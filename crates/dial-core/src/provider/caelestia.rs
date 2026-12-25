//! Caelestia's options, taken from its own settings app (Nexus): the QML
//! pages carry the label, help text, range and option path of each control,
//! and the shell ships the translations. Nothing here is a fixed list, so it
//! follows whatever version is installed.

use std::collections::HashMap;
use std::path::Path;

use regex_lite::Regex;
use serde_json::Value;

use crate::backend::json;
use crate::descriptor::*;
use crate::fsutil::expand;
use crate::i18n::{humanize, languages};
use crate::lang::t;

const CONFIG: &str = "$XDG_CONFIG_HOME/caelestia/shell.json";

pub fn generate() -> Vec<Descriptor> {
    let root = ["$XDG_CONFIG_HOME/quickshell/caelestia", "/etc/xdg/quickshell/caelestia"]
        .iter()
        .map(|p| expand(p))
        .find(|p| p.join("shell.qml").exists());
    let (Some(root), Ok(text)) = (root, std::fs::read_to_string(expand(CONFIG))) else {
        return Vec::new();
    };
    let Ok(current) = json::parse(&text) else {
        return Vec::new();
    };

    let tr = translations(&root, &languages());
    // The names of its pages are known in Spanish, like the rest of Dial's
    // own texts: that is what puts them in order in any language.
    let pages = translations(&root, &["es".into()]);
    let mut files = Vec::new();
    collect(&root.join("modules/nexus/pages"), &mut files);
    files.sort();
    let mut setting: Vec<Setting> = Vec::new();
    for f in &files {
        let Ok(qml) = std::fs::read_to_string(f) else {
            continue;
        };
        let page = f.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        for s in scan(&qml, page, &tr, &pages, &current) {
            match setting.iter_mut().find(|o| o.key == s.key) {
                // The same option on two pages: keep the one that says more.
                Some(o) if o.description.is_none() && s.description.is_some() => *o = s,
                Some(_) => {}
                None => setting.push(s),
            }
        }
    }
    // Options in the file that no page shows, so nothing is left out.
    leaves(&current, String::new(), &mut |key, v| {
        if !setting.iter().any(|s| s.key.as_deref() == Some(&key)) {
            let last = key.rsplit('.').next().unwrap_or(&key);
            let parent = key.rsplit('.').nth(1).map(humanize);
            setting.push(Setting {
                id: key.clone(),
                title: humanize(last),
                page: Some(t("Sin describir")),
                section: parent,
                advanced: true,
                kind: super::discover::kind_of(last, v),
                key: Some(key),
                ..Default::default()
            });
        }
    });
    let defaults = cpp_defaults(&root);
    for s in &mut setting {
        if let Some(v) = s.key.as_ref().and_then(|k| defaults.get(k)) {
            s.default = Some(v.clone());
        }
        if s.kind == Kind::Int && s.default.as_ref().is_some_and(|d| d.is_f64()) {
            s.kind = Kind::Float;
        }
    }
    setting.retain(|s| !s.looks_secret() && !s.id.ends_with("HistoryJson"));
    vec![Descriptor {
        app: AppInfo {
            id: "caelestia".into(),
            name: "Caelestia".into(),
            category: Category::Projects,
            icon: Some("preferences-desktop-plasma".into()),
            description: Some(t("El shell que dibuja la barra, el lanzador, el panel y los avisos.")),
            ..Default::default()
        },
        source: vec![Source {
            id: "shell".into(),
            format: Format::Json,
            path: Some(CONFIG.into()),
            ..Default::default()
        }],
        setting,
    }]
}

fn collect(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|x| x == "qml") {
            out.push(p);
        }
    }
}

fn leaves(v: &Value, prefix: String, f: &mut impl FnMut(String, &Value)) {
    match v {
        Value::Object(m) if !m.is_empty() => {
            for (k, x) in m {
                let k = crate::backend::escape_segment(k);
                leaves(x, if prefix.is_empty() { k } else { format!("{prefix}.{k}") }, f);
            }
        }
        Value::Object(_) | Value::Null => {}
        _ => f(prefix, v),
    }
}

/// Defaults live in the shell's C++ plugin. The sources are around when the
/// shell was built or is updated here; without them, defaults stay unknown.
fn cpp_defaults(root: &Path) -> HashMap<String, Value> {
    const DIR: &str = "plugin/src/Caelestia/Config";
    let places = [
        root.to_path_buf(),
        expand("$XDG_CONFIG_HOME/caelestia-update/repo/shell"),
        expand("~/caelestia-kde/shell"),
    ];
    let class = Regex::new(r"(?m)^class (\w+)\b[^;\n]*(?:\{|\n)").unwrap();
    let prop = Regex::new(r"CONFIG_(?:GLOBAL_)?PROPERTY\((bool|int|qreal|double|QString), (\w+), ([^\n]+)\)").unwrap();
    let choice = Regex::new(r"CONFIG_(?:GLOBAL_)?ENUM_PROPERTY\(\w+, (\w+), \w+::(\w+)\)").unwrap();
    let sub = Regex::new(r"CONFIG_(?:GLOBAL_)?SUBOBJECT\((\w+), (\w+)\)").unwrap();
    #[derive(Default)]
    struct Class {
        values: Vec<(String, Value)>,
        children: Vec<(String, String)>,
    }
    let mut classes: HashMap<String, Class> = HashMap::new();
    // A copy may hold only the files someone changed: read them all, with the
    // installed one last so it wins.
    for f in places
        .iter()
        .rev()
        .flat_map(|p| std::fs::read_dir(p.join(DIR)).into_iter().flatten().flatten())
        .filter(|f| f.path().extension().is_some_and(|x| x == "hpp"))
    {
        let text = std::fs::read_to_string(f.path()).unwrap_or_default();
        let starts: Vec<_> = class
            .captures_iter(&text)
            .map(|c| (c.get(0).unwrap().start(), c[1].to_string()))
            .collect();
        for (i, (at, name)) in starts.iter().enumerate() {
            let body = &text[*at..starts.get(i + 1).map_or(text.len(), |n| n.0)];
            let mut c = Class::default();
            for m in prop.captures_iter(body) {
                let t = m[3].trim();
                let v = match &m[1] {
                    "QString" => t
                        .strip_prefix("u\"")
                        .and_then(|t| t.strip_suffix("\"_s"))
                        .filter(|t| !t.contains('\\'))
                        .map(Value::from),
                    _ => serde_json::from_str(t)
                        .ok()
                        .filter(|v: &Value| v.is_boolean() || v.is_number()),
                };
                c.values.extend(v.map(|v| (m[2].to_string(), v)));
            }
            c.values
                .extend(choice.captures_iter(body).map(|m| (m[1].to_string(), m[2].into())));
            c.children
                .extend(sub.captures_iter(body).map(|m| (m[2].to_string(), m[1].to_string())));
            classes.insert(name.clone(), c);
        }
    }
    fn flatten(classes: &HashMap<String, Class>, class: &str, at: &str, depth: u8, out: &mut HashMap<String, Value>) {
        let Some(c) = classes.get(class).filter(|_| depth < 8) else {
            return;
        };
        out.extend(c.values.iter().map(|(k, v)| (format!("{at}{k}"), v.clone())));
        for (name, ty) in &c.children {
            flatten(classes, ty, &format!("{at}{name}."), depth + 1, out);
        }
    }
    let mut out = HashMap::new();
    flatten(&classes, "ConfigRoot", "", 0, &mut out);
    out
}

/// Qt Linguist source files: `<source>` followed by `<translation>`.
fn translations(root: &Path, languages: &[String]) -> HashMap<String, String> {
    let Some(text) = languages
        .iter()
        .find_map(|l| std::fs::read_to_string(root.join(format!("translations/caelestia_{l}.ts"))).ok())
    else {
        return HashMap::new();
    };
    let plain = |s: &str| {
        s.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&")
    };
    let mut out = HashMap::new();
    for m in text.split("<message").skip(1) {
        let src = m.split_once("<source>").and_then(|(_, r)| r.split_once("</source>"));
        let dst = m
            .split_once("<translation>")
            .and_then(|(_, r)| r.split_once("</translation>"));
        if let (Some((s, _)), Some((t, _))) = (src, dst)
            && !t.is_empty()
        {
            out.entry(plain(s)).or_insert_with(|| plain(t));
        }
    }
    out
}

/// Control blocks of one page, in order.
fn scan(
    qml: &str,
    page: &str,
    tr: &HashMap<String, String>,
    pages: &HashMap<String, String>,
    current: &Value,
) -> Vec<Setting> {
    const ROWS: [&str; 6] = [
        "ToggleRow",
        "StepperRow",
        "DoubleStepperRow",
        "SelectRow",
        "TextFieldRow",
        "SliderRow",
    ];
    let say = |s: &str| tr.get(s).cloned().unwrap_or_else(|| s.to_string());
    let re = |p: &str| Regex::new(p).expect("constant pattern");
    let text = re(r#"(?m)^\s*(label|text|subtext|title):\s*qsTr\("((?:[^"\\]|\\.)*)"\)"#);
    let assign = re(r"GlobalConfig\.([A-Za-z0-9_.]+?)\s*=[^=]");
    let reset = re(r#"node:\s*GlobalConfig\.([A-Za-z0-9_.]+),\s*setting:\s*"(\w+)""#);
    let num = |b: &str, n: &str| {
        re(&format!(r"(?m)^\s*{n}:\s*(-?[\d.]+)\s*$"))
            .captures(b)
            .and_then(|c| c[1].parse::<f64>().ok())
    };
    let divisor = re(r"Config\.[A-Za-z0-9_.?]+\s*(?:\?\?\s*[\d.]+\)?)?\s*/\s*(\d+)");
    let percent = re(r"Config\.[A-Za-z0-9_.?]+\s*(?:\?\?\s*[\d.]+\)?)?\s*\*\s*100\b");
    let fallback = re(r#"Config\.[A-Za-z0-9_.?]+\s*\?\?\s*("[^"]*"|true|false|-?[\d.]+)"#);

    let title = re(r#"(?m)^\s{0,8}title:\s*qsTr\("([^"]+)"\)"#)
        .captures(qml)
        .map(|c| c[1].to_string());
    let page_title = title.unwrap_or_else(|| {
        humanize(
            page.trim_end_matches("Page")
                .trim_end_matches("Panel")
                .trim_start_matches("Bar"),
        )
    });
    let page_title = match pages.get(&page_title).map(|p| (p, t(p))) {
        // Its own translation is better than none of ours.
        Some((p, ours)) if ours != *p || crate::lang::current() == "es" => ours,
        _ => say(&page_title),
    };
    let mut section: Option<String> = None;
    let mut out: Vec<Setting> = Vec::new();
    let lines: Vec<&str> = qml.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let Some(name) = line.trim().strip_suffix('{').map(str::trim) else {
            continue;
        };
        if name != "SectionHeader" && !ROWS.contains(&name) {
            continue;
        }
        // A block ends at the closing brace with the same indentation.
        let indent = line.len() - line.trim_start().len();
        let end = lines[i + 1..]
            .iter()
            .position(|l| l.trim() == "}" && l.len() - l.trim_start().len() == indent)
            .unwrap_or(0);
        let block = lines[i + 1..i + 1 + end].join("\n");
        let mut label = None;
        let mut sub = None;
        for c in text.captures_iter(&block) {
            let slot = if &c[1] == "subtext" { &mut sub } else { &mut label };
            slot.get_or_insert_with(|| say(&c[2].replace("\\\"", "\"").replace("\\n", " ")));
        }
        if name == "SectionHeader" {
            section = label;
            continue;
        }
        let Some(title) = label else { continue };
        let Some(key) = assign
            .captures(&block)
            .map(|c| c[1].to_string())
            .or_else(|| reset.captures(&block).map(|c| format!("{}.{}", &c[1], &c[2])))
        else {
            continue;
        };
        let mut s = Setting {
            id: key.clone(),
            title,
            description: sub,
            page: Some(page_title.clone()),
            section: section.clone(),
            keywords: vec![key.rsplit('.').next().unwrap_or(&key).into()],
            key: Some(key.clone()),
            default: fallback.captures(&block).and_then(|c| serde_json::from_str(&c[1]).ok()),
            ..Default::default()
        };
        match name {
            "ToggleRow" => {
                // A switch over a text or list option isn't a plain bool.
                if json::get(current, &key).is_some_and(|v| !v.is_boolean()) || block.contains("=== \"") {
                    continue;
                }
                s.kind = Kind::Bool;
                s.default = s.default.filter(Value::is_boolean);
            }
            "StepperRow" | "DoubleStepperRow" | "SliderRow" => {
                (s.min, s.max, s.step) = (num(&block, "from"), num(&block, "to"), num(&block, "stepSize"));
                let whole = [s.min, s.max, s.step].iter().flatten().all(|f| f.fract() == 0.0);
                if let Some(d) = divisor.captures(&block).and_then(|c| c[1].parse::<f64>().ok()) {
                    s.factor = Some(1.0 / d);
                } else if percent.is_match(&block) {
                    s.factor = Some(100.0);
                    s.unit = Some("%".into());
                }
                s.kind = if whole && name == "StepperRow" && s.step.is_some() {
                    Kind::Int
                } else {
                    Kind::Float
                };
                s.default = s.default.filter(Value::is_number);
                if json::get(current, &key).is_some_and(|v| !v.is_number()) {
                    continue;
                }
            }
            "SelectRow" => {
                s.options = choices(qml, &block, &say);
                if s.options.is_empty() {
                    continue; // built at run time by the shell; shown undescribed
                }
                s.kind = Kind::Enum;
            }
            _ => s.kind = Kind::String,
        }
        out.push(s);
    }
    out
}

/// Labels and values of a `SelectRow`, when the page lists them as
/// `xItems: [MenuItem { text: qsTr("A") } ...]` and `xValues: ["a", ...]`.
fn choices(qml: &str, block: &str, say: &impl Fn(&str) -> String) -> Vec<EnumOption> {
    let list = |name: &str| {
        let at = qml.find(&format!(" {name}: ["))?;
        let body = &qml[at..];
        // Up to the bracket that closes the list.
        let mut depth = 0;
        let end = body.char_indices().find_map(|(i, c)| {
            depth += match c {
                '[' => 1,
                ']' => -1,
                _ => 0,
            };
            (c == ']' && depth == 0).then_some(i)
        })?;
        Some(&body[body.find('[')?..end])
    };
    let word = Regex::new(r"menuItems:\s*(?:root\.)?(\w+)").unwrap();
    let vals = Regex::new(r"(?:root\.)?(\w+[Vv]alues)\[").unwrap();
    let items = word.captures(block).and_then(|c| list(&c[1]));
    let values = vals.captures(block).and_then(|c| list(&c[1]));
    let (Some(items), Some(values)) = (items, values) else {
        return Vec::new();
    };
    let label = Regex::new(r#"text:\s*(?:qsTr\()?"([^"]+)""#).unwrap();
    let labels: Vec<String> = label.captures_iter(items).map(|c| say(&c[1])).collect();
    let values: Vec<Value> = serde_json::from_str(&format!("{values}]")).unwrap_or_default();
    if labels.len() != values.len() {
        return Vec::new();
    }
    values
        .into_iter()
        .zip(labels)
        .map(|(value, label)| EnumOption { value, label })
        .collect()
}
