//! Dial's own texts. They are written in Spanish; `data/i18n/<lang>.json`
//! maps each one to its translation. A missing one shows in English, and
//! then in Spanish, so nothing is ever blank.

use std::collections::HashMap;
use std::sync::RwLock;

/// (code, name in its own language), in the order they are offered.
pub const LANGUAGES: [(&str, &str); 6] = [
    ("en", "English"),
    ("es", "Español"),
    ("pt", "Português"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("it", "Italiano"),
];

struct Table {
    code: String,
    texts: HashMap<String, String>,
}

static TABLE: RwLock<Option<Table>> = RwLock::new(None);

/// The system's language when Dial speaks it, English otherwise.
pub fn system() -> &'static str {
    let raw = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default();
    // LANGUAGE is a list of preferences and wins, except over "C".
    let list = match raw.as_str() {
        "" | "C" | "POSIX" => String::new(),
        _ => std::env::var("LANGUAGE").unwrap_or_default(),
    };
    let wanted = list.split(':').chain([raw.as_str()]);
    wanted
        .filter_map(|l| {
            LANGUAGES
                .iter()
                .find(|(c, _)| l.split(['_', '.', '@']).next() == Some(c))
        })
        .map(|(c, _)| *c)
        .next()
        .unwrap_or("en")
}

fn load(code: &str) -> HashMap<String, String> {
    crate::data::text(&format!("i18n/{code}.json"))
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// `None` follows the system.
pub fn select(code: Option<&str>) -> &'static str {
    let known = LANGUAGES.iter().find(|(c, _)| Some(*c) == code);
    crate::i18n::select(known.map(|(c, _)| *c));
    let code = known.map_or_else(system, |(c, _)| c);
    let mut texts = HashMap::new();
    if code != "es" {
        texts = load("en");
        texts.extend(if code == "en" { HashMap::new() } else { load(code) });
    }
    *TABLE.write().unwrap() = Some(Table {
        code: code.into(),
        texts,
    });
    code
}

pub fn current() -> String {
    if let Some(t) = TABLE.read().unwrap().as_ref() {
        return t.code.clone();
    }
    select(None).into()
}

/// The text in the current language.
pub fn t(text: &str) -> String {
    let find = || Some(TABLE.read().unwrap().as_ref()?.texts.get(text).cloned());
    let found = find().unwrap_or_else(|| {
        select(None);
        find().flatten()
    });
    found.unwrap_or_else(|| text.to_string())
}

/// The source text of a translation, for what is saved to disk.
pub fn source(text: &str) -> String {
    let table = TABLE.read().unwrap();
    let texts = table.as_ref().map(|t| &t.texts);
    let found = texts.and_then(|t| t.iter().filter(|(_, v)| *v == text).map(|(k, _)| k).min());
    found.map_or_else(|| text.to_string(), Clone::clone)
}

/// Fills each `{}` in order.
pub fn fill(text: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut args = args.iter();
    let mut parts = text.split("{}");
    let mut out = parts.next().unwrap_or_default().to_string();
    for p in parts {
        if let Some(a) = args.next() {
            out += &a.to_string();
        }
        out += p;
    }
    out
}

/// `tr!("Falta «{}»", name)`: a text of Dial's in the current language.
#[macro_export]
macro_rules! tr {
    ($t:literal) => { $crate::lang::t($t) };
    ($t:literal, $($a:expr),+ $(,)?) => { $crate::lang::fill(&$crate::lang::t($t), &[$(&$a),+]) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tools/textos.py finds texts that lack a translation; this, broken ones.
    #[test]
    fn translations_keep_their_gaps() {
        for (code, _) in LANGUAGES.iter().filter(|(c, _)| *c != "es") {
            let texts = load(code);
            assert!(texts.len() > 1500, "{code}: {} texts", texts.len());
            for (es, t) in texts {
                assert!(
                    !t.is_empty() && t.matches("{}").count() == es.matches("{}").count(),
                    "{code}: {es}"
                );
            }
        }
    }
}
