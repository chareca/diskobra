//! Mounted volumes.

use std::ffi::{CStr, OsStr, c_char, c_int, c_void};
use std::mem::zeroed;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Startup,
    Internal,
    External,
    Network,
    /// A disk of an SSH host.
    Remote,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub name: String,
    pub path: PathBuf,
    pub total: u64,
    pub free: u64,
    pub kind: Kind,
}

/// The volumes that the user can scan. The startup volume is first.
pub fn list() -> Vec<Volume> {
    let mut volumes: Vec<_> = table().into_iter().filter_map(volume).collect();
    volumes.sort_by_cached_key(|v| (v.kind as u8, v.name.to_lowercase()));
    volumes
}

/// The mount points of all volumes, also of the hidden volumes.
pub(crate) fn mounted() -> Vec<PathBuf> {
    table().iter().map(mount_point).collect()
}

/// The mount table of the kernel. The kernel does not ask the file systems, so a dead network share cannot block it.
fn table() -> Vec<libc::statfs> {
    // SAFETY: a null buffer asks only for the number of volumes.
    let mut capacity = unsafe { libc::getfsstat(null_mut(), 0, libc::MNT_NOWAIT) }.max(0) as usize;
    loop {
        // Some volumes can appear between the two calls.
        capacity += 16;
        if let Some(table) = read_table(capacity) {
            return table;
        }
    }
}

/// The result is `None` if the buffer is full, because then some volumes can be missing.
fn read_table(capacity: usize) -> Option<Vec<libc::statfs>> {
    let mut table = Vec::<libc::statfs>::with_capacity(capacity);
    let bytes = (capacity * size_of::<libc::statfs>()) as c_int;
    // SAFETY: the kernel writes a maximum of `bytes` bytes, and returns the number of the structures that it wrote.
    unsafe {
        let written = libc::getfsstat(table.as_mut_ptr(), bytes, libc::MNT_NOWAIT).max(0) as usize;
        table.set_len(written.min(capacity));
    }
    (table.len() < capacity).then_some(table)
}

fn bytes(text: &[c_char]) -> &[u8] {
    // SAFETY: `c_char` and `u8` have the same size and alignment.
    let text = unsafe { std::slice::from_raw_parts(text.as_ptr().cast::<u8>(), text.len()) };
    text.split(|&b| b == 0).next().unwrap_or_default()
}

fn mount_point(fs: &libc::statfs) -> PathBuf {
    OsStr::from_bytes(bytes(&fs.f_mntonname)).into()
}

fn volume(mut fs: libc::statfs) -> Option<Volume> {
    let path = mount_point(&fs);
    let is_startup = path == Path::new("/");
    if !is_startup && fs.f_flags & libc::MNT_DONTBROWSE as u32 != 0 {
        return None;
    }
    // A local disk answers immediately. Ask it, because the numbers in the mount table can be old.
    let is_disk = fs.f_flags & libc::MNT_LOCAL as u32 != 0 && bytes(&fs.f_mntfromname).starts_with(b"/dev/");
    if is_disk {
        // SAFETY: all bytes of this C structure can be zero. `f_mntonname` ends with NUL, and the kernel fills `new`.
        unsafe {
            let mut new: libc::statfs = zeroed();
            if libc::statfs(fs.f_mntonname.as_ptr(), &mut new) == 0 {
                fs = new;
            }
        }
    }
    let kind = match () {
        () if is_startup => Kind::Startup,
        () if fs.f_flags & libc::MNT_LOCAL as u32 == 0 => Kind::Network,
        () if is_disk && is_internal(&path) => Kind::Internal,
        () => Kind::External,
    };
    let name = if is_startup { startup_name() } else { path.file_name().map(|n| n.to_string_lossy().into_owned()) };
    Some(Volume {
        name: name.unwrap_or_else(|| path.display().to_string()),
        // All volumes of an APFS container share its blocks, so these are the numbers of the container.
        total: fs.f_blocks * u64::from(fs.f_bsize),
        free: fs.f_bavail * u64::from(fs.f_bsize),
        path,
        kind,
    })
}

fn startup_name() -> Option<String> {
    let mut wanted = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: 0,
        volattr: libc::ATTR_VOL_INFO | libc::ATTR_VOL_NAME,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    // The length of the result, then the offset (from byte 4) and the length of the name, then the name.
    let mut buffer = [0_u8; 1024];
    // SAFETY: the pointers are valid during the call. The kernel writes a maximum of `buffer.len()` bytes.
    let status = unsafe {
        libc::getattrlist(c"/".as_ptr(), (&raw mut wanted).cast(), buffer.as_mut_ptr().cast(), buffer.len(), 0)
    };
    let offset = u32::from_ne_bytes(*buffer[4..].first_chunk()?) as usize;
    let name = CStr::from_bytes_until_nul(buffer[4..].get(offset..)?).ok()?.to_string_lossy().into_owned();
    (status == 0 && !name.is_empty()).then_some(name)
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFURLVolumeIsInternalKey: *const c_void;
    static kCFURLIsUbiquitousItemKey: *const c_void;
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: *const c_void,
        path: *const u8,
        length: isize,
        is_directory: u8,
    ) -> *const c_void;
    fn CFURLCopyResourcePropertyForKey(
        url: *const c_void,
        key: *const c_void,
        value: *mut *const c_void,
        error: *mut *const c_void,
    ) -> u8;
    fn CFBooleanGetValue(value: *const c_void) -> u8;
    fn CFRelease(value: *const c_void);
}

/// Tells if the disk is in the computer. A disk image is not.
fn is_internal(path: &Path) -> bool {
    // SAFETY: the key is a constant of CoreFoundation, and its value is a CFBoolean.
    unsafe { is_true(path, true, kCFURLVolumeIsInternalKey) }
}

/// iCloud can also contain the Desktop folder and the Documents folder, which stay in the home directory.
pub(crate) fn is_in_icloud(path: &Path) -> bool {
    // SAFETY: the key is a constant of CoreFoundation, and its value is a CFBoolean.
    unsafe { is_true(path, false, kCFURLIsUbiquitousItemKey) }
}

/// Asks macOS for a property of a path.
///
/// # Safety
/// The value of `key` must be a CFBoolean.
unsafe fn is_true(path: &Path, is_directory: bool, key: *const c_void) -> bool {
    let path = path.as_os_str().as_bytes();
    // SAFETY: the path is valid during the call. The code releases the two objects that it gets, and uses no null
    // object.
    unsafe {
        let url =
            CFURLCreateFromFileSystemRepresentation(null(), path.as_ptr(), path.len() as isize, is_directory.into());
        if url.is_null() {
            return false;
        }
        let mut value = null();
        let found = CFURLCopyResourcePropertyForKey(url, key, &mut value, null_mut()) != 0;
        let answer = found && !value.is_null() && CFBooleanGetValue(value) != 0;
        if !value.is_null() {
            CFRelease(value);
        }
        CFRelease(url);
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_table_is_not_complete() {
        let count = table().len();
        assert!(read_table(1).is_none() && read_table(count + 16).is_some_and(|t| !t.is_empty()));
    }

    #[test]
    fn startup_volume_is_first_and_system_volumes_are_hidden() {
        let volumes = list();
        let first = &volumes[0];
        assert_eq!((first.path.as_path(), first.kind), (Path::new("/"), Kind::Startup));
        assert!(first.free > 0 && first.free < first.total && first.name != "/" && !first.name.is_empty());
        assert!(volumes.iter().skip(1).all(|v| !v.path.starts_with("/System") && v.kind != Kind::Startup));
        assert!(mounted().len() > volumes.len());
    }
}
