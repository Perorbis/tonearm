//! The interface in other languages.
//!
//! Every string the interface shows is written in English in the code, wrapped in [`tr`] (or
//! [`trf`] when it has values in it). Each language is a table from those English strings to
//! its own (`de.rs`, `fr.rs`, …); a string a table lacks shows in English. Only the language in
//! use is turned into a map, once, when it's chosen.
//!
//! Placeholders are named in braces: `trf("Added {n} songs to {name}", &[("n", &n), ("name", &name)])`.
//! A translation may put them in any order.

mod de;
mod es;
mod fr;
mod it;
mod nl;
mod pt;
mod sv;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// The languages offered: code, name in that language, and its table.
pub const LANGUAGES: &[(&str, &str, &[(&str, &str)])] = &[
    ("en", "English", &[]),
    ("de", "Deutsch", de::T),
    ("es", "Español", es::T),
    ("fr", "Français", fr::T),
    ("it", "Italiano", it::T),
    ("nl", "Nederlands", nl::T),
    ("pt", "Português", pt::T),
    ("sv", "Svenska", sv::T),
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static MAPS: [OnceLock<HashMap<&'static str, &'static str>>; 8] = [const { OnceLock::new() }; 8];

/// The language the system prefers, when Tonearm has it ("de" for "de-AT").
pub fn system_language() -> Option<&'static str> {
    let locale = sys_locale::get_locale()?;
    let code = locale.split(['-', '_']).next()?.to_ascii_lowercase();
    LANGUAGES.iter().map(|l| l.0).find(|c| *c == code)
}

/// Uses `code` ("" for the system's language, English when Tonearm doesn't have that).
pub fn set_language(code: &str) {
    let code = if code.is_empty() { system_language().unwrap_or("en") } else { code };
    let i = LANGUAGES.iter().position(|l| l.0 == code).unwrap_or(0);
    CURRENT.store(i, Ordering::Relaxed);
}

/// The code of the language in use ("en", "de", …), for add-ons that speak several.
pub fn language() -> &'static str {
    LANGUAGES[CURRENT.load(Ordering::Relaxed)].0
}

fn map(i: usize) -> &'static HashMap<&'static str, &'static str> {
    MAPS[i].get_or_init(|| LANGUAGES[i].2.iter().copied().collect())
}

/// `s` in the language in use.
pub fn tr(s: &'static str) -> &'static str {
    let i = CURRENT.load(Ordering::Relaxed);
    if i == 0 {
        return s;
    }
    map(i).get(s).copied().unwrap_or(s)
}

/// `s` in the language in use, when it matches one of Tonearm's known strings.
pub fn tr_known(s: &str) -> &str {
    let i = CURRENT.load(Ordering::Relaxed);
    if i == 0 {
        return s;
    }
    map(i).get(s).copied().unwrap_or(s)
}

/// `template` in the language in use, its `{name}`s filled in.
pub fn trf(template: &'static str, values: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut out = tr(template).to_string();
    for (k, v) in values {
        out = out.replace(&format!("{{{k}}}"), &v.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every string the code marks for translation, from the sources.
    fn keys() -> std::collections::BTreeSet<String> {
        let mut out = std::collections::BTreeSet::new();
        // Shortcut labels are shown through `tr(sc.label)`, so they're listed here instead.
        out.extend(crate::app::shortcuts::SHORTCUTS.iter().map(|s| s.label.to_string()));
        let mut stack = vec![std::path::PathBuf::from("src")];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    if !p.ends_with("i18n") {
                        stack.push(p);
                    }
                    continue;
                }
                let src = std::fs::read_to_string(&p).unwrap();
                for call in ["tr(\"", "trf(\""] {
                    let mut rest = src.as_str();
                    while let Some(i) = rest.find(call) {
                        // Not part of a longer name (`str("`).
                        let ok = rest[..i].chars().last().is_none_or(|c| !c.is_alphanumeric() && c != '_');
                        rest = &rest[i + call.len()..];
                        let mut lit = String::new();
                        let mut chars = rest.chars();
                        while let Some(c) = chars.next() {
                            match c {
                                '\\' => match chars.next() {
                                    Some('n') => lit.push('\n'),
                                    Some(c) => lit.push(c),
                                    None => break,
                                },
                                '"' => break,
                                c => lit.push(c),
                            }
                        }
                        if ok {
                            out.insert(lit);
                        }
                    }
                }
            }
        }
        for (_, l) in crate::app::palette::PAGES {
            out.insert(l.to_string());
        }
        for (_, l) in crate::app::palette::ACTIONS {
            out.insert(l.to_string());
        }
        out
    }

    #[test]
    fn every_language_has_every_string() {
        let keys = keys();
        assert!(keys.len() > 50, "found {} strings", keys.len());
        let mut missing = Vec::new();
        for (code, _, table) in &LANGUAGES[1..] {
            let have: std::collections::HashSet<&str> = table.iter().map(|(k, _)| *k).collect();
            for k in &keys {
                if !have.contains(k.as_str()) {
                    missing.push(format!("{code}: {k:?}"));
                }
            }
            // Placeholders survive translation.
            for (k, v) in table.iter() {
                let names = |s: &str| -> Vec<String> {
                    let mut n: Vec<String> = s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|x| x.0.to_string())).collect();
                    n.sort();
                    n
                };
                assert_eq!(names(k), names(v), "{code}: placeholders differ in {k:?} → {v:?}");
            }
        }
        assert!(missing.is_empty(), "{} missing:\n{}", missing.len(), missing.join("\n"));
    }

    #[test]
    fn fills_placeholders() {
        assert_eq!(trf("Added {n} songs to {name}", &[("n", &3), ("name", &"Road Trip")]), "Added 3 songs to Road Trip");
    }
}
