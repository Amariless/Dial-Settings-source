//! Translations that already exist on the system: KDE's gettext catalogs
//! cover most schema labels, and metadata files carry `Name[es]` keys.

use std::collections::HashMap;
use std::path::Path;
use std::sync::RwLock;

static LANGS: RwLock<Option<&'static [String]>> = RwLock::new(None);

/// Language candidates, most specific first: ["es_CO", "es"].
pub fn languages() -> &'static [String] {
    if let Some(l) = *LANGS.read().unwrap() {
        return l;
    }
    let raw = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default();
    set(&raw)
}

/// `None` follows the system.
pub fn select(code: Option<&str>) {
    match code {
        Some(c) => drop(set(c)),
        None => *LANGS.write().unwrap() = None,
    }
}

fn set(list: &str) -> &'static [String] {
    let mut out: Vec<String> = Vec::new();
    for l in list.split(':') {
        let l = l.split(['.', '@']).next().unwrap_or("");
        if l.starts_with("en") || l == "C" || l == "POSIX" {
            break; // sources are in English: nothing to look up
        }
        for c in [l, l.split('_').next().unwrap_or(l)] {
            if !c.is_empty() && !out.iter().any(|x| x == c) {
                out.push(c.to_string());
            }
        }
    }
    // A few words each time the user picks another language.
    let out: &'static [String] = out.leak();
    *LANGS.write().unwrap() = Some(out);
    out
}

/// Picks `key[lang]` from a lookup function, falling back to `key`.
pub fn localized<T>(key: &str, get: impl Fn(&str) -> Option<T>) -> Option<T> {
    languages()
        .iter()
        .find_map(|l| get(&format!("{key}[{l}]")))
        .or_else(|| get(key))
}

/// Merged gettext catalogs, keyed by normalized source text.
#[derive(Default)]
pub struct Catalog(HashMap<String, String>);

fn normalize(s: &str) -> String {
    s.rsplit('\u{4}')
        .next()
        .unwrap_or(s)
        .replace('&', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches([':', '.'])
        .to_lowercase()
}

impl Catalog {
    /// Loads every catalog whose file name passes `want`.
    pub fn load(want: impl Fn(&str) -> bool) -> Self {
        let mut map = HashMap::new();
        for lang in languages() {
            let dir = format!("/usr/share/locale/{lang}/LC_MESSAGES");
            let mut files: Vec<_> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .collect();
            files.sort();
            for f in files {
                if f.extension().is_some_and(|x| x == "mo") && f.file_stem().and_then(|s| s.to_str()).is_some_and(&want)
                {
                    read_mo(&f, &mut map);
                }
            }
        }
        Catalog(map)
    }

    /// Translation of `text`, without accelerators or trailing colons.
    pub fn get(&self, text: &str) -> Option<&str> {
        self.0.get(&normalize(text)).map(String::as_str)
    }

    /// Translated text, or the source text tidied up.
    pub fn tr(&self, text: &str) -> String {
        let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.get(&clean).map_or(clean, str::to_string)
    }
}

/// Reads a compiled gettext catalog (little-endian, as produced on x86/ARM).
fn read_mo(path: &Path, map: &mut HashMap<String, String>) -> Option<()> {
    let b = std::fs::read(path).ok()?;
    let u = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize);
    if u(0)? != 0x9504_12de {
        return None;
    }
    let (n, orig, trans) = (u(8)?, u(12)?, u(16)?);
    let text = |table: usize, i: usize| {
        let (len, off) = (u(table + i * 8)?, u(table + i * 8 + 4)?);
        std::str::from_utf8(b.get(off..off + len)?).ok()?.split('\0').next()
    };
    for i in 1..n {
        if let (Some(o), Some(t)) = (text(orig, i), text(trans, i))
            && !t.is_empty()
            && o.len() < 600
        {
            map.entry(normalize(o))
                .or_insert_with(|| t.replace('&', "").trim_end_matches(':').to_string());
        }
    }
    Some(())
}

/// "TitlebarDoubleClickCommand" / "max_icon-size" -> "Titlebar double click command".
pub fn humanize(key: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = key.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if matches!(c, '_' | '-' | '.' | ' ') {
            if !out.ends_with(' ') {
                out.push(' ');
            }
            continue;
        }
        let prev = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1);
        let starts_word = c.is_uppercase()
            && prev.is_some_and(|p| {
                p.is_lowercase() || p.is_ascii_digit() || (p.is_uppercase() && next.is_some_and(|n| n.is_lowercase()))
            });
        if starts_word && !out.ends_with(' ') {
            out.push(' ');
        }
        let acronym = c.is_uppercase()
            && (next.is_some_and(|n| n.is_uppercase())
                || prev.is_some_and(|p| p.is_uppercase()) && !next.is_some_and(|n| n.is_lowercase()));
        if out.is_empty() {
            out.extend(c.to_uppercase());
        } else if acronym {
            out.push(c);
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out.trim().to_string()
}
