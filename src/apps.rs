//! Installed apps, their files, and the files that removed apps left behind.
//!
//! The evidence is in this sequence: the code signature, the launch items, the links, the receipts of the installer
//! packages and the bundle IDs are exact. The start of an ID and the name of an app are not.
//!
//! All this data comes from the apps, so it is not trusted: it selects only direct entries of known directories in the
//! tree. For the program of a launch item or a link, the app only reads if it exists.

use crate::cleanup::{ancestors, extension, tidy};
use crate::scan::SF_DATALESS;
use crate::{Group, NodeId, Tree};
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::os::macos::fs::MetadataExt;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc;
use std::time::Duration;

pub struct App {
    pub name: String,
    pub bundle_id: String,
    pub node: NodeId,
    /// Files that belong to this app, in one or more groups. Groups with `certain == false` are doubtful: the note of
    /// the group tells the risk.
    pub files: Vec<Group>,
}

/// What a directory contains.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// Settings, caches and logs. They do not contain work of the user.
    Settings,
    /// The app decides what it keeps here. It can be work of the user.
    Data,
    /// The name of an entry is never an ID.
    Names,
    /// Only the hidden entries of the home directory.
    Hidden,
    PlugIn,
    AllUsers,
    /// Only entries with exact evidence.
    Command,
    Homebrew,
    Cloud,
}

/// The directories that apps write in. `~` is the home directory, and `/` is the root of the tree.
const PLACES: &[(&str, Place)] = &[
    ("~/Library/Caches", Place::Settings),
    ("~/Library/Cookies", Place::Settings),
    ("~/Library/HTTPStorages", Place::Settings),
    ("~/Library/LaunchAgents", Place::Settings),
    ("~/Library/Logs", Place::Settings),
    ("~/Library/Logs/DiagnosticReports", Place::Settings),
    ("~/Library/Logs/DiagnosticReports/Retired", Place::Settings),
    ("~/Library/Preferences", Place::Settings),
    ("~/Library/Preferences/ByHost", Place::Settings),
    ("~/Library/Saved Application State", Place::Settings),
    ("~/Library/SyncedPreferences", Place::Settings),
    ("~/Library/Application Scripts", Place::Data),
    ("~/Library/Application Support", Place::Data),
    ("~/Library/Autosave Information", Place::Data),
    ("~/Library/Containers", Place::Data),
    ("~/Library/Group Containers", Place::Data),
    ("~/Library/WebKit", Place::Data),
    ("~/Library/Application Support/CrashReporter", Place::Names),
    ("~/.cache", Place::Names),
    ("~/.config", Place::Names),
    ("~/.local/share", Place::Names),
    ("~/.local/state", Place::Names),
    ("~", Place::Hidden),
    ("~/Library/Audio/Plug-Ins/CLAP", Place::PlugIn),
    ("~/Library/Audio/Plug-Ins/Components", Place::PlugIn),
    ("~/Library/Audio/Plug-Ins/VST", Place::PlugIn),
    ("~/Library/Audio/Plug-Ins/VST3", Place::PlugIn),
    ("~/Library/ColorPickers", Place::PlugIn),
    ("~/Library/Input Methods", Place::PlugIn),
    ("~/Library/Internet Plug-Ins", Place::PlugIn),
    ("~/Library/PreferencePanes", Place::PlugIn),
    ("~/Library/QuickLook", Place::PlugIn),
    ("~/Library/Screen Savers", Place::PlugIn),
    ("~/Library/Services", Place::PlugIn),
    ("~/Library/Spotlight", Place::PlugIn),
    ("~/Library/Widgets", Place::PlugIn),
    ("/Library/Application Support", Place::AllUsers),
    ("/Library/Audio/Plug-Ins/CLAP", Place::AllUsers),
    ("/Library/Audio/Plug-Ins/Components", Place::AllUsers),
    ("/Library/Audio/Plug-Ins/HAL", Place::AllUsers),
    ("/Library/Audio/Plug-Ins/VST", Place::AllUsers),
    ("/Library/Audio/Plug-Ins/VST3", Place::AllUsers),
    ("/Library/Caches", Place::AllUsers),
    ("/Library/ColorPickers", Place::AllUsers),
    ("/Library/Extensions", Place::AllUsers),
    ("/Library/Frameworks", Place::AllUsers),
    ("/Library/Input Methods", Place::AllUsers),
    ("/Library/Internet Plug-Ins", Place::AllUsers),
    ("/Library/LaunchAgents", Place::AllUsers),
    ("/Library/LaunchDaemons", Place::AllUsers),
    ("/Library/Logs", Place::AllUsers),
    ("/Library/Logs/DiagnosticReports", Place::AllUsers),
    ("/Library/Logs/DiagnosticReports/Retired", Place::AllUsers),
    ("/Library/PreferencePanes", Place::AllUsers),
    ("/Library/Preferences", Place::AllUsers),
    ("/Library/PrivilegedHelperTools", Place::AllUsers),
    ("/Library/QuickLook", Place::AllUsers),
    ("/Library/Screen Savers", Place::AllUsers),
    ("/Library/Services", Place::AllUsers),
    ("/Library/Spotlight", Place::AllUsers),
    ("/Library/Widgets", Place::AllUsers),
    ("/Users/Shared", Place::AllUsers),
    ("/opt", Place::AllUsers),
    ("~/.local/bin", Place::Command),
    ("~/bin", Place::Command),
    ("/opt/homebrew/bin", Place::Command),
    ("/usr/local/bin", Place::Command),
    ("/opt/homebrew/Caskroom", Place::Homebrew),
    ("/usr/local/Caskroom", Place::Homebrew),
];

/// The groups of an app: the title, and the reason of the risk. The first group is certain.
const REASONS: &[(&str, &str)] = &[
    ("App data", "Settings, sign-in data, caches and logs that only this app uses."),
    ("iCloud data", "These files are in iCloud. The removal also deletes them on your other devices."),
    ("Shared data", "Another app can also use these files."),
    ("Documents and data", "These files can contain your documents, projects or messages."),
    (
        "Files for all users",
        "All the users of this Mac share these files. Only an administrator can remove some of them.",
    ),
    ("Plug-ins", "Other apps can use these plug-ins."),
    ("Commands", "Scripts and other programs can need these commands."),
    ("Homebrew record", "Homebrew needs this record to update the app."),
    ("Unconfirmed data", "The scan does not show all your apps. Another app can use these files."),
    ("Possible app data", "Only the name is similar. These files can belong to another app."),
];
const OWN: usize = 0;
const CLOUD: usize = 1;
const SHARED: usize = 2;
const WORK: usize = 3;
const ALL_USERS: usize = 4;
const PLUG_IN: usize = 5;
const COMMAND: usize = 6;
const HOMEBREW: usize = 7;
const UNCONFIRMED: usize = 8;
const SIMILAR: usize = 9;

/// Directories that an app fills again, in lower case. All other data can be work of the user.
const REBUILT: &[&str] = &[
    "cache",
    "cache_data",
    "caches",
    "code cache",
    "cookies",
    "crashpad",
    "dawncache",
    "dawngraphitecache",
    "dawnwebgpucache",
    "gpucache",
    "grshadercache",
    "httpstorages",
    "logs",
    "preferences",
    "saved application state",
    "shadercache",
    "tmp",
];

/// Bundles with an ID of their own. All of them show that an ID is in use.
const BUNDLES: &[&str] = &[
    "app",
    "appex",
    "clap",
    "colorpicker",
    "component",
    "driver",
    "kext",
    "mdimporter",
    "plugin",
    "prefpane",
    "qlgenerator",
    "saver",
    "service",
    "systemextension",
    "vst",
    "vst3",
    "wdgt",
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

/// Usual words in IDs and hidden directories. They do not identify an app. Without spaces, in lower case.
const USUAL_NAMES: &[&str] = &[
    "agent",
    "application",
    "bash",
    "bashhistory",
    "bashprofile",
    "bashrc",
    "browser",
    "cache",
    "cargo",
    "client",
    "config",
    "cups",
    "desktop",
    "editor",
    "electron",
    "git",
    "gitconfig",
    "gnupg",
    "helper",
    "launcher",
    "lesshst",
    "local",
    "macos",
    "main",
    "netrc",
    "npm",
    "player",
    "profile",
    "rustup",
    "share",
    "ssh",
    "state",
    "trash",
    "viminfo",
    "zprofile",
    "zsh",
    "zshenv",
    "zshhistory",
    "zshrc",
    "zshsessions",
];

/// The start of IDs that macOS or its tools use, without `com.apple`.
const SYSTEM_IDS: &[&str] = &["is.workflow", "org.cups", "org.llvm", "org.swift", "homebrew.mxcl"];

/// A larger `Info.plist` is not usual. The limit also limits the depth of the data.
const MAX_PLIST: u64 = 512 * 1024;

/// The parser frees nested data recursively. This stack is sufficient for the maximum depth.
const STACK: usize = 256 << 20;

#[derive(Debug, Default, PartialEq)]
struct Info {
    id: Option<String>,
    /// The names that can go to the interface. The first one is the best.
    names: Vec<String>,
    executable: Option<String>,
    /// The privileged helpers that the app can install (`SMPrivilegedExecutables`).
    helpers: Vec<String>,
    /// The application groups, from the code signature. Each is the name of a directory in `Group Containers`.
    groups: Vec<String>,
    /// The iCloud containers, from the code signature.
    clouds: Vec<String>,
}

/// An entry of one of the places.
struct Item {
    node: NodeId,
    place: Place,
    /// The ID of the app in lower case, or the name without its extension.
    id: String,
    /// The apps that exact evidence shows, without the ID.
    apps: HashSet<NodeId>,
    /// The program that a launch item starts, or the target of a link.
    target: Option<PathBuf>,
}

/// All the apps and extensions in the tree, and the entries of the places.
struct Evidence {
    info: HashMap<NodeId, Info>,
    /// The outermost apps that use an ID or an application group, in lower case.
    users: HashMap<String, HashSet<NodeId>>,
    items: Vec<Item>,
    /// The tree contains the home directory and the `Applications` directory of the same disk.
    complete: bool,
    /// The application groups of all the installed apps are known.
    signatures_read: bool,
}

/// The installed apps, largest first.
///
/// This function reads the property lists and the code signatures of the apps, and starts `pkgutil` one time.
pub fn installed(tree: &Tree, home: &Path) -> Vec<App> {
    with_large_stack(|| find_installed(tree, home))
}

/// Files of apps that are not installed now.
///
/// All the groups are doubtful. The tree does not show apps on other disks, and command line tools, plug-ins and
/// scripts also use names of this type. Thus no name shows with certainty that nothing uses the files.
pub fn leftovers(tree: &Tree, home: &Path) -> Vec<Group> {
    with_large_stack(|| find_leftovers(tree, home))
}

fn with_large_stack<T: Default + Send>(work: impl FnOnce() -> T + Send) -> T {
    rayon::ThreadPoolBuilder::new().stack_size(STACK).build().map(|pool| pool.install(work)).unwrap_or_default()
}

fn find_installed(tree: &Tree, home: &Path) -> Vec<App> {
    let root = Path::new(tree.name(Tree::ROOT));
    let mut evidence = Evidence::new(tree, home);
    let mut apps: Vec<_> = app_nodes(tree, home).into_iter().filter_map(|node| evidence.app(tree, node)).collect();
    apps.sort_by_key(|app| (Reverse(tree.size(app.node)), app.node));
    if evidence.complete && tree.find(&root.join("private/var/db/receipts")).is_some() {
        evidence.add_receipts(tree, root);
    }

    let names = names(tree, &evidence, &apps);
    let mut found: HashMap<_, _> = apps.iter().map(|app| (app.node, vec![Vec::new(); REASONS.len()])).collect();
    let mut add = |apps: &HashSet<NodeId>, node, reason: usize| {
        for app in apps {
            if let Some(groups) = found.get_mut(app) {
                groups[reason].push(node);
            }
        }
    };
    for item in &evidence.items {
        let exact = evidence.exact_users(item);
        if !exact.is_empty() {
            add(&exact, item.node, reason(tree, &evidence, item, exact.len()));
            continue;
        }
        let similar = evidence.similar_users(item);
        add(similar, item.node, SIMILAR);
        if !similar.is_empty() || matches!(item.place, Place::Command | Place::Homebrew | Place::Cloud) {
            continue;
        }
        let name = simple(&item.id);
        if let Some(apps) = names.get(&name) {
            add(apps, item.node, SIMILAR);
        }
        // For example `Google/Chrome` for Google Chrome, or `JetBrains/PyCharm2026.1` for PyCharm.
        if tree.is_dir(item.node) && !is_apple_name(&name) && !matches!(item.place, Place::Hidden | Place::PlugIn) {
            for child in tree.children(item.node).filter(|&c| !is_apple(&lower_name(tree, c))) {
                let child_name = simple(&lower_name(tree, child));
                let product = child_name.trim_end_matches(|c: char| c.is_ascii_digit());
                let with_vendor = names.get(&format!("{name}{child_name}")).into_iter().flatten().copied();
                let is_vendor = |app: &&NodeId| {
                    let id = evidence.info.get(app).and_then(|i| i.id.as_deref()).unwrap_or_default();
                    id.split('.').nth(1).is_some_and(|v| v.len() >= 3 && name.starts_with(&simple(v)))
                };
                let own = [&*child_name, product]
                    .into_iter()
                    .filter_map(|n| names.get(n))
                    .flatten()
                    .filter(is_vendor)
                    .copied();
                add(&with_vendor.chain(own).collect(), child, SIMILAR);
            }
        }
    }

    for app in &mut apps {
        let groups = found.remove(&app.node).unwrap_or_default().into_iter().enumerate();
        let groups = groups.map(|(i, nodes)| group(REASONS[i].0, REASONS[i].1, i == OWN, nodes)).collect();
        app.files = tidy(tree, groups, 0);
    }
    apps
}

/// The `Applications` directories. The root of the tree can be the last or the second one.
fn app_dirs(tree: &Tree, home: &Path) -> impl Iterator<Item = NodeId> {
    let root = Path::new(tree.name(Tree::ROOT));
    let dirs = [root.join("Applications"), home.join("Applications"), "/Applications".into()];
    dirs.into_iter().filter_map(|dir| tree.find(&dir))
}

/// The apps in the `Applications` directories, and in the folders there.
fn app_nodes(tree: &Tree, home: &Path) -> HashSet<NodeId> {
    let mut nodes = HashSet::new();
    for dir in app_dirs(tree, home) {
        for id in tree.children(dir).filter(|&c| tree.is_dir(c)) {
            if is_app(tree, id) {
                nodes.insert(id);
            } else {
                nodes.extend(tree.children(id).filter(|&c| is_app(tree, c)));
            }
        }
    }
    nodes
}

/// The reason for the group of an item that exact evidence connects to `users` apps.
fn reason(tree: &Tree, evidence: &Evidence, item: &Item, users: usize) -> usize {
    // An installer can also use the directory of its developer, where other apps have data.
    let is_general = || item.place == Place::AllUsers && tree.is_dir(item.node) && !item.id.contains('.');
    // An app with a signature that nobody can read can also use the container.
    let is_unclear_group = || {
        let parent = tree.parent(item.node);
        !evidence.signatures_read && parent.is_some_and(|p| lower_name(tree, p) == "group containers")
    };
    match item.place {
        Place::Cloud => CLOUD,
        Place::Command => COMMAND,
        Place::Homebrew => HOMEBREW,
        _ if users > 1 || is_general() || is_unclear_group() => SHARED,
        Place::AllUsers => ALL_USERS,
        Place::PlugIn => PLUG_IN,
        Place::Names | Place::Hidden => SIMILAR,
        _ if !evidence.complete => UNCONFIRMED,
        Place::Data if can_contain_work(tree, item.node) => WORK,
        Place::Data | Place::Settings => OWN,
    }
}

/// True if the directory contains a file that the app does not make again.
fn can_contain_work(tree: &Tree, node: NodeId) -> bool {
    let mut pending = vec![node];
    while let Some(id) = pending.pop() {
        let name = lower_name(tree, id);
        if tree.is_dir(id) {
            if id == node || !REBUILT.contains(&&*name) {
                pending.extend(tree.children(id));
            }
            continue;
        }
        let is_system = name == ".ds_store" || name == ".com.apple.containermanagerd.metadata.plist";
        // A container has links to directories of the user. Their removal does not remove the directories.
        if !is_system && !name.ends_with(".log") && tree.path(id).read_link().is_err() {
            return true;
        }
    }
    false
}

/// The names of the apps, without spaces and in lower case.
fn names(tree: &Tree, evidence: &Evidence, apps: &[App]) -> HashMap<String, HashSet<NodeId>> {
    let mut names: HashMap<String, HashSet<NodeId>> = HashMap::new();
    for app in apps {
        let file_name = Path::new(tree.name(app.node)).file_stem().unwrap_or_default().to_string_lossy();
        let info = evidence.info.get(&app.node);
        let in_info = info.iter().flat_map(|i| i.names.iter().chain(&i.executable)).map(String::as_str);
        // `com.microsoft.VSCode` also uses `.vscode`.
        let in_id = app.bundle_id.rsplit('.').next();
        for name in in_info.chain(in_id).chain([&*file_name, &*app.name]) {
            let (simple, is_apple) = (simple(name), is_apple(name));
            let is_usual = USUAL_NAMES.contains(&&*simple) || is_apple_name(&simple);
            if simple.chars().count() >= 3 && !is_apple && !is_usual {
                names.entry(simple).or_default().insert(app.node);
            }
        }
    }
    names
}

fn find_leftovers(tree: &Tree, home: &Path) -> Vec<Group> {
    let evidence = Evidence::new(tree, home);
    if !evidence.complete {
        return Vec::new();
    }
    let (mut settings, mut data, mut all_users, mut same_vendor) = (vec![], vec![], vec![], vec![]);
    let (mut launch, mut commands, mut words) = (vec![], vec![], HashSet::new());
    let unused = evidence.items.iter().filter(|i| {
        matches!(i.place, Place::Settings | Place::Data | Place::AllUsers | Place::Command)
            && evidence.exact_users(i).is_empty()
            && evidence.similar_users(i).is_empty()
    });
    let unused: Vec<_> = unused.map(|item| (item, without_group_prefix(&item.id))).collect();
    let is_launch_item =
        |item: &Item| tree.parent(item.node).is_some_and(|p| lower_name(tree, p).starts_with("launch"));
    // A launch item without other files is usually a script of the user.
    let with_files: HashSet<_> = unused.iter().filter(|(i, _)| !is_launch_item(i)).map(|(_, id)| *id).collect();
    let vendors: HashSet<_> = evidence.users.keys().map(|id| vendor(without_group_prefix(id))).collect();
    for &(item, id) in &unused {
        let is_gone = item.target.as_deref().is_some_and(is_gone);
        if item.place == Place::Command {
            if is_gone {
                commands.push(item.node);
            }
        } else if is_gone && is_launch_item(item) {
            launch.push(item.node);
        } else if !is_reverse_dns(id) || !with_files.contains(id) {
        } else if vendors.contains(vendor(id)) {
            same_vendor.push(item.node);
        } else {
            // `com.spotify.client` can also have a `Spotify` directory.
            words.extend(id.split('.').skip(1).filter(|w| w.len() >= 4).map(str::to_owned));
            match item.place {
                Place::AllUsers => &mut all_users,
                Place::Data if can_contain_work(tree, item.node) => &mut data,
                _ => &mut settings,
            }
            .push(item.node);
        }
    }

    let installed_words: HashSet<_> = evidence.users.keys().flat_map(|id| id.split('.')).collect();
    let names = evidence.info.values().flat_map(|i| &i.names).map(|n| n.to_lowercase());
    let installed_names: HashSet<_> = evidence.info.keys().map(|&n| lower_name(tree, n)).chain(names).collect();
    let is_similar = |&id: &NodeId| {
        let name = lower_name(tree, id);
        let word = name.trim_start_matches('.');
        words.contains(word)
            && !is_apple_name(word)
            && !USUAL_NAMES.contains(&word)
            && !installed_words.contains(word)
            && !installed_names.iter().any(|n| n.contains(word))
    };
    let named = |i: &&Item| !matches!(i.place, Place::Command | Place::Homebrew | Place::Cloud | Place::PlugIn);
    let similar = evidence.items.iter().filter(named).map(|i| i.node).filter(is_similar).collect();

    let groups = [
        (
            "Files of removed apps",
            "No app on this disk uses these names. An app on another disk or a command line tool can use them.",
            settings,
        ),
        (
            "Documents and data of removed apps",
            "No app on this disk uses these names, but the files can contain your documents, projects or messages.",
            data,
        ),
        (
            "Files from developers of installed apps",
            "Another app of the same developer is installed, and it can use these files.",
            same_vendor,
        ),
        (
            "Background items without a program",
            "These items start a program that is not on this disk. It can be on another disk.",
            launch,
        ),
        ("Commands without a program", "These links point to an app that is not on this disk.", commands),
        (
            "Files of removed apps for all users",
            "All the users of this Mac share these files. Only an administrator can remove some of them.",
            all_users,
        ),
        ("Folders with similar names", "The names are similar to the names of removed apps.", similar),
    ];
    tidy(tree, groups.into_iter().map(|(title, note, nodes)| group(title, note, false, nodes)).collect(), 0)
}

/// True if the file does not exist on a disk that is always available.
fn is_gone(path: &Path) -> bool {
    path.is_absolute()
        && !path.starts_with("/Volumes")
        && !path.starts_with("/Network")
        && matches!(path.try_exists(), Ok(false))
}

fn group(title: &str, note: &str, certain: bool, nodes: Vec<NodeId>) -> Group {
    Group { title: title.into(), note: note.into(), certain, nodes }
}

impl Evidence {
    fn new(tree: &Tree, home: &Path) -> Self {
        let is_bundle = |&id: &NodeId| {
            tree.is_dir(id)
                && extension(tree, id).is_some_and(|e| BUNDLES.contains(&&*e))
                // The apps of macOS have only `com.apple` IDs. An app in the Trash is not installed.
                && !ancestors(tree, id).any(|a| {
                    tree.name(a) == ".Trash" || (tree.name(a) == "System" && tree.parent(a) == Some(Tree::ROOT))
                })
        };
        // If the scan did not read all of these directories, an app can be missing.
        let signatures_read =
            AtomicBool::new(app_dirs(tree, home).all(|dir| !tree.is_unread(dir) && !tree.is_in_cloud(dir)));
        let fail = |id: NodeId| {
            if ancestors(tree, id).any(|a| tree.name(a) == "Applications") {
                signatures_read.store(false, Relaxed);
            }
        };
        let read = |id: NodeId| {
            let path = tree.path(id);
            let file = ["Contents/Info.plist", "Info.plist"].iter().find_map(|p| tree.find(&path.join(p)));
            if file.is_none() && tree.is_unread(id) {
                fail(id);
            }
            let Ok(plist) = read_plist(&tree.path(file?)) else {
                fail(id);
                return None;
            };
            let mut info = parse_info(&plist);
            let program = info
                .executable
                .as_ref()
                .and_then(|e| tree.find(&path.join("Contents/MacOS").join(e)).or_else(|| tree.find(&path.join(e))));
            let signed = match program {
                Some(program) => open(&tree.path(program)).ok().and_then(|file| entitlements(&file)),
                None => (!tree.is_unread(id)).then_some(None),
            };
            if signed.is_none() {
                fail(id);
            }
            if let Some(signed) = signed.flatten() {
                let texts = |keys: &[&str]| {
                    let value = |k: &&str| signed.as_dictionary()?.get(k);
                    keys.iter().flat_map(|k| texts(value(k))).filter(|id| is_bundle_id(id)).collect()
                };
                info.groups = texts(&["com.apple.security.application-groups"]);
                info.clouds = texts(&[
                    "com.apple.developer.icloud-container-identifiers",
                    "com.apple.developer.ubiquity-container-identifiers",
                ]);
            }
            Some((id, info))
        };
        let nodes: Vec<_> = tree.ids().filter(is_bundle).collect();
        let info: HashMap<_, _> = nodes.into_par_iter().filter_map(read).collect();

        let mut users: HashMap<String, HashSet<NodeId>> = HashMap::new();
        for (&node, info) in &info {
            let outermost = ancestors(tree, node).filter(|&a| is_app(tree, a)).last().unwrap_or(node);
            for id in info.id.iter().chain(&info.helpers).chain(&info.groups) {
                users.entry(id.to_ascii_lowercase()).or_default().insert(outermost);
            }
        }
        let root = Path::new(tree.name(Tree::ROOT));
        let applications = tree.find(&root.join("Applications"));
        let complete = root != home
            && tree.find(&home.join("Library")).is_some()
            && applications.is_some_and(|d| tree.children(d).any(|c| info.contains_key(&c)));
        let mut evidence =
            Self { info, users, items: Vec::new(), complete, signatures_read: signatures_read.into_inner() };
        evidence.add_items(tree, root, home);
        evidence
    }

    fn add_items(&mut self, tree: &Tree, root: &Path, home: &Path) {
        let mut places: Vec<_> = PLACES
            .iter()
            .filter(|(path, _)| path.starts_with('~') || root != home)
            .filter_map(|&(path, place)| {
                let (base, path) = path.split_at(1);
                let base = if base == "~" { home } else { root };
                let relative = path.trim_start_matches('/');
                Some((if relative.is_empty() { tree.find(base) } else { tree.find(&base.join(relative)) }?, place))
            })
            .collect();
        // The caches and temporary files of each user: `/private/var/folders/xx/name/C/com.vendor.app`.
        let folders = tree.find(&root.join("private/var/folders"));
        let folders = folders.iter().flat_map(|&f| tree.children(f)).flat_map(|f| tree.children(f));
        let folders = folders.flat_map(|f| tree.children(f));
        let is_known = |&f: &NodeId| ["0", "C", "T", "X"].iter().any(|n| tree.name(f) == *n);
        places.extend(folders.filter(is_known).map(|f| (f, Place::Settings)));

        // A place must never be an item.
        let reserved: HashSet<_> =
            places.iter().flat_map(|&(p, _)| std::iter::once(p).chain(ancestors(tree, p))).collect();
        for (dir, place) in places {
            let entries = tree.children(dir).filter(|c| !reserved.contains(c));
            let items: Vec<_> = entries.filter_map(|node| self.item(tree, node, place)).collect();
            self.items.extend(items);
        }

        // The content of an iCloud container. macOS controls the container.
        let documents = home.join("Library/Mobile Documents");
        for (&node, info) in &self.info {
            let outermost = ancestors(tree, node).filter(|&a| is_app(tree, a)).last().unwrap_or(node);
            for name in info.clouds.iter().map(|c| c.replace('.', "~")) {
                for node in tree.find(&documents.join(name)).iter().flat_map(|&c| tree.children(c)) {
                    let apps = HashSet::from([outermost]);
                    self.items.push(Item { node, place: Place::Cloud, id: String::new(), apps, target: None });
                }
            }
        }
    }

    /// `None` for an entry of Apple, and for an entry that is not useful without more evidence.
    fn item(&self, tree: &Tree, node: NodeId, place: Place) -> Option<Item> {
        let name = tree.name(node).to_str()?;
        let parent = lower_name(tree, tree.parent(node)?);
        let path = || tree.path(node);
        let mut item = Item { node, place, id: stem(name).to_ascii_lowercase(), apps: HashSet::new(), target: None };
        if place == Place::Hidden {
            item.id = name.strip_prefix('.')?.to_ascii_lowercase();
        } else if place == Place::Command {
            let target = path().read_link().ok().map(|t| resolve(tree, node, &t));
            item.apps.extend(target.as_deref().and_then(|t| app_at(tree, t)));
            item.target = target.filter(|t| app_part(t).is_some());
        } else if place == Place::Homebrew {
            // Homebrew moves the app, and leaves a link to it in `Caskroom/<name>/<version>`.
            let links = tree.children(node).flat_map(|version| tree.children(version));
            let links = links.filter(|&l| !tree.is_dir(l) && extension(tree, l).is_some_and(|e| e == "app"));
            item.apps.extend(links.filter_map(|l| app_at(tree, &resolve(tree, l, &tree.path(l).read_link().ok()?))));
        } else if parent == "launchagents" || parent == "launchdaemons" {
            if let Ok(plist) = read_plist(&path()) {
                let value = |key: &str| plist.as_dictionary()?.get(key);
                let program = texts(value("Program")).chain(texts(value("ProgramArguments"))).next();
                item.target = program.map(PathBuf::from);
                item.apps.extend(item.target.as_deref().and_then(|t| app_at(tree, t)));
                for id in texts(value("AssociatedBundleIdentifiers")) {
                    item.apps.extend(self.users.get(&id.to_ascii_lowercase()).into_iter().flatten());
                }
            }
        } else if parent == "diagnosticreports" || parent == "retired" {
            item.id = reported_app(&path())?.to_ascii_lowercase();
        } else if is_uuid(name) {
            // The container of an iPhone app.
            let plist = read_plist(&path().join(".com.apple.containermanagerd.metadata.plist")).ok()?;
            item.id = texts(plist.as_dictionary()?.get("MCMMetadataIdentifier")).next()?.to_ascii_lowercase();
        } else if let Some(id) = self.info.get(&node).and_then(|i| i.id.as_ref()) {
            item.id = id.to_ascii_lowercase();
        }
        (!is_apple(name) && !is_apple(&item.id)).then_some(item)
    }

    /// Adds the apps of the installer packages to the items that the same packages installed.
    fn add_receipts(&mut self, tree: &Tree, root: &Path) {
        let apps = self.info.keys().filter(|&&n| is_app(tree, n)).map(|&n| (tree.path(n), n));
        let known = apps.chain(self.items.iter().map(|i| (tree.path(i.node), i.node))).collect();
        for package in packages(root, &known) {
            let (apps, files): (HashSet<_>, HashSet<_>) = package.into_iter().partition(|n| is_app(tree, *n));
            for item in self.items.iter_mut().filter(|i| files.contains(&i.node)) {
                item.apps.extend(&apps);
            }
        }
    }

    /// The apps that use this item, from exact evidence.
    fn exact_users(&self, item: &Item) -> HashSet<NodeId> {
        let mut users = item.apps.clone();
        if !matches!(item.place, Place::Names | Place::Hidden) {
            users.extend(self.users.get(&item.id).into_iter().flatten());
            // A name such as `com.vendor` can be the ID of one app and the directory of all the apps of the vendor.
            if !users.is_empty() && item.id.matches('.').count() == 1 {
                let is_below = |id: &str| id.strip_prefix(&*item.id).is_some_and(|r| r.starts_with('.'));
                users.extend(self.users.iter().filter(|(id, _)| is_below(id)).flat_map(|(_, u)| u));
            }
        }
        users.remove(&item.node);
        users
    }

    /// The apps with the longest ID that the ID of this item starts with.
    fn similar_users(&self, item: &Item) -> &HashSet<NodeId> {
        static NONE: std::sync::LazyLock<HashSet<NodeId>> = std::sync::LazyLock::new(HashSet::new);
        let prefixes = |id| std::iter::successors(Some(id), |id: &&str| Some(id.rsplit_once('.')?.0));
        prefixes(&*item.id)
            .chain(prefixes(without_group_prefix(&item.id)))
            .filter_map(|id| self.users.get(id))
            .find(|users| users.iter().any(|&u| u != item.node))
            .unwrap_or(&NONE)
    }

    fn app(&self, tree: &Tree, node: NodeId) -> Option<App> {
        // An iPhone app on the Mac is in a wrapper: `Name.app/Wrapper/Name.app`.
        let wrapped = || {
            let wrapper = tree.children(node).find(|&c| tree.name(c) == "Wrapper")?;
            tree.children(wrapper).find_map(|c| self.info.get(&c))
        };
        let info = self.info.get(&node).or_else(wrapped)?;
        let file_name = || Path::new(tree.name(node)).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let name = info.names.first().cloned().unwrap_or_else(file_name);
        Some(App { name, bundle_id: info.id.clone()?, node, files: Vec::new() })
    }
}

/// The known nodes that each installer package installed.
fn packages(root: &Path, known: &HashMap<PathBuf, NodeId>) -> Vec<Vec<NodeId>> {
    let run = |arguments: &[&str]| -> Option<String> {
        let mut command = Command::new("/usr/sbin/pkgutil");
        command.arg("--volume").arg(root).args(arguments).stdin(Stdio::null()).stderr(Stdio::null());
        let mut child = command.stdout(Stdio::piped()).spawn().ok()?;
        let output = child.stdout.take()?;
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut data = Vec::new();
            let result = output.take(256 << 20).read_to_end(&mut data);
            _ = sender.send(result.map(|_| data));
        });
        let data = receiver.recv_timeout(Duration::from_secs(15));
        _ = child.kill();
        _ = child.wait();
        Some(String::from_utf8_lossy(&data.ok()?.ok()?).into_owned())
    };
    let list = run(&["--pkgs"]).unwrap_or_default();
    let ids = list.lines().filter(|id| !id.is_empty() && !id.starts_with('-') && !is_apple(id));
    let arguments: Vec<_> = ids.flat_map(|id| ["--pkg-info", id, "--files", id]).collect();
    if arguments.is_empty() {
        return Vec::new();
    }
    let (mut packages, mut base) = (Vec::new(), root.to_owned());
    for line in run(&arguments).unwrap_or_default().lines() {
        if line.starts_with("package-id: ") {
            packages.push(Vec::new());
        } else if let Some(location) = line.strip_prefix("location:") {
            base = root.join(location.trim().trim_start_matches('/'));
        } else if let (Some(package), false) = (packages.last_mut(), line.is_empty()) {
            package.extend(known.get(&base.join(line.trim_start_matches('/'))));
        }
    }
    packages
}

/// The absolute target of a link, without `..`.
fn resolve(tree: &Tree, link: NodeId, target: &Path) -> PathBuf {
    let mut path = PathBuf::new();
    for part in tree.path(link).parent().unwrap_or(Path::new("/")).join(target).components() {
        if part == Component::ParentDir {
            path.pop();
        } else {
            path.push(part);
        }
    }
    path
}

/// The path of the outermost app that contains this path.
fn app_part(path: &Path) -> Option<&Path> {
    let is_app = |p: &&Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app"));
    path.ancestors().filter(is_app).last()
}

fn app_at(tree: &Tree, path: &Path) -> Option<NodeId> {
    tree.find(app_part(path)?).filter(|&n| is_app(tree, n))
}

/// The name without the parts that macOS and the usual libraries add to an ID.
fn stem(name: &str) -> &str {
    let suffixes = [".plist", ".savedState", ".binarycookies", ".code_sign_clone"];
    let name = suffixes.iter().find_map(|s| name.strip_suffix(s)).unwrap_or(name);
    // `ByHost` has the UUID of the Mac after the ID.
    let uuid = name.len().checked_sub(36).filter(|&i| i > 1 && name.is_char_boundary(i) && is_uuid(&name[i..]));
    let name = uuid.map_or(name, |i| name[..i].trim_end_matches(['.', '_']));
    // The updater of Electron apps.
    name.strip_suffix(".ShipIt").unwrap_or(name)
}

fn is_uuid(text: &str) -> bool {
    let is_valid = |(i, b): (usize, u8)| if [8, 13, 18, 23].contains(&i) { b == b'-' } else { b.is_ascii_hexdigit() };
    text.len() == 36 && text.bytes().enumerate().all(is_valid)
}

/// Removes `group.` and the team ID (10 letters and digits) from the name of a group container.
fn without_group_prefix(name: &str) -> &str {
    let is_team = |s: &str| {
        s.len() == 10 && s.bytes().any(|b| b.is_ascii_digit()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
    };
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

/// Only the letters and the digits, in lower case.
fn simple(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn is_apple_name(name: &str) -> bool {
    let name = simple(name);
    APPLE_NAMES.iter().any(|a| simple(a) == name)
}

fn is_apple(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("com.apple") || name.contains("com~apple")
}

/// The first two parts of an ID, for example `com.google`.
fn vendor(id: &str) -> &str {
    id.match_indices('.').nth(1).map_or(id, |(end, _)| &id[..end])
}

/// True if the text can be one name in a path.
fn is_plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\0'])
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

/// Does not follow a symbolic link, does not wait for a pipe, and does not download a file from the cloud.
fn open(path: &Path) -> io::Result<File> {
    if path.symlink_metadata()?.st_flags() & SF_DATALESS != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(io::ErrorKind::InvalidData.into()) }
}

fn read_plist(path: &Path) -> io::Result<plist::Value> {
    let file = open(path)?;
    if file.metadata()?.len() > MAX_PLIST {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let mut data = Vec::new();
    file.take(MAX_PLIST).read_to_end(&mut data)?;
    parse_plist(data)
}

/// Call this function only in `with_large_stack`.
fn parse_plist(data: Vec<u8>) -> io::Result<plist::Value> {
    let reader = Limited { remaining: 4 * MAX_PLIST as usize, data: Cursor::new(data) };
    plist::Value::from_reader(reader).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// One text, or the texts of an array.
fn texts(value: Option<&plist::Value>) -> impl Iterator<Item = String> {
    let array = value.and_then(|v| v.as_array()).into_iter().flatten();
    value.into_iter().chain(array).filter_map(|v| Some(v.as_string()?.to_owned())).collect::<Vec<_>>().into_iter()
}

fn parse_info(plist: &plist::Value) -> Info {
    let value = |key: &str| plist.as_dictionary()?.get(key);
    let text = |key| value(key)?.as_string();
    // Only visible text can go to the interface.
    let clean = |name: &str| {
        let is_hidden = |c: char| {
            c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        };
        let name: String = name.chars().filter(|&c| !is_hidden(c)).take(100).collect();
        Some(name.trim().to_owned()).filter(|n| !n.is_empty())
    };
    let helpers = value("SMPrivilegedExecutables").and_then(|v| v.as_dictionary()).into_iter().flat_map(|d| d.keys());
    Info {
        id: text("CFBundleIdentifier").filter(|id| is_bundle_id(id)).map(str::to_owned),
        names: ["CFBundleDisplayName", "CFBundleName"].into_iter().filter_map(text).filter_map(clean).collect(),
        executable: text("CFBundleExecutable").filter(|e| is_plain(e)).map(str::to_owned),
        helpers: helpers.filter(|id| is_bundle_id(id)).cloned().collect(),
        ..Info::default()
    }
}

/// The bundle ID in a crash report. The first line is a JSON object with the metadata.
fn reported_app(path: &Path) -> Option<String> {
    let mut start = Vec::new();
    open(path).ok()?.take(4096).read_to_end(&mut start).ok()?;
    let start = String::from_utf8_lossy(&start);
    let (_, value) = start.lines().next()?.split_once("\"bundleID\"")?;
    let id = value.trim_start_matches([' ', ':']).strip_prefix('"')?.split('"').next()?;
    is_bundle_id(id).then(|| id.to_owned())
}

/// The entitlements in the code signature of a program. The constants are from `mach-o/loader.h`, `mach-o/fat.h` and
/// `cs_blobs.h`. This does not make sure that the signature is valid.
///
/// `None` if the data is damaged or not readable, and `Some(None)` if the program has no entitlements.
fn entitlements(file: &File) -> Option<Option<plist::Value>> {
    if file.metadata().ok()?.len() < 28 {
        return Some(None);
    }
    let read = |offset: u64, length: u64| {
        let mut data = vec![0; usize::try_from(length).ok().filter(|&l| l <= MAX_PLIST as usize)?];
        file.read_exact_at(&mut data, offset).ok().map(|()| data)
    };
    let big = |data: &[u8], at: usize| Some(u32::from_be_bytes(*data.get(at..)?.first_chunk()?));
    let little = |data: &[u8], at: usize| Some(u32::from_le_bytes(*data.get(at..)?.first_chunk()?));

    // All the architectures of a universal program have the same entitlements.
    let start = read(0, 28)?;
    let base = match big(&start, 0)? {
        0xcafe_babe => big(&start, 16)?.into(),
        0xcafe_babf => u64::from(big(&start, 16)?) << 32 | u64::from(big(&start, 20)?),
        _ => 0,
    };
    let header = read(base, 28)?;
    let header_size = match little(&header, 0)? {
        0xfeed_facf => 32,
        0xfeed_face => 28,
        _ => return Some(None),
    };
    let commands = read(base.checked_add(header_size)?, little(&header, 20)?.into())?;
    let mut at = 0;
    while at != commands.len() && little(&commands, at)? != 0x1d {
        at = at.checked_add(little(&commands, at + 4)? as usize).filter(|&next| next > at)?;
    }
    if at == commands.len() {
        return Some(None);
    }
    let signature = base.checked_add(little(&commands, at + 8)?.into())?;
    let start = read(signature, 12)?;
    if big(&start, 0)? != 0xfade_0cc0 {
        return None;
    }
    let index = read(signature.checked_add(12)?, u64::from(big(&start, 8)?) * 8)?;
    let find = |kind| index.as_chunks::<8>().0.iter().find(|entry| big(*entry, 0) == Some(kind));
    let Some(entry) = find(5) else {
        // Kind 7 has the same data in a format that this function does not read.
        return find(7).is_none().then_some(None);
    };
    let blob = signature.checked_add(big(entry, 4)?.into())?;
    let start = read(blob, 8)?;
    let length = u64::from(big(&start, 4)?).checked_sub(8).filter(|_| big(&start, 0) == Some(0xfade_7171))?;
    parse_plist(read(blob.checked_add(8)?, length)?).ok().map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Progress, scan};
    use std::fs;
    use std::os::unix::fs::symlink;

    /// A synthetic startup disk.
    struct Disk(PathBuf);

    impl Disk {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("diskobra-apps-{name}-{}", std::process::id()));
            _ = fs::remove_dir_all(&path);
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn home(&self) -> PathBuf {
            self.0.join("Users/n")
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn files(&self, paths: &[&str]) {
            paths.iter().for_each(|path| self.write(path, "data"));
        }

        fn library(&self, paths: &[&str]) {
            paths.iter().for_each(|path| self.write(&format!("Users/n/Library/{path}"), "data"));
        }

        fn link(&self, path: &str, target: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            symlink(target, path).unwrap();
        }

        /// `more` has additional keys of the property list.
        fn bundle(&self, path: &str, id: &str, name: &str, more: &str) {
            let text = format!(
                "<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string>\
                <key>CFBundleExecutable</key><string>program</string>\
                <key>CFBundleName</key><string>{name}</string>{more}</dict></plist>"
            );
            self.write(&format!("{path}/Contents/Info.plist"), &text);
        }

        /// Adds a signed program to a bundle. The values are arrays of entitlements.
        fn sign(&self, bundle: &str, entitlements: &[(&str, &str)]) {
            let values = entitlements.iter().map(|(k, v)| format!("<key>{k}</key><array><string>{v}</string></array>"));
            let text = format!("<plist version=\"1.0\"><dict>{}</dict></plist>", values.collect::<String>());
            self.write("entitlements.plist", &text);
            let program = self.0.join("program");
            fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
            let mut command = Command::new("/usr/bin/codesign");
            command.args(["--force", "--sign", "-", "--entitlements"]).arg(self.0.join("entitlements.plist"));
            assert!(command.arg(&program).stderr(Stdio::null()).status().unwrap().success());
            let target = self.0.join(bundle).join("Contents/MacOS/program");
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::rename(program, target).unwrap();
        }

        fn scan(&self) -> Tree {
            scan::scan(&self.0, &Progress::default()).unwrap()
        }

        /// The sorted paths of each group, relative to `~/Library`, to the home directory (`~`) or to the disk (`/`).
        fn groups(&self, tree: &Tree, groups: &[Group]) -> Vec<(String, Vec<String>)> {
            let (library, home) = (self.home().join("Library"), self.home());
            let short = |&n: &NodeId| {
                let path = tree.path(n);
                let below = |base: &Path, mark| Some(format!("{mark}{}", path.strip_prefix(base).ok()?.display()));
                below(&library, "").or_else(|| below(&home, "~/")).or_else(|| below(&self.0, "/")).unwrap()
            };
            let mut found: Vec<_> = groups
                .iter()
                .map(|g| {
                    assert_eq!(g.certain, g.title == "App data");
                    let mut paths: Vec<_> = g.nodes.iter().map(short).collect();
                    paths.sort();
                    (g.title.clone(), paths)
                })
                .collect();
            found.sort();
            found
        }

        /// The groups of one app.
        fn app(&self, id: &str) -> Vec<(String, Vec<String>)> {
            let tree = self.scan();
            let apps = installed(&tree, &self.home());
            self.groups(&tree, &apps.iter().find(|a| a.bundle_id == id).unwrap().files)
        }
    }

    impl Drop for Disk {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    fn expect(groups: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
        groups.iter().map(|(title, paths)| (title.to_string(), paths.iter().map(|p| p.to_string()).collect())).collect()
    }

    #[test]
    fn finds_all_the_places_with_the_id() {
        let disk = Disk::new("id");
        disk.bundle(
            "Applications/Foo.app",
            "com.acme.foo",
            "Foo",
            "<key>SMPrivilegedExecutables</key><dict><key>org.odd.helper</key><string>x</string></dict>",
        );
        disk.bundle("Applications/Foo.app/Contents/PlugIns/Share.appex", "net.share.ext", "Share", "");
        let report = |id: &str| format!("{{\"app_name\":\"x\",\"bundleID\":\"{id}\"}}\n{{}}");
        disk.write("Users/n/Library/Logs/DiagnosticReports/x-2026.ips", &report("com.acme.foo"));
        disk.write("Users/n/Library/Logs/DiagnosticReports/y-2026.ips", &report("com.apple.foo"));
        let phone = "Containers/0A1B2C3D-0000-4000-8000-00000000000F";
        disk.write(
            &format!("Users/n/Library/{phone}/.com.apple.containermanagerd.metadata.plist"),
            "<plist><dict><key>MCMMetadataIdentifier</key><string>net.share.ext</string></dict></plist>",
        );
        disk.library(&[
            "Caches/com.acme.foo/a",
            "Caches/com.acme.foo.ShipIt/a",
            "Caches/com.acme.foobar/a",
            "Preferences/com.acme.foo.plist",
            "Preferences/com.acme.foo.other.plist",
            "Preferences/ByHost/com.acme.foo.0A1B2C3D-0000-4000-8000-00000000000F.plist",
            "Saved Application State/com.acme.foo.savedState/a",
            "Application Support/com.acme.foo/Cache/a",
            "Containers/net.share.ext/Data/Documents/a",
            "Containers/com.apple.foo/a",
            "QuickLook/com.acme.foo.bundle",
            "Services/com.acme.foo",
        ]);
        disk.files(&[
            "private/var/folders/zz/n/C/com.acme.foo/a",
            "private/var/folders/zz/n/X/com.acme.foo.code_sign_clone/a",
            "Library/PrivilegedHelperTools/org.odd.helper",
            "Library/LaunchDaemons/org.odd.helper.plist",
        ]);
        assert_eq!(
            disk.app("com.acme.foo"),
            expect(&[
                (
                    "App data",
                    &[
                        "/private/var/folders/zz/n/C/com.acme.foo",
                        "/private/var/folders/zz/n/X/com.acme.foo.code_sign_clone",
                        "Application Support/com.acme.foo",
                        "Caches/com.acme.foo",
                        "Caches/com.acme.foo.ShipIt",
                        phone,
                        "Logs/DiagnosticReports/x-2026.ips",
                        "Preferences/ByHost/com.acme.foo.0A1B2C3D-0000-4000-8000-00000000000F.plist",
                        "Preferences/com.acme.foo.plist",
                        "Saved Application State/com.acme.foo.savedState",
                    ]
                ),
                ("Documents and data", &["Containers/net.share.ext"]),
                (
                    "Files for all users",
                    &["/Library/LaunchDaemons/org.odd.helper.plist", "/Library/PrivilegedHelperTools/org.odd.helper"]
                ),
                ("Plug-ins", &["Services/com.acme.foo"]),
                ("Possible app data", &["Preferences/com.acme.foo.other.plist", "QuickLook/com.acme.foo.bundle"]),
            ])
        );
    }

    #[test]
    fn the_signature_gives_the_shared_and_the_icloud_containers() {
        const GROUPS: &str = "com.apple.security.application-groups";
        const CLOUDS: &str = "com.apple.developer.icloud-container-identifiers";
        let disk = Disk::new("signature");
        for (name, group) in [("One", "group.acme.both"), ("Two", "group.acme.both"), ("Three", "AB12345678.odd")] {
            let app = format!("Applications/{name}.app");
            disk.bundle(&app, &format!("com.acme.{name}"), name, "");
            disk.sign(&app, &[(GROUPS, group), (CLOUDS, &format!("iCloud.com.acme.{name}"))]);
        }
        disk.library(&[
            "Group Containers/group.acme.both/a",
            "Group Containers/AB12345678.odd/Library/Caches/a",
            "Group Containers/AB12345678.other/a",
            "Mobile Documents/iCloud~com~acme~One/Documents/a",
            "Mobile Documents/com~apple~CloudDocs/a",
        ]);
        let both: (&str, &[&str]) = ("Shared data", &["Group Containers/group.acme.both"]);
        let cloud: (&str, &[&str]) = ("iCloud data", &["Mobile Documents/iCloud~com~acme~One/Documents"]);
        assert_eq!(disk.app("com.acme.One"), expect(&[both, cloud]));
        assert_eq!(disk.app("com.acme.Two"), expect(&[both]));
        assert_eq!(disk.app("com.acme.Three"), expect(&[("App data", &["Group Containers/AB12345678.odd"])]));
    }

    #[test]
    fn a_group_container_is_not_certain_if_a_signature_is_damaged() {
        let disk = Disk::new("damaged");
        for name in ["One", "Two"] {
            disk.bundle(&format!("Applications/{name}.app"), &format!("com.acme.{name}"), name, "");
        }
        disk.sign("Applications/One.app", &[("com.apple.security.application-groups", "group.acme.one")]);
        disk.library(&["Group Containers/group.acme.one/Library/Caches/a"]);
        let container: &[&str] = &["Group Containers/group.acme.one"];
        assert_eq!(disk.app("com.acme.One"), expect(&[("App data", container)]));

        let program = fs::read(disk.0.join("Applications/One.app/Contents/MacOS/program")).unwrap();
        let damaged = disk.0.join("Applications/Two.app/Contents/MacOS/program");
        fs::create_dir_all(damaged.parent().unwrap()).unwrap();
        fs::write(&damaged, &program[..program.len() / 2]).unwrap();
        assert_eq!(disk.app("com.acme.One"), expect(&[("Shared data", container)]));
        // A script has no signature.
        fs::write(&damaged, "#!/bin/sh\necho 'this program is a script'\n").unwrap();
        assert_eq!(disk.app("com.acme.One"), expect(&[("App data", container)]));
    }

    #[test]
    fn a_group_container_is_not_certain_if_an_app_can_be_missing() {
        let disk = Disk::new("missing");
        disk.bundle("Applications/One.app", "com.acme.One", "One", "");
        disk.sign("Applications/One.app", &[("com.apple.security.application-groups", "group.acme.one")]);
        disk.files(&["Users/n/Applications/a"]);
        disk.library(&["Group Containers/group.acme.one/Library/Caches/a"]);
        let title = |change: fn(&mut Tree, NodeId), dir: &str| {
            let mut tree = disk.scan();
            let node = tree.find(&disk.0.join(dir)).unwrap();
            change(&mut tree, node);
            installed(&tree, &disk.home())[0].files[0].title.clone()
        };
        assert_eq!(title(|_, _| (), "Applications"), "App data");
        for dir in ["Applications", "Users/n/Applications"] {
            assert_eq!(title(Tree::set_unread, dir), "Shared data");
            assert_eq!(title(Tree::set_cloud, dir), "Shared data");
        }
    }

    #[test]
    fn only_a_real_link_is_not_work_of_the_user() {
        let disk = Disk::new("work");
        disk.bundle("Applications/Foo.app", "com.acme.foo", "Foo", "");
        disk.link("Users/n/Library/Containers/com.acme.foo/Data/Downloads", "../../../../Downloads");
        let container: &[&str] = &["Containers/com.acme.foo"];
        assert_eq!(disk.app("com.acme.foo"), expect(&[("App data", container)]));
        disk.library(&["Containers/com.acme.foo/Data/Movies"]);
        assert_eq!(disk.app("com.acme.foo"), expect(&[("Documents and data", container)]));
    }

    #[test]
    fn the_root_can_be_the_applications_directory() {
        let entries = [("Foo.app/Contents/a", 1), ("Folder/Bar.app/a", 1), ("Other/a", 1)];
        let home = Path::new("/Users/n");
        for (root, count) in [("/Applications", 2), ("/Users/n/Applications", 2), ("/Volumes/x", 0)] {
            assert_eq!(app_nodes(&crate::cleanup::sample(root, &entries), home).len(), count, "{root}");
        }
    }

    #[test]
    fn links_and_launch_items_point_into_the_app() {
        let disk = Disk::new("links");
        disk.bundle("Applications/Foo.app", "com.acme.foo", "Foo", "");
        disk.files(&["Applications/Foo.app/Contents/MacOS/tool", "usr/local/bin/foo"]);
        let tool = disk.0.join("Applications/Foo.app/Contents/MacOS/tool");
        disk.link("usr/local/bin/one", tool.to_str().unwrap());
        disk.link("opt/homebrew/bin/two", "../../../Applications/Foo.app/Contents/MacOS/tool");
        disk.link("opt/homebrew/bin/other", "../Cellar/other/bin/other");
        disk.link("opt/homebrew/Caskroom/odd/1.0/Foo.app", disk.0.join("Applications/Foo.app").to_str().unwrap());
        disk.link("usr/local/bin/gone", "/Applications/Diskobra does not exist.app/tool");
        let item = |key, value: &str| format!("<plist><dict><key>{key}</key>{value}</dict></plist>");
        let program = format!("<array><string>{}</string><string>x</string></array>", tool.display());
        disk.write("Users/n/Library/LaunchAgents/odd.plist", &item("ProgramArguments", &program));
        let associated = item("AssociatedBundleIdentifiers", "<string>com.acme.foo</string>");
        disk.write("Library/LaunchDaemons/odd.plist", &associated);
        let missing = item("Program", "<string>/Applications/Diskobra does not exist.app/x</string>");
        disk.write("Users/n/Library/LaunchAgents/gone.plist", &missing);
        disk.write("Users/n/Library/LaunchAgents/script.plist", &item("Program", "<string>/bin/sh</string>"));
        assert_eq!(
            disk.app("com.acme.foo"),
            expect(&[
                ("App data", &["LaunchAgents/odd.plist"]),
                ("Commands", &["/opt/homebrew/bin/two", "/usr/local/bin/one"]),
                ("Files for all users", &["/Library/LaunchDaemons/odd.plist"]),
                ("Homebrew record", &["/opt/homebrew/Caskroom/odd"]),
            ])
        );
        let tree = disk.scan();
        let found: Vec<_> = leftovers(&tree, &disk.home())
            .iter()
            .flat_map(|g| g.nodes.iter().map(|&n| format!("{}: {}", g.title, tree.name(n).display())))
            .collect();
        assert_eq!(found, ["Background items without a program: gone.plist", "Commands without a program: gone"]);
    }

    #[test]
    fn receipts_show_files_with_other_names() {
        let disk = Disk::new("receipts");
        disk.bundle("Applications/Foo.app", "com.acme.foo", "Foo", "");
        disk.files(&["Library/Audio/Plug-Ins/VST3/Odd.vst3/a", "Library/Application Support/Vendor/a"]);
        let receipts = "private/var/db/receipts";
        disk.files(&[&format!("{receipts}/x")]);
        disk.link("var", "private/var");
        let bom = disk.0.join(receipts).join("com.acme.pkg.bom");
        // The package has only the app and the library.
        let content = disk.0.join("package");
        fs::create_dir_all(&content).unwrap();
        for name in ["Applications", "Library"] {
            assert!(Command::new("/bin/cp").arg("-R").arg(disk.0.join(name)).arg(&content).status().unwrap().success());
        }
        assert!(Command::new("/usr/bin/mkbom").arg(&content).arg(bom).status().unwrap().success());
        fs::remove_dir_all(&content).unwrap();
        disk.write(
            &format!("{receipts}/com.acme.pkg.plist"),
            "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>InstallPrefixPath</key><string></string>\
            <key>PackageIdentifier</key><string>com.acme.pkg</string><key>PackageVersion</key><string>1</string>\
            <key>InstallDate</key><date>2026-01-01T00:00:00Z</date></dict></plist>",
        );
        disk.files(&["Library/Audio/Plug-Ins/VST3/Other.vst3/a", "Users/n/Library/a"]);
        assert_eq!(
            disk.app("com.acme.foo"),
            expect(&[
                ("Files for all users", &["/Library/Audio/Plug-Ins/VST3/Odd.vst3"]),
                ("Shared data", &["/Library/Application Support/Vendor"]),
            ])
        );
    }

    #[test]
    fn names_are_never_certain() {
        let disk = Disk::new("names");
        disk.bundle("Applications/Google Chrome.app", "com.google.Chrome", "Chrome", "");
        disk.bundle("Applications/Code.app", "com.microsoft.VSCode", "Code", "");
        disk.bundle("Applications/PyCharm.app", "com.jetbrains.pycharm", "PyCharm", "");
        for (file, id, name) in [
            ("Go", "org.golang.Go", "Go"),
            ("Notes", "net.other.Notes", "Notes"),
            ("Docs", "com.readdle.client", "Documents"),
            ("Config", "net.config.Config", "ssh"),
            ("Evil", "net.evil.two", "com.apple.Mail"),
            ("Evil2", "../../../Documents", "Evil"),
        ] {
            disk.bundle(&format!("Applications/{file}.app"), id, name, "");
        }
        disk.bundle("Applications/Safari.app", "com.apple.Safari", "Safari", "");
        disk.library(&[
            "Application Support/Google/Chrome/a",
            "Application Support/Google/Other/a",
            "Application Support/Code/a",
            "Application Support/JetBrains/PyCharm2026.1/a",
            "Application Support/JetBrains/Other2026.1/a",
            "Application Support/Go/a",
            "Application Support/Notes/a",
            "Application Support/client/a",
            "Application Support/com.apple.Mail/a",
            "Application Support/X/com.apple.Mail/a",
            "Caches/com.google.Other/a",
            "Caches/com.google/a",
        ]);
        disk.files(&[
            "Users/n/.vscode/a",
            "Users/n/.go/a",
            "Users/n/.notes/a",
            "Users/n/.ssh/a",
            "Users/n/.config/a/b",
            "Users/n/Documents/a",
            "Users/n/Code/a",
        ]);
        let similar = |paths| expect(&[("Possible app data", paths)]);
        assert_eq!(disk.app("com.google.Chrome"), similar(&["Application Support/Google/Chrome"]));
        assert_eq!(disk.app("com.microsoft.VSCode"), similar(&["Application Support/Code", "~/.vscode"]));
        assert_eq!(disk.app("com.jetbrains.pycharm"), similar(&["Application Support/JetBrains/PyCharm2026.1"]));
        for id in ["org.golang.Go", "net.other.Notes", "com.readdle.client", "net.config.Config", "net.evil.two"] {
            assert_eq!(disk.app(id), [], "{id}");
        }
        assert_eq!(installed(&disk.scan(), &disk.home()).len(), 8);
    }

    #[test]
    fn data_of_two_apps_is_not_certain() {
        let disk = Disk::new("shared");
        disk.bundle("Applications/Folder/Bar.app", "org.bar.Bar", "Bar", "");
        disk.bundle("Users/n/Applications/Bar copy.app", "org.bar.Bar", "Bar", "");
        disk.bundle("Applications/Acme.app", "com.acme", "Acme Main", "");
        disk.bundle("Applications/Tool.app", "com.acme.tool", "Tool", "");
        disk.library(&["Caches/org.bar.Bar/a", "Caches/com.acme/a", "Caches/com.acme.tool/a"]);
        assert_eq!(disk.app("org.bar.Bar"), expect(&[("Shared data", &["Caches/org.bar.Bar"])]));
        assert_eq!(disk.app("com.acme"), expect(&[("Shared data", &["Caches/com.acme"])]));

        // Without the `Applications` directory in the tree, another app can use the same ID.
        let tree = scan::scan(&disk.home(), &Progress::default()).unwrap();
        let apps = installed(&tree, &disk.home());
        assert_eq!(apps.len(), 1);
        assert_eq!(disk.groups(&tree, &apps[0].files), expect(&[("Unconfirmed data", &["Caches/org.bar.Bar"])]));
    }

    #[test]
    fn leftovers_are_doubtful_and_never_from_installed_apps() {
        let disk = Disk::new("leftovers");
        disk.bundle("Applications/Foo.app", "com.acme.foo", "Foo", "");
        disk.bundle("Applications/Foo.app/Contents/Library/LoginItems/H.app", "net.helper.item", "H", "");
        disk.bundle("Tools/Other.app", "org.other.tool", "Other", "");
        disk.bundle("Users/n/.Trash/Gone.app", "com.gone.client", "Gone", "");
        disk.library(&[
            "Caches/com.gone.client/a",
            "Preferences/com.gone.client.plist",
            "Containers/com.gone.client/Data/Documents/a",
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
        disk.files(&["Library/PrivilegedHelperTools/com.gone.helper", "Users/n/.gone/a"]);
        let tree = disk.scan();
        assert_eq!(
            disk.groups(&tree, &leftovers(&tree, &disk.home())),
            expect(&[
                ("Documents and data of removed apps", &["Containers/com.gone.client"]),
                ("Files from developers of installed apps", &["Caches/com.acme.second"]),
                (
                    "Files of removed apps",
                    &["Caches/com.addressbook.x", "Caches/com.gone.client", "Preferences/com.gone.client.plist"]
                ),
                ("Files of removed apps for all users", &["/Library/PrivilegedHelperTools/com.gone.helper"]),
                ("Folders with similar names", &["Application Support/Gone", "~/.gone"]),
            ])
        );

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
        assert!(with_large_stack(|| {
            assert_eq!(parse_info(&parse_plist(deep.into_bytes()).unwrap()), Info::default());
            assert!(parse_plist(deep_binary(MAX_PLIST as u32 / 10 - 10)).is_ok());
            assert!(parse_plist(repeated(5)).is_ok());
            assert!(parse_plist(repeated(60)).is_err());
            true
        }));
    }

    #[test]
    fn hostile_programs_do_not_stop_the_app() {
        let disk = Disk::new("programs");
        disk.bundle("Applications/Foo.app", "com.acme.foo", "Foo", "");
        disk.sign("Applications/Foo.app", &[("com.apple.security.application-groups", "group.a")]);
        let good = fs::read(disk.0.join("Applications/Foo.app/Contents/MacOS/program")).unwrap();
        let path = disk.0.join("x");
        let read = |data: &[u8]| {
            fs::write(&path, data).unwrap();
            entitlements(&File::open(&path).unwrap()).flatten().is_some()
        };
        assert!(with_large_stack(|| read(&good)));
        // The load commands are at the start of the file.
        for at in (0..4096).step_by(4) {
            for value in [0, u32::MAX, 1 << 31] {
                let mut bad = good[..8192].to_vec();
                bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
                assert!(!read(&bad));
            }
        }
        for length in [0, 3, 27, 28, 40, good.len() - 20] {
            read(&good[..length]);
        }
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
