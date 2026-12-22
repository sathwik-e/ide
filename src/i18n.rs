//! The interface in other languages.
//!
//! English text is the key: `tr("Save All")` gives the current language's
//! words, or the English when a language lacks them. Each language is a
//! tab-separated file in `locales/` (English, a tab, the translation), built
//! into the app. The menus, command palette, Settings, the welcome screen
//! and the tour are translated; messages made at run time stay English.
//!
//! Self-tests run in English unless they test translations, so their checks
//! of on-screen text keep working.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};

/// (code, name in that language), in the order Settings lists them.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("es", "Español"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("pt-BR", "Português (Brasil)"),
    ("ja", "日本語"),
    ("zh-CN", "简体中文"),
    ("hi", "हिन्दी"),
];

const FILES: &[(&str, &str)] = &[
    ("es", include_str!("../locales/es.tsv")),
    ("fr", include_str!("../locales/fr.tsv")),
    ("de", include_str!("../locales/de.tsv")),
    ("pt-BR", include_str!("../locales/pt-BR.tsv")),
    ("ja", include_str!("../locales/ja.tsv")),
    ("zh-CN", include_str!("../locales/zh-CN.tsv")),
    ("hi", include_str!("../locales/hi.tsv")),
];

type Table = HashMap<&'static str, &'static str>;

fn parse(text: &'static str) -> Table {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .filter(|(en, tr)| !en.is_empty() && !tr.trim().is_empty())
        .collect()
}

fn tables() -> &'static HashMap<&'static str, Table> {
    static TABLES: OnceLock<HashMap<&'static str, Table>> = OnceLock::new();
    TABLES.get_or_init(|| FILES.iter().map(|(code, text)| (*code, parse(text))).collect())
}

static CURRENT: RwLock<&'static str> = RwLock::new("en");
/// English text asked for while recording (the translations self-test).
static ASKED: Mutex<Option<BTreeSet<String>>> = Mutex::new(None);
static RECORDING: AtomicBool = AtomicBool::new(false);

/// The language code a setting stands for: "system" follows the computer's
/// language when QStar has it, else English.
pub fn resolve(setting: &str) -> &'static str {
    let wanted = if setting.is_empty() || setting == "system" {
        sys_locale::get_locale().unwrap_or_default()
    } else {
        setting.to_string()
    };
    from_locale(&wanted)
}

fn from_locale(locale: &str) -> &'static str {
    let lower = locale.replace('_', "-").to_ascii_lowercase();
    if let Some((code, _)) = LANGUAGES.iter().find(|(c, _)| c.eq_ignore_ascii_case(&lower)) {
        return code;
    }
    let primary = lower.split('-').next().unwrap_or("");
    match primary {
        "pt" => "pt-BR",
        // Only Simplified Chinese is translated; Traditional stays English.
        "zh" if !(lower.contains("hant") || lower.ends_with("-tw") || lower.ends_with("-hk") || lower.ends_with("-mo")) => "zh-CN",
        "zh" => "en",
        _ => LANGUAGES.iter().find(|(c, _)| *c == primary).map(|(c, _)| *c).unwrap_or("en"),
    }
}

/// Switch the interface to `setting` ("system" or a code from [`LANGUAGES`]).
/// Self-tests other than the translations one stay in English.
pub fn set(setting: &str) {
    let selftest = std::env::args().any(|a| a.starts_with("--selftest") && a != "--selftest-i18n");
    let code = if selftest { "en" } else { resolve(setting) };
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = code;
}

pub fn current() -> &'static str {
    *CURRENT.read().unwrap_or_else(|e| e.into_inner())
}

/// `english` in the current language.
pub fn tr<'a>(english: &'a str) -> &'a str {
    if RECORDING.load(Ordering::Relaxed) && english.chars().any(char::is_alphabetic) {
        if let Some(asked) = ASKED.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            asked.insert(english.to_string());
        }
    }
    let code = current();
    if code == "en" {
        return english;
    }
    tables().get(code).and_then(|t| t.get(english).copied()).unwrap_or(english)
}

/// `english` in language `code`, if that language has it.
pub fn lookup(code: &str, english: &str) -> Option<&'static str> {
    tables().get(code).and_then(|t| t.get(english).copied())
}

/// Start or stop noting what [`tr`] is asked for; stopping returns it.
pub fn record(on: bool) -> BTreeSet<String> {
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    RECORDING.store(on, Ordering::Relaxed);
    if on {
        *asked = Some(BTreeSet::new());
        BTreeSet::new()
    } else {
        asked.take().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_language_from_the_computer() {
        assert_eq!(from_locale("es-ES"), "es");
        assert_eq!(from_locale("es_MX"), "es");
        assert_eq!(from_locale("pt-PT"), "pt-BR");
        assert_eq!(from_locale("pt-BR"), "pt-BR");
        assert_eq!(from_locale("zh-Hans-CN"), "zh-CN");
        assert_eq!(from_locale("zh-CN"), "zh-CN");
        assert_eq!(from_locale("zh-Hant-TW"), "en");
        assert_eq!(from_locale("zh-TW"), "en");
        assert_eq!(from_locale("ja-JP"), "ja");
        assert_eq!(from_locale("hi-IN"), "hi");
        assert_eq!(from_locale("en-GB"), "en");
        assert_eq!(from_locale("te-IN"), "en");
        assert_eq!(from_locale(""), "en");
    }

    /// Each translation keeps what the English needs to work: its
    /// placeholders, shortcuts, the ellipsis that says a dialog follows, and
    /// names that stay as they are.
    #[test]
    fn translations_keep_placeholders_and_names() {
        let mut wrong = Vec::new();
        for (code, text) in FILES {
            let mut seen = BTreeSet::new();
            for (n, line) in text.lines().enumerate() {
                if line.trim().is_empty() || line.starts_with('#') {
                    continue;
                }
                let Some((en, tr)) = line.split_once('\t') else {
                    wrong.push(format!("{code}:{}: no tab", n + 1));
                    continue;
                };
                if !seen.insert(en) {
                    wrong.push(format!("{code}:{}: \"{en}\" twice", n + 1));
                }
                if tr.trim().is_empty() || tr.contains('\t') {
                    wrong.push(format!("{code}:{}: bad translation for \"{en}\"", n + 1));
                }
                if en.matches("{}").count() != tr.matches("{}").count() {
                    wrong.push(format!("{code}:{}: placeholders differ in \"{en}\"", n + 1));
                }
                if en.ends_with('…') && !tr.ends_with('…') {
                    wrong.push(format!("{code}:{}: lost the … in \"{en}\"", n + 1));
                }
                for keep in ["QStar", "Git", "GitHub", "Vim", "Emmet", "Claude", "ChatGPT", "Gemini", "settings.json", "keybindings.json", "Unreal", "iCloud", "LSP", "PATH", "'qstar'"] {
                    if en.contains(keep) && !tr.contains(keep) {
                        wrong.push(format!("{code}:{}: \"{keep}\" missing from the translation of \"{en}\"", n + 1));
                    }
                }
                for key in ["⌘", "⇧", "⌥", "⌃"] {
                    if en.matches(key).count() != tr.matches(key).count() {
                        wrong.push(format!("{code}:{}: shortcut changed in \"{en}\"", n + 1));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn falls_back_to_english() {
        assert_eq!(lookup("es", "a string nobody translated"), None);
        assert_eq!(lookup("xx", "Save"), None);
    }
}
