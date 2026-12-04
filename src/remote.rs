//! Scan and removal on an SSH host, with the `ssh` program of macOS.
//!
//! The app sends a POSIX script to `sh -s` on the host. Thus the login shell of the host has no effect on the quotes.
//! The host is not trusted: each line has a maximum length, and no path can be outside the selected directory.

use crate::remove::{CHANGED, PROTECTED, Removal, VOLUME, refused};
use crate::tree::Entry;
use crate::volumes::{Kind, Volume};
use crate::{Item, NodeId, Progress, Tree};
use std::collections::HashSet;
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

/// GNU and BusyBox have `stat -c`. BSD and macOS have `stat -f`.
/// The fields: mode, blocks, bytes in a block, modification time, device, inode, links, path.
const SCAN: &str = r#"
nl='
'
if cd -- "$root"; then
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
/// The removal starts only after the answer `safe`. Each check needs a positive result: if a command fails or writes
/// nothing, there is no `safe`. `delete` cannot leave the file system of the item.
/// The checks compare directories with `-ef` (device and inode), because a path can have more than one text.
const REMOVE: &str = r#"
say() { echo "$1"; exit 1; }
go() { cd -P -- "$1" && [ . -ef "$PWD" ]; }
is_item() {
    if [ -L "$path" ]; then
        [ "${1##*/}" = "$name" ] && [ "${1%/*}/" -ef "$real" ]
    else
        [ "$1" -ef "$path" ]
    fi
}
is_inside() {
    at=$real
    while [ -n "$at" ]; do
        [ "$at" -ef "$1" ] && return 0
        at=${at%/*}
    done
    return 1
}
# Refuses the item if it is the directory `$1` or contains it.
keep() {
    at=$1
    while [ -n "$at" ]; do
        if is_item "$at"; then say protected; fi
        at=${at%/*}
    done
    # The same for the real path.
    if [ "$2" != real ] && cd -P -- "$1"; then
        [ . -ef "$PWD" ] || say unknown
        keep "$PWD" real
    fi
}
# Refuses also the content of `$1`.
tree() {
    [ -e "$1" ] || [ -L "$1" ] || return 0
    keep "$1"
    if is_inside "$1"; then say protected; fi
}
home() {
    keep "$1"
    for keys in .ssh .gnupg Library/Keychains; do tree "$1/$keys"; done
}
places() (
    [ / -ef /. ] && [ ! / -ef /dev/null ] || say unknown
    homes=$(cut -d: -f6 /etc/passwd && echo end)
    case $homes in (*"$nl"end) ;; (*) say unknown ;; esac
    IFS=$nl
    set -f
    for line in $homes "$HOME"; do
        case ${line%/} in (/*) home "${line%/}" ;; esac
    done
    set +f
    # The entries of these directories are protected, and the keys in them. Do not list `/home`: on macOS, this can need
    # minutes.
    for line in / /System/Volumes/Data /private /home /Users /usr/home /usr/local /var /var/lib /var/services/homes \
        /mnt /media /run/media /Volumes /share /share/homes /volume[0-9]* /volume[0-9]*/homes; do
        keep "$line"
        near=$path
        while [ -n "$near" ]; do
            if [ "${near%/*}/" -ef "$line" ]; then home "$near"; fi
            near=${near%/*}
        done
    done
    for line in /bin /boot /dev /etc /lib /lib32 /lib64 /libexec /proc /sbin /sys /var/db /var/lib/dpkg /Library/Keychains \
        /System/Volumes/Data/System; do
        tree "$line"
    done
    for line in /usr/local /usr/home /run/media /System/Volumes/Data; do
        if is_inside "$line"; then exit 0; fi
    done
    for line in /usr /run /System; do tree "$line"; done
)
# On Linux, a bind mount can have the device of its parent, so only this list shows it. The kernel writes a backslash, a
# space and a tab as octal numbers.
mounts() {
    case $(uname -s) in (Linux) ;; (?*) return 0 ;; (*) say unknown ;; esac
    list=$nl$(cut -d ' ' -f 2 /proc/self/mounts && echo end)
    case $list in (*"${nl}end") ;; (*) say unknown ;; esac
    case $list in (*"$nl/$nl"*) ;; (*) say unknown ;; esac
    code=$(printf '%s\n' "$path" | sed 's/\\/\\134/g; s/ /\\040/g; s/[[:blank:]]/\\011/g')
    case $code in (*"$nl"*) say unknown ;; (/*) ;; (*) say unknown ;; esac
    case $list in (*"$nl$code$nl"*|*"$nl$code/"*) say volume ;; esac
}
# The item is as the scan found it, and it is not a volume.
same() {
    option=-f fields='%d %Xp %i %m'
    if stat -c %f / >/dev/null; then option=-c fields='%d %f %i %Y'; fi
    set -- $(stat $option "$fields" . "./$name")
    [ $# = 8 ] || say unknown
    case $6 in
        (4???) [ "$1" = "$5" ] || say volume; now=dir ;;
        (????) now=file ;;
        (*) say unknown ;;
    esac
    [ $now = "$kind" ] || say changed
    # FAT, exFAT and FUSE on Linux can give a new inode to the same item.
    if [ $option = -c ]; then
        case $(stat -f -c %t .) in (4d44|2011bab0|65735546) now=time ;; esac
    fi
    case $now in
        (dir) [ "$7" = "$inode" ] ;;
        (file) [ "$7 $8" = "$inode $modified" ] ;;
        (time) [ "$8" = "$modified" ] ;;
    esac || say changed
}
delete() {
    if rm -f --one-file-system 2>/dev/null; then
        rm -rf --one-file-system -- "./$name"
    elif rm -f -x 2>/dev/null; then
        rm -rfx -- "./$name"
    else
        # BusyBox does not have `-delete` in all builds. `rmdir -p` also removes the parents that are then empty.
        find "./$name" -xdev ! -type d -exec rm -f {} +
        find "./$name" -xdev -type d -exec rmdir -p {} + 2>/dev/null
    fi
}
# Go makes directories that their owner cannot write. `chmod` follows links, so the shell goes into each directory first
# and makes sure that it is there.
unlock() {
    find "./$name" -xdev -type d ! -perm -200 -exec sh -c '
        cd -P . && top=$PWD
        for dir do
            (cd -P -- "$dir" && [ "$PWD" = "${top%/}/${dir#./}" ] && [ . -ef "$PWD" ] && chmod u+w .)
        done
    ' sh {} + 2>/dev/null
}
check() {
    nl='
'
    go "$root" && top=${PWD#/System/Volumes/Data} && go "./$parent" && real=$PWD || { echo missing; return; }
    below=${real#/System/Volumes/Data}
    [ "${below%/}" = "${top%/}${parent:+/$parent}" ] || { echo changed; return; }
    [ -e "./$name" ] || [ -L "./$name" ] || { echo missing; return; }
    path=${real%/}/$name
    for prepare in : unlock; do
        $prepare
        # A dead network disk can stop a check. `head` ends after the first line, and does not wait for the jobs.
        # `exec` closes the error pipe of SSH in the jobs. If not, the connection stays open until their end.
        answer=$(
            (
                exec 2>/dev/null
                { places && mounts && same && echo safe || echo unknown; } &
                { sleep 15; echo late; } &
            ) | head -n 1
        )
        [ "$answer" = safe ] || { echo "${answer:-unknown}"; return; }
        delete
        [ -e "./$name" ] || [ -L "./$name" ] || { echo removed; return; }
    done
    echo exists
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
        ("timed out", "The host did not answer."),
    ];
    match known.iter().find(|(sign, _)| stderr.contains(sign)) {
        Some((_, text)) => io::Error::other(*text),
        None if stderr.is_empty() => io::Error::other("The host did not start the task."),
        None => io::Error::other(stderr),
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
        (true, _) => Err(io::Error::other("The connection to the host stopped before the end of the task.")),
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
    let mut list = Vec::new();
    run(command, b"df -kP", &Progress::default(), Duration::from_secs(30), |line| {
        if list.len() < 256 {
            list.extend(parse_volume(&String::from_utf8_lossy(line)));
        }
        Ok(())
    })?;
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
    let script = [b"root=", quote(root.as_os_str().as_bytes()).as_slice(), SCAN.as_bytes()].concat();
    let stderr = run(command, &script, progress, Duration::MAX, |line| builder.add(line, progress))?;
    if !builder.has_root {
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
    /// Device and inode of the files with more than one name.
    links: HashSet<(u64, u64)>,
    has_root: bool,
    bytes: u64,
    memory: usize,
}

impl Builder {
    fn new(root: &Path) -> Self {
        let parents = vec![(b".".to_vec(), Tree::ROOT)];
        Self { tree: Tree::new(root), parents, links: HashSet::new(), has_root: false, bytes: 0, memory: 0 }
    }

    fn add(&mut self, line: &[u8], progress: &Progress) -> io::Result<()> {
        if line == b"closed" {
            return Err(io::Error::other("The app could not open this directory on the host."));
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
            self.has_root = true;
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
        let is_link = !is_dir && entry.links > 1;
        let size = if is_link && !self.links.insert(entry.id) { 0 } else { entry.size };
        self.memory += 80 + name.len() + if is_link { 40 } else { 0 };
        if self.memory > MAX_MEMORY {
            return Err(invalid("This directory has too many files. Select a smaller directory."));
        }
        self.bytes = self
            .bytes
            .checked_add(size)
            .filter(|&b| b <= i64::MAX as u64)
            .ok_or_else(|| invalid("The answer of the host is not valid."))?;
        let node = Entry { name: OsStr::from_bytes(name), size, modified: entry.modified, inode: entry.id.1, is_dir };
        let id = self.tree.push(self.parents[level].1, &node);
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
    id: (u64, u64),
    links: u64,
}

fn parse_entry(line: &[u8]) -> Option<(RemoteEntry, &[u8])> {
    let mut fields = line.splitn(8, |&b| b == b' ');
    let mut text = || str::from_utf8(fields.next()?).ok();
    let mode = u32::from_str_radix(text()?, 16).ok()?;
    let size = text()?.parse::<u64>().ok()?.checked_mul(text()?.parse().ok()?)?;
    let modified = text()?.parse().ok()?;
    let id = (text()?.parse().ok()?, text()?.parse().ok()?);
    let links = text()?.parse().ok()?;
    Some((RemoteEntry { mode, size, modified, id, links }, fields.next()?))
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
    // The components are without `.` and double slashes, so the script can compare the text.
    let parent: PathBuf = parent.components().collect();
    let mut script = Vec::new();
    for (key, value) in [("root", root.as_os_str()), ("parent", parent.as_os_str()), ("name", name)] {
        script.extend([key.as_bytes(), b"=", &quote(value.as_bytes()), b"\n"].concat());
    }
    let kind = if item.is_dir { "dir" } else { "file" };
    script.extend(format!("kind={kind}\ninode={}\nmodified={}\n", item.inode, item.modified).into_bytes());
    script.extend(REMOVE.as_bytes());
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
        b"unknown" => Err(refused("The host does not have the functions to examine this item.")),
        b"late" => Err(refused("The host could not examine its home directories. A network disk can be the cause.")),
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
        Item { path: path.into(), inode: m.ino(), modified: m.mtime(), is_dir: m.is_dir() }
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
                let found = Item { path: data.join("data/dir/-rf"), ..tree.item(node) };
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
                .contains("permission")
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

    /// A local shell is in the place of `ssh`, because `ssh` reads the configuration of the user.
    #[test]
    fn records_the_start_and_the_result() {
        let logs = crate::log::test_dir();
        let t = Temp::new("records");
        let host = Host::parse("test.invalid").unwrap();
        let file = item(&t.file("recorded", "x"));
        let remove = || remove_and_record(t.shell(), &host, &t.0, &file, Removal::Permanent);
        remove().unwrap();
        remove().unwrap_err();
        let log = fs::read_to_string(logs.join("diskobra.jsonl")).unwrap();
        let target = format!("test.invalid:{}", file.path.display());
        let rows: Vec<_> = log.lines().filter(|l| l.contains(&target)).collect();
        assert_eq!(rows.len(), 4);
        for (row, result) in rows.iter().zip(["started", "ok", "started", "error"]) {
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
        std::os::unix::fs::symlink("/usr", t.0.join("link")).unwrap();
        for path in ["home/.gnupg/x", "home/Library/Keychains/x", "home/Library/Caches/x"] {
            t.file(path, "x");
        }
        let remove = |path: &Path| {
            let mut command = t.shell();
            command.env("PATH", format!("{}:/usr/bin:/bin", t.0.join("bin").display()));
            // The identity does not matter here: the guard comes first.
            let found = fs::symlink_metadata(path).map(|_| item(path)).unwrap_or(Item {
                path: path.into(),
                inode: 1,
                modified: 1,
                is_dir: false,
            });
            // `/etc` and other paths are links on macOS. Their parent is the root of the scan.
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
            "link/bin",
            "",
        ]
        .map(|p| t.0.join(p));
        let system =
            ["/", "/etc", "/etc/hosts", "/usr", "/usr/bin", "/bin", "/private", "/private/var", "/var/db", "/Users"];
        for path in own.iter().map(PathBuf::as_path).chain(system.map(Path::new)) {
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
        case "$2 $4" in
            ("%d %Xp %i %m ./mnt"*) /usr/bin/stat -f "$2" . && /usr/bin/stat -f "99 %Xp %i %m" "$4" ;;
            (*) exec /usr/bin/stat "$@" ;;
        esac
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

    /// The homes in `/etc/passwd` can go through links. A false `cut` gives the homes, and a false `rm` removes nothing.
    #[test]
    fn protects_the_physical_paths_of_homes() {
        let t = Temp::new("homes");
        let record = t.0.join("record");
        let program = |name: &str, text: &str| {
            let path = t.file(&format!("bin/{name}"), &format!("#!/bin/sh\n{text}\n"));
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        };
        program("rm", &format!("echo \"$@\" >> '{}'", record.display()));
        program("cut", &format!("echo relative; echo '{0}/link/bob'; echo '{0}/link/closed/'", t.0.display()));
        for path in ["data/homes/bob/.ssh/x", "data/homes/bob/a", "data/homes/closed/x", "data/keys/x", "data/free"] {
            t.file(path, "x");
        }
        std::os::unix::fs::symlink(t.0.join("data/homes"), t.0.join("link")).unwrap();
        std::os::unix::fs::symlink(t.0.join("data/keys"), t.0.join("data/homes/bob/.gnupg")).unwrap();
        let closed = t.0.join("data/homes/closed");
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        let remove = |path: &str| {
            let mut command = t.shell();
            command.env("PATH", format!("{}:/usr/bin:/bin", t.0.join("bin").display()));
            remove_with(command, &t.0, &item(&t.0.join(path))).unwrap_err().to_string()
        };
        let bob = ["data/homes/bob", "data/homes/bob/.ssh", "data/homes/bob/.ssh/x", "data/homes/bob/.gnupg"];
        let others = ["link", "data", "data/homes", "data/homes/closed", "data/keys", "data/keys/x"];
        for path in bob.iter().chain(&others) {
            assert_eq!(remove(path), PROTECTED, "{path}");
        }
        assert!(!record.exists());
        for path in ["data/free", "data/homes/bob/a"] {
            assert!(remove(path).contains("did not remove"), "{path}");
        }

        // A home on a dead network disk: the script refuses after some time. The false `sleep` ends immediately.
        fs::remove_file(&record).unwrap();
        program("cut", "/bin/sleep 60");
        program("sleep", "");
        let start = Instant::now();
        assert!(remove("data/free").contains("home directories"));
        assert!(start.elapsed() < Duration::from_secs(20) && !record.exists());
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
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
        for name in ["cut", "stat", "uname", "head"] {
            for text in ["exit 1", "exit 0", "kill -9 $$"] {
                let bin = format!("{name}-{text}").replace([' ', '$'], "");
                program(&bin, name, text);
                program(&bin, "rm", &rm);
                let error = remove(&bin, &dir);
                assert!(error.contains("does not have the functions"), "{name} {text}: {error}");
            }
        }
        // A Mac has no `/proc/self/mounts`, so the list is empty.
        program("linux", "uname", "echo Linux");
        program("linux", "rm", &rm);
        assert!(remove("linux", &dir).contains("does not have the functions"));
        assert!(!record.exists());
        // Without `find`, the script does not use a different removal.
        program("find", "find", "exit 1");
        program("find", "rm", &rm);
        assert!(remove("find", &dir).contains("did not remove"));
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

    /// The functions of the script, without the checks.
    fn delete_only(command: Command, dir: &str, name: &str) {
        let functions = REMOVE.trim_end().strip_suffix("\ncheck").unwrap();
        let script = format!("{functions}\ncd '{dir}' && name='{name}' && delete");
        run(command, script.as_bytes(), &Progress::default(), Duration::from_secs(60), |_| Ok(())).unwrap();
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
        delete_only(t.shell(), t.0.to_str().unwrap(), "dir");
        let (is_kept, is_removed) = (kept.exists(), !t.0.join("dir/a/x").exists());
        hdiutil(&["detach", "-quiet", "-force"], &mount);
        assert_eq!(refused.unwrap_err(), VOLUME);
        assert!(is_kept && is_removed);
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
            let shell = || {
                let mut command = Command::new("docker");
                command.args(["exec", "-i", &name, "sh", "-s"]);
                command
            };
            let mut lines = Vec::new();
            let setup = b"mkdir -p /data/a/b '/data/new\nline' /home/pi/.ssh /mnt/usb/x /srv/up; echo x > \"/data/a/b/it's\"
                ln /data/a/b/it* /data/hard; ln -s /etc /data/etc; echo pi:x:9:9::/srv/up/pi:/bin/sh >> /etc/passwd; find --version; echo ok";
            run(shell(), setup, &Progress::default(), Duration::from_secs(20), |l| {
                lines.push(l.to_vec());
                Ok(())
            })
            .unwrap();
            assert_eq!(lines.last().unwrap(), b"ok");

            let tree = scan_with(shell(), Path::new("/data"), &Progress::default()).unwrap();
            assert_eq!(tree.files(Tree::ROOT), 3, "{image}");
            assert!(tree.find(Path::new("/data/a/b/it's")).is_some());
            let root = Path::new("/");
            // Accounts that are not in /etc/passwd, and a list of volumes that is not complete.
            let setup = b"mkdir -p /var/lib/x/.ssh /var/x/.gnupg /data/false; ln -s /missing /var/lib/x/.gnupg
                for name in sed cut stat; do mkdir /data/false/$name; printf '#!/bin/sh\\n' > /data/false/$name/$name; chmod +x /data/false/$name/$name; done
                mkdir -p /data/deep/a/b/c /data/deep/d; echo x > /data/deep/a/b/c/x; echo x > /data/up\t/x";
            run(shell(), setup, &Progress::default(), Duration::from_secs(20), |_| Ok(())).unwrap();
            let tree = scan_with(shell(), root, &Progress::default()).unwrap();
            assert!(tree.files(Tree::ROOT) > 1000);
            let remove = |path: &str| {
                let missing = Item { path: path.into(), inode: 1, modified: 1, is_dir: false };
                remove_with(shell(), root, &tree.find(Path::new(path)).map_or(missing, |n| tree.item(n)))
            };
            assert!(volumes_with(shell()).unwrap().iter().any(|v| v.path == Path::new("/")));
            for path in [
                "/etc",
                "/usr/bin",
                "/bin",
                "/home",
                "/home/pi",
                "/root",
                "/root/.ssh",
                "/var",
                "/var/lib",
                "/var/lib/dpkg",
                "/mnt/usb",
                "/data",
                "/var/x/.gnupg",
                "/var/lib/x",
                "/var/lib/x/.ssh",
                "/var/lib/x/.gnupg",
                "/data/my disk 7",
                "/data/tab\tdisk",
                "/data/up\t",
                "/data/up\t/back\\slash\\040 \u{c1}\t7",
                "/srv/up",
                "/boot",
                "/proc/1",
                "/tmp",
            ] {
                let error = remove(path).unwrap_err();
                let refused = ["protected", "contains a volume", "could not find"];
                assert!(refused.iter().any(|r| error.to_string().contains(r)), "{image} {path}: {error}");
            }
            for program in ["sed", "cut", "stat"] {
                let mut command = Command::new("docker");
                let path = format!("PATH=/data/false/{program}:/usr/bin:/bin");
                command.args(["exec", "-i", "-e", &path, &name, "sh", "-s"]);
                let deep = tree.item(tree.find(Path::new("/data/deep")).unwrap());
                let error = remove_with(command, root, &deep).unwrap_err().to_string();
                assert!(error.contains("does not have the functions"), "{image} {program}: {error}");
            }
            remove("/data/deep").unwrap();
            // `delete` alone does not remove the content of a volume in the item.
            let list =
                |path: &str| scan_with(shell(), Path::new(path), &Progress::default()).unwrap().files(Tree::ROOT);
            let disk = "/data/up\t/back\\slash\\040 \u{c1}\t7";
            let script = format!("mkdir '{disk}/empty'; echo x > '{disk}/kept'");
            run(shell(), script.as_bytes(), &Progress::default(), Duration::from_secs(20), |_| Ok(())).unwrap();
            delete_only(shell(), "/data", "up\t");
            assert_eq!((list("/data/up\t"), list(disk)), (0, 1), "{image}");
            assert!(scan_with(shell(), &Path::new(disk).join("empty"), &Progress::default()).is_ok());
            assert_eq!(remove("/data/etc/passwd").unwrap_err().to_string(), CHANGED);
            for path in ["/data/a", "/data/etc", "/mnt/usb/x"] {
                remove(path).unwrap();
            }
            let check = b"[ -e /etc/passwd ] && [ ! -e /data/a ] && [ -e /data/hard ] && [ -d /root ] && echo ok";
            lines.clear();
            run(shell(), check, &Progress::default(), Duration::from_secs(20), |l| {
                lines.push(l.to_vec());
                Ok(())
            })
            .unwrap();
            assert_eq!(lines, [b"ok"]);

            // `/home` and `/var` can be links to a different disk. `eve` is not in /etc/passwd.
            let setup = b"mkdir -p /data/home/bob/.ssh /data/home/bob/a /data/home/eve/.ssh /data/people/ann/.ssh /data/people/\xc3\x81na/.ssh
                [ -d /var/lib/postgresql ] || { mv /var /data/var; ln -s /data/var /var; }; rm -r /home; ln -s /data/home /home; ln -s /data/people /people
                echo bob:x:8:8::/home/bob:/bin/sh >> /etc/passwd; echo ann:x:7:7::/people/ann:/bin/sh >> /etc/passwd
                echo ana:x:6:6::/people/\xc3\x81na:/bin/sh >> /etc/passwd";
            run(shell(), setup, &Progress::default(), Duration::from_secs(20), |_| Ok(())).unwrap();
            let tree = scan_with(shell(), root, &Progress::default()).unwrap();
            let remove = |path: &str| remove_with(shell(), root, &tree.item(tree.find(Path::new(path)).unwrap()));
            let paths = [
                "/data/home",
                "/data/home/bob",
                "/data/home/bob/.ssh",
                "/data/home/eve",
                "/data/home/eve/.ssh",
                "/data/people",
                "/data/people/ann",
                "/data/people/\u{c1}na",
                "/data/people/\u{c1}na/.ssh",
                "/data/people/ann/.ssh",
                "/data/var",
                "/data/var/lib",
                "/data/var/lib/misc",
            ];
            // The PostgreSQL image has a volume in `/var`.
            for path in paths.iter().filter(|p| number == 0 || !p.starts_with("/data/var")) {
                assert_eq!(remove(path).unwrap_err().to_string(), PROTECTED, "{image} {path}");
            }
            remove("/data/home/bob/a").unwrap();

            // `root` can write everywhere, so a different user removes a directory that its owner cannot write.
            let setup = b"mkdir -p /srv/user/ro/sub; echo x > /srv/user/ro/sub/x; chown -R 65534 /srv/user; chmod 555 /srv/user/ro /srv/user/ro/sub";
            run(shell(), setup, &Progress::default(), Duration::from_secs(20), |_| Ok(())).unwrap();
            let user = || {
                let mut command = Command::new("docker");
                command.args(["exec", "-i", "-u", "65534", &name, "sh", "-s"]);
                command
            };
            let tree = scan_with(user(), Path::new("/srv"), &Progress::default()).unwrap();
            remove_with(user(), Path::new("/srv"), &tree.item(tree.find(Path::new("/srv/user/ro")).unwrap())).unwrap();
        }
    }
}
