//! Text for the interface: safe file names, sizes and counts.

use std::ffi::OsStr;

/// A file name can contain characters that hide or reorder text. This function shows them as code points.
pub fn safe(name: impl AsRef<OsStr>) -> String {
    let mut out = String::new();
    for c in name.as_ref().to_string_lossy().chars() {
        let hidden = c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}');
        if hidden {
            out += &format!("<U+{:04X}>", c as u32);
        } else {
            out.push(c);
        }
    }
    out
}

/// The number and the unit, in decimal units as in the Finder.
pub fn size_parts(bytes: u64) -> (String, &'static str) {
    let value = bytes as f64;
    let (number, unit) = match bytes {
        0..1_000 => (bytes.to_string(), "B"),
        1_000..999_500 => (format!("{:.0}", value / 1e3), "KB"),
        999_500..999_950_000 => (format!("{:.1}", value / 1e6), "MB"),
        999_950_000..999_995_000_000 => (format!("{:.2}", value / 1e9), "GB"),
        _ => (format!("{:.2}", value / 1e12), "TB"),
    };
    let round = number.trim_end_matches('0').strip_suffix('.');
    (round.unwrap_or(&number).to_owned(), unit)
}

pub fn size(bytes: u64) -> String {
    let (number, unit) = size_parts(bytes);
    format!("{number} {unit}")
}

/// 1234567 → "1,234,567"
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_hidden_characters() {
        assert_eq!(safe("bill\u{202e}fdp.exe"), "bill<U+202E>fdp.exe");
        assert_eq!(safe("a\nb\u{200b}"), "a<U+000A>b<U+200B>");
        assert_eq!(safe("Año 日本.txt"), "Año 日本.txt");
    }

    #[test]
    fn uses_decimal_units() {
        let sizes =
            [0, 999, 1_000, 999_499, 1_500_000, 999_950_000, 12_345_000_000, 494_000_000_000, 2_500_000_000_000];
        let texts = sizes.map(size);
        assert_eq!(texts, ["0 B", "999 B", "1 KB", "999 KB", "1.5 MB", "1 GB", "12.35 GB", "494 GB", "2.50 TB"]);
        assert_eq!(["7", "1,000", "1,234,567"], [7, 1000, 1_234_567].map(count));
    }
}
