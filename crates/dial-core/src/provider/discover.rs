//! Finds config files of programs nobody has described yet. Every value gets
//! a control guessed from its type. Reading is always safe; credentials,
//! caches and program state are skipped.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::backend::{escape_segment, kconfig, lines};
use crate::descriptor::*;
use crate::fsutil::expand;
use crate::guard::Lock;
use crate::i18n::humanize;

const MAX_BYTES: u64 = 256 * 1024;
const MAX_SETTINGS: usize = 400;

/// Folders that hold browser profiles, caches or whole programs.
const SKIP_DIRS: [&str; 44] = [
    "cache",
    "cachestorage",
    "code cache",
    "gpucache",
    "logs",
    "log",
    "backups",
    "node_modules",
    "extensions",
    "crash",
    "session",
    "sessions",
    "local storage",
    "indexeddb",
    "blob_storage",
    "history",
    "workspacestorage",
    "globalstorage",
    "google-chrome",
    "chromium",
    "bravesoftware",
    "vivaldi",
    "mozilla",
    "electron",
    "kde",
    "kdedefaults",
    "autostart",
    "pulse",
    "gtk-2.0",
    "kconf_update",
    "themes",
    "plugins",
    "snapshots",
    "menus",
    "systemd",
    "kdeconnect",
    "gh",
    "dconf",
    "libaccounts-glib",
    "epic",
    "claude",
    "temp",
    "tmp",
    "state",
];

/// Scans the config folder. `known` are files other providers already cover.
pub fn generate(known: &HashSet<PathBuf>) -> Vec<Descriptor> {
    let root = expand("$XDG_CONFIG_HOME");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let mut files = Vec::new();
        if path.is_dir() {
            if !skip_dir(&name) && !name.contains("-back") {
                walk(&path, 0, &mut files);
            }
        } else if is_config(&path) {
            files.push(path);
        }
        files.retain(|f| !known.contains(f));
        files.sort();
        let id = name
            .split('.')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&name)
            .to_string();
        let mut d = Descriptor {
            app: AppInfo {
                id: format!("file.{name}"),
                name: humanize(id.trim_end_matches("rc")),
                category: Category::Discovered,
                ..Default::default()
            },
            ..Default::default()
        };
        for f in files {
            add_file(&mut d, &root, &f);
        }
        for s in &mut d.setting {
            s.lock = Some(Lock::Undescribed);
        }
        if !d.setting.is_empty() {
            out.push(d);
        }
    }
    out.sort_by_cached_key(|d| d.app.name.to_lowercase());
    out
}

fn skip_dir(name: &str) -> bool {
    let n = name.to_lowercase();
    SKIP_DIRS.contains(&n.as_str()) || n.contains("backup") || n.contains("cache")
}

fn walk(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            if depth < 2 && !skip_dir(&e.file_name().to_string_lossy()) {
                walk(&p, depth + 1, out);
            }
        } else if is_config(&p) {
            out.push(p);
        }
    }
}

/// Settings files by name; JSON is also the favourite format for state, so
/// it needs a name that says "settings".
fn is_config(p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
    if name.starts_with('.')
        || name.contains(".bak")
        || name.ends_with('~')
        || is_secret_name(&name)
        || name.contains("state")
    {
        return false;
    }
    match name.rsplit_once('.').map(|(_, x)| x) {
        Some("toml" | "yaml" | "yml" | "conf" | "ini" | "cfg") => true,
        Some("json" | "jsonc") => ["config", "settings", "prefs", "preferences", "options"]
            .iter()
            .any(|w| name.contains(w)),
        None => name.ends_with("rc") || name == "config",
        _ => false,
    }
}

pub fn detect(path: &Path, text: &str) -> Option<Format> {
    let first = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with(['#', ';']) && !l.starts_with("//"))?;
    let name = path.file_name()?.to_str()?;
    match path.extension().and_then(|x| x.to_str()) {
        Some("toml") => Some(Format::Toml),
        Some("yaml" | "yml") => Some(Format::Yaml),
        _ if first.starts_with('{') => Some(Format::Json),
        None if name.ends_with("rc") && text.contains("\n[") | text.starts_with('[') => Some(Format::Kconfig),
        _ if first.starts_with('[') && first.ends_with(']') => Some(Format::Ini),
        _ if first.contains(['{', '}', '(', '<']) || first.ends_with(';') => None, // scripts and custom languages
        _ => Some(Format::Keyvalue),
    }
}

fn add_file(d: &mut Descriptor, root: &Path, path: &Path) {
    if path.metadata().map_or(true, |m| m.len() > MAX_BYTES || m.len() == 0) {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let Some(format) = detect(path, &text) else {
        return;
    };
    let rel = path.strip_prefix(root).unwrap_or(path).to_string_lossy().into_owned();
    let mut found: Vec<(Vec<String>, String, Value)> = Vec::new();
    match format {
        Format::Json | Format::Toml | Format::Yaml => {
            if let Ok(v) = crate::reader::parse_text(format, &text) {
                tree(&v, &mut Vec::new(), &mut found);
            }
        }
        Format::Kconfig => {
            found.extend(
                kconfig::parse(&text)
                    .iter()
                    .map(|(g, k, v)| (g.to_vec(), k.to_string(), guess(v))),
            );
        }
        _ => found.extend(
            lines::parse(&text, format == Format::Ini)
                .into_iter()
                .map(|((g, k), v)| (vec![g], k, guess(&v))),
        ),
    }
    found.retain(|(g, k, v)| {
        !is_secret_name(k)
            && !g.iter().any(|g| is_secret_name(g))
            && !v.as_str().is_some_and(|s| s.len() > 300)
            && !is_state(k, v)
    });
    if found.is_empty() || found.len() > MAX_SETTINGS {
        return; // a database in disguise
    }
    if !matches!(format, Format::Json | Format::Toml | Format::Yaml) {
        found.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1))); // hash maps lose the order
    }
    let page = rel.split_once('/').map(|(_, r)| r.to_string());
    let tree_format = matches!(format, Format::Json | Format::Toml | Format::Yaml);
    for (group, key, v) in found {
        let path_key = if tree_format {
            group
                .iter()
                .chain([&key])
                .map(|s| escape_segment(s))
                .collect::<Vec<_>>()
                .join(".")
        } else {
            key.clone()
        };
        let group: Vec<String> = group.into_iter().filter(|g| !g.is_empty()).collect();
        d.setting.push(Setting {
            id: format!(
                "{rel}:{}",
                group.iter().chain([&key]).cloned().collect::<Vec<_>>().join("/")
            ),
            title: humanize(&key),
            page: page.clone(),
            section: (!group.is_empty()).then(|| group.iter().map(|g| humanize(g)).collect::<Vec<_>>().join(" › ")),
            keywords: vec![key.clone()],
            kind: kind_of(&key, &v),
            source: Some(rel.clone()),
            key: Some(path_key),
            group: if tree_format || group.is_empty() {
                None
            } else {
                Some(GroupPath::Nested(group))
            },
            ..Default::default()
        });
    }
    d.source.push(Source {
        id: rel.clone(),
        format,
        path: Some(format!("$XDG_CONFIG_HOME/{rel}")),
        ..Default::default()
    });
}

fn tree(v: &Value, at: &mut Vec<String>, out: &mut Vec<(Vec<String>, String, Value)>) {
    let Value::Object(m) = v else { return };
    for (k, x) in m {
        match x {
            Value::Object(_) if at.len() < 6 => {
                at.push(k.clone());
                tree(x, at, out);
                at.pop();
            }
            Value::Null | Value::Object(_) => {}
            _ => out.push((at.clone(), k.clone(), x.clone())),
        }
    }
}

/// Window geometry, timestamps and the like aren't settings.
fn is_state(key: &str, v: &Value) -> bool {
    const WORDS: [&str; 14] = [
        "geometry",
        "windowstate",
        "window_state",
        "lastopen",
        "last_",
        "recent",
        "timestamp",
        "history",
        "width",
        "height",
        "x-position",
        "splitter",
        "headerstate",
        "uuid",
    ];
    let k = key.to_lowercase();
    let exact = matches!(k.as_str(), "width" | "height");
    WORDS
        .iter()
        .any(|w| k.contains(w) && (!matches!(*w, "width" | "height") || exact && v.as_f64().is_some_and(|n| n > 300.0)))
        || v.as_str()
            .is_some_and(|s| s.starts_with("@ByteArray") || s.starts_with("AAAA"))
}

fn guess(text: &str) -> Value {
    match text.trim() {
        "true" => true.into(),
        "false" => false.into(),
        t => t
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| t.parse::<f64>().map(Value::from))
            .unwrap_or_else(|_| t.into()),
    }
}

/// Control for a value nobody described.
pub fn kind_of(key: &str, v: &Value) -> Kind {
    let k = key.to_lowercase();
    match v {
        Value::Bool(_) => Kind::Bool,
        Value::Number(n) if n.is_f64() => Kind::Float,
        Value::Number(_) => Kind::Int,
        Value::String(s)
            if matches!(s.len(), 4 | 7 | 9) && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit()) =>
        {
            Kind::Color
        }
        Value::String(s)
            if (s.starts_with('/') || s.starts_with("~/"))
                && (k.contains("path") || k.contains("dir") || k.contains("file")) =>
        {
            Kind::Path
        }
        Value::Array(a) if a.iter().all(Value::is_string) => Kind::List,
        Value::Array(_) | Value::Object(_) => Kind::Raw,
        _ => Kind::String,
    }
}
