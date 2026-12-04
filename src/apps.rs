//! Installed apps, their files, and the files that removed apps left behind.
//!
//! The names and the IDs come from the `Info.plist` files of the apps. They are not trusted: they select only direct
//! children of known directories in the tree, and the app does not make a path from them.

use crate::cleanup::{ancestors, extension, tidy};
use crate::{Group, NodeId, Tree};
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub struct App {
    pub name: String,
    pub bundle_id: String,
    pub node: NodeId,
    /// Files that belong to this app, in one or more groups. Groups with `certain == false` are doubtful.
    pub files: Vec<Group>,
}

/// Directories of `~/Library` where the name of an entry is the ID of its app.
const LOCATIONS: &[&str] = &[
    "Application Scripts",
    "Application Support",
    "Caches",
    "Containers",
    "Cookies",
    "Group Containers",
    "HTTPStorages",
    "LaunchAgents",
    "Logs",
    "Preferences",
    "Saved Application State",
    "WebKit",
];

/// Directories of `/Library`. Only an administrator can change them.
const SYSTEM_LOCATIONS: &[&str] =
    &["Application Support", "Caches", "LaunchAgents", "LaunchDaemons", "Logs", "Preferences", "PrivilegedHelperTools"];

/// Directories where some apps use their name, not their ID.
const NAME_LOCATIONS: &[&str] = &["Application Support", "Caches", "Logs"];

/// Bundles with an ID of their own. All of them show that an ID is in use.
const BUNDLES: &[&str] = &[
    "app",
    "appex",
    "component",
    "driver",
    "kext",
    "plugin",
    "prefpane",
    "qlgenerator",
    "saver",
    "systemextension",
    "vst",
    "vst3",
    "xpc",
];

/// Directories of macOS with a usual name, in lower case. They never belong to a different app.
const APPLE_NAMES: &[&str] = &[
    "accounts",
    "addressbook",
    "animoji",
    "app store",
    "apple",
    "assistant",
    "automator",
    "baseband",
    "books",
    "calendar",
    "calendars",
    "callhistorydb",
    "callhistorytransactions",
    "clouddocs",
    "cloudkit",
    "contacts",
    "controlcenter",
    "crashreporter",
    "default",
    "differentialprivacy",
    "diagnosticreports",
    "diskimages",
    "dock",
    "facetime",
    "familycircle",
    "fileprovider",
    "finder",
    "freeform",
    "gamekit",
    "geoservices",
    "home",
    "icloud",
    "identityservices",
    "itunes",
    "keychains",
    "knowledge",
    "mail",
    "maps",
    "messages",
    "mobilesync",
    "music",
    "notes",
    "passkit",
    "passwords",
    "photos",
    "podcasts",
    "preview",
    "quick look",
    "quicktime",
    "reminders",
    "safari",
    "shortcuts",
    "siri",
    "spotlight",
    "stickers",
    "stocks",
    "syncservices",
    "systemuiserver",
    "time machine",
    "tv",
    "voicememos",
    "wallpaper",
    "weather",
];

/// The start of IDs that macOS or its tools use, without `com.apple`.
const SYSTEM_IDS: &[&str] = &["is.workflow", "org.cups", "org.llvm", "org.swift", "homebrew.mxcl"];

/// A larger `Info.plist` is not usual. The limit also limits the depth of the data.
const MAX_PLIST: u64 = 512 * 1024;

/// The parser frees nested data recursively. This stack is sufficient for the maximum depth.
const STACK: usize = 256 << 20;

#[derive(Debug, PartialEq)]
struct Info {
    id: Option<String>,
    name: Option<String>,
}

/// All the apps and extensions in the tree.
struct Bundles {
    info: HashMap<NodeId, Info>,
    /// The outermost apps that use an ID. The ID is in lower case.
    users: HashMap<String, HashSet<NodeId>>,
    /// The tree contains the home directory and the `Applications` directory of the same disk.
    complete: bool,
}

/// An entry of a library directory.
struct Item {
    node: NodeId,
    /// The name without its extension and without the prefix of a group container.
    id: String,
    location: &'static str,
    /// The name had the prefix of a group container.
    shared: bool,
}

/// The installed apps, largest first.
pub fn installed(tree: &Tree, home: &Path) -> Vec<App> {
    let root = Path::new(tree.name(Tree::ROOT));
    let bundles = Bundles::new(tree, home);
    let mut nodes = HashSet::new();
    for dir in [root.join("Applications"), home.join("Applications")] {
        for id in tree.find(&dir).iter().flat_map(|&d| tree.children(d)).filter(|&c| tree.is_dir(c)) {
            if is_app(tree, id) {
                nodes.insert(id);
            } else {
                nodes.extend(tree.children(id).filter(|&c| is_app(tree, c)));
            }
        }
    }
    let mut apps: Vec<_> = nodes.into_iter().filter_map(|node| bundles.app(tree, node)).collect();
    apps.sort_by_key(|app| (Reverse(tree.size(app.node)), app.node));

    // The index of each group of an app.
    const CERTAIN: usize = 0;
    const SIMILAR: usize = 1;
    const SHARED: usize = 2;
    const SYSTEM: usize = 3;
    let mut found: HashMap<NodeId, [Vec<NodeId>; 4]> = apps.iter().map(|app| (app.node, Default::default())).collect();

    // Entries with the ID of an app, or of one of its extensions.
    let exclusive: HashMap<_, _> =
        apps.iter().filter(|a| bundles.is_exclusive(a)).map(|a| (a.bundle_id.as_str(), a.node)).collect();
    let library = home.join("Library");
    for item in items(tree, &library, LOCATIONS) {
        for app in bundles.users_of(&item.id) {
            let Some(groups) = found.get_mut(app) else { continue };
            let kind = match exclusive.get(item.id.as_str()) {
                _ if item.shared => SHARED,
                Some(owner) if owner == app => CERTAIN,
                _ => SIMILAR,
            };
            groups[kind].push(item.node);
        }
    }
    let system_library = Some(root.join("Library")).filter(|l| *l != library);
    for item in system_library.iter().flat_map(|l| items(tree, l, SYSTEM_LOCATIONS)) {
        for app in bundles.users_of(&item.id) {
            if let Some(groups) = found.get_mut(app) {
                groups[SYSTEM].push(item.node);
            }
        }
    }

    // Entries with the name of an app, for example `Google/Chrome` for Google Chrome.
    let mut names: HashMap<String, Vec<NodeId>> = HashMap::new();
    for app in &apps {
        let file_name = Path::new(tree.name(app.node)).file_stem().unwrap_or_default().to_string_lossy();
        for name in HashSet::from([app.name.to_lowercase(), file_name.to_lowercase()]) {
            if name.chars().count() >= 3 && !is_apple(&name) && !APPLE_NAMES.contains(&&*name) {
                names.entry(name).or_default().push(app.node);
            }
        }
    }
    let mut match_name = |name: &str, node, kind: usize| {
        for app in names.get(name).into_iter().flatten() {
            if let Some(groups) = found.get_mut(app) {
                groups[kind].push(node);
            }
        }
    };
    for (library, kind) in [(Some(&library), SIMILAR), (system_library.as_ref(), SYSTEM)] {
        for dir in library.iter().flat_map(|l| NAME_LOCATIONS.iter().filter_map(|n| tree.find(&l.join(n)))) {
            for id in tree.children(dir) {
                let name = lower_name(tree, id);
                match_name(&name, id, kind);
                if !APPLE_NAMES.contains(&&*name) {
                    for child in tree.children(id) {
                        match_name(&format!("{name} {}", lower_name(tree, child)), child, kind);
                    }
                }
            }
        }
    }

    for app in &mut apps {
        let Some([certain, similar, shared, system]) = found.remove(&app.node) else { continue };
        let groups = vec![
            group("App data", "Settings and data that only this app uses.", true, certain),
            group(
                "Possible app data",
                "The names are similar to the name of the app. Another app can use these files.",
                false,
                similar,
            ),
            group("Shared data", "Other apps of the same developer can use these files.", false, shared),
            group("Files for all users", "Only an administrator can remove these files.", false, system),
        ];
        app.files = tidy(tree, groups, 0);
    }
    apps
}

/// Files of apps that are not installed now.
///
/// All the groups are doubtful. The tree does not show apps on other disks, and command line tools, plug-ins and
/// scripts also use names of this type. Thus no name shows with certainty that nothing uses the files.
pub fn leftovers(tree: &Tree, home: &Path) -> Vec<Group> {
    let bundles = Bundles::new(tree, home);
    if !bundles.complete {
        return Vec::new();
    }
    let items: Vec<_> = items(tree, &home.join("Library"), LOCATIONS)
        .into_iter()
        .filter(|i| is_reverse_dns(&i.id) && bundles.users_of(&i.id).is_empty())
        .collect();
    // A launch agent without other files is usually a script of the user.
    let with_files: HashSet<_> =
        items.iter().filter(|i| i.location != "LaunchAgents").map(|i| i.id.to_ascii_lowercase()).collect();
    let vendors: HashSet<_> = bundles.users.keys().map(|id| vendor(id)).collect();
    let (mut removed, mut same_vendor, mut words) = (vec![], vec![], HashSet::new());
    for item in &items {
        let id = item.id.to_ascii_lowercase();
        if vendors.contains(&vendor(&id)) {
            same_vendor.push(item.node);
        } else if with_files.contains(&id) {
            removed.push(item.node);
            // `com.spotify.client` can also have a `Spotify` directory.
            words.extend(id.split('.').skip(1).filter(|w| w.len() >= 4).map(str::to_owned));
        }
    }

    let installed_words: HashSet<_> = bundles.users.keys().flat_map(|id| id.split('.')).collect();
    let names = bundles.info.values().filter_map(|i| Some(i.name.as_ref()?.to_lowercase()));
    let installed_names: HashSet<_> = bundles.info.keys().map(|&n| lower_name(tree, n)).chain(names).collect();
    let is_similar = |&id: &NodeId| {
        let name = lower_name(tree, id);
        words.contains(&name)
            && !APPLE_NAMES.contains(&&*name)
            && !installed_words.contains(&*name)
            && !installed_names.iter().any(|n| n.contains(&name))
    };
    let dirs = NAME_LOCATIONS.iter().filter_map(|l| tree.find(&home.join("Library").join(l)));
    let similar = dirs.flat_map(|d| tree.children(d)).filter(is_similar).collect();

    let groups = vec![
        group(
            "Files of removed apps",
            "No app on this disk uses these names. An app on another disk or a command line tool can use them.",
            false,
            removed,
        ),
        group(
            "Files from developers of installed apps",
            "Another app of the same developer is installed, and it can use these files.",
            false,
            same_vendor,
        ),
        group("Folders with similar names", "The names are similar to the names of removed apps.", false, similar),
    ];
    tidy(tree, groups, 1)
}

fn group(title: &str, note: &str, certain: bool, nodes: Vec<NodeId>) -> Group {
    Group { title: title.into(), note: note.into(), certain, nodes }
}

impl Bundles {
    fn new(tree: &Tree, home: &Path) -> Self {
        let is_bundle = |&id: &NodeId| {
            tree.is_dir(id)
                && extension(tree, id).is_some_and(|e| BUNDLES.contains(&&*e))
                // The apps of macOS have only `com.apple` IDs. An app in the Trash is not installed.
                && !ancestors(tree, id).any(|a| {
                    tree.name(a) == ".Trash" || (tree.name(a) == "System" && tree.parent(a) == Some(Tree::ROOT))
                })
        };
        let read = |id: NodeId| {
            let path = tree.path(id);
            let file = ["Contents/Info.plist", "Info.plist"].iter().find_map(|p| tree.find(&path.join(p)))?;
            Some((id, read_info(&tree.path(file)).ok()?))
        };
        let nodes: Vec<_> = tree.ids().filter(is_bundle).collect();
        let pool = rayon::ThreadPoolBuilder::new().stack_size(STACK).build();
        let info: HashMap<_, _> =
            pool.map(|p| p.install(|| nodes.into_par_iter().filter_map(read).collect())).unwrap_or_default();

        let mut users: HashMap<String, HashSet<NodeId>> = HashMap::new();
        for (&node, info) in &info {
            if let Some(id) = &info.id {
                let outermost = ancestors(tree, node).filter(|&a| is_app(tree, a)).last().unwrap_or(node);
                users.entry(id.to_ascii_lowercase()).or_default().insert(outermost);
            }
        }
        let root = Path::new(tree.name(Tree::ROOT));
        let applications = tree.find(&root.join("Applications"));
        let complete = root != home
            && tree.find(&home.join("Library")).is_some()
            && applications.is_some_and(|d| tree.children(d).any(|c| info.contains_key(&c)));
        Self { info, users, complete }
    }

    fn app(&self, tree: &Tree, node: NodeId) -> Option<App> {
        // An iPhone app on the Mac is in a wrapper: `Name.app/Wrapper/Name.app`.
        let wrapped = || {
            let wrapper = tree.children(node).find(|&c| tree.name(c) == "Wrapper")?;
            tree.children(wrapper).find_map(|c| self.info.get(&c))
        };
        let info = self.info.get(&node).or_else(wrapped)?;
        let file_name = || Path::new(tree.name(node)).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let name = info.name.clone().unwrap_or_else(file_name);
        Some(App { name, bundle_id: info.id.clone()?, node, files: Vec::new() })
    }

    /// The outermost apps that use this ID, or else the longest ID that it starts with.
    /// `com.foo.app.helper` belongs to `com.foo.app` if no app has exactly this ID.
    fn users_of(&self, id: &str) -> &HashSet<NodeId> {
        static NONE: std::sync::LazyLock<HashSet<NodeId>> = std::sync::LazyLock::new(HashSet::new);
        let id = id.to_ascii_lowercase();
        std::iter::successors(Some(&*id), |id| Some(id.rsplit_once('.')?.0))
            .find_map(|id| self.users.get(id))
            .unwrap_or(&NONE)
    }

    /// True if no other app uses the ID of this app, or an ID that starts with it.
    fn is_exclusive(&self, app: &App) -> bool {
        let id = app.bundle_id.to_ascii_lowercase();
        let is_related = |other: &str| other.strip_prefix(&*id).is_some_and(|r| r.is_empty() || r.starts_with('.'));
        let mut related = self.users.iter().filter(|(other, _)| is_related(other));
        self.complete && related.all(|(_, users)| users.iter().all(|&u| u == app.node))
    }
}

/// The entries of the library directories, without the data of Apple.
fn items(tree: &Tree, library: &Path, locations: &[&'static str]) -> Vec<Item> {
    let mut items = Vec::new();
    for &location in locations {
        for node in tree.find(&library.join(location)).iter().flat_map(|&d| tree.children(d)) {
            let Some(name) = tree.name(node).to_str() else { continue };
            let suffixes = [".plist", ".savedState", ".binarycookies"];
            let name = suffixes.iter().find_map(|s| name.strip_suffix(s)).unwrap_or(name);
            let id = without_group_prefix(name);
            if !is_apple(name) {
                let shared = location == "Group Containers" || id != name;
                items.push(Item { node, id: id.to_owned(), location, shared });
            }
        }
    }
    items
}

/// Removes `group.` and the team ID (10 capital letters and digits) from the name of a group container.
fn without_group_prefix(name: &str) -> &str {
    let is_team = |s: &str| s.len() == 10 && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    match name.split_once('.') {
        Some((first, rest)) if first == "group" || is_team(first) => without_group_prefix(rest),
        _ => name,
    }
}

fn is_app(tree: &Tree, id: NodeId) -> bool {
    tree.is_dir(id) && extension(tree, id).is_some_and(|e| e == "app")
}

fn lower_name(tree: &Tree, id: NodeId) -> String {
    tree.name(id).to_string_lossy().to_lowercase()
}

fn is_apple(name: &str) -> bool {
    name.to_ascii_lowercase().contains("com.apple")
}

/// The first two parts of an ID, for example `com.google`.
fn vendor(id: &str) -> &str {
    id.match_indices('.').nth(1).map_or(id, |(end, _)| &id[..end])
}

/// True if the ID has the format of a bundle ID and is not from Apple.
fn is_bundle_id(id: &str) -> bool {
    (5..=155).contains(&id.len())
        && id.contains('.')
        && id
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        && !is_apple(id)
}

/// True for names such as `com.vendor.app`. Names with two parts are frequently file names, for example `update.log`.
fn is_reverse_dns(id: &str) -> bool {
    const ENDINGS: &[&str] = &["db", "json", "lock", "log", "old", "sqlite", "tmp", "txt", "zip"];
    let first = id.split('.').next().unwrap_or_default();
    let last = id.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    let lower = id.to_ascii_lowercase();
    is_bundle_id(id)
        && id.split('.').count() >= 3
        && first.len() >= 2
        && first.bytes().all(|b| b.is_ascii_alphabetic())
        && !ENDINGS.contains(&&*last)
        && !SYSTEM_IDS.iter().any(|s| lower.starts_with(s))
}

/// A binary plist can refer to the same object many times, so a small file can make very large data.
/// The parser reads the file again for each reference. This reader stops it after a number of bytes.
struct Limited {
    data: Cursor<Vec<u8>>,
    remaining: usize,
}

impl Read for Limited {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.data.read(buffer)?;
        self.remaining = self.remaining.checked_sub(count).ok_or(io::ErrorKind::FileTooLarge)?;
        Ok(count)
    }
}

impl Seek for Limited {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.data.seek(position)
    }
}

fn read_info(path: &Path) -> io::Result<Info> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_PLIST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = Vec::new();
    file.take(MAX_PLIST).read_to_end(&mut data)?;
    parse_info(data)
}

fn parse_info(data: Vec<u8>) -> io::Result<Info> {
    let reader = Limited { remaining: 4 * MAX_PLIST as usize, data: Cursor::new(data) };
    let plist = plist::Value::from_reader(reader).map_err(|_| io::ErrorKind::InvalidData)?;
    let text = |key| plist.as_dictionary()?.get(key)?.as_string();
    // Only visible text can go to the interface.
    let clean = |name: &str| {
        let is_hidden = |c: char| {
            c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        };
        let name: String = name.chars().filter(|&c| !is_hidden(c)).take(100).collect();
        Some(name.trim().to_owned()).filter(|n| !n.is_empty())
    };
    Ok(Info {
        id: text("CFBundleIdentifier").filter(|id| is_bundle_id(id)).map(str::to_owned),
        name: ["CFBundleDisplayName", "CFBundleName"].into_iter().filter_map(text).find_map(clean),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleanup::paths;
    use crate::{Progress, scan};
    use std::fs;
    use std::path::PathBuf;

    /// A synthetic startup disk.
    struct Disk(PathBuf);

    impl Disk {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("ronus-apps-{name}-{}", std::process::id()));
            _ = fs::remove_dir_all(&path);
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn home(&self) -> PathBuf {
            self.0.join("Users/demo")
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn bundle(&self, path: &str, id: &str, name: &str) {
            let text = format!(
                "<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string>\
                <key>CFBundleName</key><string>{name}</string></dict></plist>"
            );
            self.write(&format!("{path}/Contents/Info.plist"), &text);
        }

        fn library(&self, paths: &[&str]) {
            for path in paths {
                self.write(&format!("Users/demo/Library/{path}"), "data");
            }
        }

        fn scan(&self) -> Tree {
            scan::scan(&self.0, &Progress::default()).unwrap()
        }

        /// The certainty and the sorted paths of a group. The paths are relative to the home directory or the disk.
        fn paths(&self, tree: &Tree, groups: &[Group], title: &str) -> Option<(bool, Vec<String>)> {
            let (certain, mut paths) = paths(tree, groups, title)?;
            for path in &mut paths {
                for prefix in [self.home().join("Library"), self.0.clone()] {
                    *path = path.trim_start_matches(&format!("{}/", prefix.display())).to_owned();
                }
            }
            paths.sort();
            Some((certain, paths))
        }
    }

    impl Drop for Disk {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    fn expect(certain: bool, paths: &[&str]) -> Option<(bool, Vec<String>)> {
        Some((certain, paths.iter().map(|p| p.to_string()).collect()))
    }

    #[test]
    fn separates_certain_and_doubtful_app_files() {
        let disk = Disk::new("installed");
        disk.bundle("Applications/Foo.app", "com.acme.foo", "Acme Foo");
        disk.bundle("Applications/Foo.app/Contents/PlugIns/Share.appex", "com.acme.share", "Share");
        disk.bundle("Applications/Folder/Bar.app", "org.bar.Bar", "Bar");
        disk.bundle("Users/demo/Applications/Bar copy.app", "org.bar.Bar", "Bar");
        disk.bundle("Applications/Safari.app", "com.apple.Safari", "Safari");
        disk.bundle("Applications/Evil.app", "../../../Documents", "com.apple.Mail");
        disk.bundle("Applications/Evil2.app", "net.evil.two", "com.apple.Mail");
        disk.library(&[
            "Caches/com.acme.foo/a",
            "Preferences/com.acme.foo.plist",
            "Preferences/com.acme.foo.helper.plist",
            "Preferences/com.acme.foobar.plist",
            "Saved Application State/com.acme.foo.savedState/a",
            "Containers/com.acme.share/a",
            "Containers/com.apple.Mail/a",
            "Application Support/com.apple.Mail/a",
            "Application Support/Acme/Foo/a",
            "Application Support/Acme/Other/a",
            "Group Containers/ABCDE12345.com.acme.foo/a",
            "Caches/org.bar.Bar/a",
        ]);
        disk.write("Library/LaunchDaemons/com.acme.foo.helper.plist", "data");
        let tree = disk.scan();
        let apps = installed(&tree, &disk.home());
        let app = |id: &str| apps.iter().find(|a| a.bundle_id == id).unwrap();
        assert_eq!(apps.len(), 4);

        let foo = app("com.acme.foo");
        assert_eq!(foo.name, "Acme Foo");
        assert_eq!(
            disk.paths(&tree, &foo.files, "App data"),
            expect(
                true,
                &[
                    "Caches/com.acme.foo",
                    "Preferences/com.acme.foo.plist",
                    "Saved Application State/com.acme.foo.savedState"
                ]
            )
        );
        assert_eq!(
            disk.paths(&tree, &foo.files, "Possible app data"),
            expect(
                false,
                &["Application Support/Acme/Foo", "Containers/com.acme.share", "Preferences/com.acme.foo.helper.plist"]
            )
        );
        assert_eq!(
            disk.paths(&tree, &foo.files, "Shared data"),
            expect(false, &["Group Containers/ABCDE12345.com.acme.foo"])
        );
        assert_eq!(
            disk.paths(&tree, &foo.files, "Files for all users"),
            expect(false, &["Library/LaunchDaemons/com.acme.foo.helper.plist"])
        );
        // Two copies use the same data.
        assert_eq!(disk.paths(&tree, &app("org.bar.Bar").files, "App data"), None);
        assert_eq!(
            disk.paths(&tree, &app("org.bar.Bar").files, "Possible app data"),
            expect(false, &["Caches/org.bar.Bar"])
        );
        assert!(app("net.evil.two").files.is_empty());

        // Without the `Applications` directory in the tree, another app can use the same ID.
        let tree = scan::scan(&disk.home(), &Progress::default()).unwrap();
        let apps = installed(&tree, &disk.home());
        assert!(apps.len() == 1 && apps[0].files.iter().all(|g| !g.certain));
    }

    #[test]
    fn leftovers_are_doubtful_and_never_from_installed_apps() {
        let disk = Disk::new("leftovers");
        disk.bundle("Applications/Foo.app", "com.acme.foo", "Foo");
        disk.bundle("Applications/Foo.app/Contents/Library/LoginItems/H.app", "net.helper.item", "H");
        disk.bundle("Tools/Other.app", "org.other.tool", "Other");
        disk.bundle("Users/demo/.Trash/Gone.app", "com.gone.client", "Gone");
        disk.library(&[
            "Caches/com.gone.client/a",
            "Preferences/com.gone.client.plist",
            "Application Support/Gone/a",
            "Application Support/AddressBook/a",
            "Caches/com.addressbook.x/a",
            "Caches/com.acme.foo/a",
            "Caches/com.acme.second/a",
            "Caches/net.helper.item/a",
            "Caches/org.other.tool.sub/a",
            "Caches/com.apple.Safari/a",
            "Group Containers/group.com.apple.notes/a",
            "LaunchAgents/com.me.script.plist",
            "Logs/a.b.log",
        ]);
        let tree = disk.scan();
        let groups = leftovers(&tree, &disk.home());
        let get = |title| disk.paths(&tree, &groups, title);
        assert_eq!(
            get("Files of removed apps"),
            expect(false, &["Caches/com.addressbook.x", "Caches/com.gone.client", "Preferences/com.gone.client.plist"])
        );
        assert_eq!(get("Files from developers of installed apps"), expect(false, &["Caches/com.acme.second"]));
        assert_eq!(get("Folders with similar names"), expect(false, &["Application Support/Gone"]));

        let tree = scan::scan(&disk.home(), &Progress::default()).unwrap();
        assert!(leftovers(&tree, &disk.home()).is_empty());
        fs::remove_dir_all(disk.0.join("Applications")).unwrap();
        assert!(leftovers(&disk.scan(), &disk.home()).is_empty());
    }

    #[test]
    fn rejects_incorrect_bundle_ids() {
        for id in ["", "a.b", "nodots", "com..x", ".com.x", "com.x.", "com.x/../y", "com.Apple.x", "com.x y.z"] {
            assert!(!is_bundle_id(id), "{id}");
        }
        assert!(is_bundle_id("com.foo-bar.App_1") && is_bundle_id("md.obsidian"));
    }

    #[test]
    fn hostile_plists_do_not_stop_the_app() {
        // Very deep data, at the size limit.
        let depth = MAX_PLIST as usize / 15 - 4;
        let deep = format!("<plist>{}{}</plist>", "<array>".repeat(depth), "</array>".repeat(depth));
        // Each array contains the next array two times.
        let repeated = |levels: u8| {
            let mut data = b"bplist00".to_vec();
            (1..=levels).for_each(|next| data.extend([0xa2, next, next]));
            data.push(0x09);
            let table = data.len() as u8;
            data.extend((0..=levels).map(|i| 8 + 3 * i));
            data.extend([0, 0, 0, 0, 0, 0, 1, 1]);
            [levels + 1, 0, table].iter().for_each(|&n| data.extend(u64::from(n).to_be_bytes()));
            data
        };
        let pool = rayon::ThreadPoolBuilder::new().stack_size(STACK).build().unwrap();
        pool.install(|| {
            assert_eq!(parse_info(deep.into_bytes()).unwrap(), Info { id: None, name: None });
            assert!(parse_info(deep_binary(MAX_PLIST as u32 / 10 - 10)).is_ok());
            assert!(parse_info(repeated(5)).is_ok());
            assert!(parse_info(repeated(60)).is_err());
        });
    }

    /// Dictionaries, each one inside the previous one. Each needs 10 bytes.
    fn deep_binary(depth: u32) -> Vec<u8> {
        let mut data = b"bplist00".to_vec();
        let key = depth + 1;
        for next in 1..=depth {
            data.push(0xd1);
            data.extend(&key.to_be_bytes()[1..]);
            data.extend(&next.to_be_bytes()[1..]);
        }
        data.extend([0x09, 0x51, b'k']);
        let table = data.len() as u64;
        for index in 0..=depth {
            data.extend(&(8 + 7 * index).to_be_bytes()[1..]);
        }
        data.extend(&(8 + 7 * depth + 1).to_be_bytes()[1..]);
        data.extend([0, 0, 0, 0, 0, 0, 3, 3]);
        for number in [u64::from(depth) + 2, 0, table] {
            data.extend(number.to_be_bytes());
        }
        data
    }
}
