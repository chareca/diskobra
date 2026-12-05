//! Scan of a local directory.
//!
//! The threads share one stack of directories. Each thread opens a directory relative to its parent, and reads the
//! names and the metadata of many entries with one `getattrlistbulk` call.

use crate::remove::volume_id;
use crate::tree::Entry;
use crate::{NodeId, Progress, Tree, volumes};
use std::ffi::{CStr, CString, OsStr, c_int};
use std::io;
use std::mem::zeroed;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Condvar, Mutex};

// `libc` does not have these values of <sys/attr.h>, <sys/vnode.h>, <sys/stat.h> and <sys/resource.h>.
const ATTR_CMN_ERROR: u32 = 0x2000_0000;
const VDIR: u32 = 2;
/// The content of the file is only in the cloud. A read downloads it.
pub(crate) const SF_DATALESS: u32 = 0x4000_0000;
const IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES: c_int = 3;
const IOPOL_SCOPE_THREAD: c_int = 1;
const IOPOL_MATERIALIZE_DATALESS_FILES_OFF: c_int = 1;

unsafe extern "C" {
    fn setiopolicy_np(iotype: c_int, scope: c_int, policy: c_int) -> c_int;
}

/// The Data volume. Firmlinks show its content also below `/`.
const DATA: &str = "/System/Volumes/Data";
const BUFFER: usize = 128 * 1024;

/// A directory to read.
struct Job {
    /// The root has no parent.
    parent: Option<Arc<OwnedFd>>,
    node: NodeId,
    /// The mount points below this directory, relative to it.
    mounts: Vec<PathBuf>,
}

struct State {
    tree: Tree,
    /// A stack: the depth-first sequence keeps few directories open.
    jobs: Vec<Job>,
    /// The number of threads that read a directory.
    busy: usize,
    root_error: Option<io::Error>,
}

struct Scan<'a> {
    state: Mutex<State>,
    wake: Condvar,
    progress: &'a Progress,
}

pub fn scan(root: &Path, progress: &Progress) -> io::Result<Tree> {
    let mounts = mounts_below(&root.canonicalize()?, &volumes::mounted());
    raise_open_file_limit();
    let scan = Scan::new(root, mounts, progress);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| scan.work());
        }
    });
    if progress.cancel.load(Relaxed) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut state = scan.state.into_inner().unwrap();
    if let Some(error) = state.root_error {
        return Err(error);
    }
    state.tree.finish();
    Ok(state.tree)
}

/// The mount points below the root, relative to it. The scan compares names only, so a dead network share cannot
/// block it.
fn mounts_below(root: &Path, mounts: &[PathBuf]) -> Vec<PathBuf> {
    let through_firmlink = |path: &Path| path.strip_prefix(DATA).map_or(path.into(), |p| Path::new("/").join(p));
    let root = through_firmlink(root);
    mounts
        .iter()
        .map(|m| if m == Path::new(DATA) { m.clone() } else { through_firmlink(m) })
        .filter_map(|m| m.strip_prefix(&root).map(Path::to_owned).ok())
        .filter(|m| !m.as_os_str().is_empty())
        .collect()
}

/// A macOS app can open only 256 files by default. A very deep tree needs more.
fn raise_open_file_limit() {
    const WANTED: libc::rlim_t = 10240;
    // SAFETY: the two calls only use the structure that they get, and it is valid.
    unsafe {
        let mut limit: libc::rlimit = zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 && limit.rlim_cur < WANTED {
            limit.rlim_cur = WANTED.min(limit.rlim_max);
            libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
        }
    }
}

/// After this call, a read of a dataless directory on this thread fails. If not, iCloud downloads its content.
pub(crate) fn forbid_downloads() -> io::Result<()> {
    // SAFETY: the call has no pointer and changes only this thread.
    let policy = unsafe {
        setiopolicy_np(
            IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES,
            IOPOL_SCOPE_THREAD,
            IOPOL_MATERIALIZE_DATALESS_FILES_OFF,
        )
    };
    if policy == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

impl<'a> Scan<'a> {
    fn new(root: &Path, mounts: Vec<PathBuf>, progress: &'a Progress) -> Self {
        let state = State {
            tree: Tree::new(root),
            jobs: vec![Job { parent: None, node: Tree::ROOT, mounts }],
            busy: 0,
            root_error: None,
        };
        Self { state: Mutex::new(state), wake: Condvar::new(), progress }
    }

    fn work(&self) {
        if let Err(error) = forbid_downloads() {
            self.state.lock().unwrap().root_error = Some(error);
            return;
        }
        let mut buffer = vec![0; BUFFER];
        let mut state = self.state.lock().unwrap();
        loop {
            if self.progress.cancel.load(Relaxed) || (state.jobs.is_empty() && state.busy == 0) {
                self.wake.notify_all();
                return;
            }
            let Some(job) = state.jobs.pop() else {
                state = self.wake.wait(state).unwrap();
                continue;
            };
            state.busy += 1;
            let name = CString::new(state.tree.name(job.node).as_bytes());
            drop(state);
            let result = name.map_err(io::Error::from).and_then(|name| self.read(&job, &name, &mut buffer));
            state = self.state.lock().unwrap();
            state.busy -= 1;
            match result {
                Err(e) if job.parent.is_none() => state.root_error = Some(e),
                // Another process removed or replaced the directory during the scan.
                Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)) => {}
                Err(_) => {
                    state.tree.set_unread(job.node);
                    self.progress.denied.fetch_add(1, Relaxed);
                }
                Ok(()) => {}
            }
        }
    }

    fn read(&self, job: &Job, name: &CStr, buffer: &mut [u8]) -> io::Result<()> {
        let dir = Arc::new(open(job.parent.as_deref(), name)?);
        if job.parent.is_none() {
            let volume = volume_id(&*dir)?;
            self.state.lock().unwrap().tree.volume = volume;
        }
        while !self.progress.cancel.load(Relaxed) {
            let count = read_entries(&dir, buffer)?;
            if count == 0 {
                break;
            }
            let mut found = Vec::with_capacity(count);
            let mut rest = &*buffer;
            for _ in 0..count {
                let Some(record) = take_record(&mut rest) else { return Err(io::ErrorKind::InvalidData.into()) };
                match parse(record).map(|(name, meta)| (name, meta.map_or_else(|| stat(&dir, name), Ok))) {
                    Some((name, Ok(meta))) => found.push((name, meta)),
                    Some((_, Err(e))) if e.kind() == io::ErrorKind::NotFound => {}
                    _ => {
                        self.state.lock().unwrap().tree.set_unread(job.node);
                        self.progress.denied.fetch_add(1, Relaxed);
                    }
                }
            }
            self.add(job, &dir, &found);
        }
        Ok(())
    }

    fn add(&self, job: &Job, dir: &Arc<OwnedFd>, found: &[(&CStr, Meta)]) {
        let (mut files, mut bytes, mut jobs) = (0, 0, 0);
        let mut guard = self.state.lock().unwrap();
        let state = &mut *guard;
        for (name, meta) in found {
            let name = OsStr::from_bytes(name.to_bytes());
            // `mounts` is almost always empty.
            let mounts: Vec<_> = job.mounts.iter().filter_map(|m| m.strip_prefix(name).ok()).collect();
            let is_mount = mounts.iter().any(|m| m.as_os_str().is_empty());
            let size = meta.size;
            let node = state
                .tree
                .push(job.node, &Entry { name, size, modified: meta.modified, inode: meta.id, is_dir: meta.is_dir });
            if meta.dataless {
                state.tree.set_cloud(node);
            }
            if !meta.is_dir {
                if meta.links > 1 {
                    state.tree.set_link(node);
                }
                files += 1;
                bytes += state.tree.size(node);
            } else if !is_mount && !meta.dataless {
                let mounts = mounts.into_iter().map(Path::to_owned).collect();
                state.jobs.push(Job { parent: Some(dir.clone()), node, mounts });
                jobs += 1;
            }
        }
        drop(guard);
        self.progress.files.fetch_add(files, Relaxed);
        self.progress.bytes.fetch_add(bytes, Relaxed);
        // This thread takes one of the directories.
        for _ in 1..jobs {
            self.wake.notify_one();
        }
    }
}

#[derive(Debug, PartialEq)]
struct Meta {
    size: u64,
    modified: i64,
    id: u64,
    links: u32,
    is_dir: bool,
    /// The content of the directory is only in the cloud.
    dataless: bool,
}

/// Opens the root, or a directory relative to its parent. Then the length of the full path has no limit.
fn open(parent: Option<&OwnedFd>, name: &CStr) -> io::Result<OwnedFd> {
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NONBLOCK;
    let (at, flags) = parent.map_or((libc::AT_FDCWD, flags), |p| (p.as_raw_fd(), flags | libc::O_NOFOLLOW));
    // SAFETY: `name` ends with NUL, and `at` is open during the call.
    let fd = unsafe { libc::openat(at, name.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the descriptor is new, and no other code has it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Reads the next entries of the directory into the buffer. The result is their number, 0 at the end.
fn read_entries(dir: &OwnedFd, buffer: &mut [u8]) -> io::Result<usize> {
    let mut wanted = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS
            | ATTR_CMN_ERROR
            | libc::ATTR_CMN_NAME
            | libc::ATTR_CMN_OBJTYPE
            | libc::ATTR_CMN_MODTIME
            | libc::ATTR_CMN_FLAGS
            | libc::ATTR_CMN_FILEID,
        volattr: 0,
        dirattr: 0,
        fileattr: libc::ATTR_FILE_LINKCOUNT | libc::ATTR_FILE_ALLOCSIZE,
        forkattr: 0,
    };
    loop {
        // SAFETY: the two pointers are valid during the call. The kernel writes a maximum of `buffer.len()` bytes.
        let count = unsafe {
            libc::getattrlistbulk(
                dir.as_raw_fd(),
                (&raw mut wanted).cast(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                0,
            )
        };
        match usize::try_from(count) {
            Ok(count) => return Ok(count),
            Err(_) => match io::Error::last_os_error() {
                e if e.kind() == io::ErrorKind::Interrupted => {}
                e => return Err(e),
            },
        }
    }
}

fn take<const N: usize>(data: &mut &[u8]) -> Option<[u8; N]> {
    let (value, rest) = data.split_first_chunk()?;
    *data = rest;
    Some(*value)
}

fn take_u32(data: &mut &[u8]) -> Option<u32> {
    take(data).map(u32::from_ne_bytes)
}

/// The next record. Its first field is its length.
fn take_record<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let length = u32::from_ne_bytes(*data.first_chunk()?) as usize;
    let (record, rest) = data.split_at_checked(length).filter(|_| length >= 4)?;
    *data = rest;
    Some(record)
}

/// The name, and the metadata if the file system supplied all of it. `None` if the name is not valid.
fn parse(record: &[u8]) -> Option<(&CStr, Option<Meta>)> {
    let data = &mut &record[4..];
    let [common, _, _, file, _] = [(); 5].map(|()| take_u32(data));
    let (common, file) = (common?, file?);
    // The attributes that the file system returned are in this sequence.
    let error = if common & ATTR_CMN_ERROR != 0 { take_u32(data)? } else { 0 };
    if common & libc::ATTR_CMN_NAME == 0 {
        return None;
    }
    let reference = *data;
    let (offset, length) = (take_u32(data)? as usize, take_u32(data)? as usize);
    let name = CStr::from_bytes_until_nul(reference.get(offset..offset.checked_add(length)?)?).ok()?;
    // The path of a node must stay below its parent, also when a network server sends an incorrect name.
    if matches!(name.to_bytes(), b"" | b"." | b"..") || name.to_bytes().contains(&b'/') {
        return None;
    }
    let mut meta = || {
        let kind = (common & libc::ATTR_CMN_OBJTYPE != 0).then(|| take_u32(data))??;
        let modified = (common & libc::ATTR_CMN_MODTIME != 0).then(|| take::<16>(data))??;
        let flags = if common & libc::ATTR_CMN_FLAGS != 0 { take_u32(data)? } else { 0 };
        let id = (common & libc::ATTR_CMN_FILEID != 0).then(|| take(data))??;
        let is_dir = kind == VDIR;
        let (mut links, mut size) = (1, 0);
        if !is_dir {
            links = (file & libc::ATTR_FILE_LINKCOUNT != 0).then(|| take_u32(data))??;
            size = (file & libc::ATTR_FILE_ALLOCSIZE != 0).then(|| take(data))?.map(u64::from_ne_bytes)?;
        }
        Some(Meta {
            size,
            modified: i64::from_ne_bytes(*modified.first_chunk()?),
            id: u64::from_ne_bytes(id),
            links,
            is_dir,
            dataless: flags & SF_DATALESS != 0,
        })
    };
    let meta = if error == 0 { meta() } else { None };
    Some((name, meta))
}

/// The metadata of one entry, for a file system that does not support all the attributes.
fn stat(dir: &OwnedFd, name: &CStr) -> io::Result<Meta> {
    // SAFETY: all bytes of this C structure can be zero.
    let mut s: libc::stat = unsafe { zeroed() };
    // SAFETY: `name` ends with NUL, the descriptor is open and `s` is valid.
    if unsafe { libc::fstatat(dir.as_raw_fd(), name.as_ptr(), &mut s, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let is_dir = s.st_mode & libc::S_IFMT == libc::S_IFDIR;
    Ok(Meta {
        size: if is_dir { 0 } else { s.st_blocks.max(0) as u64 * 512 },
        modified: s.st_mtime,
        id: s.st_ino,
        links: s.st_nlink.into(),
        is_dir,
        dataless: s.st_flags & SF_DATALESS != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::fs::{self, File, Permissions};
    use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt, symlink};
    use std::process::Command;

    fn new_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("diskobra-scan-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    fn remove(dir: &Path) {
        _ = fs::set_permissions(dir.join("secret"), Permissions::from_mode(0o755));
        fs::remove_dir_all(dir).unwrap();
    }

    /// The sum of the allocated bytes, and the number of the files.
    fn walk(dir: &Path, seen: &mut HashSet<u64>) -> (u64, u32) {
        let (mut size, mut files) = (0, 0);
        for entry in fs::read_dir(dir).into_iter().flatten() {
            let entry = entry.unwrap();
            let meta = entry.metadata().unwrap();
            if meta.is_dir() {
                let (s, f) = walk(&entry.path(), seen);
                (size, files) = (size + s, files + f);
            } else {
                size += if seen.insert(meta.ino()) { meta.blocks() * 512 } else { 0 };
                files += 1;
            }
        }
        (size, files)
    }

    #[test]
    fn agrees_with_a_simple_walk() {
        let dir = new_dir("walk");
        for path in ["a/b/c", "año 💾", "secret", "wide", "empty"] {
            fs::create_dir_all(dir.join(path)).unwrap();
        }
        for i in 0..3000 {
            fs::write(dir.join(format!("wide/a file with a long name, so that one call is not sufficient {i}")), "x")
                .unwrap();
        }
        fs::write(dir.join("a/big"), vec![1; 3_000_000]).unwrap();
        fs::write(dir.join("a/big/..namedfork/rsrc"), vec![1; 500_000]).unwrap();
        fs::hard_link(dir.join("a/big"), dir.join("a/b/c/link")).unwrap();
        fs::write(dir.join("año 💾/ñandú 日本"), vec![1; 70_000]).unwrap();
        symlink(dir.join("a"), dir.join("a/b/loop")).unwrap();
        File::create(dir.join("sparse")).unwrap().write_at(b"end", 1 << 30).unwrap();
        fs::write(dir.join("secret/hidden"), vec![1; 9000]).unwrap();
        fs::set_permissions(dir.join("secret"), Permissions::from_mode(0o000)).unwrap();
        let compressed = dir.join("compressed");
        Command::new("ditto").arg("--hfsCompression").arg(dir.join("a/big")).arg(compressed).status().unwrap();

        let progress = Progress::default();
        let tree = scan(&dir, &progress).unwrap();
        let (size, files) = walk(&dir, &mut HashSet::new());
        assert!(size > 3_500_000 && size < 1 << 30);
        assert_eq!((tree.size(Tree::ROOT), tree.files(Tree::ROOT)), (size, files));
        assert_eq!((progress.bytes.into_inner(), progress.files.into_inner()), (size, files.into()));
        assert_eq!(progress.denied.into_inner(), 1);
        let node = tree.find(&dir.join("año 💾/ñandú 日本")).unwrap();
        let meta = fs::metadata(tree.path(node)).unwrap();
        assert_eq!((tree.size(node), tree.modified(node)), (meta.blocks() * 512, meta.mtime()));
        assert!(!tree.is_dir(tree.find(&dir.join("a/b/loop")).unwrap()));
        remove(&dir);
    }

    #[test]
    fn reads_paths_longer_than_path_max() {
        let dir = new_dir("deep");
        let name = CString::new("d".repeat(200)).unwrap();
        let mut parent = open(None, &CString::new(dir.as_os_str().as_bytes()).unwrap()).unwrap();
        for _ in 0..20 {
            // SAFETY: `name` ends with NUL, and the descriptor is open.
            assert_eq!(unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o755) }, 0);
            parent = open(Some(&parent), &name).unwrap();
        }
        assert_eq!(scan(&dir, &Progress::default()).unwrap().ids().count(), 21);
        remove(&dir);
    }

    #[test]
    fn root_error_and_cancel() {
        let dir = new_dir("errors");
        assert_eq!(scan(&dir.join("none"), &Progress::default()).err().unwrap().kind(), io::ErrorKind::NotFound);
        let secret = dir.join("secret");
        fs::create_dir(&secret).unwrap();
        fs::set_permissions(&secret, Permissions::from_mode(0o000)).unwrap();
        let error = scan(&secret, &Progress::default()).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        let progress = Progress::default();
        progress.cancel.store(true, Relaxed);
        assert_eq!(scan(&dir, &progress).err().unwrap().kind(), io::ErrorKind::Interrupted);
        remove(&dir);
    }

    #[test]
    fn mount_points_are_relative_to_the_root() {
        let mounts: Vec<PathBuf> =
            ["/", "/dev", DATA, "/System/Volumes/Data/home", "/Volumes/usb", "/Volumes/usb2"].map(Into::into).into();
        let below = |root: &str| mounts_below(Path::new(root), &mounts);
        let all = ["dev", "System/Volumes/Data", "home", "Volumes/usb", "Volumes/usb2"].map(PathBuf::from);
        assert_eq!(below("/"), all);
        assert_eq!(below(DATA), all);
        assert!(below("/Volumes/usb").is_empty());
        assert_eq!(below("/System/Volumes"), [PathBuf::from("Data")]);
        assert_eq!(below("/Volumes"), ["usb", "usb2"].map(PathBuf::from));
    }

    #[test]
    fn parses_only_the_returned_attributes() {
        let record = |common: u32, file: u32, parts: &[&[u8]]| {
            let mut r = vec![0; 4];
            r.extend([common, 0, 0, file, 0].iter().flat_map(|v| v.to_ne_bytes()));
            r.extend(parts.concat());
            let length = r.len() as u32;
            r[..4].copy_from_slice(&length.to_ne_bytes());
            r
        };
        let name = |n: &[u8]| [&8_u32.to_ne_bytes()[..], &(n.len() as u32).to_ne_bytes(), n].concat();
        let only_name = record(libc::ATTR_CMN_NAME, 0, &[&name(b"x\0")]);
        assert_eq!(parse(&only_name), Some((c"x", None)));
        let error = record(libc::ATTR_CMN_NAME | ATTR_CMN_ERROR, 0, &[&13_u32.to_ne_bytes(), &name(b"x\0")]);
        assert_eq!(parse(&error), Some((c"x", None)));
        for bad in [&b"..\0"[..], b"a/../b\0", b"\0", b"no end"] {
            assert_eq!(parse(&record(libc::ATTR_CMN_NAME, 0, &[&name(bad)])), None);
        }
        assert_eq!(parse(&[0; 4]), None);
        assert_eq!(take_record(&mut &only_name[..20]), None);
    }

    #[test]
    fn keeps_cloud_files_in_the_cloud() {
        unsafe extern "C" {
            fn getiopolicy_np(iotype: c_int, scope: c_int) -> c_int;
        }
        let policy = std::thread::spawn(|| {
            forbid_downloads().unwrap();
            // SAFETY: the call has no pointer.
            unsafe { getiopolicy_np(IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD) }
        });
        assert_eq!(policy.join().unwrap(), IOPOL_MATERIALIZE_DATALESS_FILES_OFF);

        // A record with all the attributes of a dataless directory.
        let common = libc::ATTR_CMN_NAME
            | libc::ATTR_CMN_OBJTYPE
            | libc::ATTR_CMN_MODTIME
            | libc::ATTR_CMN_FLAGS
            | libc::ATTR_CMN_FILEID;
        let mut record = vec![0; 4];
        record.extend([common, 0, 0, 0, 0, 40, 2, VDIR].iter().flat_map(|v| v.to_ne_bytes()));
        record.extend([7_i64.to_ne_bytes(), [0; 8]].concat());
        record.extend(SF_DATALESS.to_ne_bytes());
        record.extend(9_u64.to_ne_bytes());
        record.extend(b"d\0");
        let (name, meta) = parse(&record).unwrap();
        let meta = meta.unwrap();
        assert_eq!(meta, Meta { size: 0, modified: 7, id: 9, links: 1, is_dir: true, dataless: true });

        let progress = Progress::default();
        let scan = Scan::new(Path::new("/r"), Vec::new(), &progress);
        let job = scan.state.lock().unwrap().jobs.pop().unwrap();
        let dir = Arc::new(OwnedFd::from(File::open(std::env::temp_dir()).unwrap()));
        let local = Meta { dataless: false, id: 10, ..meta };
        scan.add(&job, &dir, &[(name, meta), (c"local", local)]);
        let state = scan.state.into_inner().unwrap();
        assert_eq!(state.jobs.len(), 1, "the scan reads only the local directory");
        let cloud = state.tree.find(Path::new("/r/d")).unwrap();
        assert!(state.tree.is_in_cloud(cloud));
    }
}
