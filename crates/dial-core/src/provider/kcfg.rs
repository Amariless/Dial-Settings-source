//! KDE settings from the `.kcfg` schemas installed with Plasma and its apps.
//! `data/kde.toml` says which file each schema writes and where it belongs;
//! schemas it doesn't know still show up, under the app that ships them.

use std::collections::HashMap;

use roxmltree::{Document, Node};
use serde::Deserialize;
use serde_json::Value;

use super::KDE;
use crate::descriptor::*;
use crate::i18n::humanize;

#[derive(Deserialize)]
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
    #[serde(default)]
    apply: Vec<Vec<String>>,
}

pub fn generate() -> Vec<Descriptor> {
    let table: Table = toml::from_str(crate::data::text("kde.toml").as_deref().unwrap_or("schema = {}"))
        .expect("data/kde.toml is valid");
    let mut files: Vec<_> = std::fs::read_dir("/usr/share/config.kcfg")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|p| {
            let stem = p.file_stem()?.to_str()?;
            let schema = table.schema.get(stem).cloned().unwrap_or_default();
            if p.extension()? != "kcfg" || schema.skip {
                return None;
            }
            let mut parsed = parse(&std::fs::read_to_string(p).ok()?, None)?;
            let rc = schema.rc.or(parsed.file)?;
            parsed.settings.iter_mut().for_each(|s| s.advanced |= schema.advanced);
            let known = table.schema.contains_key(stem);
            let id = stem.trim_end_matches("settings").trim_end_matches(['-', '_']);
            (!parsed.settings.is_empty()).then(|| Descriptor {
                app: AppInfo {
                    id: format!("kde.{id}"),
                    name: schema.name.unwrap_or_else(|| humanize(id)),
                    category: schema
                        .category
                        .unwrap_or(if known { Category::System } else { Category::Discovered }),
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
                setting: parsed.settings,
            })
        })
        .collect()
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
        let name = c.attribute("name")?;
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
