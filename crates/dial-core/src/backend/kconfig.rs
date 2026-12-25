//! KDE config files. Reading uses our own parser (one pass for every key);
//! writing goes through `kwriteconfig6`, which handles KDE's escaping and
//! locking and tells running apps about the change (`--notify`).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

use crate::tr;

const DEFAULT_GROUP: &str = "<default>";

#[derive(Debug, Default, Clone)]
pub struct KDoc {
    entries: HashMap<(Vec<String>, String), Entry>,
    /// `[$i]` before any group: the whole file is locked by the admin.
    locked: bool,
    locked_groups: HashSet<Vec<String>>,
}

#[derive(Debug, Clone)]
struct Entry {
    /// None: the key was deleted on purpose (`[$d]`), hiding system values.
    value: Option<String>,
    locked: bool,
    /// `[$e]`: `$HOME` and friends in the value are replaced when read.
    expand: bool,
}

/// What a file says about a key.
#[derive(Debug, PartialEq)]
pub enum Lookup<'a> {
    Absent,
    Deleted,
    Value(&'a str),
}

impl KDoc {
    fn key(group: &[String], key: &str) -> (Vec<String>, String) {
        (
            if group.is_empty() {
                vec![DEFAULT_GROUP.to_string()]
            } else {
                group.to_vec()
            },
            key.to_string(),
        )
    }

    pub fn lookup(&self, group: &[String], key: &str) -> Lookup<'_> {
        match self.entries.get(&Self::key(group, key)) {
            None => Lookup::Absent,
            Some(Entry { value: None, .. }) => Lookup::Deleted,
            Some(Entry { value: Some(v), .. }) => Lookup::Value(v),
        }
    }

    pub fn get(&self, group: &[String], key: &str) -> Option<&str> {
        match self.lookup(group, key) {
            Lookup::Value(v) => Some(v),
            _ => None,
        }
    }

    /// Marked immutable (`[$i]`) by the administrator.
    pub fn is_locked(&self, group: &[String], key: &str) -> bool {
        let k = Self::key(group, key);
        self.locked || self.locked_groups.contains(&k.0) || self.entries.get(&k).is_some_and(|e| e.locked)
    }

    fn expands(&self, group: &[String], key: &str) -> bool {
        self.entries.get(&Self::key(group, key)).is_some_and(|e| e.expand)
    }

    /// Every (group, key, value) in the file, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (&[String], &str, &str)> {
        self.entries.iter().filter_map(|((g, k), e)| {
            let g: &[String] = if g.len() == 1 && g[0] == DEFAULT_GROUP { &[] } else { g };
            Some((g, k.as_str(), e.value.as_deref()?))
        })
    }
}

pub fn parse(text: &str) -> KDoc {
    let mut doc = KDoc::default();
    let mut group = vec![DEFAULT_GROUP.to_string()];
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[$i]" {
            doc.locked = true;
            continue;
        }
        if line.starts_with('[') {
            group = parse_group(line);
            if line.ends_with("[$i]") {
                doc.locked_groups.insert(group.clone());
            }
            continue;
        }
        // `Key[$e]`, `Key[$i]` are flags; `Key[es]` is a translation we skip.
        let (lhs, value) = line.split_once('=').unwrap_or((line, ""));
        let lhs = lhs.trim_end();
        let (key, flags) = match lhs.rfind("[$").filter(|_| lhs.ends_with(']')) {
            Some(i) => (&lhs[..i], &lhs[i + 2..lhs.len() - 1]),
            None if lhs.ends_with(']') => continue,
            None => (lhs, ""),
        };
        if !line.contains('=') && !flags.contains('d') {
            continue;
        }
        doc.entries.insert(
            (group.clone(), key.trim().to_string()),
            Entry {
                value: (!flags.contains('d')).then(|| unescape(value.trim_start())),
                locked: flags.contains('i'),
                expand: flags.contains('e'),
            },
        );
    }
    doc
}

fn parse_group(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.strip_prefix('[') {
        let Some(end) = start.find(']') else { break };
        let name = &start[..end];
        if !name.starts_with('$') {
            parts.push(name.replace("\\x5d", "]").replace("\\x5b", "["));
        }
        rest = &start[end + 1..];
    }
    parts
}

fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut it = v.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('s') => out.push(' '),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(';') => out.push_str("\\;"),
            Some(',') => out.push_str("\\,"),
            Some('x') => {
                let hex: String = it.by_ref().take(2).collect();
                match u8::from_str_radix(&hex, 16) {
                    Ok(b) => out.push(b as char),
                    Err(_) => {
                        out.push_str("\\x");
                        out.push_str(&hex);
                    }
                }
            }
            Some(o) => {
                out.push('\\');
                out.push(o);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Signs of a file that KDE itself would misread: saving it would move keys
/// to the wrong group or drop half of it.
pub fn damage(bytes: &[u8]) -> Option<String> {
    if bytes.contains(&0) {
        return Some(tr!("contiene datos que no son texto"));
    }
    if bytes.len() > 16 << 20 {
        return Some(tr!("es demasiado grande para ser una configuración"));
    }
    let text = String::from_utf8_lossy(bytes);
    let broken = text
        .lines()
        .position(|l| l.trim_start().starts_with('[') && !l.trim_end().ends_with(']') && !l.contains('='));
    broken.map(|n| tr!("la línea {} está cortada", n + 1))
}

/// Saves (or removes, when `value` is None) one key and proves it: the file
/// must say so afterwards and keep every other key. If not, the file goes
/// back to how it was.
pub fn write(path: &Path, group: &[String], key: &str, value: Option<&str>) -> Result<(), String> {
    let before = match std::fs::read(path) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    if let Some(d) = before.as_deref().and_then(damage) {
        return Err(tr!("el archivo está dañado y no se ha tocado: {}", d));
    }
    let old = parse(&String::from_utf8_lossy(before.as_deref().unwrap_or_default()));
    // The tool drops the mark that expands "$HOME", so it is written out.
    let value = value.map(|v| match old.expands(group, key) {
        true => crate::fsutil::expand_vars(v),
        false => v.to_string(),
    });
    let done = tool(path, group, key, value.as_deref()).and_then(|()| {
        let now = parse(&String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()));
        let kept = match (&value, now.lookup(group, key)) {
            (Some(v), Lookup::Value(n)) => unescape(n.trim()) == unescape(v.trim()) || n.trim() == v.trim(),
            // An empty value may be stored as nothing at all.
            (Some(v), _) => v.is_empty(),
            (None, Lookup::Value(_)) => false,
            (None, _) => true,
        };
        let target = KDoc::key(group, key);
        let lost = old
            .entries
            .keys()
            .find(|k| **k != target && !now.entries.contains_key(*k));
        match (kept, lost) {
            (true, None) => Ok(()),
            (false, _) => Err(tr!("KDE no guardó el valor")),
            (_, Some((_, k))) => Err(tr!("al guardar se habría perdido «{}»", k)),
        }
    });
    if done.is_err() {
        let _ = match &before {
            Some(b) if std::fs::read(path).ok().as_ref() != Some(b) => crate::fsutil::atomic_write(path, b),
            None if path.exists() => std::fs::remove_file(path),
            _ => Ok(()),
        };
    }
    done
}

fn tool(path: &Path, group: &[String], key: &str, value: Option<&str>) -> Result<(), String> {
    let bin = "kwriteconfig6";
    let mut cmd = Command::new(bin);
    // KConfig names its change signal after the file argument, and programs
    // listen on the short name: an absolute path would notify nobody.
    let config_home = crate::fsutil::expand("$XDG_CONFIG_HOME");
    cmd.arg("--file").arg(path.strip_prefix(&config_home).unwrap_or(path));
    for g in group {
        cmd.arg("--group").arg(g);
    }
    cmd.arg("--key").arg(key).arg("--notify");
    match value {
        // A value starting with '-' would be read as an option.
        Some(v) => cmd.arg("--").arg(v),
        None => cmd.arg("--delete"),
    };
    let out = cmd.output().map_err(|e| format!("{bin}: {e}"))?;
    match out.status.success() {
        true => Ok(()),
        false => Err(match String::from_utf8_lossy(&out.stderr).trim() {
            "" => tr!("no se pudo guardar; puede que el archivo sea de solo lectura"),
            e => e.to_string(),
        }),
    }
}
