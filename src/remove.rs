//! Removal of local files.

use crate::Item;
use std::ffi::{CStr, CString, OsStr, c_int};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::{env, fs, io, mem, thread};
use trash::TrashContext;
use trash::macos::{DeleteMethod, TrashContextExtMacos};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Removal {
    Trash,
    Permanent,
}

pub(crate) const PROTECTED: &str = "This path is protected.";
pub(crate) const CHANGED: &str = "This item changed after the scan. Scan again.";
pub(crate) const VOLUME: &str = "This path is a volume or contains a volume.";

/// A protected path and all its content.
const ALL: usize = usize::MAX;

/// Protected paths, and how many levels are protected: 1 = the path, 2 = the path and its direct entries.
/// The nearest rule above a path decides.
const SYSTEM: &[(&str, usize)] = &[
    ("/", 2),
    ("/Applications", 1),
    ("/Applications/Utilities", 1),
    ("/Library", 2),
    ("/Library/Apple", ALL),
    ("/Library/Keychains", ALL),
    ("/System", ALL),
    ("/System/Volumes/Data", 2),
    ("/Users", 2),
    ("/Volumes", 2),
    ("/bin", ALL),
    ("/cores", 1),
    ("/dev", ALL),
    ("/opt", 1),
    ("/opt/homebrew", 1),
    ("/private", 2),
    ("/private/etc", ALL),
    ("/private/tmp", 1),
    ("/private/var", 2),
    ("/private/var/db", ALL),
    // The fourth level is the temporary directory or the cache directory of one user.
    ("/private/var/folders", 4),
    ("/private/var/root", ALL),
    ("/private/var/vm", ALL),
    ("/sbin", ALL),
    ("/usr", ALL),
    ("/usr/local", 2),
];

/// The same for paths below the home directory.
const HOME: &[(&str, usize)] = &[
    ("", 1),
    (".Trash", 1),
    (".gnupg", ALL),
    (".ssh", ALL),
    ("Applications", 1),
    ("Desktop", 1),
    ("Documents", 1),
    ("Downloads", 1),
    ("Library", 1),
    ("Library/Accounts", ALL),
    ("Library/Application Support", 1),
    ("Library/Caches", 1),
    ("Library/Calendars", 1),
    ("Library/CloudStorage", 2),
    ("Library/Containers", 1),
    ("Library/Group Containers", 1),
    ("Library/HTTPStorages", 1),
    ("Library/Keychains", ALL),
    ("Library/LaunchAgents", 1),
    ("Library/Logs", 1),
    ("Library/Mail", 1),
    ("Library/Messages", 1),
    ("Library/Mobile Documents", 2),
    ("Library/Preferences", 1),
    ("Library/Saved Application State", 1),
    ("Library/WebKit", 1),
    ("Movies", 1),
    ("Music", 1),
    ("Pictures", 1),
    ("Public", 1),
];

/// Device and inode. They are the same for each spelling of a path: case, Unicode form, symbolic link or firmlink.
type Id = (u64, u64);

fn id(path: &Path) -> Option<Id> {
    fs::symlink_metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

pub(crate) fn refused(text: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, text)
}

fn path_of(text: &[libc::c_char]) -> PathBuf {
    // SAFETY: the kernel ends the text with a zero, in the limits of the array.
    OsStr::from_bytes(unsafe { CStr::from_ptr(text.as_ptr()) }.to_bytes()).into()
}

/// The mount point of the volume of `path`, and true if the volume is local.
fn volume(path: &Path) -> io::Result<(PathBuf, bool)> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: `statfs` is plain data, and `path` ends with a zero.
    let (result, info) = unsafe {
        let mut info: libc::statfs = mem::zeroed();
        (libc::statfs(path.as_ptr(), &mut info), info)
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((path_of(&info.f_mntonname), info.f_flags & libc::MNT_LOCAL as u32 != 0))
}

/// The path with a real parent. A symbolic link in the last component stays a link.
fn resolve(path: &Path) -> io::Result<PathBuf> {
    let plain = path.components().all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if plain && path.is_absolute() => Ok(parent.canonicalize()?.join(name)),
        _ => Err(refused(PROTECTED)),
    }
}

/// Refuses a protected path. `path` comes from `resolve`.
fn guard(path: &Path, home: &Path) -> io::Result<()> {
    let target = fs::symlink_metadata(path)?;
    let target_id = (target.dev(), target.ino());
    let parent = path.parent().ok_or_else(|| refused(PROTECTED))?;
    let home = home.canonicalize()?;
    let trashes = volume(parent)?.0.join(".Trashes");

    let mut rules: Vec<(Id, usize)> = Vec::new();
    let mut protect = |path: &Path, levels| {
        // A protected directory can be a link to a different disk: protect the link and its target.
        let target = fs::metadata(path).ok().map(|m| (m.dev(), m.ino()));
        rules.extend(id(path).into_iter().chain(target).map(|id| (id, levels)));
    };
    SYSTEM.iter().for_each(|&(path, levels)| protect(Path::new(path), levels));
    HOME.iter().for_each(|&(path, levels)| protect(&home.join(path), levels));
    home.ancestors().for_each(|a| protect(a, 1));
    protect(&trashes, 2);

    for (depth, ancestor) in path.ancestors().enumerate() {
        let id = id(ancestor).ok_or_else(|| refused("The app could not examine this path."))?;
        if let Some(levels) = rules.iter().filter(|r| r.0 == id).map(|r| r.1).max() {
            if depth < levels {
                return Err(refused(PROTECTED));
            }
            break;
        }
    }
    let mounted = crate::volumes::mounted();
    if mounted.is_empty() {
        return Err(refused("The app could not examine this path."));
    }
    let contains_volume = || mounted.iter().any(|m| m.ancestors().skip(1).any(|a| id(a) == Some(target_id)));
    if target.is_dir() && (target.dev() != fs::metadata(parent)?.dev() || contains_volume()) {
        return Err(refused(VOLUME));
    }
    Ok(())
}

fn removal_of(path: &Path, home: &Path) -> io::Result<Removal> {
    let parent = path.parent().ok_or_else(|| refused(PROTECTED))?;
    let (volume, local) = volume(parent)?;
    let inside = |trash: &Path| id(trash).is_some_and(|t| parent.ancestors().any(|a| id(a) == Some(t)));
    let in_trash = inside(&home.join(".Trash")) || inside(&volume.join(".Trashes"));
    Ok(if in_trash || !local { Removal::Permanent } else { Removal::Trash })
}

/// Tells how `remove` removes this path.
pub fn removal(path: &Path) -> Removal {
    // If there is an error, `remove` finds it too, and it does not remove the path.
    let home = env::home_dir().unwrap_or_default();
    resolve(path).and_then(|p| removal_of(&p, &home)).unwrap_or(Removal::Trash)
}

/// Returns the error of the last system call if its result is negative.
fn check(result: c_int) -> io::Result<c_int> {
    if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
}

fn open_at(parent: c_int, name: &CStr, flags: c_int) -> io::Result<OwnedFd> {
    let flags = flags | libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
    // SAFETY: `name` ends with a zero. The descriptor is new, and no other code has it.
    unsafe { check(libc::openat(parent, name.as_ptr(), flags)).map(|fd| OwnedFd::from_raw_fd(fd)) }
}

fn stat_at(parent: &OwnedFd, name: &CStr) -> io::Result<libc::stat> {
    // SAFETY: `stat` is plain data, and `name` ends with a zero.
    unsafe {
        let mut stat: libc::stat = mem::zeroed();
        check(libc::fstatat(parent.as_raw_fd(), name.as_ptr(), &mut stat, libc::AT_SYMLINK_NOFOLLOW)).map(|_| stat)
    }
}

fn is_dir(stat: &libc::stat) -> bool {
    stat.st_mode & libc::S_IFMT == libc::S_IFDIR
}

/// The identity of the volume of an open directory. It stays the same after a new mount. A device number does not: a
/// different disk can get it.
pub(crate) fn volume_id(dir: &impl AsRawFd) -> io::Result<String> {
    let mut id = [0_u8; 20];
    // SAFETY: the two structures are plain data, and the pointers are valid during the calls. The kernel writes a maximum
    // of `id.len()` bytes: a length of 4 bytes, then the UUID.
    unsafe {
        let mut wanted: libc::attrlist = mem::zeroed();
        wanted.bitmapcount = libc::ATTR_BIT_MAP_COUNT;
        wanted.volattr = libc::ATTR_VOL_INFO | libc::ATTR_VOL_UUID;
        let (list, buffer) = ((&raw mut wanted).cast(), id.as_mut_ptr().cast());
        if libc::fgetattrlist(dir.as_raw_fd(), list, buffer, id.len(), 0) == 0 && id[4..] != [0; 16] {
            return Ok(id[4..].iter().map(|byte| format!("{byte:02x}")).collect());
        }
        // A network share can have no UUID. Its address is sufficient.
        let mut info: libc::statfs = mem::zeroed();
        check(libc::fstatfs(dir.as_raw_fd(), &mut info))?;
        Ok(path_of(&info.f_mntfromname).to_string_lossy().into_owned())
    }
}

/// An item of the scan in its open parent directory. A new link in the path has no effect on an open directory.
struct Found {
    parent: OwnedFd,
    name: CString,
    stat: libc::stat,
}

impl Found {
    /// Follows the path as the scan did: the root can be a link, but nothing below it.
    fn new(root: &Path, item: &Item) -> io::Result<Self> {
        let below = item.path.strip_prefix(root).map_err(|_| refused(PROTECTED))?;
        let plain = root.is_absolute() && below.components().all(|c| matches!(c, Component::Normal(_)));
        let (Some(dirs), Some(name), true) = (below.parent(), below.file_name(), plain) else {
            return Err(refused(PROTECTED));
        };
        let name = CString::new(name.as_bytes())?;
        let find = || {
            let mut parent = open_at(libc::AT_FDCWD, &CString::new(root.as_os_str().as_bytes())?, libc::O_SEARCH)?;
            // A different disk can be at the same path after the scan.
            if volume_id(&parent)? != item.volume {
                return Err(refused(CHANGED));
            }
            for dir in dirs {
                parent =
                    open_at(parent.as_raw_fd(), &CString::new(dir.as_bytes())?, libc::O_SEARCH | libc::O_NOFOLLOW)?;
            }
            let stat = stat_at(&parent, &name)?;
            Ok((parent, stat))
        };
        let (parent, stat) = find().map_err(|e: io::Error| match e.raw_os_error() {
            Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP) => refused(CHANGED),
            _ => e,
        })?;
        // An empty file on exFAT or FAT has a temporary inode at the end of the range.
        let temporary = |inode: u64| inode > u64::MAX - u64::from(u32::MAX);
        let same_inode = stat.st_ino == item.inode || (temporary(stat.st_ino) && temporary(item.inode));
        // The time of a directory changes with each removal in it.
        let same_time = item.is_dir || stat.st_mtime == item.modified;
        if is_dir(&stat) != item.is_dir || !same_inode || !same_time {
            return Err(refused(CHANGED));
        }
        Ok(Self { parent, name, stat })
    }

    fn path(&self) -> io::Result<PathBuf> {
        let mut buffer = [0; libc::PATH_MAX as usize];
        // SAFETY: `F_GETPATH` writes a maximum of `PATH_MAX` bytes.
        check(unsafe { libc::fcntl(self.parent.as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) })?;
        Ok(path_of(&buffer).join(OsStr::from_bytes(self.name.to_bytes())))
    }
}

fn names(dir: &OwnedFd) -> io::Result<Vec<CString>> {
    let mut names = Vec::new();
    // SAFETY: `fdopendir` gets its own descriptor, and `closedir` closes it. `d_name` ends with a zero.
    unsafe {
        let copy = dir.try_clone()?;
        let stream = libc::fdopendir(copy.as_raw_fd());
        if stream.is_null() {
            return Err(io::Error::last_os_error());
        }
        let _ = copy.into_raw_fd();
        let error = loop {
            *libc::__error() = 0;
            let entry = libc::readdir(stream);
            if entry.is_null() {
                break io::Error::last_os_error();
            }
            let name = CStr::from_ptr((*entry).d_name.as_ptr());
            if !matches!(name.to_bytes(), b"." | b"..") {
                names.push(name.to_owned());
            }
        };
        libc::closedir(stream);
        if error.raw_os_error() != Some(0) {
            return Err(error);
        }
    }
    Ok(names)
}

/// A directory that `remove_at` has open, or a parent of it.
struct Level {
    name: CString,
    id: (libc::dev_t, libc::ino_t),
    /// The original mode, if `enter` changed it.
    mode: Option<libc::mode_t>,
    entries: Vec<CString>,
}

fn set_mode(dir: &OwnedFd, mode: libc::mode_t) -> io::Result<()> {
    // SAFETY: `fchmod` has no memory conditions.
    check(unsafe { libc::fchmod(dir.as_raw_fd(), mode) }).map(drop)
}

/// Opens a directory of the item to remove its content.
fn enter(parent: &OwnedFd, name: CString, stat: &libc::stat, examine: bool) -> io::Result<(OwnedFd, Level)> {
    let dir = open_at(parent.as_raw_fd(), &name, libc::O_NOFOLLOW)?;
    let id = (stat.st_dev, stat.st_ino);
    let opened = stat_at(&dir, c".")?;
    if (opened.st_dev, opened.st_ino) != id {
        return Err(refused(CHANGED));
    }
    let original = opened.st_mode & 0o7777;
    let mut mode = None;
    // Go makes directories that the owner cannot write. If this fails, the removal of the first entry gives the error.
    if !examine && original & libc::S_IWUSR == 0 && set_mode(&dir, original | libc::S_IWUSR).is_ok() {
        mode = Some(original);
    }
    let entries = names(&dir).inspect_err(|_| _ = mode.map(|m| set_mode(&dir, m)))?;
    Ok((dir, Level { name, id, mode, entries }))
}

/// Gives the directories that stay after a failure their original mode.
fn restore(parent: &OwnedFd, levels: &[Level]) -> io::Result<()> {
    let mut dir = parent.try_clone()?;
    for level in levels {
        dir = open_at(dir.as_raw_fd(), &level.name, libc::O_NOFOLLOW)?;
        let opened = stat_at(&dir, c".")?;
        if (opened.st_dev, opened.st_ino) != level.id {
            return Err(refused(CHANGED));
        }
        if let Some(mode) = level.mode {
            set_mode(&dir, mode)?;
        }
    }
    Ok(())
}

/// Removes an entry of an open directory and all its content. It does not follow links and does not enter a volume.
/// It has only the current directory open and does not call itself, so the depth has no limit.
/// The system has no removal by inode: a file that another process replaces after the last check is not safe.
/// With `examine`, it only opens all the directories, and removes nothing.
fn remove_at(parent: &OwnedFd, name: &CStr, stat: &libc::stat, examine: bool) -> io::Result<()> {
    let unlink = |dir: &OwnedFd, name: &CStr, flags| {
        if examine {
            return Ok(());
        }
        // SAFETY: `name` ends with a zero.
        check(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) }).map(drop)
    };
    if !is_dir(stat) {
        return unlink(parent, name, 0);
    }
    let (mut dir, top) = enter(parent, name.into(), stat, examine)?;
    let mut levels = vec![top];
    let mut remove = || {
        while let Some(level) = levels.last_mut() {
            if let Some(entry) = level.entries.pop() {
                let found = stat_at(&dir, &entry)?;
                if found.st_dev != stat.st_dev {
                    return Err(refused(VOLUME));
                }
                if is_dir(&found) {
                    let (inner, level) = enter(&dir, entry, &found, examine)?;
                    dir = inner;
                    levels.push(level);
                } else {
                    unlink(&dir, &entry, 0)?;
                }
            } else if let [.., above, empty] = levels.as_slice() {
                dir = open_at(dir.as_raw_fd(), c"..", libc::O_SEARCH)?;
                let opened = stat_at(&dir, c".")?;
                // Another process can move the directory to a different place.
                if (opened.st_dev, opened.st_ino) != above.id {
                    return Err(refused(CHANGED));
                }
                unlink(&dir, &empty.name, libc::AT_REMOVEDIR)?;
                levels.pop();
            } else {
                break;
            }
        }
        unlink(parent, name, libc::AT_REMOVEDIR)
    };
    remove().inspect_err(|_| {
        // The error of the removal is more important than an error here.
        _ = restore(parent, &levels);
    })
}

/// A directory with its content only in the cloud gives an error: macOS has no public function to remove it without a
/// download of its list. This function uses its own thread, because the policy against downloads stays active until the
/// end of the thread.
fn remove_without_download(found: &Found, examine: bool) -> io::Result<()> {
    let remove = || {
        crate::scan::forbid_downloads()?;
        remove_at(&found.parent, &found.name, &found.stat, examine)
    };
    thread::scope(|s| s.spawn(remove).join())
        .unwrap_or_else(|_| Err(io::Error::other("The removal stopped because of an internal error.")))
        .map_err(explain)
}

fn explain(error: io::Error) -> io::Error {
    match error.raw_os_error() {
        Some(libc::EDEADLK) => io::Error::other("A part of this item is only in the cloud. Remove it in Finder."),
        _ => error,
    }
}

/// Tells if the item is still as the scan found it.
pub fn is_unchanged(root: &Path, item: &Item) -> bool {
    Found::new(root, item).is_ok()
}

pub fn remove(root: &Path, item: &Item, confirmed: Removal) -> io::Result<()> {
    let home = env::home_dir().ok_or_else(|| refused("The app could not find the home directory."))?;
    remove_with_home(root, item, confirmed, &home)
}

fn remove_with_home(root: &Path, item: &Item, confirmed: Removal, home: &Path) -> io::Result<()> {
    remove_after(|found| remove_without_download(found, true), root, item, confirmed, home)
}

/// `preflight` opens all the directories before a permanent removal, and can need some time.
fn remove_after(
    preflight: impl Fn(&Found) -> io::Result<()>,
    root: &Path,
    item: &Item,
    confirmed: Removal,
    home: &Path,
) -> io::Result<()> {
    let examine = || {
        let path = Found::new(root, item)?.path()?;
        guard(&path, home)?;
        if removal_of(&path, home)? != confirmed {
            return Err(refused("The type of removal changed. Select the item again."));
        }
        Ok(path)
    };
    let event = if confirmed == Removal::Trash { "trash" } else { "remove" };
    let target = item.path.to_string_lossy();
    let prepare = || {
        if confirmed == Removal::Permanent {
            examine()?;
            preflight(&Found::new(root, item)?)?;
        }
        // The user can restore the item from the Trash during the preflight, so all the checks come after it.
        examine()
    };
    let path = prepare().inspect_err(|e| crate::log::event(event, &target, "refused", &e.to_string()))?;
    // If the app stops during the removal, the log still shows it.
    crate::log::event(event, &target, "started", "");
    // The guard and the log need some time. Find the item again, immediately before the removal.
    let result = Found::new(root, item).and_then(|found| match confirmed {
        _ if found.path()? != path => Err(refused(CHANGED)),
        Removal::Trash => move_to_trash(&path),
        Removal::Permanent => remove_without_download(&found, false),
    });
    match &result {
        Ok(()) => crate::log::event(event, &target, "ok", ""),
        Err(e) => crate::log::event(event, &target, "error", &e.to_string()),
    }
    result
}

/// `NSFileManager` accepts only a path. If another process replaces a directory of the path between the last check and
/// this call, a different item goes to the Trash. The user can put it back from there.
fn move_to_trash(path: &Path) -> io::Result<()> {
    // The crate changes a name that is not UTF-8. The new name can be the name of a different file.
    if path.to_str().is_none() {
        return Err(refused("The name of this item is not valid text. Remove it in Finder."));
    }
    let mut context = TrashContext::new();
    context.set_delete_method(DeleteMethod::NsFileManager);
    context.delete(path).map_err(|e| {
        crate::log::event("trash", &path.to_string_lossy(), "system_error", &e.to_string());
        io::Error::other("macOS did not move this item to the Trash. Make sure that you have permission to remove it.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::Command;

    /// A directory below $TMPDIR with a home directory. `drop` removes it.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let path = env::temp_dir().join(format!("diskobra-remove-{name}-{}", std::process::id()));
            fs::create_dir_all(path.join("home")).unwrap();
            Self(path.canonicalize().unwrap())
        }

        fn home(&self) -> PathBuf {
            self.0.join("home")
        }

        fn dir(&self, path: &str) -> PathBuf {
            fs::create_dir_all(self.0.join(path)).unwrap();
            self.0.join(path)
        }

        fn file(&self, path: &str) -> PathBuf {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "x").unwrap();
            path
        }

        fn item(&self, path: &Path) -> Item {
            let volume = volume_id(&fs::File::open(&self.0).unwrap()).unwrap();
            let m = fs::symlink_metadata(path).unwrap();
            Item { path: path.into(), inode: m.ino(), modified: m.mtime(), is_dir: m.is_dir(), volume }
        }

        fn remove(&self, path: &Path, confirmed: Removal) -> io::Result<()> {
            remove_with_home(&self.0, &self.item(path), confirmed, &self.home())
        }

        fn allows(&self, path: &Path) -> bool {
            resolve(path).and_then(|p| guard(&p, &self.home())).is_ok()
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn refuses_system_paths() {
        let t = Temp::new("system");
        for path in [
            "",
            "relative",
            "/",
            "/..",
            "/usr",
            "/usr/bin/true",
            "/USR/BIN",
            "/usr/local",
            "/bin",
            "/sbin",
            "/etc",
            "/etc/hosts",
            "/private/var",
            "/var/db",
            "/tmp",
            "/private/tmp",
            "/System/Library",
            "/Library",
            "/Library/Caches",
            "/Applications",
            "/applications",
            "/Users",
            "/Users/Shared",
            "/System/Volumes/Data",
            "/System/Volumes/Data/Users",
            "/System/Volumes/Data/Applications",
            "/Volumes",
        ] {
            assert!(!t.allows(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn protects_the_home_directory_but_not_its_content() {
        let t = Temp::new("home");
        for path in [".ssh/keys", "Documents/a", "Library/Caches/app", "Library/Keychains/x", ".Trash/old"] {
            t.dir(&format!("home/{path}"));
        }
        t.dir("home/Library/Mobile Documents/com~apple~CloudDocs/a");
        symlink(t.home(), t.0.join("link")).unwrap();
        for path in [
            "home",
            "home/",
            "home/.",
            "HOME",
            "home/Documents",
            "home/documents",
            "link/Documents",
            "home/Documents/../Documents/a",
            "home/Library",
            "home/Library/Caches",
            "home/Library/Mobile Documents/com~apple~CloudDocs",
            "home/Library/Keychains/x",
            "home/.ssh",
            "link/.ssh/keys",
            "home/.Trash",
            "home/missing",
        ] {
            assert!(!t.allows(&t.0.join(path)), "{path}");
        }
        assert!(!t.allows(&t.0), "the parent of the home directory");
        for path in [
            "link",
            "home/Documents/a",
            "link/Documents/a",
            "home/Library/Caches/app",
            "home/Library/Mobile Documents/com~apple~CloudDocs/a",
            "home/.Trash/old",
        ] {
            assert!(t.allows(&t.0.join(path)), "{path}");
        }
        // The firmlink of the data volume gives the same result.
        let data = Path::new("/System/Volumes/Data").join(t.0.strip_prefix("/").unwrap());
        assert!(!t.allows(&data.join("home/Documents")));
        assert!(t.allows(&data.join("home/Documents/a")));
    }

    #[test]
    fn explains_an_item_in_the_cloud() {
        let error = explain(io::Error::from_raw_os_error(libc::EDEADLK));
        assert!(error.to_string().contains("in the cloud"));
        assert_eq!(explain(io::Error::from_raw_os_error(libc::EACCES)).raw_os_error(), Some(libc::EACCES));
    }

    #[test]
    fn records_the_start_and_the_result() {
        let logs = crate::log::test_dir();
        let t = Temp::new("records");
        let file = t.file("home/.Trash/recorded");
        t.remove(&file, Removal::Permanent).unwrap();
        let log = fs::read_to_string(logs.join("diskobra.jsonl")).unwrap();
        let rows: Vec<_> = log.lines().filter(|l| l.contains(file.to_str().unwrap())).collect();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].contains("\"result\":\"started\"") && rows[1].contains("\"result\":\"ok\""));
    }

    #[test]
    fn removes_permanently_only_after_the_same_confirmation() {
        let t = Temp::new("type");
        let home = t.home();
        let file = t.file("home/a");
        // A false confirmation. This must not remove the file, and must not use the Trash.
        assert!(t.remove(&file, Removal::Permanent).is_err());
        let trashed = t.file("home/.Trash/b/c");
        assert!(t.remove(&trashed, Removal::Trash).is_err());
        assert!(file.exists() && trashed.exists());
        assert_eq!(removal_of(&file, &home).unwrap(), Removal::Trash);

        let kept = t.file("kept/d");
        symlink(t.0.join("kept"), home.join(".Trash/b/link")).unwrap();
        symlink(t.0.join("kept"), home.join(".Trash/link")).unwrap();
        t.remove(&home.join(".Trash/link"), Removal::Permanent).unwrap();
        t.remove(&home.join(".Trash/b"), Removal::Permanent).unwrap();
        assert!(!home.join(".Trash/b").exists() && fs::symlink_metadata(home.join(".Trash/link")).is_err());
        assert!(kept.exists());
        // A link in the Trash to a directory outside: its content is not in the Trash.
        symlink(t.0.join("kept"), home.join(".Trash/link")).unwrap();
        assert!(t.remove(&home.join(".Trash/link/d"), Removal::Permanent).is_err());
        assert!(kept.exists());
    }

    #[test]
    fn refuses_an_item_that_changed_after_the_scan() {
        let t = Temp::new("changed");
        let home = t.home();
        let trash = t.dir("home/.Trash");
        let remove = |item: &Item| remove_with_home(&t.0, item, Removal::Permanent, &home);
        let changed = |item: &Item| {
            assert!(!is_unchanged(&t.0, item));
            assert_eq!(remove(item).unwrap_err().to_string(), CHANGED);
        };

        // A middle directory becomes a link, also to a different directory in the Trash.
        let item = t.item(&t.file("home/.Trash/cache/data/x"));
        let dir = t.item(&trash.join("cache/data"));
        assert!(is_unchanged(&t.0, &item) && is_unchanged(&t.0, &dir));
        fs::rename(trash.join("cache"), trash.join("moved")).unwrap();
        symlink(trash.join("moved"), trash.join("cache")).unwrap();
        changed(&item);
        changed(&dir);
        assert!(trash.join("moved/data/x").exists());

        // The same name, but a different file, time or type.
        let path = t.file("home/.Trash/file");
        let item = t.item(&path);
        fs::rename(&path, trash.join("old")).unwrap();
        fs::copy(trash.join("old"), &path).unwrap();
        let time = fs::metadata(trash.join("old")).unwrap().modified().unwrap();
        fs::File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
        changed(&item);
        changed(&Item { modified: item.modified - 1, ..t.item(&path) });
        changed(&Item { is_dir: true, ..t.item(&path) });
        assert!(path.exists());
        remove(&t.item(&path)).unwrap();
        assert!(!path.exists());

        // The time of a directory changes when the user removes its content.
        t.file("home/.Trash/dir/a");
        let dir = t.item(&trash.join("dir"));
        remove(&Item { modified: 0, ..dir }).unwrap();

        // The root can be a link. An item outside the root is not an item of the scan.
        let root = t.0.join("root");
        symlink(&trash, &root).unwrap();
        let item = t.item(&root.join("old"));
        assert!(remove_with_home(&trash, &item, Removal::Permanent, &home).is_err());
        remove_with_home(&root, &item, Removal::Permanent, &home).unwrap();
        assert!(!trash.join("old").exists());
        assert!(remove_with_home(&root, &t.item(&root), Removal::Permanent, &home).is_err());
    }

    #[test]
    fn removes_nothing_if_a_part_cannot_be_opened() {
        let t = Temp::new("part");
        let files: Vec<_> = (0..20).map(|n| t.file(&format!("home/.Trash/part/{n}"))).collect();
        let closed = t.dir("home/.Trash/part/closed");
        t.file("home/.Trash/part/closed/x");
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        let result = t.remove(&t.0.join("home/.Trash/part"), Removal::Permanent);
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(result.is_err() && files.iter().all(|f| f.exists()));
    }

    #[test]
    fn refuses_an_item_that_leaves_the_trash_during_the_preflight() {
        let t = Temp::new("restored");
        t.file("home/.Trash/Bundle/Cache/x");
        let (trashed, restored) = (t.0.join("home/.Trash/Bundle"), t.0.join("home/Bundle"));
        let item = t.item(&trashed.join("Cache"));
        let restore = |found: &Found| {
            remove_without_download(found, true)?;
            fs::rename(&trashed, &restored)
        };
        let error = remove_after(restore, &t.0, &item, Removal::Permanent, &t.home()).unwrap_err();
        assert_eq!(error.to_string(), CHANGED);
        assert!(restored.join("Cache/x").exists());
    }

    #[test]
    fn removes_directories_that_the_owner_cannot_write() {
        let t = Temp::new("locked");
        t.file("home/.Trash/mod/sub/x");
        let outside = t.dir("outside");
        symlink(&outside, t.0.join("home/.Trash/mod/link")).unwrap();
        let locked = fs::Permissions::from_mode(0o555);
        for path in ["home/.Trash/mod/sub", "home/.Trash/mod", "outside"] {
            fs::set_permissions(t.0.join(path), locked.clone()).unwrap();
        }
        t.remove(&t.0.join("home/.Trash/mod"), Removal::Permanent).unwrap();
        assert!(!t.0.join("home/.Trash/mod").exists());
        assert_eq!(fs::metadata(&outside).unwrap().mode() & 0o777, 0o555);
    }

    #[test]
    fn restores_the_mode_of_directories_that_stay() {
        let t = Temp::new("mode");
        let top = t.dir("home/.Trash/mod");
        let file = t.file("home/.Trash/mod/a/b/kept");
        // The system refuses the removal of a file with this flag, also if the directory is open for changes.
        let flag = |flag| assert!(Command::new("/usr/bin/chflags").arg(flag).arg(&file).status().unwrap().success());
        let modes =
            [("mod/a/b", 0o555), ("mod/a", 0o750), ("mod", 0o500)].map(|(p, m)| (t.0.join("home/.Trash").join(p), m));
        flag("uchg");
        for (path, mode) in &modes {
            fs::set_permissions(path, fs::Permissions::from_mode(*mode)).unwrap();
        }
        let result = t.remove(&top, Removal::Permanent);
        let after = modes.each_ref().map(|(path, _)| fs::metadata(path).unwrap().mode() & 0o7777);
        flag("nouchg");
        assert!(result.is_err() && file.exists());
        assert_eq!(after, modes.each_ref().map(|m| m.1));
        t.remove(&top, Removal::Permanent).unwrap();
        assert!(!top.exists());
    }

    #[test]
    fn removes_a_very_deep_directory() {
        let t = Temp::new("deep");
        let top = t.dir("home/.Trash/deep");
        let mut dir = open_at(libc::AT_FDCWD, &CString::new(top.as_os_str().as_bytes()).unwrap(), 0).unwrap();
        // The kernel needs much more time for each level when the path is longer.
        for _ in 0..1_000 {
            // SAFETY: the name ends with a zero.
            check(unsafe { libc::mkdirat(dir.as_raw_fd(), c"d".as_ptr(), 0o700) }).unwrap();
            dir = open_at(dir.as_raw_fd(), c"d", 0).unwrap();
        }
        drop(dir);
        let found = Found::new(&t.0, &t.item(&top)).unwrap();
        let remove = || remove_at(&found.parent, &found.name, &found.stat, false).unwrap();
        // A recursive removal needs more than this stack.
        std::thread::scope(|s| {
            std::thread::Builder::new().stack_size(128 << 10).spawn_scoped(s, remove).unwrap();
        });
        assert!(!top.exists());
    }

    /// Two disks with the same content, one after the other at the same path.
    #[test]
    #[ignore = "slow: it makes and mounts disk images"]
    fn refuses_an_item_of_a_different_disk() {
        for system in ["APFS", "ExFAT"] {
            let t = Temp::new(&format!("swap-{system}"));
            let mount = t.dir("mount");
            let hdiutil = |args: &[&str], path: &Path| {
                assert!(Command::new("/usr/bin/hdiutil").args(args).arg(path).status().unwrap().success());
            };
            let mut items = Vec::new();
            for name in ["1.dmg", "2.dmg"] {
                let image = t.0.join(name);
                hdiutil(&["create", "-quiet", "-size", "60m", "-fs", system, "-volname", "Diskobra"], &image);
                hdiutil(&["attach", "-quiet", "-nobrowse", "-mountpoint", mount.to_str().unwrap()], &image);
                let _disk = Image(mount.clone());
                t.file("mount/dir/file");
                if let Some(old) = items.first() {
                    assert!(!is_unchanged(&mount, old), "{system}");
                    let error = remove_with_home(&mount, old, Removal::Permanent, &t.home()).unwrap_err();
                    assert_eq!(error.to_string(), CHANGED, "{system}");
                }
                let tree = crate::scan::scan(&mount, &crate::Progress::default()).unwrap();
                items.push(tree.item(tree.find(&mount.join("dir")).unwrap()));
                assert!(is_unchanged(&mount, items.last().unwrap()), "{system}");
            }
            // Only the volume is different, so this test needs the identity of the volume.
            assert_eq!(
                items[0],
                Item { volume: items[0].volume.clone(), modified: items[0].modified, ..items[1].clone() }
            );
        }
    }

    /// The inodes of the scan must be the inodes of the removal on each file system.
    #[test]
    #[ignore = "slow: it makes and mounts disk images"]
    fn finds_the_items_of_a_scan_on_other_file_systems() {
        for system in ["APFS", "HFS+", "ExFAT", "MS-DOS FAT32"] {
            let t = Temp::new(&system.replace(' ', ""));
            let (image, mount) = (t.0.join("disk.dmg"), t.dir("mount"));
            let hdiutil = |args: &[&str], path: &Path| {
                assert!(Command::new("/usr/bin/hdiutil").args(args).arg(path).status().unwrap().success());
            };
            let attach = || {
                hdiutil(&["attach", "-quiet", "-nobrowse", "-mountpoint", mount.to_str().unwrap()], &image);
                Image(mount.clone())
            };
            hdiutil(&["create", "-quiet", "-size", "60m", "-fs", system, "-volname", "DiskTest"], &image);
            let disk = attach();
            let file = t.file("mount/dir/file");
            fs::write(mount.join("dir/empty"), "").unwrap();
            let _ = fs::hard_link(&file, mount.join("dir/hard"));
            symlink("file", mount.join("dir/link")).unwrap();
            let tree = crate::scan::scan(&mount, &crate::Progress::default()).unwrap();
            let items: Vec<_> = ["dir", "dir/file", "dir/empty", "dir/link"]
                .iter()
                .map(|p| tree.item(tree.find(&mount.join(p)).unwrap()))
                .collect();
            let check = || items.iter().for_each(|i| assert!(is_unchanged(&mount, i), "{system} {i:?}"));
            check();
            drop(disk);
            let _disk = attach();
            check();
        }
    }

    /// A mounted disk image. `drop` detaches it.
    struct Image(PathBuf);

    impl Drop for Image {
        fn drop(&mut self) {
            let _ = Command::new("/usr/bin/hdiutil").args(["detach", "-force", "-quiet"]).arg(&self.0).status();
        }
    }

    #[test]
    #[ignore = "slow: it makes and mounts a disk image"]
    fn uses_the_trash_of_the_volume() {
        let t = Temp::new("image");
        let (image, mount) = (t.0.join("disk.dmg"), t.dir("disks/mount"));
        let hdiutil = |args: &[&str], path: &Path| {
            assert!(Command::new("/usr/bin/hdiutil").args(args).arg(path).status().unwrap().success());
        };
        hdiutil(&["create", "-quiet", "-size", "20m", "-fs", "APFS", "-volname", "DiskTest"], &image);
        hdiutil(&["attach", "-quiet", "-nobrowse", "-mountpoint", mount.to_str().unwrap()], &image);
        let _detach = Image(mount.clone());
        let home = t.home();

        assert!(!t.allows(&mount) && !t.allows(&t.0.join("disks")) && !t.allows(&mount.join(".Trashes")));
        let kept = t.file("disks/mount/kept/inside");
        let file = t.file("disks/mount/diskobra-test-file");
        let link = mount.join("diskobra-test-link");
        symlink(mount.join("kept"), &link).unwrap();
        for path in [&file, &link] {
            assert_eq!(removal_of(path, &home).unwrap(), Removal::Trash);
            t.remove(path, Removal::Trash).unwrap();
            assert!(fs::symlink_metadata(path).is_err());
        }
        assert!(kept.exists());

        // SAFETY: `getuid` has no conditions.
        let trash = mount.join(".Trashes").join(unsafe { libc::getuid() }.to_string());
        assert!(fs::symlink_metadata(trash.join("diskobra-test-link")).unwrap().is_symlink());
        assert!(!t.allows(&trash));
        let trashed = trash.join("diskobra-test-file");
        assert!(t.remove(&trashed, Removal::Trash).is_err());
        t.remove(&trashed, Removal::Permanent).unwrap();
        assert!(!trashed.exists());
    }
}
