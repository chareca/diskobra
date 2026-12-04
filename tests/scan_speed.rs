//! `DISKOBRA_SCAN=<directory> cargo test --release --test scan_speed -- --ignored --nocapture`

use engine::{Progress, Tree, scan};
use std::path::PathBuf;
use std::time::Instant;

#[test]
#[ignore = "a measurement, not a check"]
fn speed() {
    let root = PathBuf::from(std::env::var_os("DISKOBRA_SCAN").expect("DISKOBRA_SCAN is the directory to scan"));
    for _ in 0..5 {
        let (start, progress) = (Instant::now(), Progress::default());
        let tree = scan::scan(&root, &progress).unwrap();
        let (size, files) = (tree.size(Tree::ROOT) / 1024, tree.files(Tree::ROOT));
        println!("{:?}: {size} KiB, {files} files, {} denied", start.elapsed(), progress.denied.into_inner());
    }
}
