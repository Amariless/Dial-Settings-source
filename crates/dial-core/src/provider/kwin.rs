//! KWin effects and scripts: an on/off switch for each one, plus whatever
//! options its package declares.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{argv, kcfg};
use crate::descriptor::*;
use crate::fsutil::expand;
use crate::i18n::localized;
use crate::tr;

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
    file: PathBuf,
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
        file: file.into(),
    })
}

/// Packages in the user's and the system's folder; the user's copy wins.
fn packages(root: &Path, kind: &str) -> Vec<Plugin> {
    let mut out: Vec<Plugin> = Vec::new();
    let user = (root == Path::new("/")).then(|| expand("$XDG_DATA_HOME/kwin"));
    let system = ["usr/share/kwin", "usr/share/kwin-wayland"].map(|d| root.join(d));
    for base in user.into_iter().chain(system) {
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
    let Some(file) = file else { return Vec::new() };
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut all = kcfg::parse(&text, Some(group)).map(|p| p.settings).unwrap_or_default();
    for s in &mut all {
        s.schema = Some(file.to_string_lossy().into_owned());
    }
    all
}

/// A call to KWin, only when the switch ends up as `on` (if given).
fn call(on: Option<bool>, path: &str, method: &str, args: &[&str]) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(on) = on {
        v.extend(argv(&["@when", if on { "true" } else { "false" }, "{value}"]));
    }
    v.extend(argv(&["@dbus", "org.kde.KWin", path, method]));
    v.extend(args.iter().map(|a| a.to_string()));
    v
}

const EFFECTS: &str = "org.kde.kwin.Effects";
const SCRIPTING: &str = "org.kde.kwin.Scripting";

pub fn generate(root: &Path) -> Vec<Descriptor> {
    let mut effects = packages(root, "effects");
    for dir in [
        "usr/share/kwin/builtin-effects",
        "usr/share/kwin-wayland/builtin-effects",
    ] {
        for e in std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten() {
            effects.extend(plugin(&e.path(), None).filter(|p| !effects.iter().any(|o| o.id == p.id)));
        }
    }
    effects.retain(|p| !INTERNAL.contains(&p.id.as_str()));
    effects.sort_by_cached_key(|p| p.name.to_lowercase());
    let scripts = packages(root, "scripts");
    if effects.is_empty() && scripts.is_empty() {
        return Vec::new();
    }

    let rc = |apply| Source {
        id: "rc".into(),
        format: Format::Kconfig,
        path: Some("$XDG_CONFIG_HOME/kwinrc".into()),
        apply,
        ..Default::default()
    };
    let toggle = |p: &Plugin, apply: Vec<Vec<String>>| Setting {
        id: format!("{}.enabled", p.id),
        title: p.name.clone(),
        description: Some(p.about.clone()).filter(|a| !a.is_empty()),
        keywords: vec![p.id.clone()],
        kind: Kind::Bool,
        group: Some(GroupPath::One("Plugins".into())),
        key: Some(format!("{}Enabled", p.id)),
        default: Some(p.enabled.into()),
        apply,
        schema: Some(p.file.to_string_lossy().into_owned()),
        ..Default::default()
    };

    let mut eff = Descriptor {
        app: AppInfo {
            id: "kwin.effects".into(),
            name: tr!("Efectos de KWin"),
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
            vec![
                call(Some(true), "/Effects", &format!("{EFFECTS}.loadEffect"), &[&p.id]),
                call(Some(false), "/Effects", &format!("{EFFECTS}.unloadEffect"), &[&p.id]),
            ],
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
            o.apply = vec![call(
                None,
                "/Effects",
                &format!("{EFFECTS}.reconfigureEffect"),
                &[&p.id],
            )];
            eff.setting.push(o);
        }
    }

    let start = call(None, "/Scripting", &format!("{SCRIPTING}.start"), &[]);
    let unload = |on, p: &Plugin| call(on, "/Scripting", &format!("{SCRIPTING}.unloadScript"), &[&p.id]);
    let mut out = vec![eff];
    let mut small = Descriptor {
        app: AppInfo {
            id: "kwin.scripts".into(),
            name: tr!("Scripts de KWin"),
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
        let reconfigure = call(None, "/KWin", "org.kde.KWin.reconfigure", &[]);
        let t = toggle(p, vec![reconfigure, unload(Some(false), p), start.clone()]);
        let enabled = t.id.clone();
        let mut opts = options(p, &format!("Script-{}", p.id));
        for o in &mut opts {
            o.depends = Some(enabled.clone());
            // Starting only wakes the scripts that are enabled.
            o.apply = vec![unload(None, p), start.clone()];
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
