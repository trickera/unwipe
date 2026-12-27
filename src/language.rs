//! Translation. The key is the English text itself; whatever a language lacks falls back to it.
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
    /// Primary Windows language (the low 10 bits of the LANGID).
    lang: u16,
    text: &'static str,
}

pub const LANGUAGES: [Language; 8] = [
    Language { code: "en", name: "English", lang: 0x09, text: "" },
    Language { code: "pt-BR", name: "Português", lang: 0x16, text: include_str!("../locales/pt-BR.tsv") },
    Language { code: "es", name: "Español", lang: 0x0a, text: include_str!("../locales/es.tsv") },
    Language { code: "fr", name: "Français", lang: 0x0c, text: include_str!("../locales/fr.tsv") },
    Language { code: "de", name: "Deutsch", lang: 0x07, text: include_str!("../locales/de.tsv") },
    Language { code: "ru", name: "Русский", lang: 0x19, text: include_str!("../locales/ru.tsv") },
    Language { code: "zh-CN", name: "简体中文", lang: 0x04, text: include_str!("../locales/zh-CN.tsv") },
    Language { code: "ja", name: "日本語", lang: 0x11, text: include_str!("../locales/ja.tsv") },
];

static CURRENT: AtomicU8 = AtomicU8::new(0);

fn table(n: usize) -> &'static HashMap<&'static str, &'static str> {
    static T: [OnceLock<HashMap<&'static str, &'static str>>; LANGUAGES.len()] = [const { OnceLock::new() }; LANGUAGES.len()];
    T[n].get_or_init(|| LANGUAGES[n].text.lines().filter_map(|l| l.trim_end_matches('\r').split_once('\t')).collect())
}

pub fn current() -> usize {
    CURRENT.load(Relaxed) as usize
}

pub fn set_current(n: usize) {
    CURRENT.store(n.min(LANGUAGES.len() - 1) as u8, Relaxed);
}

/// Windows language, or English when the app does not speak it.
pub fn from_windows() -> usize {
    let l = unsafe { GetUserDefaultUILanguage() } & 0x3ff;
    LANGUAGES.iter().position(|i| i.lang == l).unwrap_or(0)
}

const STORE: &str = r"Software\Unwipe";

/// What the user chose before; without a choice, the Windows one.
pub fn initial() -> usize {
    let k = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let c: Option<String> = k.open_subkey(STORE).and_then(|k| k.get_value("Language")).ok();
    c.and_then(|c| locate(&c)).unwrap_or_else(from_windows)
}

pub fn locate(code: &str) -> Option<usize> {
    LANGUAGES.iter().position(|i| i.code.eq_ignore_ascii_case(code))
}

pub fn remember(n: usize) {
    if let Ok((k, _)) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).create_subkey(STORE) {
        let _ = k.set_value("Language", &LANGUAGES[n].code);
    }
}

pub fn t(key: &'static str) -> &'static str {
    match current() {
        0 => key,
        n => table(n).get(key).copied().unwrap_or(key),
    }
}

/// Replaces `{0}`, `{1}`... with the values.
pub fn tf(key: &'static str, v: &[&dyn std::fmt::Display]) -> String {
    let m = t(key);
    let mut s = String::with_capacity(m.len() + 32);
    let mut rest = m;
    while let Some(i) = rest.find('{') {
        s.push_str(&rest[..i]);
        let r = &rest[i..];
        match r.as_bytes().get(1).filter(|_| r.as_bytes().get(2) == Some(&b'}')).and_then(|d| v.get(d.wrapping_sub(b'0') as usize)) {
            Some(x) => {
                s.push_str(&x.to_string());
                rest = &r[3..];
            }
            None => {
                s.push('{');
                rest = &r[1..];
            }
        }
    }
    s + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn marks(s: &str) -> BTreeSet<&str> {
        ["{0}", "{1}", "{2}", "{3}"].into_iter().filter(|m| s.contains(m)).collect()
    }

    /// Every quoted text passed to `t`, `tf` or `fail`, plus those in the catalog and cleanup tables.
    pub fn keys() -> BTreeSet<String> {
        let mut v = BTreeSet::new();
        for a in ["src", "src/ui", "src/disk"].into_iter().flat_map(|d| std::fs::read_dir(d).unwrap().flatten()).filter(|a| a.path().is_file()) {
            let s = std::fs::read_to_string(a.path()).unwrap();
            let s = s.split("#[cfg(test)]").next().unwrap();
            for start in ["t(\"", "tf(\"", "fail(\"", "name: \"", "desc: \"", "T(\""] {
                for (i, _) in s.match_indices(start) {
                    if s[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let r = &s[i + start.len()..];
                    let k = &r[..r.find('"').unwrap()];
                    if !k.is_empty() && !k.starts_with('=') {
                        v.insert(k.to_owned());
                    }
                }
            }
        }
        for i in &LANGUAGES {
            v.remove(i.name);
        }
        v
    }

    #[test]
    fn every_text_exists_in_every_language() {
        let v = keys();
        assert!(v.len() > 100, "{}", v.len());
        if let Ok(p) = std::env::var("UNWIPE_KEYS") {
            std::fs::write(p, v.iter().cloned().collect::<Vec<_>>().join("\n")).unwrap();
        }
        let mut errors = vec![];
        for n in 1..LANGUAGES.len() {
            for k in &v {
                match table(n).get(k.as_str()) {
                    None => errors.push(format!("{}: missing {k}", LANGUAGES[n].code)),
                    Some(x) if marks(x) != marks(k) => errors.push(format!("{}: placeholders of {k}", LANGUAGES[n].code)),
                    _ => {}
                }
            }
            for k in table(n).keys().filter(|k| !v.contains(**k)) {
                errors.push(format!("{}: unused {k}", LANGUAGES[n].code));
            }
        }
        assert!(errors.is_empty(), "{} problems\n{}", errors.len(), errors.join("\n"));
    }
}
