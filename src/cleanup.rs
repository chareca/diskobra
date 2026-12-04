//! Files that are usually safe to remove, and the largest files.

use crate::{Group, NodeId, Tree};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::Path;

/// Smaller nodes are not worth the time of the user.
const MIN_SIZE: u64 = 1024 * 1024;

/// macOS shows a directory with one of these extensions as one file, or it has content that must stay together.
const PACKAGES: &[&str] = &[
    "abbu",
    "app",
    "appex",
    "aplibrary",
    "backup",
    "backupbundle",
    "backupdb",
    "band",
    "bundle",
    "component",
    "docset",
    "dsym",
    "fcpbundle",
    "framework",
    "git",
    "imovielibrary",
    "inprogress",
    "interrupted",
    "key",
    "kext",
    "logicx",
    "lrdata",
    "lrlibrary",
    "mpkg",
    "musiclibrary",
    "numbers",
    "pages",
    "parallels",
    "photolibrary",
    "photoslibrary",
    "pkg",
    "playground",
    "plugin",
    "prefpane",
    "previous",
    "pvm",
    "qlgenerator",
    "rtfd",
    "saver",
    "scptd",
    "sparsebundle",
    "systemextension",
    "theater",
    "tvlibrary",
    "utm",
    "vmwarevm",
    "vst",
    "vst3",
    "xcarchive",
    "xcassets",
    "xcodeproj",
    "xcframework",
    "xcworkspace",
    "xpc",
];

/// Directories that apps and tools control. The user does not organize their content.
const MANAGED: &[&str] = &[
    "AppData",
    "Applications",
    "Cellar",
    "Library",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
    "Windows",
    "node_modules",
    "overlay2",
    "site-packages",
];

/// Entries of a system disk that the operating system controls.
const SYSTEM: &[&str] = &[
    "Library", "System", "bin", "boot", "cores", "dev", "etc", "lib", "lib64", "nix", "opt", "private", "proc", "run",
    "sbin", "snap", "swap.img", "swapfile", "sys", "tmp", "usr", "var",
];

/// Caches of package managers and build tools in `~/Library/Caches` and `~/.cache`, in lower case.
const TOOL_CACHES: &[&str] = &[
    "cocoapods",
    "composer",
    "electron",
    "go-build",
    "homebrew",
    "node-gyp",
    "org.swift.swiftpm",
    "pip",
    "pnpm",
    "pre-commit",
    "uv",
    "yarn",
];

/// Caches of package managers in the home directory. The tools download the content again.
const TOOL_CACHE_PATHS: &[&str] = &[
    ".bun/install/cache",
    ".cargo/registry/cache",
    ".cargo/registry/src",
    ".composer/cache",
    ".gradle/caches",
    ".npm/_cacache",
    "go/pkg/mod",
];

/// Package stores that projects and installed tools can use directly, or that can have local packages.
const STORE_PATHS: &[&str] =
    &[".local/share/pnpm/store", ".m2/repository", ".nuget/packages", ".yarn/berry/cache", "Library/pnpm/store"];

/// Entries of `~/Library/Caches` that macOS controls, or that also have data of the user. JetBrains keeps the local
/// history there, Poetry its virtual environments, and Deno the databases and the `localStorage` of programs.
const DOUBTFUL_CACHES: &[&str] = &[
    "Animoji",
    "CloudKit",
    "FamilyCircle",
    "GameKit",
    "GeoServices",
    "JetBrains",
    "Maps",
    "PassKit",
    "SiriTTS",
    "TemporaryItems",
    "deno",
    "familycircled",
    "pypoetry",
];

const LOCK_FILES: &[&str] = &["bun.lock", "bun.lockb", "package-lock.json", "pnpm-lock.yaml", "yarn.lock"];
const PYTHON_LOCK_FILES: &[&str] = &["pdm.lock", "poetry.lock", "uv.lock"];

/// `home` is the home directory of the user. It is `None` for an SSH host: then only the rules that do not need macOS apply.
pub fn find(tree: &Tree, home: Option<&Path>) -> Vec<Group> {
    let root = Path::new(tree.name(Tree::ROOT));
    // All the nodes of the paths below a directory.
    let nodes =
        |base: &Path, paths: &[&str]| -> Vec<_> { paths.iter().filter_map(|p| tree.find(&base.join(p))).collect() };
    let inside = |path: &Path| -> Vec<_> { tree.find(path).iter().flat_map(|&d| tree.children(d)).collect() };

    let mut groups = Vec::new();
    let mut add = |title: &str, note: &str, certain, nodes| {
        groups.push(Group { title: title.into(), note: note.into(), certain, nodes });
    };

    let (mut caches, mut tools, mut doubtful, mut stores) = (vec![], vec![], vec![], vec![]);
    let homes: Vec<_> = match home {
        Some(home) => vec![home.to_owned()],
        None if root.parent() == Some(Path::new("/home")) || root == Path::new("/root") => vec![root.to_owned()],
        None => inside(Path::new("/home")).into_iter().map(|h| tree.path(h)).chain(["/root".into()]).collect(),
    };
    for home in &homes {
        tools.extend(nodes(home, TOOL_CACHE_PATHS));
        stores.extend(nodes(home, STORE_PATHS));
        for node in inside(&home.join(".cache")) {
            if is_one_of(tree, node, TOOL_CACHES) { &mut tools } else { &mut doubtful }.push(node);
        }
    }

    if let Some(home) = home {
        let library = home.join("Library");
        for node in inside(&library.join("Caches")) {
            let name = tree.name(node).to_string_lossy();
            if is_one_of(tree, node, TOOL_CACHES) {
                tools.push(node);
            } else if is_one_of(tree, node, &["Google"]) {
                // Android Studio keeps the local history in its cache.
                let is_studio =
                    |&n: &NodeId| tree.name(n).to_string_lossy().to_lowercase().starts_with("androidstudio");
                let (studio, other): (Vec<_>, Vec<_>) = tree.children(node).partition(is_studio);
                doubtful.extend(studio);
                caches.extend(other);
            } else if is_one_of(tree, node, DOUBTFUL_CACHES) || name.to_lowercase().contains("com.apple") {
                doubtful.push(node);
            } else {
                caches.push(node);
            }
        }
        add("App caches", "Apps make these files again when they need them. Quit the apps first.", true, caches);

        let developer = library.join("Developer");
        let mut derived = inside(&developer.join("Xcode/DerivedData"));
        derived.extend(nodes(&developer, &["CoreSimulator/Caches"]));
        add("Xcode build data", "Xcode makes these files again when you build.", true, derived);
        add(
            "Xcode archives",
            "Builds that you archived. You need them to read the crash reports of released apps.",
            false,
            inside(&developer.join("Xcode/Archives")).into_iter().flat_map(|day| tree.children(day)).collect(),
        );
        let platforms = ["iOS DeviceSupport", "tvOS DeviceSupport", "watchOS DeviceSupport", "visionOS DeviceSupport"];
        add(
            "Xcode device support",
            "Xcode copies these files again when you connect a device with the same system version.",
            false,
            platforms.iter().flat_map(|p| inside(&developer.join("Xcode").join(p))).collect(),
        );
        add(
            "Simulator devices",
            "Simulated devices, with their apps and data.",
            false,
            inside(&developer.join("CoreSimulator/Devices")),
        );

        let mut trash = inside(&home.join(".Trash"));
        trash.extend(inside(&root.join(".Trashes")).into_iter().flat_map(|user| tree.children(user)));
        add("Trash", "Files that you already moved to the Trash. You cannot get them back.", false, trash);
        add(
            "Logs",
            "Old messages of apps. They help to find the cause of a problem.",
            false,
            inside(&library.join("Logs")),
        );
        let is_installer = |&n: &NodeId| extension(tree, n).is_some_and(|e| ["dmg", "pkg", "xip"].contains(&&*e));
        add(
            "Installers",
            "Disk images and installers in Downloads. Keep them if you cannot download them again.",
            false,
            inside(&home.join("Downloads")).into_iter().filter(is_installer).collect(),
        );
        add(
            "iPhone and iPad backups",
            "Backups of your devices on this Mac. You cannot make an old backup again.",
            false,
            inside(&library.join("Application Support/MobileSync/Backup")),
        );
        add(
            "Docker data",
            "All the images, containers and volumes of Docker Desktop.",
            false,
            nodes(&library, &["Containers/com.docker.docker/Data/vms"]),
        );
    } else {
        let packages = inside(Path::new("/var/cache/apt/archives"));
        let is_package = |&n: &NodeId| extension(tree, n).is_some_and(|e| e == "deb");
        let packages = packages.into_iter().filter(is_package).collect();
        add("System package downloads", "The system downloads these files again when it needs them.", true, packages);
        let mut logs = inside(Path::new("/var/log"));
        let mut next = 0;
        while let Some(&node) = logs.get(next) {
            logs.extend(tree.children(node));
            next += 1;
        }
        logs.retain(|&n| !tree.is_dir(n) && is_old_log(&tree.name(n).to_string_lossy()));
        add(
            "Old system logs",
            "Logs that the system already closed. They help to find the cause of a problem.",
            false,
            logs,
        );
    }
    add("Package manager caches", "The tools download these files again when they need them.", true, tools);
    add(
        "Package stores",
        "Projects and installed tools can use these packages. You must install them again.",
        false,
        stores,
    );
    add(
        "Other caches",
        "Some of these folders also have data that is not a cache, for example local history.",
        false,
        doubtful,
    );

    let (mut packages, mut cargo, mut doubtful) = (vec![], vec![], vec![]);
    walk(tree, MIN_SIZE, |id| {
        if !tree.is_dir(id) {
            return;
        }
        let has = |dir, names: &[&str]| tree.children(dir).any(|c| !tree.is_dir(c) && is_one_of(tree, c, names));
        let parent = tree.parent(id).unwrap_or(Tree::ROOT);
        let (nodes, certain) = match tree.name(id).to_str() {
            Some("node_modules") if has(parent, &["package.json"]) => (&mut packages, has(parent, LOCK_FILES)),
            Some(".venv" | "venv" | "env") if has(id, &["pyvenv.cfg"]) => {
                (&mut packages, has(parent, PYTHON_LOCK_FILES))
            }
            Some("target") if has(id, &["CACHEDIR.TAG"]) => (&mut cargo, true),
            Some("target") if has(parent, &["Cargo.toml"]) => (&mut cargo, false),
            _ => return,
        };
        // On an SSH host, a service can use these files, and the removal is permanent.
        if certain && home.is_some() { nodes } else { &mut doubtful }.push(id);
    });
    add("Project packages", "Install the packages again before you use the project.", true, packages);
    add("Rust build data", "Cargo makes these files again when you build.", true, cargo);
    add(
        "Other project packages and build data",
        "A program can use these files now, or the new files can be different.",
        false,
        doubtful,
    );
    tidy(tree, groups, MIN_SIZE)
}

/// The largest files that did not change after `before` (Unix time), largest first.
/// It does not show files of the operating system, or files inside packages (for example, a photo library).
pub fn largest(tree: &Tree, before: i64, limit: usize) -> Vec<NodeId> {
    let system = is_system_disk(tree);
    let mut heap = BinaryHeap::new();
    for id in tree.ids() {
        let key = Reverse((tree.size(id), Reverse(id)));
        let is_small = heap.len() >= limit && heap.peek().is_none_or(|smallest| key >= *smallest);
        if is_small || tree.is_dir(id) || tree.size(id) == 0 || tree.modified(id) > before {
            continue;
        }
        let is_protected = std::iter::once(id).chain(ancestors(tree, id)).any(|a| {
            is_package(tree, a) || (system && tree.parent(a) == Some(Tree::ROOT) && is_one_of(tree, a, SYSTEM))
        });
        if is_protected {
            continue;
        }
        heap.push(key);
        if heap.len() > limit {
            heap.pop();
        }
    }
    heap.into_sorted_vec().into_iter().map(|Reverse((_, Reverse(id)))| id).collect()
}

/// Visits the files and directories that the user organizes, with a minimum size. It does not go into packages,
/// hidden directories, caches, or directories that the system, an app or a tool controls.
pub(crate) fn walk(tree: &Tree, min_size: u64, mut visit: impl FnMut(NodeId)) {
    let root = Path::new(tree.name(Tree::ROOT));
    let is_managed_root =
        root.iter().any(|part| MANAGED.iter().any(|m| part == *m) || has_package_extension(Path::new(part)));
    if is_managed_root {
        return;
    }
    let system = is_system_disk(tree);
    let mut pending = vec![Tree::ROOT];
    while let Some(dir) = pending.pop() {
        if dir != Tree::ROOT && tree.children(dir).any(|c| is_one_of(tree, c, &["CACHEDIR.TAG", "pyvenv.cfg"])) {
            continue;
        }
        for id in tree.children(dir).filter(|&c| tree.size(c) >= min_size) {
            if system && dir == Tree::ROOT && is_one_of(tree, id, SYSTEM) {
                continue;
            }
            visit(id);
            let is_hidden = matches!(tree.name(id).as_encoded_bytes().first(), Some(b'.' | b'@'));
            if tree.is_dir(id) && !is_hidden && !is_package(tree, id) && !is_one_of(tree, id, MANAGED) {
                pending.push(id);
            }
        }
    }
}

/// Makes the groups safe to remove together:
/// - Each node is in one group only, and no node is inside another node.
/// - A certain node does not contain a doubtful node.
/// - The scan read all the content of a certain node, and all of it is on the disk.
///
/// Small nodes and empty groups go away. The largest nodes are first.
pub(crate) fn tidy(tree: &Tree, mut groups: Vec<Group>, min_size: u64) -> Vec<Group> {
    let is_unknown = |n: &mut NodeId| tree.is_unread(*n) || tree.is_in_cloud(*n);
    let certain = groups.iter_mut().filter(|g| g.certain);
    let unknown = certain.flat_map(|g| g.nodes.extract_if(.., is_unknown).collect::<Vec<_>>()).collect();
    groups.push(Group {
        title: "Files not fully examined".into(),
        note: "The scan could not read all of these files, or some of them are only in the cloud.".into(),
        certain: false,
        nodes: unknown,
    });
    let doubtful = groups.iter().filter(|g| !g.certain).flat_map(|g| &g.nodes);
    let mixed: HashSet<_> = doubtful.clone().flat_map(|&n| ancestors(tree, n)).collect();
    let doubtful: HashSet<_> = doubtful.copied().collect();
    for group in groups.iter_mut().filter(|g| g.certain) {
        group.nodes.retain(|n| !mixed.contains(n) && !doubtful.contains(n));
    }
    let mut owner = HashMap::new();
    for (index, group) in groups.iter().enumerate() {
        for &node in &group.nodes {
            owner.entry(node).or_insert(index);
        }
    }
    for (index, group) in groups.iter_mut().enumerate() {
        let nodes = &mut group.nodes;
        nodes.sort_unstable_by_key(|&n| (Reverse(tree.size(n)), n));
        nodes.dedup();
        nodes.retain(|&n| {
            n != Tree::ROOT
                && tree.size(n) >= min_size
                && owner[&n] == index
                && !ancestors(tree, n).any(|a| owner.contains_key(&a))
        });
    }
    groups.retain(|g| !g.nodes.is_empty());
    groups
}

/// The directories that contain the node, without the node.
pub(crate) fn ancestors(tree: &Tree, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(tree.parent(id), |&n| tree.parent(n))
}

/// The extension of the name, in lower case.
pub(crate) fn extension(tree: &Tree, id: NodeId) -> Option<String> {
    Some(Path::new(tree.name(id)).extension()?.to_str()?.to_ascii_lowercase())
}

fn has_package_extension(path: &Path) -> bool {
    path.extension().is_some_and(|e| PACKAGES.iter().any(|p| e.eq_ignore_ascii_case(p)))
}

fn is_package(tree: &Tree, id: NodeId) -> bool {
    let name = Path::new(tree.name(id));
    tree.is_dir(id) && (name == Path::new(".git") || has_package_extension(name))
}

/// The file system of a Mac usually ignores the letter case, so this comparison also ignores it.
fn is_one_of(tree: &Tree, id: NodeId, names: &[&str]) -> bool {
    names.iter().any(|n| tree.name(id).eq_ignore_ascii_case(n))
}

fn is_system_disk(tree: &Tree) -> bool {
    tree.children(Tree::ROOT).any(|c| tree.is_dir(c) && tree.name(c) == "usr")
}

/// For example `syslog.1`, `dpkg.log.2.gz`, or an archived file of the systemd journal.
fn is_old_log(name: &str) -> bool {
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    let is_number = !extension.is_empty() && extension.bytes().all(|b| b.is_ascii_digit());
    is_number
        || ["gz", "xz", "zst", "bz2", "old", "journal~"].contains(&extension)
        || (extension == "journal" && name.contains('@'))
}

/// Makes a tree from paths below the root, with their sizes in MB. A path that ends with `/` is a directory.
#[cfg(test)]
pub(crate) fn sample(root: &str, entries: &[(&str, u64)]) -> Tree {
    use std::ffi::OsStr;
    let mut tree = Tree::new(Path::new(root));
    for &(path, size) in entries {
        let parts: Vec<_> = path.trim_end_matches('/').split('/').collect();
        let mut parent = Tree::ROOT;
        for (i, part) in parts.iter().enumerate() {
            let is_dir = i + 1 < parts.len() || path.ends_with('/');
            let found = tree.children(parent).find(|&c| tree.name(c) == *part);
            parent = found.unwrap_or_else(|| {
                let size = if is_dir { 0 } else { size << 20 };
                tree.push(parent, &crate::tree::Entry { name: OsStr::new(part), size, modified: 100, inode: 1, is_dir })
            });
        }
    }
    tree.finish();
    tree
}

/// The certainty and the paths of the group with this title.
#[cfg(test)]
pub(crate) fn paths(tree: &Tree, groups: &[Group], title: &str) -> Option<(bool, Vec<String>)> {
    let group = groups.iter().find(|g| g.title == title)?;
    Some((group.certain, group.nodes.iter().map(|&n| tree.path(n).display().to_string()).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(certain: bool, nodes: Vec<NodeId>) -> Group {
        Group { title: String::new(), note: String::new(), certain, nodes }
    }

    #[test]
    fn mac_rules_separate_certain_and_doubtful_files() {
        let tree = sample(
            "/",
            &[
                ("usr/bin/x", 5),
                ("Users/demo/Library/Caches/com.foo.app/a", 5),
                ("Users/demo/Library/Caches/tiny/a", 0),
                ("Users/demo/Library/Caches/com.apple.bird/a", 5),
                ("Users/demo/Library/Caches/jetbrains/LocalHistory", 5),
                ("Users/demo/Library/Caches/Google/Chrome/a", 5),
                ("Users/demo/Library/Caches/Google/AndroidStudio2025/a", 5),
                ("Users/demo/Library/Caches/Homebrew/a", 5),
                ("Users/demo/.npm/_cacache/a", 4),
                ("Users/demo/.Trash/old", 5),
                ("Users/demo/Downloads/a.DMG", 5),
                ("Users/demo/Downloads/photo.jpg", 5),
            ],
        );
        let groups = find(&tree, Some(Path::new("/Users/demo")));
        let get = |title| paths(&tree, &groups, title).unwrap();
        let home = |names: &[&str]| names.iter().map(|n| format!("/Users/demo/{n}")).collect::<Vec<_>>();
        let sorted = |(certain, mut nodes): (bool, Vec<String>)| {
            nodes.sort();
            (certain, nodes)
        };
        assert_eq!(
            sorted(get("App caches")),
            (true, home(&["Library/Caches/Google/Chrome", "Library/Caches/com.foo.app"]))
        );
        assert_eq!(get("Package manager caches"), (true, home(&["Library/Caches/Homebrew", ".npm/_cacache"])));
        assert_eq!(
            sorted(get("Other caches")),
            (
                false,
                home(&[
                    "Library/Caches/Google/AndroidStudio2025",
                    "Library/Caches/com.apple.bird",
                    "Library/Caches/jetbrains"
                ])
            )
        );
        assert_eq!(get("Trash"), (false, home(&[".Trash/old"])));
        assert_eq!(get("Installers"), (false, home(&["Downloads/a.DMG"])));
    }

    #[test]
    fn project_rules_need_evidence() {
        let entries = [
            ("a/package.json", 0),
            ("a/pnpm-lock.yaml", 0),
            ("a/node_modules/b/package.json", 0),
            ("a/node_modules/b/node_modules/x", 9),
            ("no-lock/package.json", 0),
            ("no-lock/node_modules/x", 8),
            ("no-project/node_modules/x", 9),
            ("X.app/Contents/package.json", 0),
            ("X.app/Contents/package-lock.json", 0),
            ("X.app/Contents/node_modules/x", 9),
            (".hidden/package.json", 0),
            (".hidden/node_modules/x", 9),
            ("rust/target/CACHEDIR.TAG", 0),
            ("rust/target/x", 9),
            ("old/Cargo.toml", 0),
            ("old/target/x", 7),
            ("photos/target/x", 9),
            ("py/uv.lock", 0),
            ("py/.venv/pyvenv.cfg", 0),
            ("py/.venv/x", 5),
            ("photos/venv/x", 9),
        ];
        let tree = sample("/Volumes/d", &entries);
        let disk = |names: &[&str]| names.iter().map(|n| format!("/Volumes/d/{n}")).collect::<Vec<_>>();
        let groups = find(&tree, Some(Path::new("/Users/demo")));
        let get = |title| paths(&tree, &groups, title).unwrap();
        assert_eq!(groups.len(), 3);
        assert_eq!(get("Project packages"), (true, disk(&["a/node_modules", "py/.venv"])));
        assert_eq!(get("Rust build data"), (true, disk(&["rust/target"])));
        let other = "Other project packages and build data";
        assert_eq!(get(other), (false, disk(&["no-lock/node_modules", "old/target"])));

        // On an SSH host, all of them are doubtful.
        let groups = find(&tree, None);
        assert_eq!(groups.len(), 1);
        assert_eq!((groups[0].certain, groups[0].nodes.len()), (false, 5));
    }

    #[test]
    fn linux_rules() {
        let tree = sample(
            "/",
            &[
                ("usr/bin/x", 5),
                ("home/pi/.cache/pip/a", 5),
                ("home/pi/.cache/other/a", 5),
                ("var/cache/apt/archives/a.deb", 5),
                ("var/cache/apt/archives/lock", 5),
                ("var/log/syslog", 5),
                ("var/log/syslog.1", 5),
                ("var/log/nginx/access.log.2.gz", 4),
            ],
        );
        let groups = find(&tree, None);
        let get = |title| paths(&tree, &groups, title).unwrap();
        assert_eq!(groups.len(), 4);
        assert_eq!(get("Package manager caches"), (true, vec!["/home/pi/.cache/pip".into()]));
        assert_eq!(get("Other caches"), (false, vec!["/home/pi/.cache/other".into()]));
        assert_eq!(get("System package downloads"), (true, vec!["/var/cache/apt/archives/a.deb".into()]));
        let logs = vec!["/var/log/syslog.1".into(), "/var/log/nginx/access.log.2.gz".into()];
        assert_eq!(get("Old system logs"), (false, logs));

        // A backup of a different system is not a cache of this system.
        let entries = [("var/cache/apt/archives/a.deb", 5), ("var/log/syslog.1", 5), ("home/pi/.cache/pip/a", 5)];
        assert!(find(&sample("/mnt/backup", &entries), None).is_empty());
        let groups = find(&sample("/var", &[("cache/apt/archives/a.deb", 5)]), None);
        assert_eq!(groups.len(), 1);
    }

    #[test]
    fn tidy_removes_overlaps() {
        let tree = sample("/r", &[("a/b/c", 5), ("a/d", 5), ("e", 5), ("small", 0)]);
        let id = |p: &str| tree.find(&Path::new("/r").join(p)).unwrap();
        // A certain node must not contain a doubtful node.
        let groups = tidy(&tree, vec![group(true, vec![id("a"), id("e")]), group(false, vec![id("a/b")])], 1);
        assert_eq!(groups, [group(true, vec![id("e")]), group(false, vec![id("a/b")])]);
        // A node must not be in two groups, or inside another node.
        let nodes = vec![id("a"), id("a/d"), id("e"), id("e"), id("small")];
        let groups = tidy(&tree, vec![group(true, vec![id("a/b"), id("e")]), group(false, nodes)], 1);
        assert_eq!(groups, [group(false, vec![id("a"), id("e")])]);
    }

    #[test]
    fn a_node_that_the_scan_did_not_read_is_not_certain() {
        let mut tree = sample("/r", &[("a/b", 5), ("c/d", 5), ("e/f", 5)]);
        let [a, c, e] = ["/r/a", "/r/c", "/r/e"].map(|p| tree.find(Path::new(p)).unwrap());
        tree.set_unread(a);
        tree.set_cloud(c);
        let groups = tidy(&tree, vec![group(true, vec![a, c, e])], 1);
        let groups: Vec<_> = groups.iter().map(|g| (g.certain, g.nodes.clone())).collect();
        assert_eq!(groups, [(true, vec![e]), (false, vec![a, c])]);
    }

    #[test]
    fn largest_ignores_packages_and_system_files() {
        let mut tree = sample(
            "/",
            &[("usr/lib/x", 99), ("P.photoslibrary/db", 98), ("a/1", 5), ("a/2", 7), ("b", 6), ("removed", 50)],
        );
        tree.remove(&[tree.find(Path::new("/removed")).unwrap()]);
        let names = |before, limit| {
            largest(&tree, before, limit).into_iter().map(|n| tree.path(n).display().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(names(100, 2), ["/a/2", "/b"]);
        assert_eq!(names(100, 9), ["/a/2", "/b", "/a/1"]);
        assert!(names(99, 9).is_empty());
        assert!(names(100, 0).is_empty());
    }
}
