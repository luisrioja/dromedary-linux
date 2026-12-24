//! Translations. The Spanish text is the key; the rest are in `i18n/strings.json`.

use std::fmt::{Display, Write};
use std::sync::atomic::{AtomicU8, Ordering};

include!(concat!(env!("OUT_DIR"), "/strings.rs"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Es,
    En,
    De,
    Nl,
}

impl Language {
    pub const ALL: [Language; 4] = [Language::Es, Language::En, Language::De, Language::Nl];

    pub fn code(self) -> &'static str {
        ["es", "en", "de", "nl"][self as usize]
    }

    /// Each language in its own words, for the picker in settings.
    pub fn name(self) -> &'static str {
        ["Español", "English", "Deutsch", "Nederlands"][self as usize]
    }

    pub fn from_code(code: &str) -> Option<Language> {
        let code = code.get(..2)?.to_ascii_lowercase();
        Self::ALL.into_iter().find(|language| language.code() == code)
    }

    /// The first supported language in the usual gettext order of environment variables.
    fn from_environment() -> Language {
        let get = |name| std::env::var(name).ok().filter(|value: &String| !value.is_empty());
        let locale = get("LC_ALL").or_else(|| get("LC_MESSAGES")).or_else(|| get("LANG"));
        // LANGUAGE is a priority list, ignored (as in gettext) when the locale is plain C.
        let list = match locale.as_deref() {
            None | Some("C" | "POSIX" | "C.UTF-8") => None,
            Some(_) => get("LANGUAGE"),
        };
        list.iter()
            .flat_map(|value| value.split(':'))
            .chain(locale.as_deref())
            .find_map(Language::from_code)
            .unwrap_or(Language::En)
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Language::Es as u8);

/// `None` follows the system.
pub fn set_language(language: Option<Language>) {
    CURRENT.store(language.unwrap_or_else(Language::from_environment) as u8, Ordering::Relaxed);
}

pub fn language() -> Language {
    Language::ALL[CURRENT.load(Ordering::Relaxed) as usize]
}

/// Translates a text without arguments.
pub fn tr(key: &'static str) -> &'static str {
    match STRINGS.binary_search_by(|(candidate, _)| (*candidate).cmp(key)) {
        Ok(index) => STRINGS[index].1[language() as usize],
        Err(_) => key,
    }
}

/// Translates and fills in the `%@` / `%lld` placeholders in order.
pub fn trf(key: &'static str, arguments: &[&dyn Display]) -> String {
    fill(tr(key), arguments)
}

/// Like `trf`, choosing the singular or plural form for `count` (which is the first argument).
pub fn trn(key: &'static str, count: i64, rest: &[&dyn Display]) -> String {
    let template = match PLURALS.binary_search_by(|(candidate, _)| (*candidate).cmp(key)) {
        Ok(index) => PLURALS[index].1[language() as usize][usize::from(count != 1)],
        Err(_) => tr(key),
    };
    let mut arguments: Vec<&dyn Display> = vec![&count];
    arguments.extend(rest);
    fill(template, &arguments)
}

fn fill(template: &str, arguments: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut arguments = arguments.iter();
    let mut rest = template;
    while let Some(position) = rest.find('%') {
        out.push_str(&rest[..position]);
        rest = &rest[position..];
        if let Some(after) = rest.strip_prefix("%%") {
            out.push('%');
            rest = after;
        } else if let Some(after) = rest.strip_prefix("%@").or_else(|| rest.strip_prefix("%lld")) {
            if let Some(argument) = arguments.next() {
                let _ = write!(out, "{argument}");
            }
            rest = after;
        } else {
            out.push('%');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_placeholders() {
        assert_eq!(fill("%lld de %lld (%@) 100%%", &[&1, &2, &"x"]), "1 de 2 (x) 100%");
        assert_eq!(fill("50% off", &[]), "50% off");
    }

    /// Every literal passed to `tr`/`trf`/`trn` must exist in a catalog, or that text would silently
    /// stay in Spanish for everyone else.
    #[test]
    fn every_key_used_is_translated() {
        fn visit(dir: &std::path::Path, missing: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    visit(&path, missing);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    check(&std::fs::read_to_string(&path).unwrap(), &path, missing);
                }
            }
        }
        fn check(source: &str, path: &std::path::Path, missing: &mut Vec<String>) {
            // Unit tests, this one included, may quote anything.
            let source = source.split("#[cfg(test)]").next().unwrap();
            for call in ["tr(", "trf(", "trn("] {
                for (position, _) in source.match_indices(call) {
                    if source[..position].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let Some(literal) = source[position + call.len()..].trim_start().strip_prefix('"') else { continue };
                    let key = &literal[..literal.find('"').unwrap()];
                    let known = STRINGS.iter().any(|(k, _)| *k == key) || PLURALS.iter().any(|(k, _)| *k == key);
                    if !known {
                        missing.push(format!("{}: {key}", path.display()));
                    }
                }
            }
        }
        let mut missing = Vec::new();
        visit(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut missing);
        assert!(missing.is_empty(), "untranslated:\n{}", missing.join("\n"));
    }

    #[test]
    fn tables_are_sorted_for_binary_search() {
        assert!(STRINGS.is_sorted_by_key(|(key, _)| *key));
        assert!(PLURALS.is_sorted_by_key(|(key, _)| *key));
        assert_eq!(STRINGS.iter().find(|(key, _)| *key == "Biblioteca").unwrap().1[1], "Library");
    }
}
