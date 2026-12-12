//! Dictionary checks: both languages have the same keys and placeholders, no empty values, the
//! button rules (U-10, WRD-2), no em dash, the GLOSSARY words used here, and that every key the
//! code uses exists and no Korean text is in the code.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::*;

fn keys(list: &[(&'static str, &'static str)]) -> BTreeSet<&'static str> {
    list.iter().map(|(k, _)| *k).collect()
}

fn all(lang: Lang) -> impl Iterator<Item = (&'static str, &'static str)> {
    AREAS.iter().flat_map(move |a| {
        match lang {
            Lang::Ko => a.ko,
            Lang::En => a.en,
        }
        .iter()
        .copied()
    })
}

fn value(lang: Lang, key: &str) -> &'static str {
    all(lang).find(|(k, _)| *k == key).map(|(_, v)| v).unwrap_or_else(|| panic!("{lang:?} {key}"))
}

fn placeholder_set(s: &str) -> BTreeSet<&str> {
    placeholders(s).into_iter().collect()
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}')
}

fn last_segment(key: &str) -> &str {
    key.rsplit('.').next().unwrap_or(key)
}

#[test]
fn ko_and_en_have_the_same_keys_in_every_area() {
    for a in AREAS {
        assert_eq!(keys(a.ko), keys(a.en), "area {}", a.name);
        assert_eq!(a.ko.len(), keys(a.ko).len(), "area {} (ko) repeats a key", a.name);
        assert_eq!(a.en.len(), keys(a.en).len(), "area {} (en) repeats a key", a.name);
    }
}

#[test]
fn placeholders_match_between_ko_and_en() {
    for a in AREAS {
        for (k, ko) in a.ko {
            assert_eq!(placeholder_set(ko), placeholder_set(value(Lang::En, k)), "area {} key {k}", a.name);
        }
    }
}

#[test]
fn values_are_not_empty() {
    for lang in [Lang::Ko, Lang::En] {
        for (k, v) in all(lang) {
            assert!(!v.trim().is_empty(), "{lang:?} {k}");
        }
    }
}

#[test]
fn keys_belong_to_one_area_and_its_prefixes() {
    let mut owner: HashMap<&str, &str> = HashMap::new();
    for a in AREAS {
        for k in keys(a.ko).into_iter().chain(keys(a.en)) {
            if let Some(prev) = owner.insert(k, a.name) {
                assert_eq!(prev, a.name, "key {k} is in areas {prev} and {}", a.name);
            }
            assert!(a.prefixes.iter().any(|p| k.starts_with(p)), "area {} key {k}", a.name);
        }
    }
}

/// English values have no Hangul, except the language switch's own name of Korean.
#[test]
fn english_values_have_no_hangul() {
    for (k, v) in all(Lang::En).filter(|(k, _)| *k != "window.lang_ko") {
        assert!(!v.chars().any(is_hangul), "{k}: {v}");
    }
}

/// The same text in both languages is in `text.rs`, except the Korean language name.
#[test]
fn values_differ_between_languages() {
    for (k, ko) in all(Lang::Ko) {
        if ko == value(Lang::En, k) {
            assert_eq!(k, "window.lang_ko", "{k}: {ko}");
        }
    }
}

/// U-10: a button's key ends in `btn_`. WRD-2: button keys of one language never share a value.
#[test]
fn button_keys_start_with_btn_and_differ() {
    for lang in [Lang::Ko, Lang::En] {
        let mut seen: HashMap<&str, &str> = HashMap::new();
        for (k, v) in all(lang).filter(|(k, _)| last_segment(k).starts_with("btn_")) {
            if let Some(prev) = seen.insert(v, k) {
                panic!("{lang:?}: {prev} and {k} are both {v:?}");
            }
        }
        assert!(!seen.is_empty());
    }
}

#[test]
fn no_em_dash() {
    for lang in [Lang::Ko, Lang::En] {
        for (k, v) in all(lang) {
            assert!(!v.contains('\u{2014}'), "{lang:?} {k}: em dash in {v:?}");
        }
    }
}

/// GLOSSARY: the words used as written, and the words not to use.
#[test]
fn screen_words_follow_the_glossary() {
    for (k, v) in all(Lang::Ko) {
        // G-144 not "장치", "기기", "보드"; G-145 not "ACS 서버"; G-148 not "인증".
        for word in ["접속", "장치", "기기", "보드", "ACS 서버", "인증", "다크", "라이트", "라이선스 정보"]
        {
            // "인증서" (a certificate, HTTPS) is another word than the login "인증".
            let found = v.replace("인증서", "").contains(word);
            assert!(!found, "{k}: {word} in {v}");
        }
    }
    for (key, ko, en) in [
        ("about.title", "ACSWorker 정보", "About ACSWorker"),
        ("window.btn_about", "정보", "About"),
        ("window.lang", "언어", "Language"),
        ("about.third_party", "서드파티 라이선스", "Third-party licenses"),
        // ACSWorker words, GLOSSARY 7th edition.
        ("acs.btn_start", "ACS 시작", "Start ACS"),
        ("acs.btn_stop", "ACS 중지", "Stop ACS"),
        ("status.listening", "ACS 대기 중", "ACS listening"),
        ("status.off", "ACS 꺼짐", "ACS off"),
        ("acs.btn_settings", "ACS 설정", "ACS settings"),
        ("acsset.method", "방식", "Method"),
        ("acsset.group_login", "장비 로그인", "Device login"),
        ("acsset.username", "사용자 이름", "Username"),
        ("acsset.password", "비밀번호", "Password"),
        ("devices.col_manufacturer", "제조사", "Manufacturer"),
        ("devices.col_product", "제품 클래스", "Product class"),
        ("devices.col_serial", "시리얼 번호", "Serial number"),
        ("devices.col_last_inform", "마지막 Inform", "Last Inform"),
        ("devices.col_events", "이벤트", "Events"),
        ("devices.col_address", "주소", "Address"),
        ("acs.btn_clear", "장비 목록 지우기", "Clear device list"),
    ] {
        assert_eq!(value(Lang::Ko, key), ko, "{key}");
        assert_eq!(value(Lang::En, key), en, "{key}");
    }
}

#[test]
fn lookup_prefers_the_language_then_english() {
    assert_eq!(lookup(Lang::En, "window.lang"), Some("Language"));
    assert_eq!(lookup(Lang::Ko, "window.lang"), Some("언어"));
    assert_eq!(lookup(Lang::Ko, "no.such.key"), None);
}

#[test]
fn missing_keys_return_the_key_and_stay_the_same_string() {
    let a = missing("test.missing.key");
    let b = missing("test.missing.key");
    assert_eq!(a, "test.missing.key");
    assert!(std::ptr::eq(a, b));
    assert_eq!(t("test.another.missing"), "test.another.missing");
}

#[test]
fn set_lang_switches_t_and_tf() {
    assert_eq!(current(), Lang::En);
    {
        let _lang = test_lang(Lang::Ko);
        assert_eq!(t("window.btn_about"), "정보");
        assert_eq!(tf("about.version", &[("version", "0.1.0")]), "버전 0.1.0");
        let other = std::thread::spawn(current).join().unwrap();
        assert_eq!(other, Lang::En, "other threads keep their language");
    }
    assert_eq!(t("window.btn_about"), "About");
}

#[test]
fn substitute_rules() {
    assert_eq!(substitute("a {x} b {y}", &[("x", "1"), ("y", "2")]), "a 1 b 2");
    assert_eq!(substitute("{x}{x}", &[("x", "{y}")]), "{y}{y}", "values are not rescanned");
    assert_eq!(substitute("a {z} b", &[("x", "1")]), "a {z} b");
    assert_eq!(substitute("open { brace", &[]), "open { brace");
}

#[test]
fn env_language_rules() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |n: &str| pairs.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string())
    };
    assert_eq!(lang_from_env(env(&[("LANG", "ko_KR.UTF-8")])), Lang::Ko);
    assert_eq!(lang_from_env(env(&[("LANG", "en_US.UTF-8")])), Lang::En);
    assert_eq!(lang_from_env(env(&[])), Lang::En);
    assert_eq!(lang_from_env(env(&[("LC_ALL", "en_US"), ("LANG", "ko_KR")])), Lang::En);
    assert_eq!(lang_from_env(env(&[("LC_ALL", ""), ("LC_MESSAGES", "ko_KR"), ("LANG", "en_US")])), Lang::Ko);
    assert!(!is_korean_locale("kok_IN"), "Konkani is not Korean");
    assert!(is_korean_locale("ko@euro"));
}

// ---- the code ----

fn source_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
    out
}

fn outside_the_dictionary(p: &Path) -> bool {
    !p.components().any(|c| c.as_os_str() == "i18n")
}

/// No Korean text in the code outside the dictionary (and its tests).
#[test]
fn no_korean_text_in_the_code() {
    for p in source_files().into_iter().filter(|p| outside_the_dictionary(p)) {
        let text = std::fs::read_to_string(&p).unwrap();
        for (n, line) in text.lines().enumerate() {
            assert!(!line.chars().any(is_hangul), "{}:{}: {line}", p.display(), n + 1);
        }
    }
}

/// Every `t("key")` and `tf("key", ..)` in the code is a key of the dictionary.
#[test]
fn every_key_the_code_uses_exists() {
    let mut used = 0;
    for p in source_files().into_iter().filter(|p| outside_the_dictionary(p)) {
        let text = std::fs::read_to_string(&p).unwrap();
        for call in ["t(\"", "tf(\""] {
            let mut rest = text.as_str();
            while let Some(at) = rest.find(call) {
                let before = rest[..at].chars().last();
                let after = &rest[at + call.len()..];
                rest = after;
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue; // `format("`, `set("` ...
                }
                let key = &after[..after.find('"').unwrap()];
                used += 1;
                assert!(lookup(Lang::En, key).is_some(), "{}: key {key}", p.display());
                assert!(!value(Lang::Ko, key).is_empty());
            }
        }
    }
    assert!(used >= 15, "{used}");
}
