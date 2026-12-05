//! Tests of the interface with invented data. They do not read or change files outside the temporary directory.

#[path = "../src/ui/mod.rs"]
mod ui;

use eframe::egui::accesskit::Role;
use eframe::egui::{Color32, Key, Modifiers, Shape, Theme, Vec2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use engine::remove::Removal;
use engine::tree::Entry;
use engine::volumes::{Kind, Volume};
use engine::{Group, NodeId, Source, Tree};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;
use ui::skin::Skin;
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
    ("Applications/Sketchpad.app/Contents", 3_200),
    ("Applications/Video Studio.app/Contents", 5_900),
    ("Applications/Browser.app/Contents", 1_300),
    ("Applications/Chess Club.app/Contents", 420),
    ("Library/Audio/Loops", 9_200),
    ("Library/Developer/Tools", 4_300),
    ("System/Library/System files", 11_700),
    ("private/var/vm/sleepimage", 8_590),
    ("opt/homebrew/Cellar", 6_100),
    ("usr/local/data", 1_400),
];

fn demo_tree() -> Tree {
    tree_with(&[])
}

fn tree_with(more: &[(&str, u64)]) -> Tree {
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
    for (path, size) in FILES.iter().chain(more).filter(|(p, _)| !p.ends_with('/')) {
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

/// An invented icon: a rounded tile with a simple form. The corners are transparent, as in macOS.
fn demo_icon(app: &Path, side: usize) -> Option<Vec<u8>> {
    let name = app.file_stem()?.to_str()?;
    let seed = name.bytes().fold(7_usize, |sum, b| sum * 31 + b as usize);
    let colors = [[236, 240, 255], [255, 196, 70], [88, 200, 250], [250, 110, 120], [120, 220, 140]];
    let (back, form) =
        (colors[seed % 5], [[30, 36, 66], [120, 40, 30], [16, 60, 110], [255, 250, 240], [20, 70, 50]][seed % 5]);
    let mut pixels = Vec::with_capacity(side * side * 4);
    for i in 0..side * side {
        let d = |v: usize| ((v as f32 + 0.5) / side as f32 * 2.0 - 1.0) / 0.82;
        let (x, y) = (d(i % side), d(i / side));
        let alpha = ((1.0 - x.abs().powi(5) - y.abs().powi(5)) * side as f32 * 0.16).clamp(0.0, 1.0);
        let inside = match seed % 3 {
            0 => x.hypot(y) < 0.55 && x.hypot(y) > 0.25,
            1 => x > -0.35 && x + y.abs() < 0.5,
            _ => (x.abs() + y.abs()) < 0.6,
        };
        let light = 1.0 - 0.2 * (y + 1.0) / 2.0;
        let color = if inside { form } else { back.map(|c: i32| (c as f32 * light) as i32) };
        pixels.extend(color.map(|c| (c as f32 * alpha) as u8));
        pixels.push((alpha * 255.0) as u8);
    }
    Some(pixels)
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
        cleanup: |tree, home| {
            let caches = ["browser", "music", "maps"].map(|n| format!("Library/Caches/com.example.{n}"));
            let caches: Vec<_> = caches.iter().map(String::as_str).collect();
            let derived = "Library/Developer/Xcode/DerivedData";
            let mut groups = vec![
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
                    "You can install these packages again, but a new install does not restore your own changes in them.",
                    false,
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
            ];
            // On an SSH host, all the groups are doubtful.
            groups.iter_mut().for_each(|group| group.certain &= home.is_some());
            groups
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
            let app = |name: &str, files| engine::apps::App {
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
        icon: demo_icon,
        reduce_motion: || false,
    }
}

fn harness(engine: Engine, size: Vec2, theme: Theme, path: Option<&str>) -> Harness<'static, App> {
    scaled(engine, size, 2.0, theme, path)
}

/// The tests must not write to the log of the user.
fn log_to_target() {
    engine::log::DIR.get_or_init(|| Path::new(env!("CARGO_TARGET_TMPDIR")).join("log"));
}

fn scaled(engine: Engine, size: Vec2, scale: f32, theme: Theme, path: Option<&str>) -> Harness<'static, App> {
    log_to_target();
    let path = path.map(PathBuf::from);
    Harness::builder().with_size(size).with_pixels_per_point(scale).with_theme(theme).build_eframe(|cc| {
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

/// Waits for a thread of the test engine.
fn until(ready: impl Fn() -> bool) {
    for _ in 0..4000 {
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("the thread is not ready");
}

/// Clicks the first widget with this text.
fn click(h: &mut Harness<'static, App>, text: &str) {
    find(h, text).unwrap_or_else(|| panic!("no {text:?}")).click();
    h.run_steps(4);
}

/// Clicks the row of a folder in the map. `folder` is its name with a comma.
fn open(h: &Harness<'static, App>, folder: &str) {
    let is_row = |n: &Node<'_>| {
        n.accesskit_node().role() == Role::Button && n.accesskit_node().label().unwrap().starts_with(folder)
    };
    let row = h.get_all_by_label_contains(folder).find(is_row);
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
fn a_risky_file_shows_its_reason() {
    const REASON: &str = "Risky: The names are similar to the name of the app.";
    let mut h = scanned(demo());
    h.get_by_label("Apps").click();
    wait(&mut h, "Sketchpad");
    click(&mut h, "Sketchpad, ");
    click(&mut h, "Possible app data, ");
    // The reason is in the accessible name, and below the pointer or at the keyboard focus.
    let row = format!("Oldnotes, 1.15 GB. {REASON}");
    h.get_by_label(&row);
    assert_eq!(h.query_all_by_label_contains(REASON).count(), 1, "only the file itself");
    h.get_by_label("Select Oldnotes, 1.15 GB").focus();
    h.run_steps(5);
    assert!(h.query_all_by_label_contains(REASON).count() > 1, "the hint for the keyboard");

    // The app has the mark when the user selects the file.
    click(&mut h, "Select Oldnotes");
    h.get_by_label_contains(&format!("Sketchpad, 5.80 GB. {REASON}"));
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    h.get_by_label("Risky: Oldnotes. The names are similar to the name of the app.");
    click(&mut h, "Cancel");

    // A folder around the file is also risky.
    click(&mut h, "Clear");
    h.get_by_label("Map").click();
    h.run_steps(3);
    click(&mut h, "Select Users");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    h.get_by_label("Risky: Users. The names are similar to the name of the app.");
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
    static REMOVED: AtomicU64 = AtomicU64::new(0);
    let mut engine = demo();
    // The search ends after the removal. If it ends before the confirmation, the dialog is built again.
    engine.cleanup = |_, _| {
        until(|| REMOVED.load(Relaxed) == 1);
        std::thread::sleep(Duration::from_millis(150));
        Vec::new()
    };
    engine.remove = |_, _, _| {
        REMOVED.store(1, Relaxed);
        Ok(())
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
fn a_removal_waits_for_the_search_for_duplicates() {
    static GO: AtomicU64 = AtomicU64::new(0);
    let mut engine = demo();
    engine.duplicates = |tree, _| {
        until(|| GO.load(Relaxed) == 1);
        (demo().duplicates)(tree, &engine::Progress::default())
    };
    let mut h = scanned(engine);
    h.get_by_label("Duplicates").click();
    h.run_steps(3);
    click(&mut h, "Find duplicates");
    h.get_by_label("Large files").click();
    wait(&mut h, "Patagonia");
    for copy in 0..2 {
        h.get_all_by_label("Select Interview, camera B.mov, 14.90 GB").nth(copy).unwrap().click();
        h.run_steps(3);
    }
    h.get_by_label("2 items · 29.80 GB");
    click(&mut h, "Remove…");
    wait(&mut h, "Diskobra waits for the search for duplicates");
    for _ in 0..20 {
        h.step();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(find(&h, "Remove 2 items").is_none());
    // The user can cancel, and then ask again.
    click(&mut h, "Cancel");
    h.get_by_label("2 items · 29.80 GB");
    click(&mut h, "Remove…");
    GO.store(1, Relaxed);
    wait(&mut h, "Remove 1 item, 14.90 GB?");
}

#[test]
fn removes_a_folder_only_if_an_unchanged_copy_of_its_duplicates_stays() {
    let mut engine = demo();
    engine.remove = |_, item, _| {
        assert!(!item.path.ends_with("Downloads"), "the copy outside the folder changed");
        Ok(())
    };
    engine.is_unchanged = |_, item| !item.path.ends_with("Movies/Old trailers/Teaser.mov");
    engine.removal = |_, _| Removal::Permanent;
    let mut h = with_duplicates(engine);
    h.get_by_label("Map").click();
    h.run_steps(3);
    for folder in ["Users, ", "demo, "] {
        open(&h, folder);
        h.run_steps(3);
    }
    click(&mut h, "Select Downloads");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    click(&mut h, "I understand");
    h.get_by_label("Delete permanently").click();
    wait(&mut h, "Nothing was removed");
    wait(&mut h, "did not find an unchanged copy");
    assert!(find(&h, "A part of this item").is_none(), "the removal did not start");
}

#[test]
fn the_dialog_gets_the_risks_of_a_search_that_ends_later() {
    static GO: AtomicU64 = AtomicU64::new(0);
    let mut engine = demo();
    engine.apps = |tree, home| {
        until(|| GO.load(Relaxed) == 1);
        (demo().apps)(tree, home)
    };
    let mut h = scanned(engine);
    h.get_by_label("Apps").click();
    h.run_steps(3);
    h.get_by_label("Map").click();
    h.run_steps(3);
    click(&mut h, "Select Users");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    assert!(find(&h, "Risky: Users. The names").is_none());
    GO.store(1, Relaxed);
    wait(&mut h, "Risky: Users. The names");
}

#[test]
fn a_panic_of_the_removal_keeps_the_known_results() {
    let mut engine = demo();
    engine.remove = |_, item, _| {
        assert!(item.path.ends_with("opt"), "the test stops the removal here");
        Ok(())
    };
    let mut h = scanned(engine);
    click(&mut h, "Select opt");
    click(&mut h, "Select usr");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    h.get_by_label("Move to Trash").click();
    wait(&mut h, "Removed 1 item, 6.10 GB");
    wait(&mut h, "stopped because of an internal error");
    // Nobody knows if the other item is gone, so only a new scan closes the report.
    assert!(find(&h, "Scan again").is_some() && find(&h, "Done").is_none());
    assert!(find(&h, "Select opt").is_none() && find(&h, "Select usr").is_some());
}

#[test]
fn a_failed_permanent_removal_of_a_folder_is_possibly_not_complete() {
    const PART: &str = "A part of this item is possibly removed.";
    for (kind, error, expected) in [
        (Removal::Permanent, std::io::ErrorKind::Other, true),
        (Removal::Permanent, std::io::ErrorKind::PermissionDenied, true),
        (Removal::Trash, std::io::ErrorKind::Other, false),
    ] {
        let mut engine = demo();
        engine.removal = if kind == Removal::Trash { |_, _| Removal::Trash } else { |_, _| Removal::Permanent };
        engine.remove = match error {
            std::io::ErrorKind::Other => |_, _, _| Err(std::io::Error::other("The disk does not answer.")),
            // The engine can also refuse an item after it removed a part.
            _ => |_, _, _| Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "This item is protected.")),
        };
        let mut h = scanned(engine);
        click(&mut h, "Select opt");
        click(&mut h, "Remove…");
        wait(&mut h, "Cancel");
        if kind == Removal::Permanent {
            click(&mut h, "I understand");
        }
        let button = if kind == Removal::Trash { "Move to Trash" } else { "Delete permanently" };
        h.get_by_label(button).click();
        wait(&mut h, if expected { "No removal is confirmed" } else { "Nothing was removed" });
        assert_eq!(find(&h, PART).is_some(), expected, "{kind:?} {error:?}");
        assert!(find(&h, "Scan again").is_some());
    }
}

/// The connection to a host can stop after the removal.
#[test]
fn a_lost_answer_for_a_file_is_not_a_failed_removal() {
    for (error, title) in [
        (std::io::ErrorKind::ConnectionAborted, "No removal is confirmed"),
        (std::io::ErrorKind::PermissionDenied, "Nothing was removed"),
    ] {
        let mut engine = demo();
        engine.removal = |_, _| Removal::Permanent;
        engine.remove = match error {
            std::io::ErrorKind::ConnectionAborted => |_, _, _| Err(std::io::ErrorKind::ConnectionAborted.into()),
            _ => |_, _, _| Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "This item is protected.")),
        };
        let mut h = scanned(engine);
        for folder in ["Users, ", "demo, ", "Movies, "] {
            open(&h, folder);
            h.run_steps(3);
        }
        click(&mut h, "Select Interview, camera A");
        click(&mut h, "Remove…");
        wait(&mut h, "Cancel");
        click(&mut h, "I understand");
        h.get_by_label("Delete permanently").click();
        wait(&mut h, title);
        let uncertain = error == std::io::ErrorKind::ConnectionAborted;
        assert_eq!(find(&h, "This item is possibly removed.").is_some(), uncertain);
        // The list can be old then, so each way to close the report starts a scan.
        assert_eq!(find(&h, "Done").is_none(), uncertain);
        h.key_press(Key::Escape);
        wait(&mut h, "Clean up");
        assert_eq!(find(&h, "Select Interview, camera A").is_none(), uncertain);
    }
}

#[test]
fn a_group_that_is_partly_selected_has_a_mixed_checkbox() {
    let mut h = scanned(demo());
    h.get_by_label("Clean up").click();
    wait(&mut h, "App caches");
    click(&mut h, "App caches, ");
    click(&mut h, "Select com.example.maps");
    let group = h.get_by_label_contains("Select App caches").accesskit_node().toggled();
    assert_eq!(group, Some(eframe::egui::accesskit::Toggled::Mixed));
}

#[test]
fn a_folder_path_keeps_its_spaces() {
    let mut engine = demo();
    engine.scan = |source, _| {
        assert_eq!(*source, Source::Local("/Users/demo/Music ".into()));
        Ok(demo_tree())
    };
    let mut h = harness(engine, vec2(1180.0, 900.0), Theme::Dark, None);
    wait(&mut h, "Macintosh HD");
    h.get_by_role_and_label(Role::TextInput, "Folder").focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Folder").type_text("~/Music ");
    h.run_steps(2);
    click(&mut h, "Scan folder");
    wait(&mut h, "Clean up");
}

#[test]
fn an_old_refresh_does_not_replace_a_new_connection() {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    static GO: AtomicU64 = AtomicU64::new(0);
    static ENDED: AtomicU64 = AtomicU64::new(0);

    /// The end of the thread. Then its result is ready.
    struct End;

    impl Drop for End {
        fn drop(&mut self) {
            ENDED.store(1, Relaxed);
        }
    }

    thread_local!(static END: std::cell::OnceCell<End> = const { std::cell::OnceCell::new() });
    let mut engine = demo();
    engine.connect = |_| {
        let free = match CALLS.fetch_add(1, Relaxed) {
            0 => 41,
            1 => {
                END.with(|end| _ = end.set(End));
                until(|| GO.load(Relaxed) == 1);
                7
            }
            _ => 52,
        };
        Ok(vec![disk("/", "/", 64, free, Kind::Remote)])
    };
    let mut h = connected(engine);
    click(&mut h, "Scan / on pi");
    wait(&mut h, "Clean up");
    click(&mut h, "Select opt");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    click(&mut h, "I understand");
    h.get_by_label("Delete permanently").click();
    wait(&mut h, "Removed 1 item");
    click(&mut h, "Done");
    click(&mut h, "‹ Disks");
    h.get_by_label("pi@raspberry.example").click();
    wait(&mut h, "52 GB free");
    GO.store(1, Relaxed);
    until(|| ENDED.load(Relaxed) == 1);
    h.run_steps(3);
    assert!(find(&h, "52 GB free").is_some() && find(&h, ", 7 GB free").is_none());
}

#[test]
fn reads_the_motion_setting_again_when_the_window_gets_the_focus() {
    let mut engine = demo();
    engine.reduce_motion = || true;
    let mut h = harness(engine, vec2(1180.0, 760.0), Theme::Dark, None);
    h.state_mut().still = false;
    h.run_steps(2);
    assert!(!h.state().still);
    h.event(eframe::egui::Event::WindowFocused(true));
    h.run_steps(2);
    assert!(h.state().still);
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
    until(|| CALLS.load(Relaxed) == 1);
    click(&mut h, "Stop");
    CONTINUE.store(1, Relaxed);
    wait(&mut h, "Removed 1 item, 6.10 GB");
    h.get_by_label("The removal stopped before 1 item.");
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
    let paths = ["a", "b", "c"].map(|name| format!("/stopped-{name}-{}", std::process::id()));
    for path in &paths {
        let mut h = harness(engine.clone(), vec2(1180.0, 760.0), Theme::Dark, Some(path));
        wait(&mut h, "Stop");
        h.get_by_role_and_label(Role::Button, "Stop").click();
        h.run_steps(3);
        // The app closes now.
        eframe::App::on_exit(h.state_mut());
    }
    let log = std::fs::read_to_string(engine::log::DIR.get().unwrap().join("diskobra.jsonl")).unwrap();
    let place = |path| log.lines().position(|l| l.contains(path) && l.contains("\"result\":\"stopped\"")).unwrap();
    assert!(paths.iter().map(place).is_sorted());
}

#[test]
fn a_long_list_shows_only_its_visible_rows() {
    let mut h = scanned(long_list());
    let count = |h: &Harness<'static, App>| h.get_all_by_label_contains("Select File").count();
    assert!((10..40).contains(&count(&h)), "{}", count(&h));
    let last = h.get_all_by_label_contains("Select File").last().unwrap().rect().bottom();
    assert!(last > 700.0, "the rows fill the list: {last}");

    // The arrow keys go to rows that were not visible.
    h.get_by_label_contains("Select File 00000").focus();
    h.run_steps(2);
    for _ in 0..40 {
        h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
        h.run_steps(2);
    }
    assert!(h.get_by_label_contains("Select File 00040").is_focused());
    h.get_by_label_contains("41 items · ");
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
    h.run_steps(2);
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

/// A folder with almost all the content of the disk, as a home folder in `/Users`.
fn home_tree() -> Tree {
    let mut tree = Tree::new(Path::new("/"));
    let mut add = |parent, name: &str, mb: u64, is_dir| {
        let entry = Entry { name: name.as_ref(), size: mb * 1_000_000, modified: 1, inode: 1, is_dir };
        tree.push(parent, &entry)
    };
    let home = add(Tree::ROOT, "sam", 0, true);
    for (i, name) in ["Movies", "Library", "Pictures", "Projects", "Music", "Downloads"].into_iter().enumerate() {
        let dir = add(home, name, 0, true);
        add(dir, "data", 180_000 >> i, false);
        add(dir, "more", 90_000 >> i, false);
    }
    for i in 0..30 {
        add(home, &format!("note {i:02}"), 40 - i, false);
    }
    add(Tree::ROOT, "Shared", 18, false);
    add(Tree::ROOT, ".localized", 0, false);
    tree.finish();
    tree
}

fn home_folder() -> Harness<'static, App> {
    let mut engine = demo();
    engine.scan = |_, _| Ok(home_tree());
    // All the rows are visible.
    let mut h = harness(engine, vec2(1180.0, 1000.0), Theme::Dark, Some("/"));
    wait(&mut h, "Clean up");
    h
}

#[test]
fn a_folder_with_almost_all_the_content_shows_its_content() {
    let mut h = home_folder();
    // The folder stays, and the largest items in it are below it, indented.
    let left = |h: &Harness<'static, App>, label: &str| h.get_by_label_contains(label).rect().left();
    assert!(left(&h, "Select Movies, 270 GB") > left(&h, "Select sam, "));
    assert_eq!(left(&h, "Select Shared, "), left(&h, "Select sam, "));
    h.get_by_label("20 smaller items, 410 MB");
    let [ribbon, list] = colors(&h);
    for color in &Skin::default().parts() {
        assert!(ribbon.contains(color) && list.contains(color), "{color:?}");
    }

    // An item in a selected folder counts one time, also in a range.
    click(&mut h, "Select Movies");
    h.get_by_label("1 item · 270 GB");
    shift_click(&mut h, "Select Pictures");
    h.get_by_label("3 items · 472.50 GB");
    click(&mut h, "Select sam");
    h.get_by_label_contains("1 item · 532");
    assert!(is_disabled(&h, "Select Movies, 270 GB"));
    click(&mut h, "Clear");
    click(&mut h, "Select sam");
    shift_click(&mut h, "Select Shared");
    h.get_by_label_contains("2 items · 532");
    click(&mut h, "Select sam");
    h.get_by_label("1 item · 18 MB");

    // A click opens an indented folder.
    open(&h, "Library, ");
    h.run_steps(3);
    assert!(find(&h, "Select data").is_some() && find(&h, "Select sam").is_none());
}

#[test]
fn gpu_snapshot_home_folder() {
    let mut h = home_folder();
    h.remove_cursor();
    h.run_steps(3);
    save(&mut h, "home");
    h.get_by_label_contains("Select sam, ").hover();
    let place = h.get_by_label_contains("Select sam, ").rect().right_center() + vec2(90.0, 0.0);
    h.hover_at(place);
    h.run_steps(3);
    save(&mut h, "home-hover");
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
    let parts = Skin::default().parts();
    for color in &parts[..8] {
        assert!(ribbon.contains(color) && list.contains(color), "{color:?}");
    }
    assert!(!ribbon.contains(&parts[8]) && !list.contains(&parts[8]));
}

/// Connects to an SSH host on the first screen.
fn connected(engine: Engine) -> Harness<'static, App> {
    let mut h = harness(engine, vec2(1180.0, 900.0), Theme::Dark, None);
    wait(&mut h, "Macintosh HD");
    address(&h).focus();
    h.run_steps(2);
    address(&h).type_text("pi@raspberry.example");
    h.run_steps(2);
    click(&mut h, "Connect");
    wait(&mut h, "Scan / on pi@raspberry.example");
    h
}

fn address<'h>(h: &'h Harness<'static, App>) -> Node<'h> {
    h.get_by_role_and_label(Role::TextInput, "Computer with SSH")
}

#[test]
fn forget_removes_the_disks_of_the_host() {
    let mut h = connected(demo());
    click(&mut h, "Forget pi@raspberry.example");
    assert!(find(&h, "pi@raspberry.example").is_none());
    h.get_by_label("Scan Macintosh HD");
}

#[test]
fn a_refresh_of_an_ssh_disk_changes_only_its_space() {
    static REMOVED: AtomicU64 = AtomicU64::new(0);
    let mut engine = demo();
    engine.connect = |_| {
        let free = 41 + 6 * REMOVED.load(Relaxed);
        Ok(vec![disk("/", "/", 64, free, Kind::Remote), disk("/srv/media", "/srv/media", 2000, 310, Kind::Remote)])
    };
    engine.remove = |_, _, _| {
        REMOVED.store(1, Relaxed);
        Ok(())
    };
    let mut h = connected(engine);
    // The user starts to write the address of a different host.
    address(&h).focus();
    h.run_steps(2);
    address(&h).type_text("nas");
    h.run_steps(2);
    click(&mut h, "/srv/media on pi");
    click(&mut h, "Scan /srv/media on pi");
    wait(&mut h, "Clean up");
    click(&mut h, "Select opt");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    click(&mut h, "I understand");
    h.get_by_label("Delete permanently").click();
    wait(&mut h, "Removed 1 item");
    click(&mut h, "Done");
    click(&mut h, "‹ Disks");
    wait(&mut h, "/ on pi@raspberry.example, Disk over SSH, 47 GB free");
    assert_eq!(address(&h).value().as_deref(), Some("nas"));
    h.get_by_label("Scan /srv/media on pi@raspberry.example");
    assert_eq!(h.get_all_by_label_contains("Forget ").count(), 1);
}

#[test]
fn stop_keeps_the_other_items_of_an_ssh_disk() {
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
    let mut h = connected(engine);
    click(&mut h, "Scan / on pi@raspberry.example");
    wait(&mut h, "Clean up");
    click(&mut h, "Select opt");
    click(&mut h, "Select usr");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    click(&mut h, "I understand");
    h.get_by_label("Delete permanently").click();
    wait(&mut h, "Removing: 0 of 2");
    until(|| CALLS.load(Relaxed) == 1);
    click(&mut h, "Stop");
    CONTINUE.store(1, Relaxed);
    wait(&mut h, "The removal stopped before 1 item.");
    assert_eq!(CALLS.load(Relaxed), 1);
}

#[test]
fn a_lost_connection_stops_the_removal() {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let mut engine = demo();
    engine.remove = |_, _, _| {
        CALLS.fetch_add(1, Relaxed);
        Err(std::io::ErrorKind::ConnectionAborted.into())
    };
    let mut h = connected(engine);
    click(&mut h, "Scan / on pi@raspberry.example");
    wait(&mut h, "Clean up");
    click(&mut h, "Select opt");
    click(&mut h, "Select usr");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    click(&mut h, "I understand");
    h.get_by_label("Delete permanently").click();
    wait(&mut h, "The removal stopped before 1 item.");
    assert!(find(&h, "can still be at work").is_some());
    assert_eq!(CALLS.load(Relaxed), 1);
}

#[test]
fn an_item_that_is_gone_does_not_stop_the_removal() {
    let mut engine = demo();
    engine.remove = |_, item, _| {
        if item.path.ends_with("opt") { Err(std::io::ErrorKind::NotFound.into()) } else { Ok(()) }
    };
    let mut h = connected(engine);
    click(&mut h, "Scan / on pi@raspberry.example");
    wait(&mut h, "Clean up");
    click(&mut h, "Select opt");
    click(&mut h, "Select usr");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    click(&mut h, "I understand");
    h.get_by_label("Delete permanently").click();
    wait(&mut h, "Removed 1 item, 1.40 GB");
}

#[test]
fn an_ssh_disk_has_no_views_for_macos() {
    let mut h = connected(demo());
    click(&mut h, "Scan / on pi@raspberry.example");
    wait(&mut h, "Clean up");
    assert!(find(&h, "Large files").is_some());
    for text in ["Duplicates", "Apps", "Leftovers", "Show in Finder"] {
        assert!(find(&h, text).is_none(), "{text}");
    }
}

#[test]
fn shows_the_unreadable_items_of_each_source() {
    let mut engine = demo();
    engine.scan = |_, progress| {
        progress.denied.store(7, Relaxed);
        Ok(demo_tree())
    };
    let mut h = connected(engine.clone());
    click(&mut h, "Scan / on pi");
    wait(&mut h, "Diskobra could not read 7 items");
    assert!(find(&h, "Open settings").is_none());

    let mut h = harness(engine, vec2(1180.0, 760.0), Theme::Dark, Some("/Volumes/Field Recorder"));
    wait(&mut h, "Diskobra could not read 7 items");
    assert!(find(&h, "Open settings").is_none());
}

#[test]
fn does_not_show_technical_errors() {
    let mut engine = demo();
    engine.scan = |_, _| Err(std::io::Error::from_raw_os_error(20));
    let mut h = harness(engine.clone(), vec2(1180.0, 760.0), Theme::Dark, Some("/notes.txt"));
    wait(&mut h, "Could not scan notes.txt: Select a folder, not a file.");
    // EDEADLK: the scan does not download a folder.
    engine.scan = |_, _| Err(std::io::Error::from_raw_os_error(11));
    let mut h = harness(engine.clone(), vec2(1180.0, 760.0), Theme::Dark, Some("/cloud"));
    wait(&mut h, "only in the cloud. Open it in Finder first.");
    engine.scan = |_, _| Err(std::io::Error::from_raw_os_error(5));
    let mut h = harness(engine, vec2(1180.0, 760.0), Theme::Dark, Some("/broken"));
    wait(&mut h, "Could not scan broken: ");
    assert!(find(&h, "os error").is_none());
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
    wait(&mut h, "Diskobra could not read 12 items");
    click(&mut h, "Hide");
    assert!(find(&h, "12 items").is_none());
}

/// The time until the next frame that the app asks for.
fn next_frame(h: &Harness<'static, App>) -> Duration {
    h.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap()
}

#[test]
fn animations_stop_in_the_background() {
    for (screen, path, engine, text) in [
        ("start", None, full_disk(), "Macintosh HD"),
        ("map", Some("/"), full_disk(), "Clean up"),
        ("scan", Some("/"), endless(full_disk()), "Stop"),
    ] {
        let mut h = harness(engine, vec2(1180.0, 760.0), Theme::Dark, path);
        wait(&mut h, text);
        h.state_mut().still = false;
        h.run_steps(5);
        assert!(next_frame(&h) < Duration::from_millis(40), "{screen}: the animation is active");
        let hidden: [fn(&mut eframe::egui::ViewportInfo); 3] =
            [|v| v.focused = Some(false), |v| v.occluded = Some(true), |v| v.minimized = Some(true)];
        for hide in hidden {
            for view in h.input_mut().viewports.values_mut() {
                (view.focused, view.occluded, view.minimized) = (Some(true), Some(false), Some(false));
                hide(view);
            }
            h.run_steps(5);
            // Only the numbers of a scan change, one time in a second.
            let least = if screen == "scan" { Duration::from_millis(999) } else { Duration::from_secs(60) };
            assert!(next_frame(&h) >= least, "{screen}: {:?}", next_frame(&h));
        }
        for view in h.input_mut().viewports.values_mut() {
            (view.focused, view.occluded, view.minimized) = (Some(true), Some(false), Some(false));
        }
        h.run_steps(2);
        assert!(next_frame(&h) < Duration::from_millis(40), "{screen}: the animation continues");
    }
}

#[test]
fn a_removal_ends_in_the_background() {
    let mut h = scanned(demo());
    h.state_mut().still = false;
    click(&mut h, "Select usr");
    click(&mut h, "Remove…");
    wait(&mut h, "Cancel");
    h.get_by_label("Move to Trash").click();
    h.run_steps(1);
    h.input_mut().viewports.values_mut().for_each(|v| v.focused = Some(false));
    wait(&mut h, "Removed 1 item");
}

/// Storage in the memory.
#[derive(Default)]
struct Memory(std::collections::HashMap<String, String>);

impl eframe::Storage for Memory {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }

    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.into(), value);
    }

    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }

    fn flush(&mut self) {}
}

#[test]
fn the_settings_are_saved_and_can_be_reset() {
    let start = || {
        let mut h = harness(demo(), vec2(1180.0, 900.0), Theme::Dark, None);
        wait(&mut h, "Macintosh HD");
        h
    };
    let mut h = start();
    assert!(find(&h, "Cobra color: Green").is_none());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run_steps(3);
    click(&mut h, "Cobra color: Green");
    click(&mut h, "Hat color: Ivory");
    click(&mut h, "Eye color: Blue");
    click(&mut h, "Background color: Gray");
    h.get_by_label("Light").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Tab, "Scan").click();
    h.run_steps(3);
    for switch in ["Files", "Cobra", "Animations"] {
        h.get_by_role_and_label(Role::CheckBox, switch).click();
        h.run_steps(3);
    }
    assert_eq!(h.ctx.theme(), Theme::Light);
    let skin = h.state().skin;
    let standard = Skin::default();
    assert!(skin.cobra != standard.cobra && skin.hat != standard.hat && skin.eye != standard.eye);
    assert!(skin.background.is_some() && !skin.files && !skin.snake && !skin.animations);

    // The app has the same settings after a new start.
    let mut storage = Memory::default();
    eframe::App::save(h.state_mut(), &mut storage);
    let mut again = Harness::builder().with_size(vec2(1180.0, 900.0)).build_eframe(|cc| {
        cc.storage = Some(&storage);
        App::new(cc, demo(), None)
    });
    assert!(again.state().skin == skin);
    again.run_steps(1);

    h.get_by_role_and_label(Role::Tab, "Appearance").click();
    h.run_steps(3);
    click(&mut h, "Reset to defaults");
    assert!(h.state().skin == standard);
    click(&mut h, "Close");
    assert!(find(&h, "Cobra color: Green").is_none());
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_steps(3);
    assert!(find(&h, "Cobra color: Green").is_some());
    // Escape closes the settings.
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(find(&h, "Cobra color: Green").is_none());
    // The menu of macOS calls this function.
    ui::open_settings(&h.ctx);
    h.run_steps(3);
    assert!(find(&h, "Cobra color: Green").is_some());
}

#[test]
fn the_arrow_keys_go_through_the_settings() {
    let mut h = harness(demo(), vec2(1180.0, 760.0), Theme::Dark, None);
    wait(&mut h, "Macintosh HD");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run_steps(4);
    let mut expect = |key, text: &str| {
        h.key_press(key);
        h.run_steps(4);
        assert!(find(&h, text).is_some(), "{text}");
    };
    expect(Key::ArrowDown, "The detective that looks for your files");
    expect(Key::ArrowDown, "No saved computers");
    expect(Key::ArrowRight, "Full Disk Access");
    expect(Key::ArrowDown, "Source code");
    expect(Key::ArrowDown, "Reset to defaults");
    expect(Key::ArrowUp, "GPL-3.0");
    // The Tab key goes into the section.
    expect(Key::Tab, "GPL-3.0");
    assert!(h.get_by_label("Open").is_focused());
}

#[test]
fn the_settings_can_forget_a_computer() {
    let mut h = connected(demo());
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Tab, "Computers").click();
    h.run_steps(3);
    h.get_all_by_label("Forget pi@raspberry.example").last().unwrap().click();
    h.run_steps(3);
    assert!(find(&h, "No saved computers").is_some() && find(&h, "pi@raspberry.example").is_none());
}

#[test]
fn each_switch_of_the_scan_works() {
    let cells = |files, snake, animations| {
        let mut h = harness(endless(full_disk()), vec2(1180.0, 760.0), Theme::Dark, Some("/"));
        h.state_mut().skin = Skin { files, snake, animations, ..Skin::default() };
        h.state_mut().still = false;
        wait(&mut h, "Stop");
        h.run_steps(60);
        h.get_by_label_contains("218 GB");
        if !animations {
            assert!(next_frame(&h) >= Duration::from_millis(99));
        }
        let meshes =
            h.output().shapes.iter().filter_map(|s| if let Shape::Mesh(m) = &s.shape { Some(m) } else { None });
        meshes.map(|m| m.vertices.len()).sum::<usize>()
    };
    let (all, no_files, no_snake, none) =
        (cells(true, true, true), cells(false, true, true), cells(true, false, true), cells(false, false, true));
    assert!(
        all > no_files && all > no_snake && no_files > none && no_snake > none,
        "{all} {no_files} {no_snake} {none}"
    );
    cells(true, true, false);
}

#[test]
fn escape_in_the_settings_does_not_stop_the_scan() {
    let mut h = harness(endless(full_disk()), vec2(1180.0, 760.0), Theme::Dark, Some("/"));
    wait(&mut h, "Stop");
    ui::open_settings(&h.ctx);
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(find(&h, "Stop").is_some() && find(&h, "Cobra color: Green").is_none());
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

/// The real sizes of a window: the smallest one, quarters and halves of a screen, and full screens up to 4K.
const WINDOWS: [(f32, f32); 14] = [
    (480.0, 430.0),
    (600.0, 430.0),
    (720.0, 437.0),
    (720.0, 875.0),
    (756.0, 950.0),
    (960.0, 1050.0),
    (1280.0, 1406.0),
    (1180.0, 760.0),
    (1440.0, 875.0),
    (1512.0, 950.0),
    (1920.0, 1050.0),
    (2560.0, 1406.0),
    (3440.0, 1406.0),
    (3840.0, 2126.0),
];

/// The app in a window of this size. The app sets the same scale.
fn window(engine: Engine, (w, h): (f32, f32), path: Option<&str>) -> Harness<'static, App> {
    let zoom = ui::zoom(vec2(w, h));
    let scale = if w > 2000.0 { zoom } else { 2.0 * zoom };
    scaled(engine, vec2(w, h) / zoom, scale, Theme::Dark, path)
}

/// An almost full disk.
fn full_disk() -> Engine {
    let mut engine = demo();
    engine.volumes = || {
        vec![
            disk("Macintosh HD", "/", 340, 33, Kind::Startup),
            disk("Field Recorder", "/Volumes/Field Recorder", 1000, 820, Kind::External),
        ]
    };
    engine
}

/// A scan that does not end.
fn endless(mut engine: Engine) -> Engine {
    engine.scan = |_, progress| {
        progress.files.store(1_284_302, Relaxed);
        progress.bytes.store(218 * GB, Relaxed);
        while !progress.cancel.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(std::io::ErrorKind::Interrupted.into())
    };
    engine
}

/// No text goes out of its place at the sides. `complete`: no text ends with "…".
fn examine_texts(h: &Harness<'static, App>, place: &str, complete: bool) {
    let window = h.ctx.content_rect();
    let mut shapes: Vec<_> = h.output().shapes.iter().map(|s| (s.clip_rect, &s.shape)).collect();
    while let Some((clip, shape)) = shapes.pop() {
        match shape {
            Shape::Vec(inner) => shapes.extend(inner.iter().map(|s| (clip, s))),
            Shape::Text(text) => {
                let rect = text.visual_bounding_rect();
                let limit = clip.intersect(window);
                let name = text.galley.text();
                if rect.is_positive() && rect.intersects(limit) {
                    let fits = rect.left() >= limit.left() - 1.0 && rect.right() <= limit.right() + 1.0;
                    assert!(fits, "{place}: {name:?} is cut: {rect} in {limit}");
                    // A narrow place does not break a word into letters.
                    let words = name.split_whitespace().count().max(1);
                    assert!(text.galley.rows.len() <= words, "{place}: {name:?} is broken");
                    assert!(!complete || !text.galley.elided, "{place}: {name:?} is not complete");
                }
            }
            _ => {}
        }
    }
}

/// The gear is at the same place, and no text or picture is below it.
fn examine_gear(h: &Harness<'static, App>, place: &str) {
    let gear = h.get_by_role_and_label(Role::Button, "Settings").rect();
    let window = h.ctx.content_rect();
    assert_eq!((window.right() - gear.right(), gear.top() - window.top()), (12.0, 10.0), "{place}");
    let sign = gear.shrink(4.0);
    let mut shapes: Vec<_> = h.output().shapes.iter().map(|s| (s.clip_rect, &s.shape)).collect();
    while let Some((clip, shape)) = shapes.pop() {
        match shape {
            Shape::Vec(inner) => shapes.extend(inner.iter().map(|s| (clip, s))),
            Shape::Text(text) => {
                let rect = text.visual_bounding_rect().intersect(clip);
                let covers = rect.is_positive() && rect.intersects(sign);
                assert!(!covers, "{place}: {:?} is below the gear", text.galley.text());
            }
            // The ribbon.
            Shape::Mesh(mesh) if mesh.vertices.len() > 3000 && place.starts_with("map") => {
                assert!(!mesh.vertices.iter().any(|v| sign.contains(v.pos)), "{place}: the ribbon is below the gear");
            }
            _ => {}
        }
    }
}

#[test]
fn each_screen_fits_each_window() {
    let mut shape = None;
    for size in WINDOWS {
        let place = |screen: &str| format!("{screen} at {size:?}");
        let mut h = window(endless(full_disk()), size, Some("/"));
        wait(&mut h, "Stop");
        examine_texts(&h, &place("scan"), true);
        examine_gear(&h, &place("scan"));

        let mut h = window(full_disk(), size, None);
        wait(&mut h, "Macintosh HD");
        examine_texts(&h, &place("start"), true);
        examine_gear(&h, &place("start"));
        h.get_by_role_and_label(Role::Button, "Settings").click_accesskit();
        h.run_steps(3);
        for section in ["Appearance", "Scan", "Computers", "Privacy", "About"] {
            h.get_by_role_and_label(Role::Tab, section).click_accesskit();
            h.run_steps(3);
            examine_texts(&h, &place(section), false);
        }
        h.key_press(Key::Escape);
        h.run_steps(3);
        h.get_by_label("Scan Macintosh HD").click_accesskit();
        wait(&mut h, "Clean up");
        h.remove_cursor();
        h.run_steps(5);
        examine_texts(&h, &place("map"), true);
        examine_gear(&h, &place("map"));

        // The ribbon has the most cells of all the pictures.
        let meshes = h.output().shapes.iter().filter_map(|s| match &s.shape {
            Shape::Mesh(mesh) => Some(mesh),
            _ => None,
        });
        let bounds = meshes.max_by_key(|m| m.vertices.len()).unwrap().calc_bounds();
        let form = bounds.width() / bounds.height();
        let first = *shape.get_or_insert(form);
        assert!((form / first - 1.0).abs() < 0.08, "{}: the spiral is not round: {bounds}", place("map"));
        assert!(bounds.size().max_elem() <= ui::MAX_SPIRAL + 12.0, "{}: {bounds}", place("map"));
        assert!(h.ctx.content_rect().contains_rect(bounds), "{}: {bounds}", place("map"));
        // A name and its size are near each other.
        let row = h.get_by_role_and_label(Role::Button, "Users, 254.62 GB").rect();
        assert!(row.width() <= ui::MAX_LIST, "{}: {row}", place("map"));

        for (view, text) in [
            ("Clean up", "App caches"),
            ("Large files", "Patagonia"),
            ("Apps", "Sketchpad"),
            ("Leftovers", "removed apps"),
        ] {
            h.get_by_label(view).click_accesskit();
            wait(&mut h, text);
            examine_texts(&h, &place(view), false);
            examine_gear(&h, &place(view));
        }
        h.get_by_label("Duplicates").click_accesskit();
        h.run_steps(3);
        examine_texts(&h, &place("Duplicates"), false);
        h.get_by_label("Map").click_accesskit();
        h.run_steps(3);
        h.get_by_label_contains("Select Users").click_accesskit();
        h.run_steps(3);
        h.get_by_label("Remove…").click_accesskit();
        wait(&mut h, "Cancel");
        examine_texts(&h, &place("dialog"), true);
    }
}

#[test]
fn gpu_snapshot_sizes() {
    for size in WINDOWS {
        let name = |screen: &str| format!("size-{}x{}-{screen}", size.0, size.1);
        let mut h = window(full_disk(), size, None);
        wait(&mut h, "Macintosh HD");
        save(&mut h, &name("start"));
        h.get_by_label("Scan Macintosh HD").click_accesskit();
        wait(&mut h, "Clean up");
        h.remove_cursor();
        h.run_steps(5);
        save(&mut h, &name("map"));
        let mut h = window(endless(full_disk()), size, Some("/"));
        wait(&mut h, "Stop");
        save(&mut h, &name("scan"));
        h.get_by_label("Stop").hover();
        h.run_steps(3);
        save(&mut h, &name("stop"));
    }
}

#[test]
fn the_wave_rises_with_the_scan() {
    static BYTES: AtomicU64 = AtomicU64::new(0);
    let mut engine = full_disk();
    engine.scan = |_, progress| {
        while BYTES.load(Relaxed) < 307 * GB && !progress.cancel.load(Relaxed) {
            progress.bytes.store(BYTES.load(Relaxed), Relaxed);
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(demo_tree())
    };
    let mut h = scaled(engine, vec2(1180.0, 760.0), 1.0, Theme::Dark, None);
    wait(&mut h, "Macintosh HD");
    let level = |h: &Harness<'static, App>| (h.state().wave_level().unwrap() * 100.0).round();
    assert_eq!(level(&h), 90.0);
    click(&mut h, "Scan Macintosh HD");
    assert_eq!(level(&h), 0.0);
    BYTES.store(170 * GB, Relaxed);
    wait(&mut h, "170 GB");
    assert_eq!(level(&h), 50.0);
    BYTES.store(307 * GB, Relaxed);
    wait(&mut h, "Clean up");
    assert_eq!(level(&h), 90.0);
}

#[test]
fn a_very_large_window_has_a_larger_interface() {
    let zoom = [(480.0, 430.0), (1512.0, 950.0), (1280.0, 1406.0), (2560.0, 1406.0)].map(|(w, h)| ui::zoom(vec2(w, h)));
    assert_eq!(zoom, [1.0, 1.0, 1.0, 1.3]);
}

#[test]
fn loads_the_icons_of_visible_apps_only() {
    static LOADED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    let mut engine = demo();
    engine.scan = |_, _| {
        let mut tree = Tree::new(Path::new("/Applications"));
        for i in 0..300_u64 {
            let name = format!("App {i:03}.app");
            let entry = Entry { name: name.as_ref(), size: 0, modified: 1, inode: i, is_dir: true };
            let app = tree.push(Tree::ROOT, &entry);
            tree.push(app, &Entry { name: "data".as_ref(), size: (900 - i) << 20, is_dir: false, ..entry });
        }
        tree.push(Tree::ROOT, &Entry { name: "Notes".as_ref(), size: 1 << 32, modified: 1, inode: 1, is_dir: false });
        tree.finish();
        Ok(tree)
    };
    engine.icon = |app, side| {
        LOADED.lock().unwrap().push(app.to_owned());
        demo_icon(app, side)
    };
    let mut h = scanned(engine.clone());
    for _ in 0..80 {
        h.step();
        std::thread::sleep(Duration::from_millis(2));
    }
    let loaded = LOADED.lock().unwrap().clone();
    assert!(loaded.contains(&"/Applications/App 000.app".into()) && !loaded.contains(&"/Applications/Notes".into()));
    assert!((10..40).contains(&loaded.len()), "{} icons", loaded.len());

    // The path of an SSH disk is not a path on this Mac.
    LOADED.lock().unwrap().clear();
    let mut h = connected(engine);
    click(&mut h, "Scan / on pi");
    wait(&mut h, "Clean up");
    h.run_steps(20);
    assert!(LOADED.lock().unwrap().is_empty());
}

/// A home folder with files that are only in the cloud, and with iCloud Drive.
fn cloud_folder() -> Harness<'static, App> {
    let mut engine = demo();
    engine.scan = |_, _| {
        let mut tree = Tree::new(Path::new("/Users/demo"));
        let add = |tree: &mut Tree, parent, name: &str, mb: u64, is_dir| {
            let entry = Entry { name: name.as_ref(), size: mb * 1_000_000, modified: 1, inode: 1, is_dir };
            tree.push(parent, &entry)
        };
        for name in ["nothing 1", "nothing 2", "nothing 3"] {
            add(&mut tree, Tree::ROOT, name, 0, true);
        }
        add(&mut tree, Tree::ROOT, "Local.zip", 900, false);
        for (name, is_dir) in [("Thesis.pdf", false), ("Old photos", true)] {
            let node = add(&mut tree, Tree::ROOT, name, 0, is_dir);
            tree.set_cloud(node);
        }
        let library = add(&mut tree, Tree::ROOT, "Library", 0, true);
        let drive = add(&mut tree, library, "Mobile Documents", 0, true);
        add(&mut tree, drive, "Downloaded.key", 300, false);
        tree.finish();
        Ok(tree)
    };
    scanned(engine)
}

#[test]
fn gpu_snapshot_cloud() {
    let mut h = cloud_folder();
    h.remove_cursor();
    h.run_steps(3);
    save(&mut h, "cloud");
}

#[test]
fn files_in_the_cloud_are_not_empty() {
    const REASON: &str = "It is in the cloud. The removal also deletes it on your other devices.";
    let mut h = cloud_folder();
    h.get_by_label("3 empty items, 0 B");
    h.get_by_label(&format!("Thesis.pdf, In the cloud. Risky: {REASON}"));
    click(&mut h, "Old photos, In the cloud");
    h.get_by_label("The content of this folder is only in the cloud.");
    click(&mut h, "‹ Back");

    let warns = |h: &mut Harness<'static, App>, item: &str| {
        click(h, &format!("Select {item}"));
        click(h, "Remove…");
        wait(h, "Cancel");
        let warns = find(h, &format!("Risky: {item}. {REASON}")).is_some();
        click(h, "Cancel");
        click(h, "Clear");
        warns
    };
    assert!(warns(&mut h, "Thesis.pdf"));
    assert!(warns(&mut h, "Library"), "a folder around iCloud Drive");
    assert!(!warns(&mut h, "Local.zip"));
    for folder in ["Library, ", "Mobile Documents, "] {
        if h.query_all_by_label_contains("Select Downloaded").next().is_none() {
            open(&h, folder);
            h.run_steps(3);
        }
    }
    assert!(warns(&mut h, "Downloaded.key"), "the file is also on this disk");
}

#[test]
fn empty_items_are_in_one_row_that_opens() {
    let mut engine = demo();
    engine.scan = |_, _| Ok(tree_with(&[("Volumes", 0), ("tmp", 0), ("cores", 0)]));
    let mut h = scanned(engine);
    assert!(find(&h, "Select tmp").is_none());
    click(&mut h, "3 empty items");
    assert!(find(&h, "Select tmp").is_some());
    click(&mut h, "3 empty items");
    assert!(find(&h, "Select tmp").is_none());
}

/// The steps of one shot, at three window sizes.
#[test]
fn gpu_snapshot_shot() {
    for size in [(1180.0, 760.0), (720.0, 875.0), (2560.0, 1406.0)] {
        let zoom = ui::zoom(size.into());
        let builder = Harness::builder().with_size(vec2(size.0, size.1) / zoom).with_pixels_per_point(zoom);
        let mut h: Harness<'static, App> =
            builder.with_step_dt(0.05).build_eframe(|cc| App::new(cc, endless(full_disk()), Some("/".into())));
        h.run_steps(58);
        for frame in 0..16 {
            h.step();
            save(&mut h, &format!("shot-{}-{frame:02}", size.0));
        }
    }
}

#[test]
fn gpu_snapshot_settings() {
    for (theme, size, name) in [
        (Theme::Dark, vec2(1180.0, 760.0), "dark"),
        (Theme::Light, vec2(1180.0, 760.0), "light"),
        (Theme::Dark, vec2(480.0, 430.0), "small"),
    ] {
        let mut h = connected(full_disk());
        h.ctx.set_theme(theme);
        h.set_size(size);
        h.run_steps(3);
        h.get_by_role_and_label(Role::Button, "Settings").hover();
        h.run_steps(4);
        save(&mut h, &format!("settings-{name}-gear"));
        ui::open_settings(&h.ctx);
        h.run_steps(4);
        for section in ["Appearance", "Scan", "Computers", "Privacy", "About"] {
            h.get_by_role_and_label(Role::Tab, section).click_accesskit();
            h.remove_cursor();
            h.run_steps(4);
            save(&mut h, &format!("settings-{name}-{}", section.to_lowercase()));
        }
    }
}

#[test]
fn gpu_snapshot_switches() {
    for (name, snake, files) in [("no-snake", false, true), ("no-files", true, false), ("none", false, false)] {
        let mut h = harness(endless(full_disk()), vec2(1180.0, 760.0), Theme::Dark, Some("/"));
        h.state_mut().skin = Skin { snake, files, ..Skin::default() };
        wait(&mut h, "Stop");
        save(&mut h, &format!("switch-{name}"));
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

/// A folder with 100,000 files.
fn long_list() -> Engine {
    let mut engine = full_disk();
    engine.scan = |_, _| {
        let mut tree = Tree::new(Path::new("/"));
        for i in 0..100_000_u64 {
            let name = format!("File {i:05}");
            let size = (200_000 - i) * 1000;
            tree.push(Tree::ROOT, &Entry { name: name.as_ref(), size, modified: 1, inode: 1, is_dir: false });
        }
        tree.finish();
        Ok(tree)
    };
    engine
}

/// The work of one frame on a large screen, without the GPU: `cargo test --release --test ui frame_time -- --ignored --nocapture`
#[test]
#[ignore = "only useful in a release build"]
fn frame_time() {
    log_to_target();
    for (name, engine) in [("scan", endless(demo())), ("map", demo()), ("100,000 rows", long_list())] {
        let builder = Harness::builder().with_size(vec2(2560.0, 1406.0) / 1.3).with_pixels_per_point(2.6);
        let mut h: Harness<'static, App> = builder.build_eframe(|cc| App::new(cc, engine, Some("/".into())));
        h.run_steps(40);
        let start = std::time::Instant::now();
        h.run_steps(100);
        println!("{name}: {:?} for each frame", start.elapsed() / 100);
    }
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

/// The GIF: the disks, the scan, the map, and the Trash. As in the app, only the removal from the Trash is permanent.
fn film(images: &Path) {
    static STEP: AtomicU64 = AtomicU64::new(0);
    const SCAN: u64 = 112;
    const EMPTY: u64 = 248;
    let mut engine = demo();
    engine.volumes =
        || vec![disk("Macintosh HD", "/", 500, if STEP.load(Relaxed) >= EMPTY { 197 } else { 47 }, Kind::Startup)];
    engine.scan = |_, progress| {
        while STEP.load(Relaxed) < SCAN && !progress.cancel.load(Relaxed) {
            let done = STEP.load(Relaxed).saturating_sub(16);
            progress.files.store(done * 12_347, Relaxed);
            progress.bytes.store(done * 4_728_210_000, Relaxed);
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(tree_with(&[
            ("Users/demo/.Trash/Drone footage 2023", 92_000),
            ("Users/demo/.Trash/Backup of the old laptop.zip", 55_000),
        ]))
    };
    engine.cleanup = |tree, home| {
        let mut groups = (demo().cleanup)(tree, home);
        groups.retain(|g| ["Xcode build data", "App caches", "Trash"].contains(&&*g.title));
        let trash = tree.find(&Path::new(HOME).join(".Trash")).unwrap();
        groups.last_mut().unwrap().nodes = tree.children(trash).collect();
        groups
    };
    engine.removal = |_, path| {
        assert!(path.starts_with("/Users/demo/.Trash"));
        Removal::Permanent
    };
    log_to_target();
    let frames = Path::new(env!("CARGO_TARGET_TMPDIR")).join("frames");
    std::fs::create_dir_all(&frames).unwrap();
    let builder = Harness::builder().with_size(vec2(960.0, 600.0)).with_pixels_per_point(2.0).with_theme(Theme::Dark);
    let mut h: Harness<'static, App> = builder.with_step_dt(0.05).build_eframe(|cc| App::new(cc, engine, None));
    const FRAMES: u64 = 324;
    for frame in 0..FRAMES {
        STEP.store(frame, Relaxed);
        match frame {
            16 => find(&h, "Scan Macintosh HD").unwrap().click_accesskit(),
            178 => open(&h, "Users, "),
            206 => h.get_by_label("Clean up").click_accesskit(),
            222 => h.get_by_label_contains("Select Drone footage").click_accesskit(),
            225 => h.get_by_label_contains("Select Backup of the old laptop").click_accesskit(),
            228 => h.get_by_label_contains("Select Teaser").click_accesskit(),
            234 => h.get_by_label("Remove…").click_accesskit(),
            242 => h.get_by_label_contains("I understand").click_accesskit(),
            EMPTY => h.get_by_label("Delete permanently").click_accesskit(),
            298 => h.get_by_label("Done").click_accesskit(),
            _ => {}
        }
        h.remove_cursor();
        std::thread::sleep(Duration::from_millis(8));
        h.step();
        h.render().unwrap().save(frames.join(format!("{frame:03}.png"))).unwrap();
    }
    let gif = "fps=10,scale=720:-1:flags=area,split[a][b];[a]palettegen=max_colors=128[p];[b][p]paletteuse=dither=none:diff_mode=rectangle";
    let mut ffmpeg = std::process::Command::new("ffmpeg");
    ffmpeg.args(["-v", "error", "-y", "-framerate", "20", "-i"]).arg(frames.join("%03d.png"));
    ffmpeg.args(["-frames:v", &FRAMES.to_string(), "-vf", gif]).arg(images.join("diskobra.gif"));
    assert!(ffmpeg.status().unwrap().success());
}

/// The spiral on a black squircle with the margins of a macOS icon.
fn icon(path: &Path) {
    use eframe::egui::{Mesh, Rect, pos2};
    use ui::pixels::{BLACK, Leds, heat_color, spiral, trace};
    let mut h = Harness::builder().with_size(vec2(1024.0, 1024.0)).build_ui(|ui| {
        ui.painter().rect_filled(ui.max_rect().expand(50.0), 0, BLACK);
        let leds = Leds::new(Rect::from_center_size(pos2(512.0, 512.0), vec2(700.0, 700.0)), 20.0, 1.0);
        let cells = trace(
            leds.cols,
            leds.rows,
            spiral(Rect::from_min_size(pos2(0.0, 0.0), vec2(leds.cols as f32, leds.rows as f32))).into_iter(),
        );
        let mut mesh = Mesh::default();
        for (i, cell) in cells.iter().enumerate() {
            let heat = 0.22 + 0.78 * (1.0 - i as f32 / cells.len() as f32).powf(1.2);
            let heat = if cell.depth() == 0 { heat * 0.85 } else { heat };
            leds.cell(&mut mesh, cell.at, heat, heat_color(heat));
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
