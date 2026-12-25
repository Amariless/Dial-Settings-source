//! KDE settings from the `.kcfg` schemas installed with Plasma and its apps.
//! `data/kde.toml` says which file each schema writes and where it belongs;
//! schemas it doesn't know still show up, under the app that ships them.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use roxmltree::{Document, Node};
use serde::Deserialize;
use serde_json::Value;

use super::KDE;
use crate::descriptor::*;
use crate::guard::{Known, Lock};
use crate::i18n::humanize;

#[derive(Deserialize, Default)]
struct Table {
    schema: HashMap<String, Schema>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
struct Schema {
    #[serde(default)]
    skip: bool,
    name: Option<String>,
    /// Config file, for schemas that leave it to the program.
    rc: Option<String>,
    topic: Option<String>,
    page: Option<String>,
    icon: Option<String>,
    #[serde(default)]
    category: Option<Category>,
    #[serde(default)]
    advanced: bool,
    /// Ships with a program that may simply not be installed.
    #[serde(default)]
    optional: bool,
    #[serde(default)]
    apply: Vec<Vec<String>>,
}

/// Every folder that may hold schemas. A test root stands for the whole disk.
fn folders(root: &Path) -> Vec<PathBuf> {
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let extra = std::env::split_paths(&dirs).filter(|_| root == Path::new("/"));
    let mut out: Vec<PathBuf> = Vec::new();
    for d in extra.chain([root.join("usr/local/share"), root.join("usr/share")]) {
        let d = d.join("config.kcfg");
        if d.is_absolute() && !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

pub fn generate(root: &Path) -> Vec<Descriptor> {
    let table: Table = toml::from_str(&crate::data::text("kde.toml").unwrap_or_default()).unwrap_or_default();
    let mut files: BTreeMap<String, PathBuf> = BTreeMap::new();
    for e in folders(root)
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
    {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "kcfg")
            && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
        {
            files.entry(stem.to_string()).or_insert(p);
        }
    }
    files
        .iter()
        .filter_map(|(stem, p)| {
            let schema = table.schema.get(stem).cloned().unwrap_or_default();
            if schema.skip {
                return None;
            }
            let mut parsed = parse(&std::fs::read_to_string(p).ok()?, None)?;
            // What the schema says today wins over what we wrote down.
            let rc = parsed.file.take().or(schema.rc.clone())?;
            // A name is expected; a path could point anywhere.
            if rc.contains("..") || rc.starts_with('/') {
                return None;
            }
            for s in &mut parsed.settings {
                s.advanced |= schema.advanced;
                s.schema = Some(p.to_string_lossy().into_owned());
            }
            let known = table.schema.contains_key(stem);
            (!parsed.settings.is_empty()).then(|| describe(stem, schema, known, rc, parsed.settings))
        })
        .collect()
}

fn describe(stem: &str, schema: Schema, known: bool, rc: String, setting: Vec<Setting>) -> Descriptor {
    let id = app_id(stem);
    let category = if known { Category::System } else { Category::Discovered };
    Descriptor {
        app: AppInfo {
            name: schema.name.map_or_else(|| humanize(&id[4..]), |n| crate::lang::t(&n)),
            id,
            category: schema.category.unwrap_or(category),
            icon: schema.icon,
            topic: schema.topic,
            page: schema.page,
            ..Default::default()
        },
        source: vec![Source {
            id: "rc".into(),
            format: Format::Kconfig,
            path: Some(format!("$XDG_CONFIG_HOME/{rc}")),
            apply: schema.apply,
            ..Default::default()
        }],
        setting,
    }
}

fn app_id(stem: &str) -> String {
    let id = stem.trim_end_matches("settings").trim_end_matches(['-', '_']);
    format!("kde.{id}")
}

/// Settings that the newest version Dial knows had and this one, newer
/// still, doesn't. They stay in their place, locked, instead of vanishing.
pub fn ghosts(bases: &mut Vec<Descriptor>, known: &Known, titled: impl Fn(&str, &str) -> bool) {
    let table: Table = toml::from_str(&crate::data::text("kde.toml").unwrap_or_default()).unwrap_or_default();
    for (stem, schema) in table.schema.into_iter().filter(|(_, s)| !s.skip) {
        let id = app_id(&stem);
        let at = bases.iter().position(|d| d.app.id == id);
        if at.is_none() && schema.optional {
            continue;
        }
        let here = |s: &str| at.is_some_and(|i| bases[i].setting(s).is_some());
        let mut gone: Vec<Setting> = known
            .latest(&id)
            .filter(|(s, _)| titled(&id, s) && !here(s))
            .map(|(s, seen)| Setting {
                id: s.into(),
                title: s.into(),
                kind: seen.kind,
                key: Some(s.rsplit('.').next().unwrap_or(s).into()),
                lock: Some(Lock::Gone),
                ..Default::default()
            })
            .collect();
        gone.sort_by(|a, b| a.id.cmp(&b.id));
        match at {
            _ if gone.is_empty() => {}
            Some(i) => bases[i].setting.extend(gone),
            None => {
                let rc = schema.rc.clone().unwrap_or_else(|| "kdeglobals".into());
                bases.push(describe(&stem, schema, true, rc, gone));
            }
        }
    }
}

/// The setting as `text`, its schema, declares it now.
pub fn find(text: &str, s: &Setting, plugin: bool) -> Option<Setting> {
    let group = s.group_parts();
    let name = plugin.then(|| group.concat());
    let all = parse(text, name.as_deref())?.settings;
    all.into_iter().find(|x| x.key == s.key && x.group_parts() == group)
}

pub struct Parsed {
    pub file: Option<String>,
    pub settings: Vec<Setting>,
}

/// Parses a KConfigXT schema. `group` replaces the schema's group: KWin
/// effects and scripts store theirs under "Effect-x" / "Script-x".
pub fn parse(text: &str, group: Option<&str>) -> Option<Parsed> {
    // Some schemas carry a DOCTYPE; roxmltree never fetches it.
    let doc = Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .ok()?;
    let root = doc.root_element();
    let file = child(root, "kcfgfile")
        .and_then(|f| f.attribute("name"))
        .filter(|n| !n.is_empty())
        .map(str::to_string);
    let mut settings = Vec::new();
    for g in root.children().filter(|n| n.tag_name().name() == "group") {
        let name = group.or(g.attribute("name")).unwrap_or("");
        // Groups named at run time ("$(id)") have no fixed address.
        if name.contains("$(") {
            continue;
        }
        let parts: Vec<String> = match (group, g.attribute("parentGroupName")) {
            (None, Some(p)) => vec![p.into(), name.into()],
            _ => name.split("][").map(str::to_string).collect(),
        };
        for e in g.children().filter(|n| n.tag_name().name() == "entry") {
            if let Some(s) = entry(e, &parts, group.is_some()) {
                if !settings.iter().any(|o: &Setting| o.id == s.id) {
                    settings.push(s);
                }
            }
        }
    }
    Some(Parsed { file, settings })
}

fn child<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.children().find(|c| c.tag_name().name() == name)
}

fn text(n: Node, name: &str) -> Option<String> {
    n.children()
        .filter(|c| c.tag_name().name() == name)
        .filter_map(|c| c.text())
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .find(|t| !t.is_empty())
}

fn entry(e: Node, group: &[String], bare_id: bool) -> Option<Setting> {
    let key = e.attribute("key").or(e.attribute("name"))?;
    if key.contains("$(") || e.attribute("hidden") == Some("true") || child(e, "parameter").is_some() {
        return None;
    }
    let ty = e.attribute("type").unwrap_or("String").to_lowercase();
    let mut kind = match ty.as_str() {
        "bool" => Kind::Bool,
        "int" | "uint" | "longlong" | "ulonglong" | "int64" | "uint64" => Kind::Int,
        "double" => Kind::Float,
        "enum" => Kind::Enum,
        "color" => Kind::Color,
        "font" => Kind::Font,
        "path" | "url" => Kind::Path,
        "stringlist" | "pathlist" | "urllist" | "intlist" => Kind::List,
        "string" | "password" | "time" => Kind::String,
        _ => return None, // geometry, dates: program state, not settings
    };
    let mut options = Vec::new();
    let mut names = Vec::new();
    for c in child(e, "choices")
        .into_iter()
        .flat_map(|c| c.children())
        .filter(|c| c.tag_name().name() == "choice")
    {
        let Some(name) = c.attribute("name") else { continue };
        let label = text(c, "label").map_or_else(|| humanize(name), |l| KDE.tr(&l));
        names.push(name);
        options.push(EnumOption {
            value: c.attribute("value").unwrap_or(name).into(),
            label,
        });
    }
    if kind == Kind::Enum && options.is_empty() {
        kind = Kind::Int;
    }
    let default = child(e, "default")
        .filter(|d| d.attribute("code") != Some("true"))
        .map(|d| {
            let t = d.text().unwrap_or("").trim();
            match kind {
                Kind::Bool => Value::Bool(t.eq_ignore_ascii_case("true")),
                Kind::Int => t.parse::<i64>().map_or(Value::Null, Value::from),
                Kind::Float => t.parse::<f64>().map_or(Value::Null, Value::from),
                Kind::Enum => {
                    // By position, by name (maybe a C++ path: "Options::Click") or by value.
                    let last = |s: &str| s.rsplit("::").next().unwrap_or(s).to_string();
                    let at = t.parse().ok().or_else(|| names.iter().position(|n| last(n) == last(t)));
                    let o = at
                        .and_then(|i: usize| options.get(i))
                        .or_else(|| options.iter().find(|o| o.value == t));
                    o.map_or(Value::Null, |o| o.value.clone())
                }
                _ => t.into(),
            }
        });
    // Without a declared default, KConfigXT uses the type's empty value.
    let default = match (default, kind, child(e, "default").is_some()) {
        (Some(Value::Null), ..) => None,
        (None, Kind::Bool, false) => Some(false.into()),
        (None, Kind::String | Kind::List | Kind::Path, false) => Some("".into()),
        (d, ..) => d,
    };
    // A color default may be a C++ or SVG name: keep only real values.
    let default =
        default.filter(|d| kind != Kind::Color || d.as_str().is_some_and(|t| crate::value::color_to_hex(t).is_some()));
    let label = text(e, "label");
    let help = text(e, "whatsthis").or_else(|| text(e, "tooltip"));
    // Some schemas put a paragraph in <label>: use it as the description.
    let (title, description) = match (label, help) {
        (Some(l), h) if l.len() <= 90 => (Some(l), h),
        (Some(l), h) => (None, Some(h.unwrap_or(l))),
        (None, Some(h)) if h.len() <= 60 => (Some(h), None),
        (None, h) => (None, h),
    };
    let num = |n: &str| text(e, n).and_then(|t| t.parse::<f64>().ok());
    Some(Setting {
        id: if bare_id || group.concat().is_empty() {
            key.into()
        } else {
            format!("{}.{key}", group.join("/"))
        },
        advanced: title.is_none(),
        title: title
            .as_deref()
            .map_or_else(|| humanize(key), |t| KDE.tr(t).trim_end_matches('.').to_string()),
        description: description
            .map(|d| KDE.tr(&d))
            .filter(|d| Some(d.as_str()) != title.as_deref()),
        keywords: vec![key.into()],
        kind,
        key: Some(key.into()),
        group: match group {
            [] => None,
            [one] if one.is_empty() => None,
            [one] => Some(GroupPath::One(one.clone())),
            many => Some(GroupPath::Nested(many.to_vec())),
        },
        default,
        min: num("min"),
        max: num("max"),
        options,
        ..Default::default()
    })
}
