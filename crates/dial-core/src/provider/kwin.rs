//! KWin effects and scripts: an on/off switch for each one, plus whatever
//! options its package declares.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{argv, kcfg};
use crate::descriptor::*;
use crate::fsutil::expand;
use crate::i18n::localized;

/// Plugins that are part of how KWin works rather than something to choose.
const INTERNAL: [&str; 10] = [
    "blendchanges",
    "colorpicker",
    "kscreen",
    "outputlocator",
    "screentransform",
    "startupfeedback",
    "highlightwindow",
    "dialogparent",
    "sessionquit",
    "tileseditor",
];

struct Plugin {
    id: String,
    name: String,
    about: String,
    category: String,
    enabled: bool,
    icon: Option<String>,
    dir: Option<PathBuf>,
}

fn plugin(file: &Path, dir: Option<PathBuf>) -> Option<Plugin> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let k = &v["KPlugin"];
    let get = |key: &str| localized(key, |x| k[x].as_str().map(str::to_string));
    let id = k["Id"].as_str().map(str::to_string).or_else(|| {
        let p = if dir.is_some() {
            dir.as_deref()?.file_name()?
        } else {
            file.file_stem()?
        };
        Some(p.to_str()?.to_string())
    })?;
    Some(Plugin {
        name: get("Name")?,
        about: get("Description").unwrap_or_default(),
        category: k["Category"].as_str().unwrap_or("").into(),
        enabled: k["EnabledByDefault"].as_bool().unwrap_or(false),
        icon: k["Icon"].as_str().map(str::to_string),
        id,
        dir,
    })
}

/// Packages in the user's and the system's folder; the user's copy wins.
fn packages(kind: &str) -> Vec<Plugin> {
    let mut out: Vec<Plugin> = Vec::new();
    for base in [
        expand("$XDG_DATA_HOME/kwin"),
        "/usr/share/kwin".into(),
        "/usr/share/kwin-wayland".into(),
    ] {
        for e in std::fs::read_dir(base.join(kind)).into_iter().flatten().flatten() {
            if let Some(p) = plugin(&e.path().join("metadata.json"), Some(e.path()))
                && !out.iter().any(|o| o.id == p.id)
            {
                out.push(p);
            }
        }
    }
    out
}

fn options(p: &Plugin, group: &str) -> Vec<Setting> {
    let file = p.dir.as_ref().map(|d| d.join("contents/config/main.xml"));
    let text = file.and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    kcfg::parse(&text, Some(group)).map(|p| p.settings).unwrap_or_default()
}

fn sh(script: &str, args: &[&str]) -> Vec<String> {
    let mut v = argv(&["sh", "-c", script, "_"]);
    v.extend(args.iter().map(|a| a.to_string()));
    v
}

pub fn generate() -> Vec<Descriptor> {
    if crate::fsutil::which("kwin_wayland").is_none() && crate::fsutil::which("kwin_x11").is_none() {
        return Vec::new();
    }
    let mut effects = packages("effects");
    for dir in [
        "/usr/share/kwin/builtin-effects",
        "/usr/share/kwin-wayland/builtin-effects",
    ] {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            effects.extend(plugin(&e.path(), None).filter(|p| !effects.iter().any(|o| o.id == p.id)));
        }
    }
    effects.retain(|p| !INTERNAL.contains(&p.id.as_str()));
    effects.sort_by_cached_key(|p| p.name.to_lowercase());
    let scripts = packages("scripts");

    let rc = |apply| Source {
        id: "rc".into(),
        format: Format::Kconfig,
        path: Some("$XDG_CONFIG_HOME/kwinrc".into()),
        apply,
        ..Default::default()
    };
    let toggle = |p: &Plugin, apply| Setting {
        id: format!("{}.enabled", p.id),
        title: p.name.clone(),
        description: Some(p.about.clone()).filter(|a| !a.is_empty()),
        keywords: vec![p.id.clone()],
        kind: Kind::Bool,
        group: Some(GroupPath::One("Plugins".into())),
        key: Some(format!("{}Enabled", p.id)),
        default: Some(p.enabled.into()),
        apply: vec![apply],
        ..Default::default()
    };

    let mut eff = Descriptor {
        app: AppInfo {
            id: "kwin.effects".into(),
            name: "Efectos de KWin".into(),
            category: Category::System,
            icon: Some("preferences-desktop-effects".into()),
            topic: Some("effects".into()),
            ..Default::default()
        },
        source: vec![rc(vec![])],
        setting: Vec::new(),
    };
    for p in &effects {
        let mut t = toggle(
            p,
            sh(
                r#"[ "$1" = true ] && m=loadEffect || m=unloadEffect; exec qdbus6 org.kde.KWin /Effects "org.kde.kwin.Effects.$m" "$2""#,
                &["{value}", &p.id],
            ),
        );
        let page = match p.category.as_str() {
            "Accessibility" => "Accesibilidad",
            "Focus" | "Window Management" => "Foco y vista general",
            "Candy" => "Decorativos",
            "Window Open/Close Animation"
            | "Minimize Animation"
            | "Virtual Desktop Switching Animation"
            | "Show Desktop Animation"
            | "Peek at Desktop Animation" => "Animaciones",
            "Tools" | "Development" => "Herramientas",
            _ => "Apariencia",
        };
        t.page = Some(page.into());
        t.section = (page == "Animaciones").then(|| section_of(&p.category).into());
        t.advanced = p.category == "Development";
        let enabled = t.id.clone();
        eff.setting.push(t);
        let short =
            p.id.trim_start_matches("kwin4_effect_")
                .trim_start_matches("kwin6_effect_");
        for mut o in options(p, &format!("Effect-{}", p.id)) {
            o.id = format!("{}.{}", p.id, o.id);
            o.page = Some(page.into());
            o.section = Some(p.name.clone());
            o.keywords.push(short.into());
            o.depends = Some(enabled.clone());
            o.apply = vec![argv(&[
                "qdbus6",
                "org.kde.KWin",
                "/Effects",
                "org.kde.kwin.Effects.reconfigureEffect",
                &p.id,
            ])];
            eff.setting.push(o);
        }
    }

    let start = r#"q="qdbus6 org.kde.KWin"; $q /KWin reconfigure; [ "$1" = true ] || $q /Scripting unloadScript "$2"; exec $q /Scripting start"#;
    let reload = r#"q="qdbus6 org.kde.KWin /Scripting"; [ "$($q isScriptLoaded "$1")" = true ] || exit 0; $q unloadScript "$1"; exec $q start"#;
    let mut out = vec![eff];
    let mut small = Descriptor {
        app: AppInfo {
            id: "kwin.scripts".into(),
            name: "Scripts de KWin".into(),
            category: Category::System,
            icon: Some("preferences-system-windows-script".into()),
            topic: Some("windows".into()),
            page: Some("Scripts".into()),
            ..Default::default()
        },
        source: vec![rc(vec![])],
        setting: Vec::new(),
    };
    for p in &scripts {
        let t = toggle(p, sh(start, &["{value}", &p.id]));
        let enabled = t.id.clone();
        let mut opts = options(p, &format!("Script-{}", p.id));
        for o in &mut opts {
            o.depends = Some(enabled.clone());
            o.apply = vec![sh(reload, &[&p.id])];
        }
        if opts.len() < 12 {
            small.setting.push(t);
            for mut o in opts {
                o.id = format!("{}.{}", p.id, o.id);
                o.section = Some(p.name.clone());
                small.setting.push(o);
            }
            continue;
        }
        // Big scripts (tiling managers) deserve a sidebar entry of their own.
        out.push(Descriptor {
            app: AppInfo {
                id: p.id.clone(),
                name: p.name.clone(),
                category: Category::Projects,
                icon: p.icon.clone().or(Some("preferences-system-windows-script".into())),
                description: Some(p.about.clone()),
                ..Default::default()
            },
            source: vec![rc(vec![])],
            setting: std::iter::once(t).chain(opts).collect(),
        });
    }
    if !small.setting.is_empty() {
        out.push(small);
    }
    out
}

fn section_of(category: &str) -> &'static str {
    match category {
        "Window Open/Close Animation" => "Abrir y cerrar ventanas",
        "Minimize Animation" => "Minimizar",
        "Virtual Desktop Switching Animation" => "Cambiar de escritorio",
        _ => "Mostrar el escritorio",
    }
}
