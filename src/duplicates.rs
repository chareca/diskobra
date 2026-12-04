//! Files with the same content.

use crate::scan::SF_DATALESS;
use crate::{NodeId, Progress, Tree, cleanup};
use rayon::prelude::*;
use std::cmp::Reverse;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::macos::fs::MetadataExt as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

const MIN_SIZE: u64 = 1024 * 1024;
/// The bytes that the first comparison reads at the start and at the end of each file.
const BLOCK: usize = 16 * 1024;

struct Candidate {
    node: NodeId,
    length: u64,
    device: u64,
    inode: u64,
}

/// Each result is a set of files with the same content. The set that wastes the most space is first.
/// In a set, the oldest file is first. If the user cancels, the result is empty.
///
/// APFS clones (for example, copies that Finder makes) share their blocks. They are also in the result, but their
/// removal frees less space than their size.
pub fn find(tree: &Tree, progress: &Progress) -> Vec<Vec<NodeId>> {
    let mut nodes = Vec::new();
    cleanup::walk(tree, MIN_SIZE, |id| {
        if !tree.is_dir(id) {
            nodes.push(id);
        }
    });
    let mut files: Vec<_> = nodes.into_par_iter().filter_map(|node| examine(tree, node, progress)).collect();
    // Hard links to the same file do not use more space.
    files.sort_unstable_by_key(|f| (f.length, f.device, f.inode, f.node));
    files.dedup_by_key(|f| (f.device, f.inode));

    let same_length = repeated(files, |f| f.length);
    let same_ends = repeated(hash(tree, same_length, progress, hash_ends), |(hash, f)| (f.length, *hash));
    let files = same_ends.into_iter().map(|(_, f)| f).collect();
    let mut same = repeated(hash(tree, files, progress, hash_all), |(hash, f)| (f.length, *hash));
    if progress.cancel.load(Relaxed) {
        return Vec::new();
    }
    same.sort_unstable_by_key(|(hash, _)| *hash);
    let mut sets: Vec<Vec<_>> =
        same.chunk_by(|a, b| a.0 == b.0).map(|set| set.iter().map(|(_, f)| f.node).collect()).collect();
    for set in &mut sets {
        set.sort_unstable_by_key(|&n| (tree.modified(n), n));
    }
    sets.sort_by_cached_key(|set| (Reverse(set.iter().skip(1).map(|&n| tree.size(n)).sum::<u64>()), set[0]));
    sets
}

/// Keeps only the items that have the same key as a different item.
fn repeated<T, K: Ord>(mut items: Vec<T>, key: impl Fn(&T) -> K) -> Vec<T> {
    items.sort_by_cached_key(&key);
    let keys: Vec<_> = items.iter().map(&key).collect();
    let is_repeated = |i: usize| (i > 0 && keys[i - 1] == keys[i]) || keys.get(i + 1) == Some(&keys[i]);
    items.into_iter().enumerate().filter(|(i, _)| is_repeated(*i)).map(|(_, item)| item).collect()
}

fn examine(tree: &Tree, node: NodeId, progress: &Progress) -> Option<Candidate> {
    if progress.cancel.load(Relaxed) {
        return None;
    }
    let data = tree.path(node).symlink_metadata().ok()?;
    let file = Candidate { node, length: data.len(), device: data.dev(), inode: data.ino() };
    is_unchanged(tree, &file, &data).then_some(file)
}

/// True if this is a real file on the disk that did not change after the scan.
fn is_unchanged(tree: &Tree, file: &Candidate, data: &Metadata) -> bool {
    data.is_file()
        && data.st_flags() & SF_DATALESS == 0
        && (data.len(), data.dev(), data.ino()) == (file.length, file.device, file.inode)
        && data.mtime() == tree.modified(file.node)
        && data.blocks() == tree.size(file.node).div_ceil(512)
}

type Hasher = fn(&mut File, &Progress) -> io::Result<blake3::Hash>;

/// Hashes the files in parallel. Files that changed, and files that the app cannot read, go away.
fn hash(tree: &Tree, files: Vec<Candidate>, progress: &Progress, hasher: Hasher) -> Vec<([u8; 32], Candidate)> {
    let run = |file: &Candidate| {
        let mut handle = open(&tree.path(file.node))?;
        // The file can change between the two steps, and during the read.
        let before = handle.metadata()?;
        if !is_unchanged(tree, file, &before) {
            return Ok(None);
        }
        let hash = hasher(&mut handle, progress)?;
        let after = handle.metadata()?;
        let times = |m: &Metadata| (m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec());
        let same = is_unchanged(tree, file, &after) && times(&before) == times(&after);
        Ok::<_, io::Error>(same.then_some(*hash.as_bytes()))
    };
    let hash_one = |file: Candidate| {
        if progress.cancel.load(Relaxed) {
            return None;
        }
        let result = run(&file);
        progress.files.fetch_add(1, Relaxed);
        match result {
            Ok(hash) => Some((hash?, file)),
            Err(error) => {
                if error.kind() == io::ErrorKind::PermissionDenied {
                    progress.denied.fetch_add(1, Relaxed);
                }
                None
            }
        }
    };
    // ponytail: one thread for each core, also on a hard disk, where fewer threads can be faster.
    files.into_par_iter().filter_map(hash_one).collect()
}

/// Does not follow a symbolic link, and does not wait for a pipe that replaced the file.
fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)
}

fn hash_ends(file: &mut File, progress: &Progress) -> io::Result<blake3::Hash> {
    let mut blocks = [0; 2 * BLOCK];
    file.read_exact(&mut blocks[..BLOCK])?;
    file.seek(SeekFrom::End(-(BLOCK as i64)))?;
    file.read_exact(&mut blocks[BLOCK..])?;
    progress.bytes.fetch_add(blocks.len() as u64, Relaxed);
    Ok(blake3::hash(&blocks))
}

fn hash_all(file: &mut File, progress: &Progress) -> io::Result<blake3::Hash> {
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        if progress.cancel.load(Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        match file.read(&mut buffer) {
            Ok(0) => return Ok(hasher.finalize()),
            Ok(count) => {
                hasher.update(&buffer[..count]);
                progress.bytes.fetch_add(count as u64, Relaxed);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("diskobra-duplicates-{name}-{}", std::process::id()));
            _ = fs::remove_dir_all(&path);
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn write(&self, name: &str, length: usize, change: Option<usize>) {
            let mut data: Vec<_> = (0..length).map(|i| (i % 251) as u8).collect();
            if let Some(index) = change {
                data[index] ^= 1;
            }
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }

        fn scan(&self) -> Tree {
            crate::scan::scan(&self.0, &Progress::default()).unwrap()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    fn names(tree: &Tree, sets: Vec<Vec<NodeId>>) -> Vec<Vec<String>> {
        let name = |n| tree.name(n).to_string_lossy().into_owned();
        let mut names: Vec<Vec<_>> = sets.into_iter().map(|set| set.into_iter().map(name).collect()).collect();
        names.iter_mut().for_each(|set| set.sort());
        names
    }

    #[test]
    fn finds_only_real_files_with_the_same_content() {
        const MB: usize = 1 << 20;
        let dir = Dir::new("find");
        for name in ["a", "sub/b"] {
            dir.write(name, 2 * MB, None);
        }
        for name in ["big1", "big2"] {
            dir.write(name, 5 * MB, None);
        }
        dir.write("other-middle", 2 * MB, Some(MB));
        dir.write("other-end", 2 * MB, Some(2 * MB - 1));
        dir.write("X.app/Contents/a", 2 * MB, None);
        dir.write(".git/a", 2 * MB, None);
        dir.write("small1", 9000, None);
        dir.write("small2", 9000, None);
        fs::hard_link(dir.0.join("big1"), dir.0.join("link")).unwrap();
        std::os::unix::fs::symlink("a", dir.0.join("symlink")).unwrap();
        let tree = dir.scan();

        let mut found = names(&tree, find(&tree, &Progress::default()));
        // The scan counts only one of the two hard links.
        found[0].iter_mut().filter(|n| *n == "link").for_each(|n| *n = "big1".into());
        found[0].sort();
        assert_eq!(found, [["big1", "big2"], ["a", "b"]]);

        let progress = Progress::default();
        progress.cancel.store(true, Relaxed);
        assert!(find(&tree, &progress).is_empty());

        // A file that changed after the scan is not a duplicate.
        dir.write("sub/b", 3 * MB, None);
        assert_eq!(find(&tree, &Progress::default()).len(), 1);
        let file = File::options().write(true).open(dir.0.join("big2")).unwrap();
        file.set_modified(std::time::UNIX_EPOCH).unwrap();
        assert!(find(&tree, &Progress::default()).is_empty());
    }

    #[test]
    fn finds_a_change_in_the_same_second() {
        let dir = Dir::new("change");
        dir.write("a", 2 << 20, None);
        let tree = dir.scan();
        let progress = Progress::default();
        let node = tree.find(&dir.0.join("a")).unwrap();
        let run = |hasher| hash(&tree, vec![examine(&tree, node, &progress).unwrap()], &progress, hasher).len();
        assert_eq!(run(hash_ends), 1);
        // This changes only `ctime`.
        let change = |file: &mut File, progress: &Progress| {
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            hash_ends(file, progress)
        };
        assert_eq!(run(change), 0);
    }

    #[test]
    fn does_not_open_a_symbolic_link() {
        let dir = Dir::new("link");
        dir.write("a", 10, None);
        std::os::unix::fs::symlink("a", dir.0.join("b")).unwrap();
        assert!(open(&dir.0.join("a")).is_ok());
        assert!(open(&dir.0.join("b")).is_err());
    }
}
