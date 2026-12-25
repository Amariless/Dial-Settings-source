//! GSettings schemas (GTK and GNOME apps), read from their XML so titles,
//! ranges and choices come along. Desktop-wide ones that matter on Plasma are
//! placed by the curated layer; the rest stays under its own app.

use std::collections::{BTreeMap, HashMap};

use roxmltree::{Document, Node};

use crate::backend::gsettings as gv;
use crate::descriptor::*;
use crate::i18n::{Catalog, humanize};

/// GNOME Shell / GNOME session schemas: no effect outside GNOME.
const GNOME_ONLY: [&str; 12] = [
    "org.gnome.desktop.a11y",
    "org.gnome.desktop.app-folders",
    "org.gnome.desktop.background",
    "org.gnome.desktop.break",
    "org.gnome.desktop.lockdown",
    "org.gnome.desktop.notifications",
    "org.gnome.desktop.peripherals",
    "org.gnome.desktop.screen",
    "org.gnome.desktop.search",
    "org.gnome.desktop.session",
    "org.gnome.desktop.wm",
    "org.gnome.desktop.input-sources",
];

pub fn generate() -> Vec<Descriptor> {
    if crate::fsutil::which("gsettings").is_none() {
        return Vec::new();
    }
    let tr = Catalog::load(|n| {
        n.starts_with("gsettings-desktop") || matches!(n, "gtk30" | "gtk40" | "virt-manager" | "missioncenter")
    });
    let mut files: Vec<_> = std::fs::read_dir("/usr/share/glib-2.0/schemas")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    let texts: Vec<String> = files
        .iter()
        .filter(|p| p.to_string_lossy().ends_with(".gschema.xml") || p.to_string_lossy().ends_with(".enums.xml"))
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .collect();
    let docs: Vec<Document> = texts
        .iter()
        .filter_map(|t| {
            Document::parse_with_options(
                t,
                roxmltree::ParsingOptions {
                    allow_dtd: true,
                    ..Default::default()
                },
            )
            .ok()
        })
        .collect();

    let mut enums: HashMap<&str, Vec<&str>> = HashMap::new();
    for n in docs
        .iter()
        .flat_map(|d| d.descendants())
        .filter(|n| n.tag_name().name() == "enum")
    {
        if let Some(id) = n.attribute("id") {
            enums.insert(id, n.children().filter_map(|v| v.attribute("nick")).collect());
        }
    }

    let mut apps: BTreeMap<String, Descriptor> = BTreeMap::new();
    for schema in docs
        .iter()
        .flat_map(|d| d.descendants())
        .filter(|n| n.tag_name().name() == "schema")
    {
        let Some(id) = schema.attribute("id") else {
            continue;
        };
        // Relocatable schemas have no fixed path, so nothing to read.
        if schema.attribute("path").is_none()
            || GNOME_ONLY.iter().any(|g| id.starts_with(g))
            || id.contains(".Debug")
            || id.contains(".Inspector")
        {
            continue;
        }
        let app = app_of(id);
        let d = apps.entry(app.clone()).or_insert_with(|| Descriptor {
            app: AppInfo {
                name: humanize(app.rsplit('.').next().unwrap_or(&app)),
                id: format!("gsettings.{app}"),
                category: Category::Discovered,
                ..Default::default()
            },
            source: vec![Source {
                id: "gsettings".into(),
                format: Format::Gsettings,
                ..Default::default()
            }],
            setting: Vec::new(),
        });
        let page = id
            .strip_prefix(&app)
            .map(|r| r.trim_start_matches('.'))
            .filter(|r| !r.is_empty())
            .map(humanize);
        for k in schema.children().filter(|n| n.tag_name().name() == "key") {
            d.setting.extend(key(k, id, page.clone(), &enums, &tr));
        }
    }
    apps.into_values().filter(|d| !d.setting.is_empty()).collect()
}

/// "org.virt-manager.virt-manager.console" -> "org.virt-manager.virt-manager".
fn app_of(schema: &str) -> String {
    if schema.starts_with("org.gnome.") || schema.starts_with("org.gtk.") {
        return schema.into();
    }
    schema.split('.').take(3).collect::<Vec<_>>().join(".")
}

fn key(k: Node, schema: &str, page: Option<String>, enums: &HashMap<&str, Vec<&str>>, tr: &Catalog) -> Option<Setting> {
    let name = k.attribute("name")?;
    let text = |tag: &str| {
        k.children()
            .find(|c| c.tag_name().name() == tag)
            .and_then(|c| c.text())
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|t| !t.is_empty())
    };
    let default = text("default").map(|t| gv::parse(&t));
    let choices: Vec<&str> = match k.attribute("enum").and_then(|e| enums.get(e)) {
        Some(v) => v.clone(),
        None => k
            .children()
            .filter(|c| c.tag_name().name() == "choices")
            .flat_map(|c| c.children().filter_map(|x| x.attribute("value")))
            .collect(),
    };
    let kind = match k.attribute("type") {
        _ if !choices.is_empty() => Kind::Enum,
        Some("b") => Kind::Bool,
        Some("i" | "u" | "x" | "t" | "n" | "q" | "y") => Kind::Int,
        Some("d") => Kind::Float,
        Some("s") => Kind::String,
        Some("as") => Kind::List,
        _ => return None,
    };
    let range = k.children().find(|c| c.tag_name().name() == "range");
    let edge = |a: &str| range.and_then(|r| r.attribute(a)).and_then(|v| v.parse().ok());
    let summary = text("summary");
    Some(Setting {
        id: format!("{}.{name}", schema.rsplit('.').next().unwrap_or(schema)),
        title: summary.as_deref().map_or_else(|| humanize(name), |s| tr.tr(s)),
        description: text("description")
            .filter(|d| Some(d) != summary.as_ref())
            .map(|d| tr.tr(&d)),
        page,
        keywords: vec![name.into(), schema.into()],
        kind,
        key: Some(name.into()),
        group: Some(GroupPath::One(schema.into())),
        default,
        min: edge("min"),
        max: edge("max"),
        options: choices
            .iter()
            .map(|c| EnumOption {
                value: (*c).into(),
                label: humanize(c),
            })
            .collect(),
        ..Default::default()
    })
}
