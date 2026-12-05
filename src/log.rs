//! A local JSON Lines log of the actions: `~/Library/Logs/Diskobra/diskobra.jsonl`.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// The directory of the log. A test of the interface must set it, because only the unit tests of this crate do not
/// write to the home directory.
pub static DIR: OnceLock<PathBuf> = OnceLock::new();

static FAILED: AtomicBool = AtomicBool::new(false);

/// Tells if the app could not write an event after its start. Then the log is not complete.
pub fn failed() -> bool {
    FAILED.load(Relaxed)
}

const MAX_BYTES: u64 = 5_000_000;

/// Records one event. `reason` is the cause of the result, or an empty text. The function `level` selects
/// the level from the result.
pub fn event(event: &str, target: &str, result: &str, reason: &str) {
    let default = || std::env::home_dir().filter(|_| !cfg!(test)).map(|h| h.join("Library/Logs/Diskobra"));
    let Some(dir) = DIR.get().cloned().or_else(default) else {
        FAILED.fetch_or(!cfg!(test), Relaxed);
        return;
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut line = format!("{{\"timestamp\":\"{}\"", utc(now.as_secs() as i64, now.subsec_millis()));
    for (key, value) in
        [("level", level(result)), ("event", event), ("target", target), ("result", result), ("reason", reason)]
    {
        line += &format!(",\"{key}\":\"{}\"", escape(value));
    }
    line += "}\n";
    write(&dir, &line);
}

/// A log failure must not stop the action of the user.
fn write(dir: &Path, line: &str) {
    if append(dir, line, MAX_BYTES).is_err() {
        FAILED.store(true, Relaxed);
    }
}

/// The log of the unit tests. The end of the test process removes it.
#[cfg(test)]
pub(crate) fn test_dir() -> &'static Path {
    extern "C" fn clean() {
        _ = fs::remove_dir_all(test_dir());
    }
    DIR.get_or_init(|| {
        // SAFETY: `clean` is a function without conditions.
        unsafe { libc::atexit(clean) };
        std::env::temp_dir().join(format!("diskobra-logs-{}", std::process::id()))
    })
}

fn level(result: &str) -> &'static str {
    if matches!(result, "ok" | "started" | "stopped" | "canceled") { "info" } else { "error" }
}

fn append(dir: &Path, line: &str, max_bytes: u64) -> io::Result<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let path = dir.join("diskobra.jsonl");
    if fs::symlink_metadata(&path).is_ok_and(|m| m.len() >= max_bytes) {
        fs::rename(&path, dir.join("diskobra.old.jsonl"))?;
    }
    let mut options = OpenOptions::new();
    options.append(true).create(true).mode(0o600).custom_flags(libc::O_NOFOLLOW);
    options.open(path)?.write_all(line.as_bytes())
}

/// RFC 3339.
fn utc(seconds: i64, millis: u32) -> String {
    // SAFETY: all bytes of this C structure can be zero, and the two pointers are valid during the call.
    let t = unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        libc::gmtime_r(&seconds, &mut t);
        t
    };
    let (year, month) = (t.tm_year + 1900, t.tm_mon + 1);
    format!("{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}.{millis:03}Z", t.tm_mday, t.tm_hour, t.tm_min, t.tm_sec)
}

/// The text between the quotes of a JSON string.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out += &format!("\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn formats_time_and_text() {
        assert_eq!(utc(0, 7), "1970-01-01T00:00:00.007Z");
        assert_eq!(utc(1_709_210_096, 0), "2024-02-29T12:34:56.000Z");
        assert_eq!(escape("a\"b\\c\n\u{1}\u{9f}ñ"), "a\\\"b\\\\c\\u000a\\u0001\\u009fñ");
    }

    #[test]
    fn a_stop_of_the_user_is_not_an_error() {
        assert_eq!(["ok", "stopped", "canceled"].map(level), ["info"; 3]);
        assert_eq!(["refused", "error", ""].map(level), ["error"; 3]);
    }

    #[test]
    fn remembers_a_failure() {
        assert!(!failed());
        write(Path::new("/dev/null/logs"), "x\n");
        assert!(failed());
    }

    #[test]
    fn appends_rotates_and_is_private() {
        let dir = std::env::temp_dir().join(format!("diskobra-log-{}", std::process::id()));
        _ = fs::remove_dir_all(&dir);
        for line in ["one\n", "two\n", "three\n"] {
            append(&dir, line, 8).unwrap();
        }
        assert_eq!(fs::read_to_string(dir.join("diskobra.old.jsonl")).unwrap(), "one\ntwo\n");
        let path = dir.join("diskobra.jsonl");
        assert_eq!(fs::read_to_string(&path).unwrap(), "three\n");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        fs::remove_dir_all(&dir).unwrap();
    }
}
