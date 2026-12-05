//! Translation of the interface text. The English text is the key, and also the fallback.
//!
//! To add a language: make `src/i18n/es.rs` with a `TEXTS` table, declare `mod es;` here,
//! and add `("es", es::TEXTS)` to `LANGUAGES`. The app then follows the language of macOS.

use objc2_foundation::NSLocale;
use std::collections::HashMap;
use std::sync::LazyLock;

/// Pairs of the English text and its translation.
type Texts = &'static [(&'static str, &'static str)];

const LANGUAGES: &[(&str, Texts)] = &[];

/// Translates a constant text. Put values in after the translation: `t("{n} items").replace("{n}", &n)`.
pub fn t(text: &str) -> &str {
    static TEXTS: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
        let preferred: Vec<String> = NSLocale::preferredLanguages().iter().map(|l| l.to_string()).collect();
        choose(&preferred, LANGUAGES).iter().copied().collect()
    });
    TEXTS.get(text).copied().unwrap_or(text)
}

/// The texts of the first preferred language that the app has. English needs no texts.
fn choose(preferred: &[String], languages: &[(&str, Texts)]) -> Texts {
    let speaks = |tag: &str, code: &str| tag.strip_prefix(code).is_some_and(|r| r.is_empty() || r.starts_with('-'));
    preferred
        .iter()
        .find_map(|tag| {
            if speaks(tag, "en") {
                return Some(&[][..]);
            }
            languages.iter().find(|(code, _)| speaks(tag, code)).map(|&(_, texts)| texts)
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_preferred_languages() {
        const ES: Texts = &[("Remove", "Eliminar")];
        let languages = &[("es", ES)];
        let choose = |tags: &[&str]| choose(&tags.iter().map(|t| t.to_string()).collect::<Vec<_>>(), languages);
        assert_eq!(choose(&["fr-FR", "es-AR", "en-US"]), ES);
        assert!(choose(&["en-GB", "es-ES"]).is_empty());
        assert!(choose(&["est-EE"]).is_empty());
        assert_eq!(t("Text without a translation"), "Text without a translation");
    }
}
