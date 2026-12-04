//! Tests of the interface with invented data. They do not read or change files outside the temporary directory.

#[path = "../src/ui/mod.rs"]
mod ui;

use eframe::egui::{Color32, Key, Modifiers, Theme, Vec2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use ronus::remove::Removal;
use ronus::tree::Entry;
use ronus::volumes::{Kind, Volume};
use ronus::{Group, NodeId, Source, Tree};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;
use ui::{App, Engine};

const GB: u64 = 1_000_000_000;
const HOME: &str = "/Users/demo";

/// Paths with their sizes in MB. A path that ends with `/` is a directory.
const FILES: &[(&str, u64)] = &[
    ("Users/demo/Movies/Patagonia 2025.fcpbundle", 61_400),
    ("Users/demo/Movies/Interview, camera A.mov", 18_200),
    ("Users/demo/Movies/Interview, camera B.mov", 14_900),
    ("Users/demo/Movies/Old trailers/Teaser.mov", 2_310),
    ("Users/demo/Pictures/Photos Library.photoslibrary", 48_700),
    ("Users/demo/Pictures/Scans/Negatives 1987.tiff", 3_900),
    ("Users/demo/Library/Caches/com.example.browser/", 0),
    ("Users/demo/Library/Caches/com.example.browser/data", 6_420),
    ("Users/demo/Library/Caches/com.example.music/data", 3_870),
    ("Users/demo/Library/Caches/com.example.maps/data", 940),
    ("Users/demo/Library/Developer/Xcode/DerivedData/Lantern/data", 11_300),
    ("Users/demo/Library/Developer/Xcode/DerivedData/Harbor/data", 4_700),
    ("Users/demo/Library/Application Support/Sketchpad/data", 2_600),
    ("Users/demo/Library/Application Support/Oldnotes/data", 1_150),
    ("Users/demo/Library/Containers/com.example.mail/data", 9_800),
    ("Users/demo/Projects/lantern/node_modules/data", 1_840),
    ("Users/demo/Projects/lantern/src/data", 120),
    ("Users/demo/Projects/harbor/target/data", 7_300),
    ("Users/demo/Projects/atlas/data", 5_200),
    ("Users/demo/Music/Field recordings/Rain.wav", 4_100),
    ("Users/demo/Music/Library/data", 12_600),
    ("Users/demo/Documents/Contracts.zip", 860),
    ("Users/demo/Documents/Archive/Thesis data.csv", 2_950),
    ("Users/demo/Downloads/Studio installer.dmg", 5_640),
    ("Users/demo/Downloads/Interview, camera B.mov", 14_900),
    ("Users/demo/Downloads/Teaser.mov", 2_310),
    ("Users/demo/.Trash/Teaser (old).mov", 3_300),
    ("Applications/Sketchpad.app", 3_200),
    ("Applications/Video Studio.app", 5_900),
    ("Applications/Browser.app", 1_300),
    ("Applications/Chess Club.app", 420),
    ("Library/Audio/Loops", 9_200),
    ("Library/Developer/Tools", 4_300),
    ("System/Library/System files", 11_700),
    ("private/var/vm/sleepimage", 8_590),
    ("opt/homebrew/Cellar", 6_100),
    ("usr/local/data", 1_400),
];

fn demo_tree() -> Tree {
    let mut tree = Tree::new(Path::new("/"));
    let mut dirs = std::collections::HashMap::from([(PathBuf::new(), Tree::ROOT)]);
    let mut add = |path: &str, size: u64| {
        let path = Path::new(path);
        let mut parent = Tree::ROOT;
        for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev().skip(1) {
            let is_dir = dir != path;
            parent = *dirs.entry(dir.to_owned()).or_insert_with(|| {
                let size = if is_dir { 0 } else { size };
                let modified = 1_600_000_000 + size as i64 % 1000;
                tree.push(parent, &Entry { name: dir.file_name().unwrap(), size, modified, inode: 1, is_dir })
            });
        }
    };
    for (path, size) in FILES.iter().filter(|(p, _)| !p.ends_with('/')) {
        add(path, size * 1_000_000);
    }
    for i in 0..60_u64 {
        add(&format!("Users/demo/Pictures/Exports/Print {i:02}.png"), 90_000_000 / (i + 1));
        add(&format!("Users/demo/Projects/atlas-{i:02}/data"), 900_000_000 / (i + 3));
    }
    tree.finish();
    tree
}

fn nodes(tree: &Tree, paths: &[&str]) -> Vec<NodeId> {
    paths.iter().map(|p| tree.find(&Path::new(HOME).join(p)).expect(p)).collect()
}

fn group(title: &str, note: &str, certain: bool, nodes: Vec<NodeId>) -> Group {
    Group { title: title.into(), note: note.into(), certain, nodes }
}

fn disk(name: &str, path: &str, total: u64, free: u64, kind: Kind) -> Volume {
    Volume { name: name.into(), path: path.into(), total: total * GB, free: free * GB, kind }
}

fn demo() -> Engine {
    Engine {
        home: Some(HOME.into()),
        volumes: || {
            vec![
                disk("Macintosh HD", "/", 494, 127, Kind::Startup),
                disk("Field Recorder", "/Volumes/Field Recorder", 1000, 820, Kind::External),
                disk("studio-nas", "/Volumes/studio-nas", 8000, 1900, Kind::Network),
            ]
        },
        connect: |_| {
            Ok(vec![disk("/", "/", 64, 41, Kind::Remote), disk("/srv/media", "/srv/media", 2000, 310, Kind::Remote)])
        },
        scan: |_, _| Ok(demo_tree()),
        cleanup: |tree, _| {
            let caches = ["browser", "music", "maps"].map(|n| format!("Library/Caches/com.example.{n}"));
            let caches: Vec<_> = caches.iter().map(String::as_str).collect();
            let derived = "Library/Developer/Xcode/DerivedData";
            vec![
                group(
                    "Xcode build data",
                    "Xcode makes these files again when you build.",
                    true,
                    nodes(tree, &[&format!("{derived}/Lantern"), &format!("{derived}/Harbor")]),
                ),
                group(
                    "App caches",
                    "Apps make these files again when they need them. Quit the apps first.",
                    true,
                    nodes(tree, &caches),
                ),
                group(
                    "Rust build data",
                    "Cargo makes these files again when you build.",
                    true,
                    nodes(tree, &["Projects/harbor/target"]),
                ),
                group(
                    "Project packages",
                    "Install the packages again before you use the project.",
                    true,
                    nodes(tree, &["Projects/lantern/node_modules"]),
                ),
                group(
                    "Installers",
                    "Disk images and installers in Downloads. Keep them if you cannot download them again.",
                    false,
                    nodes(tree, &["Downloads/Studio installer.dmg"]),
                ),
                group(
                    "Trash",
                    "Files that you already moved to the Trash. You cannot get them back.",
                    false,
                    nodes(tree, &[".Trash/Teaser (old).mov"]),
                ),
            ]
        },
        largest: |tree, _, limit| {
            let mut files: Vec<_> = tree.ids().filter(|&n| !tree.is_dir(n)).collect();
            files.sort_by_key(|&n| std::cmp::Reverse(tree.size(n)));
            files.truncate(limit);
            files
        },
        duplicates: |tree, _| {
            vec![
                nodes(tree, &["Movies/Interview, camera B.mov", "Downloads/Interview, camera B.mov"]),
                nodes(tree, &["Movies/Old trailers/Teaser.mov", "Downloads/Teaser.mov"]),
            ]
        },
        apps: |tree, _| {
            let app = |name: &str, files| ronus::apps::App {
                name: name.into(),
                bundle_id: format!("com.example.{name}"),
                node: tree.find(&Path::new("/Applications").join(format!("{name}.app"))).unwrap(),
                files,
            };
            let data = nodes(tree, &["Library/Application Support/Sketchpad"]);
            let possible = nodes(tree, &["Library/Application Support/Oldnotes"]);
            vec![
                app("Video Studio", vec![]),
                app(
                    "Sketchpad",
                    vec![
                        group("App data", "Settings and data that only this app uses.", true, data),
                        group("Possible app data", "The names are similar to the name of the app.", false, possible),
                    ],
                ),
                app("Browser", vec![]),
                app("Chess Club", vec![]),
            ]
        },
        leftovers: |tree, _| {
            let note = "No app on this disk uses these names.";
            vec![group("Files of removed apps", note, false, nodes(tree, &["Library/Application Support/Oldnotes"]))]
        },
        removal: |source, _| if matches!(source, Source::Local(_)) { Removal::Trash } else { Removal::Permanent },
        remove: |_, _, _| Ok(()),
        is_unchanged: |_, _| true,
    }
}

fn harness(engine: Engine, size: Vec2, theme: Theme, path: Option<&str>) -> Harness<'static, App> {
    ronus::log::DIR.get_or_init(|| Path::new(env!("CARGO_TARGET_TMPDIR")).join("log"));
    let path = path.map(PathBuf::from);
    Harness::builder().with_size(size).with_pixels_per_point(2.0).with_theme(theme).build_eframe(|cc| {
        let mut app = App::new(cc, engine, path);
        app.still = true;
        app
    })
}

fn scanned(engine: Engine) -> Harness<'static, App> {
    let mut h = harness(engine, vec2(1180.0, 760.0), Theme::Dark, Some("/"));
    wait(&mut h, "Clean up");
    h
}

fn find<'h>(h: &'h Harness<'static, App>, text: &'h str) -> Option<Node<'h>> {
    h.query_all_by_label_contains(text).next()
}

/// Waits for the threads.
fn wait(h: &mut Harness<'static, App>, text: &str) {
    for _ in 0..400 {
        h.step();
        if find(h, text).is_some() {
            return h.run_steps(3);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the interface did not show {text:?}");
}

/// Clicks the first widget with this text.
fn click(h: &mut Harness<'static, App>, text: &str) {
    find(h, text).unwrap_or_else(|| panic!("no {text:?}")).click();
    h.run_steps(4);
}

/// Clicks the row of a folder in the map. `folder` is its name with a comma.
fn open(h: &Harness<'static, App>, folder: &str) {
    let row = h.get_all_by_label_contains(folder).find(|n| n.accesskit_node().label().unwrap().starts_with(folder));
    row.unwrap().click();
}

fn save(h: &mut Harness<'static, App>, name: &str) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("screens");
    std::fs::create_dir_all(&dir).unwrap();
    h.render().unwrap().save(dir.join(name).with_extension("png")).unwrap();
}

fn is_disabled(h: &Harness<'static, App>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn counts_an_item_inside_a_selected_folder_once() {
    let mut h = scanned(demo());
    h.get_by_label("Clean up").click();
    wait(&mut h, "App caches");
    click(&mut h, "Select Xcode build data");
    h.get_by_label("2 items · 16 GB");
    h.get_by_label("Map").click();
    h.run_steps(3);
    for folder in ["Users, ", "demo, ", "Library, "] {
        open(&h, folder);
        h.run_steps(3);
    }
    click(&mut h, "Select Developer");
    h.get_by_label("1 item · 16 GB");
}

#[test]
fn keeps_one_copy_of_each_duplicate() {
    let mut h = scanned(demo());
    h.get_by_label("Duplicates").click();
    h.run_steps(3);
    click(&mut h, "Find duplicates");
    wait(&mut h, "2 copies");
    // The checkbox of the set keeps the first copy, and nobody can select it there.
    click(&mut h, "Select Teaser.mov");
    h.get_by_label("1 item · 2.31 GB");
    click(&mut h, "Teaser.mov, 2.31 GB. 2 copies");
    let copies: Vec<_> =
        h.get_all_by_label("Select Teaser.mov, 2.31 GB").map(|n| n.accesskit_node().is_disabled()).collect();
    assert_eq!(copies, [false, true, false]);

    // A different view cannot select the last copy either.
    h.get_by_label("Large files").click();
    wait(&mut h, "Patagonia");
    for _ in 0..2 {
        let copies: Vec<_> = h.get_all_by_label("Select Interview, camera B.mov, 14.90 GB").collect();
        copies
            .iter()
            .find(|n| n.accesskit_node().toggled() == Some(eframe::egui::accesskit::Toggled::False))
            .unwrap()
            .click();
        h.run_steps(3);
    }
    wait(&mut h, "keeps the last copy of Interview, camera B.mov");
    h.get_by_label("2 items · 17.21 GB");
}

#[test]
fn doubtful_items_have_no_common_checkbox() {
    let mut h = scanned(demo());
    h.get_by_label("Clean up").click();
    wait(&mut h, "App caches");
    assert!(find(&h, "Select App caches").is_some());
    assert!(find(&h, "Select Trash").is_none());
    assert!(find(&h, "Select Installers").is_none());
    assert!(find(&h, " items · ").is_none(), "nothing is selected at the start");
    click(&mut h, "Select Teaser (old).mov");
    h.get_by_label("1 item · 3.30 GB");
}

#[test]
fn a_permanent_removal_needs_a_second_act() {
    static REMOVED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    let mut engine = demo();
    engine.removal = |_, _| Removal::Permanent;
    engine.remove = |_, item, confirmed| {
        assert_eq!(confirmed, Removal::Permanent);
        REMOVED.lock().unwrap().push(item.path.clone());
        Ok(())
    };
    let mut h = scanned(engine);
    click(&mut h, "Select opt");
    click(&mut h, "Remove…");
    wait(&mut h, "Delete permanently");
    assert!(is_disabled(&h, "Delete permanently"));

    // The default button is Cancel.
    assert!(h.get_by_label("Cancel").is_focused());
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(find(&h, "Cancel").is_none());
    assert!(REMOVED.lock().unwrap().is_empty());

    click(&mut h, "Remove…");
    wait(&mut h, "Delete permanently");
    click(&mut h, "I understand that 1 item is deleted permanently");
    assert!(!is_disabled(&h, "Delete permanently"));
    h.get_by_label("Delete permanently").click();
    wait(&mut h, "Removed 1 item, 6.10 GB");
    assert_eq!(*REMOVED.lock().unwrap(), [Path::new("/opt")]);
    click(&mut h, "Done");
    assert!(find(&h, "opt, ").is_none());
}

#[test]
fn shows_each_error_and_keeps_the_item() {
    let mut engine = demo();
    engine.remove = |_, _, _| Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "This item is protected."));
    let mut h = scanned(engine);
    click(&mut h, "Select usr");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    h.get_by_label("Move to Trash").click();
    wait(&mut h, "Nothing was removed");
    h.get_by_label("This item is protected.");
    click(&mut h, "Done");
    assert!(find(&h, "Select usr").is_some());
}

#[test]
fn a_search_does_not_block_the_end_of_a_removal() {
    let mut engine = demo();
    engine.cleanup = |_, _| {
        std::thread::sleep(Duration::from_millis(150));
        Vec::new()
    };
    let mut h = scanned(engine);
    click(&mut h, "Select usr");
    h.get_by_label("Clean up").click();
    h.run_steps(2);
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    h.get_by_label("Move to Trash").click();
    wait(&mut h, "Removed 1 item");
}

/// Starts the search for duplicates.
fn with_duplicates(engine: Engine) -> Harness<'static, App> {
    let mut h = scanned(engine);
    h.get_by_label("Duplicates").click();
    h.run_steps(3);
    click(&mut h, "Find duplicates");
    wait(&mut h, "2 copies");
    h
}

#[test]
fn removes_a_duplicate_only_if_an_unchanged_copy_stays() {
    let mut engine = demo();
    engine.remove = |_, item, _| {
        assert!(!item.path.ends_with("Teaser.mov"), "the other copy changed");
        Ok(())
    };
    engine.is_unchanged = |_, item| !item.path.ends_with("Movies/Old trailers/Teaser.mov");
    let mut h = with_duplicates(engine);
    // The rule is valid for each view.
    h.get_by_label("Map").click();
    h.run_steps(3);
    for folder in ["Users, ", "demo, ", "Downloads, "] {
        open(&h, folder);
        h.run_steps(3);
    }
    click(&mut h, "Select Teaser.mov");
    click(&mut h, "Select Interview, camera B.mov");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    h.get_by_label("Move to Trash").click();
    wait(&mut h, "Removed 1 item, 14.90 GB");
    wait(&mut h, "did not find an unchanged copy");
}

#[test]
fn warns_about_the_folders_around_all_the_copies() {
    let mut h = with_duplicates(demo());
    h.get_by_label("Map").click();
    h.run_steps(3);
    for folder in ["Users, ", "demo, "] {
        open(&h, folder);
        h.run_steps(3);
    }
    click(&mut h, "Select Downloads");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    assert!(find(&h, "This also removes all the copies").is_none());
    click(&mut h, "Cancel");
    click(&mut h, "Select Movies");
    click(&mut h, "Remove…");
    wait(&mut h, "This also removes all the copies of 2 duplicate files");
}

#[test]
fn stop_keeps_the_other_items() {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    static CONTINUE: AtomicU64 = AtomicU64::new(0);
    let mut engine = demo();
    engine.remove = |_, _, _| {
        CALLS.fetch_add(1, Relaxed);
        while CONTINUE.load(Relaxed) == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    };
    let mut h = scanned(engine);
    click(&mut h, "Select opt");
    click(&mut h, "Select usr");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    h.get_by_label("Move to Trash").click();
    wait(&mut h, "Removing: 0 of 2");
    click(&mut h, "Stop");
    CONTINUE.store(1, Relaxed);
    wait(&mut h, "Removed 1 item, 6.10 GB");
    h.get_by_label("You stopped before 1 item.");
    click(&mut h, "Done");
    assert_eq!(CALLS.load(Relaxed), 1);
    assert!(find(&h, "Select opt").is_none());
    // The other item is still there, and still selected.
    assert!(find(&h, "Select usr").is_some());
    h.get_by_label("1 item · 1.40 GB");
}

/// Removes almost all the content of the largest folder, and goes back to its parent.
fn after_a_large_removal() -> Harness<'static, App> {
    let mut h = scanned(demo());
    for folder in ["Users, ", "demo, ", "Movies, "] {
        open(&h, folder);
        h.run_steps(3);
    }
    for item in ["Select Patagonia", "Select Interview, camera A", "Select Interview, camera B"] {
        click(&mut h, item);
    }
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    h.get_by_label("Move to Trash").click();
    wait(&mut h, "Removed 3 items, 94.50 GB");
    click(&mut h, "Done");
    click(&mut h, "‹ Back");
    h.remove_cursor();
    h.run_steps(3);
    h
}

#[test]
fn the_map_is_in_order_after_a_removal() {
    let h = after_a_large_removal();
    let mut rows: Vec<_> = h
        .get_all_by_label_contains("Select ")
        .map(|n| (n.rect().top() as i32, n.accesskit_node().label().unwrap()))
        .collect();
    rows.sort();
    let names: Vec<_> = rows.iter().map(|(_, label)| label.split([' ', ',']).nth(1).unwrap()).collect();
    assert_eq!(names, ["Pictures", "Library", "Downloads", "Projects", "Music", "Documents", ".Trash", "Movies"]);
    h.get_by_label("demo, 160.12 GB");
}

#[test]
fn logs_a_scan_that_the_user_stops() {
    let mut engine = demo();
    engine.scan = |_, progress| {
        while !progress.cancel.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(std::io::ErrorKind::Interrupted.into())
    };
    // The log can have lines of earlier test runs.
    let path = format!("/stopped-by-test-{}", std::process::id());
    let mut h = harness(engine, vec2(1180.0, 760.0), Theme::Dark, Some(&path));
    wait(&mut h, "Stop");
    h.get_by_role_and_label(eframe::egui::accesskit::Role::Button, "Stop").click();
    h.run_steps(3);
    let log = std::fs::read_to_string(ronus::log::DIR.get().unwrap().join("ronus-disk.jsonl")).unwrap_or_default();
    assert!(log.lines().any(|l| l.contains(&path) && l.contains("\"result\":\"stopped\"")));
}

/// The selected rows of the map, from top to bottom.
fn selected(h: &Harness<'static, App>) -> Vec<String> {
    let on = |n: &Node<'_>| n.accesskit_node().toggled() == Some(eframe::egui::accesskit::Toggled::True);
    let boxes = h.get_all_by_label_contains("Select ").filter(on);
    let mut rows: Vec<_> = boxes.map(|n| (n.rect().top() as i32, n.accesskit_node().label().unwrap())).collect();
    rows.sort();
    rows.into_iter().map(|(_, label)| label["Select ".len()..].split(',').next().unwrap().to_owned()).collect()
}

fn shift_click(h: &mut Harness<'static, App>, text: &str) {
    h.get_all_by_label_contains(text).next().unwrap().click_modifiers(Modifiers::SHIFT);
    h.run_steps(3);
    h.run_steps(1);
}

#[test]
fn shift_selects_all_the_rows_between_two_rows() {
    let mut h = scanned(demo());
    click(&mut h, "Select System");
    shift_click(&mut h, "Select opt");
    assert_eq!(selected(&h), ["System", "Applications", "private", "opt"]);
    // The range is from the first click. A click on the row itself does not open the folder.
    shift_click(&mut h, "Library, ");
    assert_eq!(selected(&h), ["Library", "System", "Applications", "private", "opt"]);
    h.get_by_label("Select Users, 254.62 GB");
}

#[test]
fn shift_works_with_the_keyboard() {
    let mut h = scanned(demo());
    h.get_by_label_contains("Select Library").focus();
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(2);
    for _ in 0..2 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
        h.run_steps(2);
    }
    assert_eq!(selected(&h), ["Library", "System", "Applications"]);
    h.get_by_label_contains("Select opt").focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::SHIFT, Key::Space);
    h.run_steps(2);
    assert_eq!(selected(&h), ["Library", "System", "Applications", "private", "opt"]);
}

#[test]
fn a_range_does_not_go_into_doubtful_items() {
    let mut engine = demo();
    engine.cleanup = |tree, _| {
        let doubtful = ["Movies", "Pictures", "Music"];
        vec![
            group("App caches", "", true, nodes(tree, &["Library/Caches/com.example.maps", "Downloads"])),
            group("Installers", "", false, nodes(tree, &doubtful)),
            group("Logs", "", false, nodes(tree, &["Documents"])),
        ]
    };
    let mut h = scanned(engine);
    h.get_by_label("Clean up").click();
    wait(&mut h, "App caches");
    click(&mut h, "Select App caches");
    shift_click(&mut h, "Select Music");
    h.get_by_label_contains("3 items · ");
    // In one doubtful group, a range is an explicit act.
    shift_click(&mut h, "Select Movies");
    h.get_by_label_contains("5 items · ");
    shift_click(&mut h, "Select Documents");
    h.get_by_label_contains("6 items · ");
}

#[test]
fn a_range_keeps_one_copy_of_each_duplicate() {
    let mut h = with_duplicates(demo());
    click(&mut h, "Select Interview, camera B.mov");
    shift_click(&mut h, "Select Teaser.mov");
    h.get_by_label("2 items · 17.21 GB");
    click(&mut h, "Clear");
    // The first box is for the set, and the others are for the two copies.
    click(&mut h, "Teaser.mov, 2.31 GB. 2 copies");
    h.get_all_by_label("Select Teaser.mov, 2.31 GB").nth(1).unwrap().click();
    h.run_steps(3);
    h.get_all_by_label("Teaser.mov, 2.31 GB").last().unwrap().click_modifiers(Modifiers::SHIFT);
    h.run_steps(3);
    h.get_by_label("1 item · 2.31 GB");
    h.get_by_label_contains("keeps the last copy");
}

#[test]
fn animations_do_not_block_the_user() {
    let mut h = scanned(demo());
    h.state_mut().still = false;
    // The first picture after a scan moves for approximately one second.
    h.get_by_label("Scan again").click();
    wait(&mut h, "Clean up");
    h.get_by_label("Clean up").click();
    h.run_steps(1);
    wait(&mut h, "App caches");
    h.get_by_label("Map").click();
    h.run_steps(3);
    click(&mut h, "Select usr");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    h.get_by_label("Move to Trash").click();
    wait(&mut h, "Removed 1 item");
}

/// The colors of the cells at the left (the ribbon) and at the right (the list) of the window.
fn colors(h: &Harness<'static, App>) -> [std::collections::HashSet<Color32>; 2] {
    let mut sides = [(); 2].map(|_| std::collections::HashSet::new());
    for shape in &h.output().shapes {
        if let eframe::egui::Shape::Mesh(mesh) = &shape.shape {
            let right = mesh.calc_bounds().left() > 637.0;
            sides[right as usize].extend(mesh.vertices.iter().map(|v| v.color));
        }
    }
    sides
}

#[test]
fn the_list_has_the_colors_of_the_ribbon() {
    let mut h = scanned(demo());
    for folder in ["Users, ", "demo, "] {
        open(&h, folder);
        h.run_steps(3);
    }
    h.remove_cursor();
    h.run_steps(3);
    let [ribbon, list] = colors(&h);
    for color in &ui::pixels::PARTS[..8] {
        assert!(ribbon.contains(color) && list.contains(color), "{color:?}");
    }
    assert!(!ribbon.contains(&ui::pixels::PARTS[8]) && !list.contains(&ui::pixels::PARTS[8]));
}

#[test]
fn an_ssh_disk_has_no_views_for_macos() {
    let mut h = harness(demo(), vec2(1180.0, 900.0), Theme::Dark, None);
    wait(&mut h, "Macintosh HD");
    h.get_by_label("Computer with SSH").click();
    h.get_by_role_and_label(eframe::egui::accesskit::Role::TextInput, "Computer with SSH")
        .type_text("pi@raspberry.example");
    h.run_steps(2);
    click(&mut h, "Connect");
    wait(&mut h, "Scan / on pi@raspberry.example");
    click(&mut h, "Scan / on pi@raspberry.example");
    wait(&mut h, "Clean up");
    assert!(find(&h, "Large files").is_some());
    for text in ["Duplicates", "Apps", "Leftovers", "Show in Finder"] {
        assert!(find(&h, text).is_none(), "{text}");
    }
}

#[test]
fn tells_why_a_scan_failed_and_what_macos_denied() {
    let mut engine = demo();
    engine.scan = |_, _| Err(std::io::ErrorKind::NotFound.into());
    let mut h = harness(engine, vec2(1180.0, 760.0), Theme::Dark, Some("/missing"));
    wait(&mut h, "Could not scan missing: This item does not exist.");

    let mut engine = demo();
    engine.scan = |_, progress| {
        progress.denied.store(12, Relaxed);
        Ok(demo_tree())
    };
    let mut h = scanned(engine);
    wait(&mut h, "macOS did not let RonusDisk read 12 items");
    click(&mut h, "Hide");
    assert!(find(&h, "12 items").is_none());
}

#[test]
fn needs_no_frames_when_nothing_moves() {
    let mut h = scanned(demo());
    // `run` fails if the interface asks for more frames.
    h.run();
    h.state_mut().still = false;
    h.run_steps(200);
    h.run();
}

#[test]
fn gpu_snapshot_screens() {
    for (theme, size, tag) in [
        (Theme::Dark, vec2(1180.0, 760.0), "dark"),
        (Theme::Light, vec2(1180.0, 760.0), "light"),
        (Theme::Dark, vec2(480.0, 700.0), "small"),
    ] {
        let mut h = harness(demo(), size, theme, None);
        wait(&mut h, "Macintosh HD");
        save(&mut h, &format!("{tag}-start"));
        click(&mut h, "Scan Macintosh HD");
        wait(&mut h, "Clean up");
        save(&mut h, &format!("{tag}-map"));
        for (view, text) in [
            ("Clean up", "App caches"),
            ("Large files", "Patagonia"),
            ("Apps", "Sketchpad"),
            ("Leftovers", "removed apps"),
        ] {
            h.get_by_label(view).click();
            wait(&mut h, text);
            if view == "Apps" {
                click(&mut h, "Sketchpad, ");
            }
            if view == "Clean up" {
                click(&mut h, "Select Xcode build data");
            }
            save(&mut h, &format!("{tag}-{}", view.to_lowercase().replace(' ', "-")));
        }
        h.get_by_label("Duplicates").click();
        h.run_steps(3);
        save(&mut h, &format!("{tag}-duplicates-start"));
        click(&mut h, "Find duplicates");
        wait(&mut h, "2 copies");
        save(&mut h, &format!("{tag}-duplicates"));
        click(&mut h, "Remove…");
        wait(&mut h, "Move to Trash");
        save(&mut h, &format!("{tag}-confirm"));
        h.get_by_label("Move to Trash").click();
        wait(&mut h, "Removed 2");
        save(&mut h, &format!("{tag}-report"));
    }
}

#[test]
fn gpu_snapshot_after_removal() {
    save(&mut after_a_large_removal(), "after-removal");
}

#[test]
fn gpu_snapshot_scan() {
    let mut engine = demo();
    engine.scan = |_, progress| {
        progress.files.store(1_284_302, Relaxed);
        progress.bytes.store(218 * GB + 460_000_000, Relaxed);
        while !progress.cancel.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(std::io::ErrorKind::Interrupted.into())
    };
    let mut h = harness(engine, vec2(1180.0, 760.0), Theme::Dark, Some("/"));
    wait(&mut h, "Stop");
    save(&mut h, "scan");
}

/// Writes the images of the README and the app icon:
/// `cargo test --test ui gpu_snapshot_readme -- --ignored`
#[test]
#[ignore = "changes files of the repository"]
fn gpu_snapshot_readme() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let images = root.join("docs/images");
    std::fs::create_dir_all(&images).unwrap();
    icon(&root.join("assets/icon.png"));

    film(&images);

    let mut h = scanned(demo());
    for folder in ["Users, ", "demo, "] {
        open(&h, folder);
        h.run_steps(3);
    }
    h.remove_cursor();
    h.run_steps(3);
    h.render().unwrap().save(images.join("map.png")).unwrap();
    h.get_by_label("Clean up").click();
    wait(&mut h, "App caches");
    click(&mut h, "Select Xcode build data");
    h.remove_cursor();
    h.run_steps(3);
    h.render().unwrap().save(images.join("cleanup.png")).unwrap();
}

/// The GIF: the disks, the scan, the map and a removal.
fn film(images: &Path) {
    static STEP: AtomicU64 = AtomicU64::new(0);
    const SCAN: u64 = 80;
    let mut engine = demo();
    engine.volumes =
        || vec![disk("Macintosh HD", "/", 494, if STEP.load(Relaxed) >= 190 { 307 } else { 187 }, Kind::Startup)];
    engine.scan = |_, progress| {
        while STEP.load(Relaxed) < SCAN && !progress.cancel.load(Relaxed) {
            let done = STEP.load(Relaxed).saturating_sub(16);
            progress.files.store(done * 18_347, Relaxed);
            progress.bytes.store(done * 4_790_210_000, Relaxed);
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(demo_tree())
    };
    engine.removal = |_, _| Removal::Permanent;
    let frames = Path::new(env!("CARGO_TARGET_TMPDIR")).join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let builder = Harness::builder().with_size(vec2(1000.0, 640.0)).with_pixels_per_point(2.0).with_theme(Theme::Dark);
    let mut h: Harness<'static, App> = builder.with_step_dt(0.05).build_eframe(|cc| App::new(cc, engine, None));
    const FRAMES: u64 = 265;
    for frame in 0..FRAMES {
        STEP.store(frame, Relaxed);
        match frame {
            16 => find(&h, "Scan Macintosh HD").unwrap().click_accesskit(),
            130 => open(&h, "Users, "),
            145 => open(&h, "demo, "),
            165 => h.get_by_label_contains("Select Movies").click_accesskit(),
            168 => h.get_by_label_contains("Select Downloads").click_accesskit(),
            175 => h.get_by_label("Remove…").click_accesskit(),
            182 => h.get_by_label_contains("I understand").click_accesskit(),
            190 => h.get_by_label("Delete permanently").click_accesskit(),
            _ => {}
        }
        h.remove_cursor();
        std::thread::sleep(Duration::from_millis(8));
        h.step();
        let image = h.render().unwrap();
        if frame == 64 {
            image.save(images.join("scan.png")).unwrap();
        }
        image.save(frames.join(format!("{frame:03}.png"))).unwrap();
    }
    let gif = "fps=20,scale=800:-1:flags=area,split[a][b];[a]palettegen=max_colors=128[p];[b][p]paletteuse=dither=none";
    let mut ffmpeg = std::process::Command::new("ffmpeg");
    ffmpeg.args(["-v", "error", "-y", "-framerate", "20", "-i"]).arg(frames.join("%03d.png"));
    ffmpeg.args(["-frames:v", &FRAMES.to_string(), "-vf", gif]).arg(images.join("ronusdisk.gif"));
    assert!(ffmpeg.status().unwrap().success());
}

/// The spiral on a black squircle with the margins of a macOS icon.
fn icon(path: &Path) {
    use eframe::egui::{Mesh, Rect, pos2};
    use ui::pixels::{BLACK, Leds, spiral, trace};
    let mut h = Harness::builder().with_size(vec2(1024.0, 1024.0)).build_ui(|ui| {
        ui.painter().rect_filled(ui.max_rect().expand(50.0), 0, BLACK);
        let leds = Leds::new(Rect::from_center_size(pos2(512.0, 512.0), vec2(700.0, 700.0)), 20.0, 1.0);
        let cells = trace(leds.cols, leds.rows, spiral(leds.cols, leds.rows, 0.0).into_iter());
        let mut mesh = Mesh::default();
        for (i, cell) in cells.iter().enumerate() {
            let heat = 0.22 + 0.78 * (1.0 - i as f32 / cells.len() as f32).powf(1.2);
            leds.cell(&mut mesh, cell.at, if cell.edge { heat * 0.85 } else { heat }, 1.0);
        }
        ui.painter().add(mesh);
    });
    let mut image = h.render().unwrap();
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        // |x|^5 + |y|^5 = 1, with 4 × 4 samples for each pixel.
        let inside = (0..16).filter(|i| {
            let d = |v: u32, i: u32| ((v as f32 + (i as f32 + 0.5) / 4.0 - 512.0) / 412.0).abs().powi(5);
            d(x, i % 4) + d(y, i / 4) <= 1.0
        });
        pixel.0[3] = (inside.count() * 255 / 16) as u8;
    }
    image.save(path).unwrap();
}
