//! UI text dictionary, as in RouteWorker 0.4.0 and TermWorker 0.4.0: every string the user reads is
//! a key with an English and a Korean value from the start.
//!
//! - Key shape: `area.snake_name`. A tooltip ends in `_tip`, an input error starts with `err_`, and
//!   a button's text has a last segment that starts with `btn_` (RULES U-10).
//! - A placeholder is `{name}`; both languages use the same ones (a test checks).
//! - A string that is the same in both languages is not in the dictionary: it is in
//!   [`crate::text`]. The one exception is a Korean word shown on English screens too (the
//!   language switch's "Korean"), since the code holds no Hangul.
//! - The words of `company-docs/ui/GLOSSARY.md` are used as written (a test checks the ones here).

mod about;
mod acs;
mod acsset;
mod commands;
mod devices;
mod log;
mod params;
mod window;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Ko,
    En,
}

/// One area's tables.
pub struct Area {
    // Only the tests read the names and prefixes.
    #[cfg_attr(not(test), allow(dead_code))]
    pub name: &'static str,
    #[cfg_attr(not(test), allow(dead_code))]
    pub prefixes: &'static [&'static str],
    pub ko: &'static [(&'static str, &'static str)],
    pub en: &'static [(&'static str, &'static str)],
}

const AREAS: &[Area] =
    &[about::AREA, acs::AREA, acsset::AREA, commands::AREA, devices::AREA, log::AREA, params::AREA, window::AREA];

/// The language of the screens. The app sets it at start ([`chosen_lang`]) and the toolbar's
/// language switch changes it.
static LANG: AtomicU8 = AtomicU8::new(LANG_EN);
const LANG_KO: u8 = 0;
const LANG_EN: u8 = 1;

type Map = HashMap<&'static str, &'static str>;

struct Dict {
    ko: Map,
    en: Map,
}

fn dict() -> &'static Dict {
    static DICT: OnceLock<Dict> = OnceLock::new();
    DICT.get_or_init(|| {
        let mut d = Dict { ko: Map::new(), en: Map::new() };
        for area in AREAS {
            for (k, v) in area.ko {
                d.ko.entry(k).or_insert(v);
            }
            for (k, v) in area.en {
                d.en.entry(k).or_insert(v);
            }
        }
        d
    })
}

/// The `key` of `lang`, else the English one.
fn lookup(lang: Lang, key: &str) -> Option<&'static str> {
    let d = dict();
    let primary = match lang {
        Lang::Ko => &d.ko,
        Lang::En => &d.en,
    };
    primary.get(key).or_else(|| d.en.get(key)).copied()
}

/// A missing key shows as the key itself (leaked once per key); a test checks that every key in
/// the code exists.
fn missing(key: &str) -> &'static str {
    static MISSING: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let map = MISSING.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = map.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = map.get(key) {
        return s;
    }
    let leaked: &'static str = Box::leak(key.to_owned().into_boxed_str());
    map.insert(key.to_owned(), leaked);
    leaked
}

/// The text of the current language, else English, else the key.
pub fn t(key: &str) -> &'static str {
    lookup(current(), key).unwrap_or_else(|| missing(key))
}

/// [`t`] with the `{name}` placeholders filled in. A placeholder without a value stays as it is.
pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    substitute(t(key), args)
}

/// A duration in the language of the screens (GM-54): under a minute it is the seconds with the
/// language's unit word ("10 s" in English); a minute or more is words, never like a clock (G-112):
/// "1 min 5 s", "1 h 2 min"; a zero last part is left out.
pub fn duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    let n = |v: u64| v.to_string();
    if h > 0 {
        if m == 0 {
            return tf("common.hours", &[("h", &n(h))]);
        }
        return tf("common.hours_minutes", &[("h", &n(h)), ("m", &n(m))]);
    }
    if m > 0 {
        if s == 0 {
            return tf("common.minutes", &[("m", &n(m))]);
        }
        return tf("common.minutes_seconds", &[("m", &n(m)), ("s", &n(s))]);
    }
    tf("common.seconds", &[("n", &n(s))])
}

/// A count with the English singular form when it is one (`{key}_one`).
pub fn count(key: &str, n: usize) -> String {
    let key = if n == 1 { format!("{key}_one") } else { key.to_owned() };
    tf(&key, &[("count", &n.to_string())])
}
/// Switches the language of every screen from the next frame. In tests it only switches the
/// language of the test's own thread ([`test_lang`]).
pub fn set_lang(lang: Lang) {
    #[cfg(test)]
    TEST_LANG.with(|l| l.set(Some(lang)));
    #[cfg(not(test))]
    LANG.store(if lang == Lang::Ko { LANG_KO } else { LANG_EN }, Ordering::Relaxed);
}

pub fn current() -> Lang {
    #[cfg(test)]
    {
        if let Some(lang) = TEST_LANG.with(std::cell::Cell::get) {
            return lang;
        }
    }
    match LANG.load(Ordering::Relaxed) {
        LANG_KO => Lang::Ko,
        _ => Lang::En,
    }
}

#[cfg(test)]
thread_local! {
    static TEST_LANG: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

/// A test's language: set for this thread only, and back to the default when the value is dropped.
#[cfg(test)]
pub(crate) fn test_lang(lang: Lang) -> TestLang {
    set_lang(lang);
    TestLang
}

#[cfg(test)]
pub(crate) struct TestLang;

#[cfg(test)]
impl Drop for TestLang {
    fn drop(&mut self) {
        TEST_LANG.with(|l| l.set(None));
    }
}

/// The language of this run: `ACSWORKER_LANG=ko` or `en` when set (for a test or demo run), else
/// the OS language.
/// Names the language of a test or demo run, over the OS language and the saved choice.
pub const LANG_ENV: &str = "ACSWORKER_LANG";

pub fn chosen_lang() -> Lang {
    match std::env::var(LANG_ENV).ok().as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("ko") => Lang::Ko,
        Some("en") => Lang::En,
        _ => os_lang(),
    }
}

/// Korean when the OS language is Korean, else English.
pub fn os_lang() -> Lang {
    match ui_language_is_korean() {
        Some(true) => Lang::Ko,
        Some(false) => Lang::En,
        None => lang_from_env(|name| std::env::var(name).ok()),
    }
}

/// Whether the user's Windows display language is Korean (`GetUserDefaultUILanguage`); `None`
/// elsewhere.
#[cfg(windows)]
fn ui_language_is_korean() -> Option<bool> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: no arguments and no preconditions; it returns one LANGID.
    let langid = unsafe { GetUserDefaultUILanguage() };
    // The low 10 bits are the primary language; LANG_KOREAN = 0x12.
    Some(langid & 0x03ff == 0x12)
}

#[cfg(not(windows))]
fn ui_language_is_korean() -> Option<bool> {
    None
}

/// The first non-empty of `LC_ALL`, `LC_MESSAGES`, `LANG` ("ko", "ko_KR.UTF-8" ...).
fn lang_from_env(get: impl Fn(&str) -> Option<String>) -> Lang {
    let value = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(|n| get(n).filter(|v| !v.is_empty()));
    match value {
        Some(v) if is_korean_locale(&v) => Lang::Ko,
        _ => Lang::En,
    }
}

fn is_korean_locale(v: &str) -> bool {
    let lower = v.to_ascii_lowercase();
    match lower.strip_prefix("ko") {
        Some(rest) => rest.is_empty() || rest.starts_with(['_', '.', '@', '-']),
        None => false,
    }
}

/// The `{name}` placeholders of a text, in order.
#[cfg(test)]
fn placeholders(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        out.push(&after[..close]);
        rest = &after[close + 1..];
    }
    out
}

/// One pass over `template`: what is filled in is not scanned again.
fn substitute(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                let name = &after[..close];
                match args.iter().find(|(k, _)| *k == name) {
                    Some((_, v)) => out.push_str(v),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[close + 1..];
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests;
