//! Scan and removal on an SSH host, with the `ssh` program of macOS.
//!
//! The app sends a POSIX script to `sh -s` on the host. Thus the login shell of the host has no effect on the quotes.
//! The host is not trusted: each line has a maximum length, and no path can be outside the selected directory.

use crate::remove::{CHANGED, PROTECTED, Removal, VOLUME, refused};
use crate::tree::Entry;
use crate::volumes::{Kind, Volume};
use crate::{Item, NodeId, Progress, Tree};
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::Ipv6Addr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread;
use std::time::{Duration, Instant};

/// A destination for `ssh`: an alias of `~/.ssh/config`, `user@host` or `ssh://user@host:port`.
#[derive(Clone, Debug, PartialEq)]
pub struct Host(String);

const OPTIONS: &[&str] = &[
    "BatchMode=yes",
    "ClearAllForwardings=yes",
    "ConnectTimeout=10",
    "ControlMaster=no",
    "ForkAfterAuthentication=no",
    "ForwardAgent=no",
    "ForwardX11=no",
    "LogLevel=ERROR",
    "NoHostAuthenticationForLocalhost=no",
    "PermitLocalCommand=no",
    "RemoteCommand=none",
    "RequestTTY=no",
    "ServerAliveCountMax=3",
    "ServerAliveInterval=10",
    "SessionType=default",
    "StdinNull=no",
    "StrictHostKeyChecking=yes",
    "Tunnel=no",
];

const START: &[u8] = b"Diskobra start";
const END: &[u8] = b"Diskobra end";

/// A path has a maximum of 4096 bytes on Linux. The other values in a line are short.
const MAX_LINE: u64 = 8192;
/// The limit for the memory of the tree: approximately 20 million files.
const MAX_MEMORY: usize = 2 << 30;

/// The identity of the file system: on Linux its ID and the device, on other systems the device and the creation time of
/// `$root`. The scan sends it, and the removal compares it.
const VOLUME_ID: &str = r#"
disk() {
    if stat -c %d . >/dev/null 2>&1; then
        echo "$(stat -f -c %i .):$(stat -c %d .)"
    else
        stat -f %d:%B "$root/."
    fi
}
"#;

/// GNU and BusyBox have `stat -c`. BSD and macOS have `stat -f`.
/// The fields: mode, blocks, bytes in a block, modification time, device, inode, links, path.
const SCAN: &str = r#"
nl='
'
if cd -- "$root"; then
    echo "disk $(disk)"
    if stat -c %f / >/dev/null 2>&1; then
        find . -xdev -name "*$nl*" -prune -o -exec stat -c '%f %b %B %Y %d %i %h %n' {} +
    else
        find . -xdev -name "*$nl*" -prune -o -exec stat -f '%Xp %b 512 %m %d %i %l %N' {} +
    fi
else
    echo closed
fi
"#;

/// Removes `$name` in the directory `$parent` of `$root`. `$root` can be a link, but nothing below it.
///
/// It does not work as `root`: the permissions of a normal user protect the system and the other users of the host.
/// The removal starts only after the answer `safe`. If a check fails or writes nothing, there is no `safe`.
const REMOVE: &str = r#"
say() { echo "$1"; exit 1; }
# Succeeds if `$2` is `$1` or a directory above it. `-ef` compares the device and the inode, not the text.
above() {
    at=$1
    while [ -n "$at" ] && [ ! "$at" -ef "$2" ]; do at=${at%/*}; done
    [ -n "$at" ]
}
examine() {
    [ / -ef /. ] || say unknown
    case $HOME in (/*) ;; (*) say unknown ;; esac
    for keys in "$HOME" "$HOME/.ssh" "$HOME/.gnupg" "$HOME/Library/Keychains"; do
        there=$(cd -P -- "$keys" && printf '%s\n' "$PWD")
        # A directory of `root` in the home directory is closed, but it is not a link. Its parent gives the same protection.
        if [ -z "$there" ] && [ ! -L "$keys" ]; then there=$(cd -P -- "${keys%/*}/" && printf '%s\n' "$PWD"); fi
        [ -n "$there" ] || [ ! -d "$keys" ] || say unknown
        if above "$keys" "$path" || above "$there" "$path"; then say protected; fi
        if [ "$keys" != "$HOME" ] && above "$real" "$keys"; then say protected; fi
        # `-ef` follows a link, and its target can be missing.
        if [ "${keys##*/}" = "$name" ] && [ "${keys%/*}/" -ef "$real" ]; then say protected; fi
    done
    option=-f fields='%d %Xp %i %m'
    if stat -c %f / >/dev/null; then option=-c fields='%d %f %i %Y'; fi
    set -- $(stat $option "$fields" . "./$name")
    case $#,$6 in (8,4???) now=dir ;; (8,????) now=file ;; (*) say unknown ;; esac
    [ $now = "$kind" ] || say changed
    # A Btrfs subvolume is not in the list of volumes. `find` also writes the directory where a different device starts.
    # It comes before the list, because it can mount an NFS directory that the server has on a different disk.
    list=$({ find "./$name" -xdev -type d -exec stat $option %d {} + && echo end; } | sort -u)
    case $kind,$list in (file,end|dir,"$1${nl}end") ;; (*[0-9]*end) say volume ;; (*) say unknown ;; esac
    case $(uname -s) in
        (Linux)
            # FAT, exFAT and FUSE can give a new inode to the same item.
            case $(stat -f -c %t .) in (4d44|2011bab0|65735546) now=time ;; esac
            # The kernel writes a backslash, a space and a tab as octal numbers.
            list=$nl$(cut -d ' ' -f 2 /proc/self/mounts && printf '\nend')
            code=$(printf '%s\n' "$path" | sed 's/\\/\\134/g; s/ /\\040/g; s/[[:blank:]]/\\011/g')
            case $code in (*"$nl"*) say unknown ;; (/*) ;; (*) say unknown ;; esac
            case $list in
                (*"$nl$code$nl"*|*"$nl$code/"*) say volume ;;
                (*"$nl/$nl"*"${nl}end") ;;
                (*) say unknown ;;
            esac ;;
        ('') say unknown ;;
    esac
    [ "$(disk)" = "$volume" ] || say changed
    case $now,$7,$8 in (dir,"$inode",*|file,"$inode","$modified"|time,*,"$modified") ;; (*) say changed ;; esac
}
# The `rm` of BusyBox cannot stay on one file system. Then `find -xdev` removes the files, and after them the directories.
delete() {
    if [ -n "$one" ]; then
        rm -rf $one -- "./$name"
    else
        find "./$name" -xdev ! -type d -exec rm -f {} + && find "./$name" -xdev -depth -type d -exec rmdir {} +
    fi
}
# Go makes directories that their owner cannot write. `-xdev` also visits the top of a different file system, so only the
# directories of this device change.
unlock() {
    here=$(stat -c %d . 2>/dev/null || stat -f %d .) || return
    find "./$name" -xdev -type d ! -perm -200 -exec sh -c '
        for dir do
            [ "$(stat -c %d -- "$dir" 2>/dev/null || stat -f %d -- "$dir")" = "$0" ] && chmod u+w -- "$dir"
        done' "$here" {} +
}
check() {
    case $(id -u) in (0) echo root; return ;; (''|*[!0-9]*) echo unknown; return ;; esac
    nl='
'
    cd -P -- "$root" && top=${PWD#/System/Volumes/Data} && cd -P -- "./$parent" && real=$PWD || { echo missing; return; }
    below=${real#/System/Volumes/Data}
    [ "${below%/}" = "${top%/}${parent:+/$parent}" ] || { echo changed; return; }
    [ -e "./$name" ] || [ -L "./$name" ] || { echo missing; return; }
    path=${real%/}/$name
    # A dead network disk can stop a check. `head` does not wait for the jobs. `exec` closes the error pipe of SSH in them.
    answer=$( (exec 2>/dev/null; { examine && echo safe; } & { sleep 300; echo late; } &) | head -n 1)
    [ "$answer" = safe ] || { echo "${answer:-unknown}"; return; }
    for one in --one-file-system -x ''; do rm -f $one 2>/dev/null && break; done
    delete || { unlock; delete; }
    if [ -e "./$name" ] || [ -L "./$name" ]; then echo exists; else echo removed; fi
}
check
"#;

impl Host {
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let word = |s: &str| {
            !s.is_empty() && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        let is_ipv6 = |s: &str| s.parse::<Ipv6Addr>().is_ok();
        let url = text.strip_prefix("ssh://");
        let address = url.map_or(text, |u| u.strip_suffix('/').unwrap_or(u));
        let (user, host) = address.split_once('@').map_or((None, address), |(u, h)| (Some(u), h));
        let host_is_valid = if url.is_none() {
            word(host) || is_ipv6(host)
        } else {
            let (name, port) = match host.rsplit_once(':') {
                Some((name, port)) if !port.ends_with(']') => (name, Some(port)),
                _ => (host, None),
            };
            let ipv6 = name.strip_prefix('[').and_then(|n| n.strip_suffix(']'));
            let port = port.is_none_or(|p| !p.starts_with('+') && p.parse::<u16>().is_ok_and(|p| p > 0));
            port && (word(name) || ipv6.is_some_and(is_ipv6))
        };
        if text.len() <= 255 && user.is_none_or(word) && host_is_valid {
            Ok(Self(text.into()))
        } else {
            Err("Write a host name, user@host or ssh://user@host:port.".into())
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// `config` is only for the tests.
fn ssh(host: &Host, config: Option<&Path>) -> Command {
    let mut command = Command::new("/usr/bin/ssh");
    if let Some(config) = config {
        command.arg("-F").arg(config);
    }
    for option in OPTIONS {
        command.args(["-o", option]);
    }
    command.args(["--", &host.0, "sh -s"]);
    command
}

/// One argument for a POSIX shell.
fn quote(text: &[u8]) -> Vec<u8> {
    let mut quoted = vec![b'\''];
    for &byte in text {
        if byte == b'\'' { quoted.extend(br"'\''") } else { quoted.push(byte) }
    }
    quoted.push(b'\'');
    quoted
}

/// Text from the host, without control characters and without invisible characters, and with a maximum length.
fn clean(text: &[u8]) -> String {
    clean_to(text, 500)
}

fn clean_to(text: &[u8], length: usize) -> String {
    let invisible = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}');
    let text: String = String::from_utf8_lossy(text)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|&c| !invisible(c))
        .take(length)
        .collect();
    text.trim().into()
}

fn invalid(text: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

/// Records a connection to a host. `item` is the path on the host.
fn record<T>(event: &str, host: &Host, item: &Path, result: io::Result<T>) -> io::Result<T> {
    let target = format!("{}:{}", host.as_str(), clean_to(item.as_os_str().as_bytes(), 4096));
    let Err(error) = &result else {
        crate::log::event(event, &target, "ok", "");
        return result;
    };
    record_key(host, error);
    let outcome = match error.kind() {
        io::ErrorKind::PermissionDenied => "refused",
        io::ErrorKind::Interrupted => "canceled",
        _ => "error",
    };
    crate::log::event(event, &target, outcome, &error.to_string());
    result
}

/// A changed host key is a security event.
fn record_key(host: &Host, error: &io::Error) {
    let text = error.to_string();
    if text == KEY_CHANGED {
        crate::log::event("ssh_host_key_changed", host.as_str(), "refused", &text);
    }
}

const KEY_CHANGED: &str = "The key of this host changed. A different computer can be in its place. Make sure that the host is correct before you connect again.";

/// Why `ssh` did not start the script.
fn connection_error(stderr: &str) -> io::Error {
    let known = [
        ("IDENTIFICATION HAS CHANGED", KEY_CHANGED),
        (
            "ost key verification failed",
            "The key of this host is not known. Connect one time with ssh in Terminal, then try again.",
        ),
        ("Permission denied (", "The host did not accept an SSH key. Add your public key to the host, then try again."),
        (
            "Too many authentication failures",
            "The host did not accept an SSH key. Add your public key to the host, then try again.",
        ),
        ("Could not resolve hostname", "The app could not find this host."),
        ("Connection refused", "The host did not accept the connection. Make sure that SSH is active on the host."),
        ("connect to host", "The host did not answer."),
    ];
    match known.iter().find(|(sign, _)| stderr.contains(sign)) {
        Some((_, text)) => io::Error::new(io::ErrorKind::NotConnected, *text),
        // The host can start the task, and the answer is lost. So nobody knows the result.
        None if stderr.is_empty() => io::Error::new(io::ErrorKind::ConnectionAborted, "The host did not answer."),
        None => io::Error::new(io::ErrorKind::ConnectionAborted, stderr),
    }
}

/// Reads one line, or a part of a line that is too long. The result is empty at the end.
fn read_line(reader: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<()> {
    line.clear();
    reader.take(MAX_LINE).read_until(b'\n', line).map(drop)
}

/// Tells if the process ended, but keeps its process ID until `wait`.
fn has_ended(child: &Child) -> bool {
    // SAFETY: `siginfo_t` is plain data, and the pointer is valid during the call.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        libc::waitid(libc::P_PID, child.id(), &mut info, flags) != 0 || info.si_pid != 0
    }
}

/// Runs a script and gives each line of its output to `line`. Returns the error text of a script that came to its end.
fn run(
    mut command: Command,
    script: &[u8],
    progress: &Progress,
    limit: Duration,
    mut line: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<String> {
    // The shell runs the group only after it has all its text: a lost connection cannot cut a command.
    let mut input =
        b"{ exec </dev/null; LC_ALL=C; PATH=$PATH:/bin:/usr/bin:/sbin:/usr/sbin; export LC_ALL PATH\nprintf '\\n%s\\n' '".to_vec();
    input.extend([START, b"'\n", script, b"\nprintf '%s\\n' '", END, b"'\n}\n"].concat());

    let start = Instant::now();
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    let mut child = command.spawn()?;
    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let (Some(mut stdin), Some(stdout), Some(stderr)) = pipes else { unreachable!("the three pipes exist") };
    let done = AtomicBool::new(false);
    let (mut started, mut ended) = (false, false);

    let (result, stderr) = thread::scope(|scope| {
        // If the host closes the connection, the other threads find the cause.
        scope.spawn(move || stdin.write_all(&input));
        let errors = scope.spawn(move || {
            let (mut reader, mut part, mut text) = (BufReader::new(stderr), Vec::new(), Vec::new());
            while read_line(&mut reader, &mut part).is_ok() && !part.is_empty() {
                let message = String::from_utf8_lossy(&part);
                if message.contains("ermission denied") || message.contains("not permitted") {
                    progress.denied.fetch_add(1, Relaxed);
                }
                if text.len() < 4096 {
                    text.extend_from_slice(&part);
                }
            }
            clean(&text)
        });
        scope.spawn(|| {
            let mut last = None;
            while !has_ended(&child) {
                let now = Instant::now();
                // After the end of the output, `ssh` gets a short time to send the last errors.
                let late = done.load(Relaxed) && now - *last.get_or_insert(now) > Duration::from_secs(2);
                if late || progress.cancel.load(Relaxed) || start.elapsed() > limit {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            // The group also contains a ProxyCommand, which can keep the pipes open.
            // SAFETY: `kill` has no memory conditions. Nobody waited for the child, so no other group can have its ID.
            unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
            let _ = child.wait();
        });
        let read = || -> io::Result<()> {
            let (mut reader, mut text) = (BufReader::with_capacity(1 << 16, stdout), Vec::new());
            while !ended {
                read_line(&mut reader, &mut text)?;
                if text.is_empty() {
                    break;
                }
                if text.pop() != Some(b'\n') {
                    return Err(invalid("The answer of the host is not valid."));
                }
                match text.as_slice() {
                    START => started = true,
                    END => ended = true,
                    text if started => line(text)?,
                    // A startup file of the host can write text before the script starts.
                    _ => (),
                }
            }
            Ok(())
        };
        let result = read();
        done.store(true, Relaxed);
        (result, errors.join().unwrap_or_default())
    });

    if progress.cancel.load(Relaxed) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    result?;
    match (started, ended) {
        (_, true) => Ok(stderr),
        _ if start.elapsed() > limit => Err(io::Error::new(io::ErrorKind::TimedOut, "The host did not answer.")),
        (true, _) => {
            let text = "The connection to the host stopped before the end of the task.";
            Err(io::Error::new(io::ErrorKind::ConnectionAborted, text))
        }
        (false, _) => Err(connection_error(&stderr)),
    }
}

/// Makes sure that the script can use this path.
fn check_path(path: &Path) -> io::Result<()> {
    let plain = path.components().all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    let bytes = path.as_os_str().as_bytes();
    if plain && path.is_absolute() && bytes.len() <= 4096 && !bytes.iter().any(|b| b"\0\n".contains(b)) {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidInput, "The app cannot use this path on the host."))
    }
}

pub fn volumes(host: &Host) -> io::Result<Vec<Volume>> {
    record("ssh_volumes", host, Path::new("/"), volumes_with(ssh(host, None)))
}

fn volumes_with(command: Command) -> io::Result<Vec<Volume>> {
    let (mut list, mut failed) = (Vec::new(), false);
    let stderr = run(command, b"df -kP || echo failed", &Progress::default(), Duration::from_secs(30), |line| {
        failed |= line == b"failed";
        if list.len() < 256 {
            // A different text is the path of a different directory.
            list.extend(str::from_utf8(line).ok().and_then(parse_volume));
        }
        Ok(())
    })?;
    // `df` also fails if it cannot read one of the disks.
    if failed && list.is_empty() {
        return Err(io::Error::other(format!("The host could not list its disks. {stderr}")));
    }
    Ok(list)
}

/// A line of `df -kP`: device, size, used, available, percentage, mount point. The device can contain spaces.
fn parse_volume(line: &str) -> Option<Volume> {
    let (before, path) = line.match_indices("% ").find_map(|(i, _)| {
        let path = line[i + 2..].trim_start();
        path.starts_with('/').then_some((&line[..i], path))
    })?;
    let mut fields = before.split_whitespace().rev().skip(1);
    let mut number = || fields.next()?.parse::<u64>().ok();
    let (free, _used, total) = (number().unwrap_or(0), number()?, number()?);
    let device = fields.last()?;

    let memory = ["tmpfs", "devtmpfs", "udev", "shm", "none", "ramfs", "devfs", "efivarfs", "map"];
    let below = |dirs: &[&str]| dirs.iter().any(|d| Path::new(path).starts_with(d));
    let pseudo = memory.contains(&device)
        || (device == "overlay" && path != "/")
        || (below(&["/dev", "/etc", "/proc", "/run", "/snap", "/sys", "/System/Volumes"])
            && !below(&["/run/media", "/System/Volumes/Data"]));
    if pseudo || total == 0 || path.contains(|c: char| c.is_control()) || check_path(Path::new(path)).is_err() {
        return None;
    }
    let bytes = |kilobytes: u64| kilobytes.saturating_mul(1024);
    Some(Volume {
        name: clean(path.as_bytes()),
        path: path.into(),
        total: bytes(total),
        free: bytes(free),
        kind: Kind::Remote,
    })
}

pub fn scan(host: &Host, root: &Path, progress: &Progress) -> io::Result<Tree> {
    // The interface records the result of each scan.
    scan_with(ssh(host, None), root, progress).inspect_err(|e| record_key(host, e))
}

fn scan_with(command: Command, root: &Path, progress: &Progress) -> io::Result<Tree> {
    check_path(root)?;
    let mut builder = Builder::new(root);
    let script =
        [b"root=", quote(root.as_os_str().as_bytes()).as_slice(), VOLUME_ID.as_bytes(), SCAN.as_bytes()].concat();
    let stderr = run(command, &script, progress, Duration::MAX, |line| builder.add(line, progress))?;
    if builder.device.is_none() {
        return Err(io::Error::other(format!("The host could not list the files. {stderr}")));
    }
    builder.tree.finish();
    Ok(builder.tree)
}

/// Makes a tree from the lines of `SCAN`.
struct Builder {
    tree: Tree,
    /// The current directory and its parents. `find` writes the content of a directory immediately after it.
    parents: Vec<(Vec<u8>, NodeId)>,
    /// The device of the root, which is the first line.
    device: Option<u64>,
    bytes: u64,
    memory: usize,
}

impl Builder {
    fn new(root: &Path) -> Self {
        let parents = vec![(b".".to_vec(), Tree::ROOT)];
        Self { tree: Tree::new(root), parents, device: None, bytes: 0, memory: 0 }
    }

    fn add(&mut self, line: &[u8], progress: &Progress) -> io::Result<()> {
        if line == b"closed" {
            return Err(io::Error::other("The app could not open this directory on the host."));
        }
        if let Some(disk) = line.strip_prefix(b"disk ") {
            // If a command failed, a part is empty. Then a removal refuses all items.
            let is_part =
                |part: &[u8]| !part.is_empty() && part.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-');
            if disk.len() <= 64 && disk.split(|&b| b == b':').all(is_part) {
                self.tree.volume = String::from_utf8_lossy(disk).into_owned();
            }
            return Ok(());
        }
        if self.push(line, progress)?.is_none() {
            progress.denied.fetch_add(1, Relaxed);
        }
        Ok(())
    }

    /// Returns `None` if the line is not valid.
    fn push(&mut self, line: &[u8], progress: &Progress) -> io::Result<Option<()>> {
        let Some((entry, path)) = parse_entry(line) else { return Ok(None) };
        if path == b"." {
            self.device = Some(entry.device);
            return Ok(Some(()));
        }
        let Some(slash) = path.iter().rposition(|&b| b == b'/') else { return Ok(None) };
        let (parent, name) = (&path[..slash], &path[slash + 1..]);
        let Some(level) = self.parents.iter().rposition(|(p, _)| p == parent) else { return Ok(None) };
        if matches!(name, b"" | b"." | b"..") || name.contains(&0) {
            return Ok(None);
        }
        self.parents.truncate(level + 1);

        let is_dir = entry.mode & 0xf000 == 0x4000;
        // A file can be a bind mount from a different device, with the inode of an other file.
        let is_link = !is_dir && entry.links > 1 && self.device == Some(entry.device);
        self.memory += 80 + name.len() + if is_link { 40 } else { 0 };
        if self.memory > MAX_MEMORY {
            return Err(invalid("This directory has too many files. Select a smaller directory."));
        }
        let RemoteEntry { modified, inode, .. } = entry;
        let size = if is_link && self.tree.has_link(inode) { 0 } else { entry.size };
        self.bytes = self
            .bytes
            .checked_add(size)
            .filter(|&b| b <= i64::MAX as u64)
            .ok_or_else(|| invalid("The answer of the host is not valid."))?;
        let node = Entry { name: OsStr::from_bytes(name), size, modified, inode, is_dir };
        let id = self.tree.push(self.parents[level].1, &node);
        if is_link {
            self.tree.set_link(id);
        }
        if is_dir {
            self.parents.push((path.to_vec(), id));
        } else {
            progress.files.fetch_add(1, Relaxed);
        }
        progress.bytes.fetch_add(size, Relaxed);
        Ok(Some(()))
    }
}

struct RemoteEntry {
    mode: u32,
    size: u64,
    modified: i64,
    device: u64,
    inode: u64,
    links: u64,
}

fn parse_entry(line: &[u8]) -> Option<(RemoteEntry, &[u8])> {
    let mut fields = line.splitn(8, |&b| b == b' ');
    let mut text = || str::from_utf8(fields.next()?).ok();
    let mode = u32::from_str_radix(text()?, 16).ok()?;
    let size = text()?.parse::<u64>().ok()?.checked_mul(text()?.parse().ok()?)?;
    let modified = text()?.parse().ok()?;
    let device = text()?.parse().ok()?;
    let inode = text()?.parse().ok()?;
    let links = text()?.parse().ok()?;
    Some((RemoteEntry { mode, size, modified, device, inode, links }, fields.next()?))
}

pub fn remove(host: &Host, root: &Path, item: &Item, confirmed: Removal) -> io::Result<()> {
    remove_and_record(ssh(host, None), host, root, item, confirmed)
}

fn remove_and_record(command: Command, host: &Host, root: &Path, item: &Item, confirmed: Removal) -> io::Result<()> {
    let result = match confirmed {
        Removal::Permanent => {
            // If the app stops, the host continues. The log then still shows the removal.
            let path = clean_to(item.path.as_os_str().as_bytes(), 4096);
            crate::log::event("ssh_remove", &format!("{}:{path}", host.as_str()), "started", "");
            remove_with(command, root, item)
        }
        Removal::Trash => Err(refused("A host has no Trash. Confirm a permanent removal.")),
    };
    record("ssh_remove", host, &item.path, result)
}

fn remove_with(command: Command, root: &Path, item: &Item) -> io::Result<()> {
    check_path(root)?;
    check_path(&item.path)?;
    let below = item.path.strip_prefix(root).map_err(|_| refused(PROTECTED))?;
    let (Some(parent), Some(name)) = (below.parent(), below.file_name()) else {
        return Err(refused(PROTECTED));
    };
    if item.volume.is_empty() {
        return Err(refused(CHANGED));
    }
    // The components are without `.` and double slashes, so the script can compare the text.
    let parent: PathBuf = parent.components().collect();
    let mut script = Vec::new();
    let volume = OsStr::new(&item.volume);
    for (key, value) in [("root", root.as_os_str()), ("parent", parent.as_os_str()), ("name", name), ("volume", volume)]
    {
        script.extend([key.as_bytes(), b"=", &quote(value.as_bytes()), b"\n"].concat());
    }
    let kind = if item.is_dir { "dir" } else { "file" };
    script.extend(format!("kind={kind}\ninode={}\nmodified={}\n", item.inode, item.modified).into_bytes());
    script.extend([VOLUME_ID.as_bytes(), REMOVE.as_bytes()].concat());
    let mut answer = Vec::new();
    let stderr = run(command, &script, &Progress::default(), Duration::MAX, |line| {
        // The script writes one line. A host that writes more does not run the script.
        if !answer.is_empty() {
            return Err(invalid("The answer of the host is not valid."));
        }
        answer = line.to_vec();
        Ok(())
    })?;
    match answer.as_slice() {
        b"removed" => Ok(()),
        b"protected" => Err(refused(PROTECTED)),
        b"changed" => Err(refused(CHANGED)),
        b"volume" => Err(refused(VOLUME)),
        b"unknown" => Err(refused("The host could not examine this item.")),
        b"late" => Err(refused(
            "The host needed too much time to examine this item. A very large folder or a network disk can be the cause.",
        )),
        b"root" => Err(refused("Diskobra does not remove files as root over SSH. Connect as a normal user.")),
        b"missing" => Err(io::Error::new(io::ErrorKind::NotFound, "The host could not find this item.")),
        _ if stderr.contains("ermission denied") => {
            Err(io::Error::other("The SSH user does not have permission to remove all of this item."))
        }
        _ if stderr.contains("Read-only file system") => Err(io::Error::other("This volume is read-only.")),
        _ => Err(io::Error::other(format!("The host did not remove this item. {stderr}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::os::macos::fs::MetadataExt as _;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::{env, fs};

    /// A directory below $TMPDIR. `drop` removes it.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let path = env::temp_dir().join(format!("diskobra-remote-{name}-{}", std::process::id()));
            fs::create_dir_all(path.join("home")).unwrap();
            Self(path.canonicalize().unwrap())
        }

        fn file(&self, path: &str, content: &str) -> PathBuf {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            path
        }

        /// A local shell in the place of `ssh`, with its own home directory.
        fn shell(&self) -> Command {
            let mut command = Command::new("/bin/sh");
            command.arg("-s").env("HOME", self.0.join("home"));
            command
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::set_permissions(self.0.join("data/closed"), fs::Permissions::from_mode(0o700));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_a_connection_that_never_existed_is_a_certain_failure() {
        for text in [
            "ssh: connect to host pi port 22: Operation timed out",
            "ssh: connect to host pi port 22: Connection refused",
            "pi@pi: Permission denied (publickey).",
        ] {
            assert_eq!(connection_error(text).kind(), io::ErrorKind::NotConnected, "{text}");
        }
        for text in ["", "Timeout, server pi not responding.", "client_loop: send disconnect: Broken pipe"] {
            assert_eq!(connection_error(text).kind(), io::ErrorKind::ConnectionAborted, "{text}");
        }
    }

    #[test]
    fn accepts_only_plain_destinations() {
        for text in
            ["pi", "pi@raspberrypi.local", "10.0.0.2", "fe80::1", "ssh://pi@nas:2222", "ssh://[::1]:22/", " nas "]
        {
            assert!(Host::parse(text).is_ok(), "{text}");
        }
        for text in [
            "",
            "-oProxyCommand=id",
            "a -oProxyCommand=id",
            "a@-oProxyCommand=id",
            "-l@a",
            "@a",
            "a@",
            "a@b@c",
            "a;id",
            "$(id)",
            "`id`",
            "a\nb",
            "a\0",
            "%h",
            "host:22",
            "host/path",
            "ssh://",
            "ssh://-a",
            "ssh://a:0",
            "ssh://a:99999",
            "ssh://a:+22",
            "ssh://a/b",
            "ssh://[a]",
            "ssh://u:secret@a",
            "nás",
        ] {
            assert!(Host::parse(text).is_err(), "{text}");
        }
        assert!(Host::parse(&"a".repeat(300)).is_err());
    }

    #[test]
    fn keeps_only_real_volumes() {
        let path = |line: &str| parse_volume(line).map(|v| v.path.to_string_lossy().into_owned());
        let pi = parse_volume("/dev/root  100 40 60 40% /").unwrap();
        assert_eq!((pi.total, pi.free, pi.kind), (102_400, 61_440, Kind::Remote));
        assert_eq!(path("//user@nas/My Share 100 40 60 40% /mnt/My Disk").unwrap(), "/mnt/My Disk");
        assert_eq!(path("overlay 100 40 60 40% /").unwrap(), "/");
        for line in [
            "Filesystem 1024-blocks Used Available Capacity Mounted on",
            "tmpfs 100 0 100 0% /tmp",
            "overlay 100 40 60 40% /var/lib/docker/overlay2/x/merged",
            "map auto_home 0 0 0 100% /System/Volumes/Data/home",
            "/dev/disk1 100 40 60 40% /System/Volumes/VM",
            "/dev/a 100 40 60 40% relative",
            "/dev/a 100 40 60 40% /a/../b",
            "/dev/a 99999999999999999999999 40 60 40% /a",
            "% /",
            "",
        ] {
            assert_eq!(path(line), None, "{line}");
        }
    }

    #[test]
    fn gives_the_error_of_df_and_ignores_names_that_are_not_text() {
        let t = Temp::new("df");
        let volumes = |text: &str| {
            let df = t.file("bin/df", &format!("#!/bin/sh\n{text}\n"));
            fs::set_permissions(&df, fs::Permissions::from_mode(0o700)).unwrap();
            let mut command = t.shell();
            command.env("PATH", format!("{}:/usr/bin:/bin", t.0.join("bin").display()));
            volumes_with(command).map(|list| list.into_iter().map(|v| v.path).collect::<Vec<_>>())
        };
        let row = "echo '/dev/a 100 40 60 40% /a'";
        assert!(volumes("echo broken >&2; exit 1").unwrap_err().to_string().contains("broken"));
        // `df` also fails if it cannot read one of the disks.
        assert_eq!(volumes(&format!("{row}; exit 1")).unwrap(), [Path::new("/a")]);
        assert_eq!(volumes(&format!("printf '/dev/b 100 40 60 40%% /b\\377\\n'; {row}")).unwrap(), [Path::new("/a")]);
    }

    #[test]
    fn counts_a_file_with_more_names_one_time_on_each_device() {
        let progress = Progress::default();
        let mut b = Builder::new(Path::new("/r"));
        // The last file has the inode of the others, but it is on a different device.
        for line in
            ["41ed 8 512 5 1 1 2 .", "81a4 8 512 5 1 3 2 ./x", "81a4 8 512 5 1 3 2 ./y", "81a4 8 512 5 2 3 2 ./z"]
        {
            b.add(line.as_bytes(), &progress).unwrap();
        }
        b.tree.finish();
        assert_eq!(b.tree.size(Tree::ROOT), 2 * 8 * 512);
    }

    #[test]
    fn does_not_trust_the_lines_of_the_host() {
        let progress = Progress::default();
        let mut b = Builder::new(Path::new("/r"));
        let mut add = |line: &[u8]| b.add(line, &progress);
        add(b"41ed 8 512 5 1 1 2 .").unwrap();
        add(b"41ed 8 512 5 1 2 2 ./a dir").unwrap();
        add(b"81a4 8 512 -5 1 3 2 ./a dir/x").unwrap();
        add(b"81a4 8 512 5 1 3 2 ./a dir/y").unwrap();
        add(b"81a4 1 512 5 1 4 1 ./b\xff").unwrap();
        assert_eq!(progress.denied.load(Relaxed), 0);
        let wrong: [&[u8]; 12] = [
            b"",
            b"81a4 1 512 5 1 4 1",
            b"81a4 1 512 5 1 4 1 ",
            b"81a4 1 512 5 1 4 1 /etc/passwd",
            b"81a4 1 512 5 1 4 1 ..",
            b"81a4 1 512 5 1 4 1 ./..",
            b"81a4 1 512 5 1 4 1 ./../x",
            b"81a4 1 512 5 1 4 1 ./missing/x",
            b"81a4 1 512 5 1 4 1 ./a dir/../x",
            b"81a4 1 512 5 1 4 1 .//x",
            b"81a4 1 512 5 1 4 1 ./nul\0",
            b"81a4 18446744073709551615 512 5 1 4 1 ./x",
        ];
        for line in wrong {
            add(line).unwrap();
        }
        assert_eq!(progress.denied.load(Relaxed), wrong.len() as u64);
        assert!(add(b"81a4 9223372036854775807 1 5 1 4 1 ./x").is_err(), "the total is too large");
        b.tree.finish();
        assert_eq!((b.tree.size(Tree::ROOT), b.tree.files(Tree::ROOT)), (4096 + 4096 + 512, 3));
        assert_eq!(clean(b"a\x1b[31m\r\nb\xe2\x80\xaec"), "a [31m  bc");
    }

    #[test]
    fn stops_on_wrong_output_and_on_cancel() {
        let fake = |script: &str| {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", script]);
            command
        };
        let run = |script: &str, progress: &Progress, limit| run(fake(script), b"", progress, limit, |_| Ok(()));
        let (progress, long) = (Progress::default(), Duration::MAX);
        let text = |r: io::Result<String>| r.unwrap_err().to_string();
        assert!(text(run("head -c 99999999 /dev/zero", &progress, long)).contains("not valid"));
        assert!(text(run("echo 'Diskobra start'", &progress, long)).contains("before the end"));
        assert!(text(run("echo 'Host key verification failed.' >&2", &progress, long)).contains("in Terminal"));
        let start = Instant::now();
        assert!(text(run("sleep 60 & sleep 60", &progress, Duration::from_millis(100))).contains("did not answer"));
        thread::scope(|s| {
            s.spawn(|| {
                thread::sleep(Duration::from_millis(100));
                progress.cancel.store(true, Relaxed);
            });
            let error = run("sleep 60 & sleep 60", &progress, long).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        });
        assert!(start.elapsed() < Duration::from_secs(20));
    }

    /// The item that a scan finds now.
    fn item(path: &Path) -> Item {
        let m = fs::symlink_metadata(path).unwrap();
        Item { path: path.into(), inode: m.ino(), modified: m.mtime(), is_dir: m.is_dir(), volume: String::new() }
    }

    /// Removes an item. If it does not come from a scan, its volume is the volume of the root now.
    fn remove_with(command: Command, root: &Path, item: &Item) -> io::Result<()> {
        let mut item = item.clone();
        if item.volume.is_empty() {
            item.volume = volume_of(root);
        }
        super::remove_with(command, root, &item)
    }

    fn volume_of(root: &Path) -> String {
        fs::metadata(root).map(|m| format!("{}:{}", m.dev(), m.st_birthtime())).unwrap_or_default()
    }

    /// Scans and removes files with difficult names. `command` runs `sh -s`.
    fn exercise(t: &Temp, command: &dyn Fn() -> Command) {
        let names = ["plain", "with 'quotes' \"$(id)\" `id`", "-rf", "ñandú *", "back\\slash"];
        for name in names {
            t.file(&format!("data/dir/{name}"), &"x".repeat(5000));
        }
        t.file("data/new\nline/81a4 1 1 1 1 1 1 ./fake", "x");
        fs::hard_link(t.0.join("data/dir/plain"), t.0.join("data/hard")).unwrap();
        t.file("data/closed/x", "x");
        fs::set_permissions(t.0.join("data/closed"), fs::Permissions::from_mode(0o000)).unwrap();
        std::os::unix::fs::symlink(t.0.join("data"), t.0.join("link")).unwrap();

        let progress = Progress::default();
        let tree = scan_with(command(), &t.0.join("link"), &progress).unwrap();
        assert_eq!(tree.files(Tree::ROOT), 6);
        assert_eq!(progress.denied.load(Relaxed), 1);
        let size: u64 = tree.ids().filter(|&n| !tree.is_dir(n)).map(|n| tree.size(n)).sum();
        assert_eq!(size, 5 * 8192);
        for name in names {
            let node = tree.find(&t.0.join("link/dir").join(name)).unwrap();
            assert!(tree.modified(node) > 1_700_000_000);
            if name == "-rf" {
                // Through the firmlink of macOS.
                let data = Path::new("/System/Volumes/Data").join(t.0.strip_prefix("/").unwrap());
                let found = Item { path: data.join("data/dir/-rf"), volume: String::new(), ..tree.item(node) };
                remove_with(command(), &data, &found).unwrap();
                continue;
            }
            remove_with(command(), &t.0.join("link"), &tree.item(node)).unwrap();
        }
        assert_eq!(fs::read_dir(t.0.join("data/dir")).unwrap().count(), 0);
        let missing = Item { path: t.0.join("data/dir/plain"), ..item(&t.0.join("data/hard")) };
        assert_eq!(remove_with(command(), &t.0, &missing).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(
            remove_with(command(), &t.0, &item(&t.0.join("data/closed")))
                .unwrap_err()
                .to_string()
                .contains("could not examine")
        );
        let letters = t.file("data/ñÁ dir/ñÁ", "x");
        remove_with(command(), &t.0, &item(&letters)).unwrap();
        // Go makes directories that the owner cannot write. A link in them must not change the mode of its target.
        let outside = t.0.join("outside");
        fs::create_dir(&outside).unwrap();
        t.file("locked/with 'quote'/x", "x");
        std::os::unix::fs::symlink(&outside, t.0.join("locked/link")).unwrap();
        for path in ["locked/with 'quote'", "locked", "outside"] {
            fs::set_permissions(t.0.join(path), fs::Permissions::from_mode(0o555)).unwrap();
        }
        remove_with(command(), &t.0, &item(&t.0.join("locked"))).unwrap();
        assert!(!t.0.join("locked").exists());
        assert_eq!(fs::metadata(&outside).unwrap().mode() & 0o777, 0o555);
        // The link goes away, not the directory.
        remove_with(command(), &t.0, &item(&t.0.join("link"))).unwrap();
        assert!(t.0.join("data/dir").exists());
        remove_with(command(), &t.0, &item(&t.0.join("data/dir"))).unwrap();
        assert!(!t.0.join("data/dir").exists());
        assert!(scan_with(command(), &t.0.join("missing"), &progress).is_err());
        assert!(volumes_with(command()).unwrap().iter().any(|v| v.path == Path::new("/")));
    }

    #[test]
    fn works_with_the_local_shell() {
        let t = Temp::new("shell");
        exercise(&t, &|| t.shell());
    }

    #[test]
    fn refuses_an_item_that_changed_after_the_scan() {
        let t = Temp::new("changed");
        let changed = |item: &Item| {
            assert_eq!(remove_with(t.shell(), &t.0, item).unwrap_err().to_string(), CHANGED, "{item:?}");
        };
        // A middle directory becomes a link to other data.
        t.file("cache/sub/data/x", "x");
        let items = [item(&t.0.join("cache/sub/data")), item(&t.0.join("cache/sub/data/x"))];
        fs::rename(t.0.join("cache/sub"), t.0.join("backups")).unwrap();
        std::os::unix::fs::symlink(t.0.join("backups"), t.0.join("cache/sub")).unwrap();
        items.iter().for_each(changed);
        assert!(t.0.join("backups/data/x").exists());

        // The same name, but a different inode, time or type.
        let file = item(&t.file("file", "x"));
        let dir = item(&t.0.join("backups"));
        changed(&Item { inode: file.inode + 1, ..file.clone() });
        changed(&Item { modified: file.modified - 1, ..file.clone() });
        changed(&Item { is_dir: true, ..file.clone() });
        changed(&Item { inode: dir.inode + 1, ..dir.clone() });
        changed(&Item { is_dir: false, ..dir.clone() });
        assert!(file.path.exists() && dir.path.exists());

        // An item outside the root, and the root, are not items of the scan.
        assert!(remove_with(t.shell(), &t.0.join("cache"), &file).is_err());
        assert!(remove_with(t.shell(), &dir.path, &dir).is_err());
        remove_with(t.shell(), &t.0, &file).unwrap();
        remove_with(t.shell(), &t.0, &Item { modified: 0, ..dir }).unwrap();
        assert!(!t.0.join("file").exists() && !t.0.join("backups").exists());
        let host = Host::parse("invalid").unwrap();
        assert!(remove(&host, &t.0, &file, Removal::Trash).is_err());
    }

    /// A different disk can be at the same path after the scan.
    #[test]
    fn refuses_an_item_of_a_different_disk() {
        let t = Temp::new("disk");
        t.file("dir/x", "x");
        let tree = scan_with(t.shell(), &t.0, &Progress::default()).unwrap();
        let dir = tree.item(tree.find(&t.0.join("dir")).unwrap());
        let stat = t.file("bin/stat", "#!/bin/sh\n[ \"$2\" = %d:%B ] && echo 7:7 || exec /usr/bin/stat \"$@\"\n");
        fs::set_permissions(&stat, fs::Permissions::from_mode(0o700)).unwrap();
        let mut command = t.shell();
        command.env("PATH", format!("{}:/usr/bin:/bin", t.0.join("bin").display()));
        assert_eq!(super::remove_with(command, &t.0, &dir).unwrap_err().to_string(), CHANGED);
        // Without an identity, the app does not know the disk.
        let unknown = Item { volume: String::new(), ..dir.clone() };
        assert_eq!(super::remove_with(t.shell(), &t.0, &unknown).unwrap_err().to_string(), CHANGED);
        assert!(dir.path.exists());
        super::remove_with(t.shell(), &t.0, &dir).unwrap();
        assert!(!dir.path.exists());
    }

    /// A local shell is in the place of `ssh`, because `ssh` reads the configuration of the user.
    #[test]
    fn records_the_start_and_the_result() {
        let logs = crate::log::test_dir();
        let t = Temp::new("records");
        let host = Host::parse("test.invalid").unwrap();
        let volume = volume_of(&t.0);
        let file = Item { volume: volume.clone(), ..item(&t.file("recorded", "x")) };
        let remove = || remove_and_record(t.shell(), &host, &t.0, &file, Removal::Permanent);
        remove().unwrap();
        remove().unwrap_err();
        // The script cannot examine a closed directory. It refuses before it removes the other content.
        t.file("part/closed/x", "x");
        t.file("part/open", "x");
        fs::set_permissions(t.0.join("part/closed"), fs::Permissions::from_mode(0o000)).unwrap();
        let part = Item { volume, ..item(&t.0.join("part")) };
        let refused = remove_and_record(t.shell(), &host, &t.0, &part, Removal::Permanent).unwrap_err();
        fs::set_permissions(t.0.join("part/closed"), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(refused.to_string().contains("could not examine") && t.0.join("part/open").exists());
        // A partial removal is an error, not a refusal. This false `rm` removes only one file.
        let rm = t.file("bin/rm", "#!/bin/sh\n[ ! -e part/open ] || /bin/rm part/open\n");
        fs::set_permissions(&rm, fs::Permissions::from_mode(0o700)).unwrap();
        let mut command = t.shell();
        command.env("PATH", format!("{}:/usr/bin:/bin", t.0.join("bin").display()));
        remove_and_record(command, &host, &t.0, &part, Removal::Permanent).unwrap_err();
        assert!(part.path.exists() && !t.0.join("part/open").exists());
        let log = fs::read_to_string(logs.join("diskobra.jsonl")).unwrap();
        let target = format!("test.invalid:{}", t.0.display());
        let rows: Vec<_> = log.lines().filter(|l| l.contains(&target)).collect();
        let results = ["started", "ok", "started", "error", "started", "refused", "started", "error"];
        assert_eq!(rows.len(), results.len());
        for (row, result) in rows.iter().zip(results) {
            assert!(row.contains("ssh_remove") && row.contains(&format!("\"result\":\"{result}\"")), "{row}");
        }
    }

    /// A false `rm` records its arguments, so a defect in the guard cannot remove a file.
    #[test]
    fn refuses_protected_paths() {
        let t = Temp::new("guard");
        let record = t.0.join("record");
        let rm = t.file("bin/rm", &format!("#!/bin/sh\necho \"$@\" >> '{}'\n", record.display()));
        fs::set_permissions(&rm, fs::Permissions::from_mode(0o700)).unwrap();
        t.file("home/.ssh/authorized_keys", "x");
        t.file("home/a", "x");
        for path in ["home/.gnupg/x", "home/Library/Keychains/x", "home/Library/Caches/x"] {
            t.file(path, "x");
        }
        let remove = |path: &Path| {
            let mut command = t.shell();
            command.env("PATH", format!("{}:/usr/bin:/bin", t.0.join("bin").display()));
            let missing = Item { path: path.into(), inode: 1, modified: 1, is_dir: false, volume: String::new() };
            let found = if path.exists() { item(path) } else { missing };
            remove_with(command, path.parent().unwrap_or(path), &found)
        };
        let own = [
            "home",
            "home/.ssh",
            "home/.ssh/authorized_keys",
            "home/.gnupg/x",
            "home/Library",
            "home/Library/Keychains",
            "home/Library/Keychains/x",
            "",
        ]
        .map(|p| t.0.join(p));
        for path in &own {
            let error = remove(path).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{path:?}: {error}");
        }
        for path in ["relative", "/a/../b", "/a\nb"] {
            assert_eq!(remove(Path::new(path)).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        }
        assert!(!record.exists());
        // The false `rm` removes nothing, and the script finds this.
        assert!(remove(&t.0.join("home/a")).unwrap_err().to_string().contains("did not remove"));
        assert!(remove(&t.0.join("home/Library/Caches")).unwrap_err().to_string().contains("did not remove"));
        assert!(fs::read_to_string(&record).unwrap().contains("-- ./a"));
    }

    /// A false `stat`: each directory with a name that starts with `mnt` is on a different device.
    const OTHER_DEVICE: &str = r#"#!/bin/sh
        [ "$1 $2" = "-f %d" ] || exec /usr/bin/stat "$@"
        shift 2
        for file do
            case $file in (*/mnt*) echo 99 ;; (*) /usr/bin/stat -f %d "$file" ;; esac
        done
    "#;

    /// On a Mac, some paths have the prefix of the data volume.
    #[test]
    fn protects_volumes_and_homes_below_the_data_volume() {
        let t = Temp::new("data");
        let record = t.0.join("record");
        let programs =
            [("rm", format!("#!/bin/sh\necho \"$@\" >> '{}'\n", record.display())), ("stat", OTHER_DEVICE.into())];
        for (name, text) in programs {
            let path = t.file(&format!("bin/{name}"), &text);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        t.file("dir/mnt/x", "x");
        t.file("dir\ttab/mnt\ttab\\ /x", "x");
        t.file("free", "x");
        t.file("home/.ssh/config", "x");
        t.file("home/a", "x");
        let data = Path::new("/System/Volumes/Data");
        let remove = |path: &str| {
            let mut command = t.shell();
            command.env("PATH", format!("{}:/usr/bin:/bin", t.0.join("bin").display()));
            remove_with(command, data, &item(&data.join(t.0.strip_prefix("/").unwrap()).join(path))).unwrap_err()
        };
        assert_eq!(remove("dir").to_string(), VOLUME);
        assert_eq!(remove("dir\ttab").to_string(), VOLUME);
        assert_eq!(remove("dir/mnt").to_string(), VOLUME);
        assert_eq!(remove("dir\ttab/mnt\ttab\\ ").to_string(), VOLUME);
        // The file system can ignore the case. Then the text of the path is different, but the directory is the same.
        assert_eq!(remove("HOME").to_string(), PROTECTED);
        assert_eq!(remove("home/.SSH").to_string(), PROTECTED);
        for path in ["home", "home/.ssh", "home/.ssh/config"] {
            assert_eq!(remove(path).to_string(), PROTECTED, "{path}");
        }
        assert!(!record.exists());
        assert!(remove("free").to_string().contains("did not remove"));
        assert!(record.exists());
    }

    /// A check that gives nothing must never permit a removal.
    #[test]
    fn refuses_if_a_check_fails() {
        let t = Temp::new("fails");
        let record = t.0.join("record");
        let program = |dir: &str, name: &str, text: &str| {
            let path = t.file(&format!("{dir}/{name}"), &format!("#!/bin/sh\n{text}\n"));
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        };
        // As the `rm` of BusyBox, it has no option for the file system.
        let rm = format!("case $2 in (-x|--one*) exit 1 ;; esac; echo \"$@\" >> '{}'", record.display());
        let file = item(&t.file("dir/file", "x"));
        let dir = item(&t.0.join("dir"));
        let remove = |bin: &str, item: &Item| {
            let mut command = t.shell();
            command.env("PATH", format!("{}:/usr/bin:/bin", t.0.join(bin).display()));
            remove_with(command, &t.0, item).unwrap_err().to_string()
        };
        for name in ["find", "head", "sort", "stat", "uname"] {
            for text in ["exit 1", "exit 0", "kill -9 $$"] {
                let bin = format!("{name}-{text}").replace([' ', '$'], "");
                program(&bin, name, text);
                program(&bin, "rm", &rm);
                let error = remove(&bin, &dir);
                assert!(error.contains("could not examine"), "{name} {text}: {error}");
            }
        }
        // A Mac has no `/proc/self/mounts`, so the list is empty.
        program("linux", "uname", "echo Linux");
        program("linux", "rm", &rm);
        assert!(remove("linux", &dir).contains("could not examine"));
        for (bin, text, error) in [
            ("root", "echo 0", "as root over SSH"),
            ("nobody", "exit 1", "could not examine"),
            ("text", "echo root", "could not examine"),
        ] {
            program(bin, "id", text);
            program(bin, "rm", &rm);
            assert!(remove(bin, &dir).contains(error), "{text}");
        }
        // A check on a dead network disk does not end. The false `sleep` ends immediately.
        program("late", "stat", "/bin/sleep 60");
        program("late", "sleep", "");
        program("late", "rm", &rm);
        assert!(remove("late", &dir).contains("too much time"));
        // Without a home directory, the script does not know the keys.
        program("home", "rm", &rm);
        for home in ["", "relative"] {
            let mut command = t.shell();
            command.env("HOME", home).env("PATH", format!("{}:/usr/bin:/bin", t.0.join("home").display()));
            assert!(remove_with(command, &t.0, &dir).unwrap_err().to_string().contains("could not examine"));
        }
        assert!(!record.exists() && file.path.exists());
    }

    /// A link to a file or a missing link is also a part of the SSH access.
    #[test]
    fn protects_links_through_a_different_path() {
        let t = Temp::new("links");
        fs::create_dir_all(t.0.join("svc")).unwrap();
        std::os::unix::fs::symlink(t.0.join("missing"), t.0.join("svc/.ssh")).unwrap();
        std::os::unix::fs::symlink(t.0.join("svc"), t.0.join("account")).unwrap();
        let data = Path::new("/System/Volumes/Data").join(t.0.strip_prefix("/").unwrap());
        for (root, home) in [(&data, "svc"), (&t.0, "account"), (&data, "account")] {
            let mut command = t.shell();
            command.env("HOME", t.0.join(home));
            let error = remove_with(command, root, &item(&root.join("svc/.ssh"))).unwrap_err();
            assert_eq!(error.to_string(), PROTECTED, "{root:?} {home}");
        }
    }

    #[test]
    fn a_closed_key_directory_does_not_stop_other_removals() {
        let t = Temp::new("closed");
        let keys = t.0.join("home/.gnupg");
        fs::create_dir_all(&keys).unwrap();
        t.file("home/a", "x");
        fs::set_permissions(&keys, fs::Permissions::from_mode(0o000)).unwrap();
        let remove = |path: &str| remove_with(t.shell(), &t.0, &item(&t.0.join(path)));
        let results = [remove("home"), remove("home/.gnupg"), remove("home/a")];
        fs::set_permissions(&keys, fs::Permissions::from_mode(0o700)).unwrap();
        let errors = results.map(|r| r.err().map(|e| e.to_string()));
        assert_eq!(errors, [Some(PROTECTED.into()), Some(PROTECTED.into()), None]);

        // The real place of a closed link is not known.
        t.file("home/b", "x");
        fs::create_dir_all(t.0.join("closed/ssh")).unwrap();
        std::os::unix::fs::symlink(t.0.join("closed/ssh"), t.0.join("home/.ssh")).unwrap();
        fs::set_permissions(t.0.join("closed/ssh"), fs::Permissions::from_mode(0o000)).unwrap();
        let result = remove_with(t.shell(), &t.0, &item(&t.0.join("home/b")));
        fs::set_permissions(t.0.join("closed/ssh"), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(result.unwrap_err().to_string().contains("could not examine"));
    }

    #[test]
    fn protects_the_targets_of_linked_keys() {
        let t = Temp::new("keys");
        for (keys, target) in [(".ssh", "data/keys/ssh"), (".gnupg", "other/gnupg")] {
            t.file(&format!("{target}/x"), "x");
            std::os::unix::fs::symlink(t.0.join(target), t.0.join("home").join(keys)).unwrap();
        }
        for path in ["data", "data/keys", "data/keys/ssh", "data/keys/ssh/x", "other", "other/gnupg"] {
            let error = remove_with(t.shell(), &t.0, &item(&t.0.join(path))).unwrap_err();
            assert_eq!(error.to_string(), PROTECTED, "{path}");
        }
    }

    #[test]
    #[ignore = "slow: it makes and mounts a disk image"]
    fn does_not_remove_the_content_of_a_volume() {
        let t = Temp::new("volume");
        t.file("dir/a/x", "x");
        let (image, mount) = (t.0.join("disk.dmg"), t.0.join("dir/a/disk\t1"));
        fs::create_dir(&mount).unwrap();
        let hdiutil = |args: &[&str], path: &Path| {
            assert!(Command::new("/usr/bin/hdiutil").args(args).arg(path).status().unwrap().success());
        };
        hdiutil(&["create", "-quiet", "-size", "20m", "-fs", "APFS", "-volname", "DiskobraTest"], &image);
        hdiutil(&["attach", "-quiet", "-nobrowse", "-mountpoint", mount.to_str().unwrap()], &image);
        let kept = t.file("dir/a/disk\t1/kept/x", "x");
        let refused = remove_with(t.shell(), &t.0, &item(&mount)).map_err(|e| e.to_string());
        let around = remove_with(t.shell(), &t.0, &item(&t.0.join("dir"))).map_err(|e| e.to_string());
        let all_kept = kept.exists() && t.0.join("dir/a/x").exists();
        hdiutil(&["detach", "-quiet", "-force"], &mount);
        assert_eq!((refused.unwrap_err(), around.unwrap_err()), (VOLUME.into(), VOLUME.into()));
        assert!(all_kept);
    }

    struct Server(Child);

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A private SSH server with its own keys. It does not use `~/.ssh`.
    #[test]
    fn works_with_ssh() {
        let t = Temp::new("ssh");
        let file = |name: &str| t.0.join(name).display().to_string();
        for key in ["host", "user", "other"] {
            let mut keygen = Command::new("/usr/bin/ssh-keygen");
            assert!(
                keygen.args(["-q", "-t", "ed25519", "-N", "", "-C", "", "-f", &file(key)]).status().unwrap().success()
            );
        }
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let server = t.file(
            "sshd_config",
            &format!(
                "ListenAddress 127.0.0.1:{port}\nHostKey {}\nAuthorizedKeysFile {}\nStrictModes no\nUsePAM no\n\
                 PasswordAuthentication no\nKbdInteractiveAuthentication no\nPidFile none\nPermitUserRC no\n\
                 SetEnv HOME={home} ZDOTDIR={home}\n",
                file("host"),
                file("user.pub"),
                home = file("home"),
            ),
        );
        let public = fs::read_to_string(t.0.join("host.pub")).unwrap();
        t.file("known", &format!("[127.0.0.1]:{port} {public}"));
        let config = |name: &str, key: &str, known: &str| {
            let text = format!(
                "Host test\nHostName 127.0.0.1\nPort {port}\nIdentityFile {}\nIdentitiesOnly yes\nIdentityAgent none\n\
                 UserKnownHostsFile {}\nGlobalKnownHostsFile /dev/null\nRemoteCommand id\nRequestTTY force\n",
                file(key),
                file(known),
            );
            t.file(name, &text)
        };
        let mut sshd = Command::new("/usr/sbin/sshd");
        sshd.args(["-D", "-e", "-f"]).arg(&server).stderr(fs::File::create(t.0.join("sshd.log")).unwrap());
        let _server = Server(sshd.spawn().unwrap());
        let host = Host::parse("test").unwrap();
        let good = config("good", "user", "known");
        let ready = (0..50).any(|_| {
            thread::sleep(Duration::from_millis(100));
            volumes_with(ssh(&host, Some(&good))).is_ok()
        });
        assert!(ready, "{}", fs::read_to_string(t.0.join("sshd.log")).unwrap());

        exercise(&t, &|| ssh(&host, Some(&good)));
        let error = |config: PathBuf| volumes_with(ssh(&host, Some(&config))).unwrap_err().to_string();
        assert!(error(config("unknown", "user", "missing")).contains("key of this host is not known"));
        let text = fs::read_to_string(t.0.join("unknown")).unwrap();
        let open = t.file("open", &(text + "StrictHostKeyChecking no\nNoHostAuthenticationForLocalhost yes\n"));
        assert!(error(open).contains("key of this host is not known"));
        assert!(error(config("denied", "other", "known")).contains("did not accept an SSH key"));
        let other = fs::read_to_string(t.0.join("other.pub")).unwrap();
        t.file("changed", &format!("[127.0.0.1]:{port} {other}"));
        assert!(error(config("new", "user", "changed")).contains("key of this host changed"));
    }

    struct Container(String);

    impl Drop for Container {
        fn drop(&mut self) {
            let _ = Command::new("docker").args(["rm", "-f", "-v", &self.0]).output();
        }
    }

    /// GNU and BusyBox tools, and the guard with a real Linux system. It uses only images that are on the computer.
    #[test]
    #[ignore = "needs Docker and its images"]
    fn works_with_linux() {
        for (number, image) in ["debian:bookworm-slim", "postgres:16-alpine"].iter().enumerate() {
            let name = format!("diskobra-test-{}-{number}", std::process::id());
            let mut start = Command::new("docker");
            start.args(["run", "-d", "--rm", "--pull", "never", "--network", "none", "--tmpfs", "/data/my disk 7"]);
            start.args(["--tmpfs", "/data/tab\tdisk", "--tmpfs", "/data/up\t/back\\slash\\040 \u{c1}\t7"]);
            start.args(["--name", &name, "--entrypoint", "sleep", image, "600"]);
            let _container = Container(name.clone());
            assert!(start.output().unwrap().status.success(), "{image}");
            let shell = |user: &str, path: &str| {
                let mut command = Command::new("docker");
                command.args([
                    "exec",
                    "-i",
                    "-u",
                    user,
                    "-e",
                    "HOME=/home/pi",
                    "-e",
                    &format!("PATH={path}/usr/bin:/bin"),
                ]);
                command.args([&name, "sh", "-s"]);
                command
            };
            let (root, user) = (|| shell("0", ""), || shell("1234", ""));
            let disk = "/data/up\t/back\\slash\\040 \u{c1}\t7";
            let setup = b"mkdir -p /data/a/b '/data/new\nline' /home/pi/.ssh /home/pi/a /data/ro/sub /data/false
                echo x > \"/data/a/b/it's\"; ln /data/a/b/it* /data/hard; ln -s /etc /data/etc; echo x > /data/ro/sub/x
                for name in cut id sed stat uname; do
                    mkdir /data/false/$name; printf '#!/bin/sh\\n' > /data/false/$name/$name; chmod +x /data/false/$name/$name
                done
                ln -s /missing /home/pi/.gnupg; chown -R 1234 /data /home/pi; chmod 555 /data/ro /data/ro/sub";
            run(root(), setup, &Progress::default(), Duration::from_secs(20), |_| Ok(())).unwrap();

            let top = Path::new("/");
            let tree = scan_with(root(), top, &Progress::default()).unwrap();
            assert!(tree.files(Tree::ROOT) > 1000 && tree.find(Path::new("/data/a/b/it's")).is_some());
            assert!(volumes_with(user()).unwrap().iter().any(|v| v.path == top));
            let found = |path: &str| tree.item(tree.find(Path::new(path)).unwrap());
            let remove = |command, path: &str| remove_with(command, top, &found(path)).map_err(|e| e.to_string());

            assert!(remove(root(), "/data/a").unwrap_err().contains("as root over SSH"), "{image}");
            for program in ["cut", "id", "sed", "stat", "uname"] {
                let error = remove(shell("1234", &format!("/data/false/{program}:")), "/data/a").unwrap_err();
                assert!(error.contains("could not examine"), "{image} {program}: {error}");
            }
            for path in ["/data/my disk 7", "/data/tab\tdisk", "/data/up\t", disk, "/data"] {
                assert_eq!(remove(user(), path).unwrap_err(), VOLUME, "{image} {path}");
            }
            // A Btrfs subvolume has its own device, but it is not in the list of volumes. This false `cut` hides all volumes.
            let hide = b"mkdir /data/false/hide; printf '#!/bin/sh\\necho /\\n' > /data/false/hide/cut; chmod +x /data/false/hide/cut";
            run(root(), hide, &Progress::default(), Duration::from_secs(20), |_| Ok(())).unwrap();
            for path in ["/data/up\t", disk] {
                let error = remove(shell("1234", "/data/false/hide:"), path).unwrap_err();
                assert_eq!(error, VOLUME, "{image} {path}");
            }
            for path in ["/home", "/home/pi", "/home/pi/.ssh", "/home/pi/.gnupg"] {
                assert_eq!(remove(user(), path).unwrap_err(), PROTECTED, "{image} {path}");
            }
            let through_link = Item { path: "/data/etc/passwd".into(), ..found("/etc/passwd") };
            assert_eq!(remove_with(user(), top, &through_link).unwrap_err().to_string(), CHANGED);
            // The host protects the system.
            assert!(remove(user(), "/etc/passwd").unwrap_err().contains("permission"));
            for path in ["/data/a", "/data/etc", "/data/ro", "/home/pi/a"] {
                remove(user(), path).unwrap();
            }
            let tree = scan_with(root(), top, &Progress::default()).unwrap();
            let exists = |path: &str| tree.find(Path::new(path)).is_some();
            assert!(exists("/etc/passwd") && exists("/data/hard") && !exists("/data/a") && !exists("/data/ro"));

            // `unlock` changes only the directories of the item, not the top of a volume in it.
            let functions = REMOVE.trim_end().strip_suffix("check").unwrap();
            let setup =
                b"chmod 555 '/data/my disk 7'; mkdir -p /data/locked/sub; chmod 555 /data/locked/sub /data/locked\n";
            let script = [&setup[..], functions.as_bytes(), b"name=data\ncd / && unlock"];
            run(root(), &script.concat(), &Progress::default(), Duration::from_secs(20), |_| Ok(())).unwrap();
            let mut modes = Vec::new();
            let check = b"stat -c %a '/data/my disk 7' /data/locked /data/locked/sub";
            run(root(), check, &Progress::default(), Duration::from_secs(20), |l| {
                modes.push(String::from_utf8_lossy(l).into_owned());
                Ok(())
            })
            .unwrap();
            assert_eq!(modes, ["555", "755", "755"], "{image}");

            // `delete` without an option for one file system, as with BusyBox: a volume in the item keeps its content.
            let functions = REMOVE.trim_end().strip_suffix("check").unwrap();
            let script =
                [b"echo x > '/data/my disk 7/kept'\n", functions.as_bytes(), b"one=\nname=data\ncd / && delete"];
            run(root(), &script.concat(), &Progress::default(), Duration::from_secs(20), |_| Ok(())).unwrap();
            let mut lines = Vec::new();
            let check = b"ls -A /data; test -f '/data/my disk 7/kept' && echo kept";
            run(root(), check, &Progress::default(), Duration::from_secs(20), |l| {
                lines.push(l.to_vec());
                Ok(())
            })
            .unwrap();
            assert!(lines.contains(&b"kept".to_vec()) && !lines.contains(&b"hard".to_vec()), "{image}: {lines:?}");
        }
    }
}
