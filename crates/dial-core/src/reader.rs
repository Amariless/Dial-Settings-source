//! Reads current values in bulk: every file, GSettings schema and D-Bus
//! object is loaded once per batch, and commands run in parallel.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::Value;

use crate::backend::{command, dbus, gsettings, json, kconfig, lines, screens, toml as tomlb, yaml};
use crate::descriptor::{Descriptor, Format, Kind, Setting, Source};
use crate::error::{Error, Result};
use crate::fsutil::expand;
use crate::value;

/// Current value of one setting.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    /// Set by the user (None = not set).
    pub stored: Option<Value>,
    /// What applies when the user sets nothing: a system-wide file, or the
    /// program's own default. None = unknown.
    pub fallback: Option<Value>,
    /// The administrator made it read-only.
    pub locked: bool,
}

impl Reading {
    pub fn effective(&self) -> Option<&Value> {
        self.stored.as_ref().or(self.fallback.as_ref())
    }

    /// The user changed it and we know what it would be otherwise.
    pub fn modified(&self) -> bool {
        matches!((&self.stored, &self.fallback), (Some(a), Some(b)) if !value::same(a, b))
    }
}

#[derive(Debug)]
enum Loaded {
    Tree(Value),
    Lines(lines::Doc),
    Kconfig(kconfig::KDoc),
    Table(HashMap<String, Value>),
    Missing,
    Failed(String),
}

#[derive(Default)]
pub struct Reader {
    files: HashMap<(Format, PathBuf), Loaded>,
    tables: HashMap<(Format, String), Loaded>,
    commands: HashMap<Vec<String>, std::result::Result<String, String>>,
}

pub fn parse_text(format: Format, text: &str) -> std::result::Result<Value, String> {
    match format {
        Format::Json => json::parse(text),
        Format::Toml => tomlb::parse(text),
        Format::Yaml => yaml::parse(text),
        _ => Err("not a tree format".into()),
    }
}

fn load(format: Format, path: &Path) -> Loaded {
    let text = match crate::fsutil::read_config(path) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
        Err(e) => return Loaded::Failed(e.to_string()),
    };
    match format {
        Format::Kconfig => Loaded::Kconfig(kconfig::parse(&text)),
        Format::Ini | Format::Keyvalue => Loaded::Lines(lines::parse(&text, format == Format::Ini)),
        _ => parse_text(format, &text).map_or_else(Loaded::Failed, Loaded::Tree),
    }
}

/// KDE reads `name` from these after the user's own file.
fn xdg_config_dirs() -> &'static [PathBuf] {
    static DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    DIRS.get_or_init(|| {
        let mut dirs = vec![expand("$XDG_CONFIG_HOME/kdedefaults")];
        let sys = std::env::var("XDG_CONFIG_DIRS")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or("/etc/xdg".into());
        for d in std::env::split_paths(&sys) {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
        dirs
    })
}

/// A file of KDE's with every layer: the user's, Plasma's and the system's.
pub fn kde_text(name: &str) -> String {
    let layers = xdg_config_dirs().iter().rev().map(|d| d.join(name));
    let texts = layers
        .chain([expand("$XDG_CONFIG_HOME").join(name)])
        .map(|p| crate::fsutil::read_config(&p).unwrap_or_default());
    let all: Vec<String> = texts.map(|b| String::from_utf8_lossy(&b).into_owned()).collect();
    all.join("\n")
}

pub fn kde_file(name: &str) -> kconfig::KDoc {
    kconfig::parse(&kde_text(name))
}

/// The command behind a reading. The arrangement of the screens comes out of
/// the same one as each screen's settings: once is enough.
fn asked(read: &[String]) -> Vec<String> {
    match read == ["@screens"] {
        true => vec!["kscreen-doctor".into(), "-o".into()],
        false => command::prepare(read, None),
    }
}

impl Reader {
    /// Runs every command the settings need, in parallel.
    pub fn prefetch<'a>(&mut self, d: &Descriptor, settings: impl IntoIterator<Item = &'a Setting>) {
        let mut todo: Vec<Vec<String>> = Vec::new();
        for s in settings {
            let is_cmd = s.kind != Kind::Action && d.source_for(s).is_some_and(|x| x.format == Format::Command);
            if let Some(read) = s.read.as_deref().filter(|_| is_cmd) {
                let argv = asked(read);
                if !self.commands.contains_key(&argv) && !todo.contains(&argv) {
                    todo.push(argv);
                }
            }
        }
        for chunk in todo.chunks(16) {
            let done: Vec<_> = std::thread::scope(|sc| {
                let hs: Vec<_> = chunk
                    .iter()
                    .map(|a| sc.spawn(|| command::run(a, command::READ_TIMEOUT)))
                    .collect();
                hs.into_iter()
                    .map(|h| h.join().unwrap_or_else(|_| Err("crashed".into())))
                    .collect()
            });
            self.commands.extend(chunk.iter().cloned().zip(done));
        }
    }

    pub fn read(&mut self, s: &Setting, src: &Source) -> Result<Reading> {
        let default = s.default.clone().map(|d| value::decode(s, src.format, d));
        let decode = |raw: Value| value::decode(s, src.format, raw);
        let key = s.key.as_deref().unwrap_or_default();
        match src.format {
            Format::Command => {
                let read = s.read.as_deref().unwrap_or_default();
                let argv = asked(read);
                let out = self
                    .commands
                    .entry(argv)
                    .or_insert_with_key(|a| command::run(a, command::READ_TIMEOUT))
                    .clone()
                    .map_err(|msg| Error::Command {
                        cmd: s.read.as_deref().unwrap_or_default().join(" "),
                        msg,
                    })?;
                let text = match &s.pattern {
                    None if read == ["@screens"] => Some(screens::text(&screens::from_doctor(&out))),
                    None => Some(out),
                    Some(p) => regex_lite::Regex::new(p).ok().and_then(|re| {
                        re.captures(&out)
                            .and_then(|c| c.get(1).or(c.get(0)))
                            .map(|m| m.as_str().into())
                    }),
                };
                // Printing nothing means "not set".
                let text = text.filter(|t| !t.is_empty());
                Ok(Reading {
                    stored: text.map(|t| decode(Value::String(t))),
                    fallback: default,
                    locked: false,
                })
            }
            Format::Gsettings | Format::Dbus => {
                let (target, path) = match src.format {
                    Format::Gsettings => (s.group_parts().concat(), String::new()),
                    _ => (
                        src.interface.clone().unwrap_or_default(),
                        src.path.clone().unwrap_or_default(),
                    ),
                };
                let table = self
                    .tables
                    .entry((src.format, format!("{target} {path}")))
                    .or_insert_with(|| {
                        match src.format {
                            Format::Gsettings => gsettings::read_schema(&target),
                            _ => dbus::read_all(&target, &path),
                        }
                        .map_or_else(Loaded::Failed, Loaded::Table)
                    });
                match table {
                    Loaded::Table(t) => Ok(Reading {
                        stored: t.get(key).cloned().map(decode),
                        fallback: default,
                        locked: false,
                    }),
                    Loaded::Failed(msg) => Err(Error::Command {
                        cmd: target,
                        msg: msg.clone(),
                    }),
                    _ => unreachable!(),
                }
            }
            _ => {
                let path = expand(src.path.as_deref().unwrap_or_default());
                let mut locked = false;
                let stored = self.in_file(s, src.format, &path, &mut locked)?;
                let mut fallback = None;
                let stored = match stored {
                    // Deleted on purpose: system-wide values don't apply.
                    Found::Deleted => None,
                    found => {
                        for p in self.fallback_files(src, &path) {
                            if let Found::Value(v) = self.in_file(s, src.format, &p, &mut locked)? {
                                fallback = Some(decode(v));
                                break;
                            }
                        }
                        match found {
                            Found::Value(v) => Some(decode(v)),
                            _ => None,
                        }
                    }
                };
                Ok(Reading {
                    stored,
                    fallback: fallback.or(default),
                    locked,
                })
            }
        }
    }

    fn fallback_files(&self, src: &Source, path: &Path) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = src.fallback.iter().map(|f| expand(f)).collect();
        if src.format == Format::Kconfig
            && let Ok(rel) = path.strip_prefix(expand("$XDG_CONFIG_HOME"))
        {
            out.extend(xdg_config_dirs().iter().map(|d| d.join(rel)));
        }
        out
    }

    fn in_file(&mut self, s: &Setting, format: Format, path: &Path, locked: &mut bool) -> Result<Found> {
        let key = s.key.as_deref().unwrap_or_default();
        let loaded = self
            .files
            .entry((format, path.to_path_buf()))
            .or_insert_with(|| load(format, path));
        Ok(match loaded {
            Loaded::Missing => Found::Absent,
            Loaded::Failed(msg) => {
                return Err(Error::Parse {
                    path: path.into(),
                    msg: msg.clone(),
                });
            }
            Loaded::Tree(doc) => json::get(doc, key).cloned().map_or(Found::Absent, Found::Value),
            Loaded::Lines(doc) => doc
                .get(&(s.group_parts().concat(), key.to_string()))
                .map_or(Found::Absent, |v| Found::Value(v.as_str().into())),
            Loaded::Kconfig(doc) => {
                let group = s.group_parts();
                *locked |= doc.is_locked(&group, key);
                match doc.lookup(&group, key) {
                    kconfig::Lookup::Absent => Found::Absent,
                    kconfig::Lookup::Deleted => Found::Deleted,
                    kconfig::Lookup::Value(v) => Found::Value(v.into()),
                }
            }
            Loaded::Table(_) => unreachable!("tables aren't files"),
        })
    }
}

enum Found {
    Absent,
    Deleted,
    Value(Value),
}
