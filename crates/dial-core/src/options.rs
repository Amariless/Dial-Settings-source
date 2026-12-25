//! Option lists that depend on what is installed: themes, fonts, audio
//! devices, apps for a file type, ...

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};

use serde_json::Value;

use crate::backend::{command, kconfig};
use crate::descriptor::{EnumOption, OptionsFrom};
use crate::fsutil::expand;
use crate::i18n;

/// Names accepted by `options_from`.
pub const BUILTIN: &[(&str, &str)] = &[
    ("icon-themes", "Installed icon themes"),
    ("cursor-themes", "Installed cursor themes"),
    ("color-schemes", "Plasma color schemes"),
    ("plasma-themes", "Plasma desktop themes"),
    ("global-themes", "Plasma global themes"),
    ("splash-screens", "Plasma splash screens"),
    ("window-switchers", "KWin task switchers"),
    ("widget-styles", "Qt application styles"),
    ("gtk-themes", "GTK themes"),
    ("sound-themes", "Sound themes"),
    ("fonts", "Font families"),
    ("timezones", "Time zones"),
    ("locales", "Generated locales"),
    ("keyboard-layouts", "Keyboard layouts"),
    ("xkb-layouts", "Keyboard layouts and their variants, as \"es(dvorak)\""),
    ("keyboard-models", "Keyboard models"),
    ("dial-themes", "Themes of this app"),
    ("audio-sinks", "Audio outputs"),
    ("audio-sources", "Microphones"),
    ("shells", "Login shells"),
    (
        "apps",
        "Installed apps; \"apps:image/png\" keeps the ones for a file type",
    ),
];

static CACHE: LazyLock<Mutex<HashMap<OptionsFrom, Arc<Vec<EnumOption>>>>> = LazyLock::new(Default::default);

/// Like [`resolve`], remembered until the next rescan. Empty on failure.
pub fn cached(from: &OptionsFrom) -> Arc<Vec<EnumOption>> {
    if let Some(v) = CACHE.lock().unwrap().get(from) {
        return v.clone();
    }
    let v = Arc::new(resolve(from).unwrap_or_default());
    CACHE.lock().unwrap().insert(from.clone(), v.clone());
    v
}

pub fn clear_cache() {
    CACHE.lock().unwrap().clear();
}

pub fn resolve(from: &OptionsFrom) -> Result<Vec<EnumOption>, String> {
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    match from {
        OptionsFrom::Command(argv) => {
            let out = command::run(&command::prepare(argv, None), command::READ_TIMEOUT)?;
            return Ok(out
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    let (v, label) = l.split_once('\t').unwrap_or((l, l));
                    opt(v.trim(), label.trim())
                })
                .collect());
        }
        OptionsFrom::Builtin(name) => {
            let (name, arg) = name.split_once(':').unwrap_or((name, ""));
            builtin(name, arg, &mut found)?;
        }
    }
    let mut v: Vec<_> = found.into_iter().map(|(v, l)| opt(&v, &l)).collect();
    // Two with the same name would be impossible to tell apart.
    let mut times: HashMap<String, usize> = HashMap::new();
    v.iter().for_each(|o| *times.entry(o.label.clone()).or_default() += 1);
    for o in &mut v {
        if times[&o.label] > 1
            && let Some(id) = o.value.as_str().filter(|id| *id != o.label)
        {
            o.label = format!("{} ({id})", o.label);
        }
    }
    v.sort_by_cached_key(|o| o.label.to_lowercase());
    Ok(v)
}

fn opt(value: &str, label: &str) -> EnumOption {
    EnumOption {
        value: value.into(),
        label: label.into(),
    }
}

/// Data folders, user first, so local themes win over system ones.
pub fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![expand("$XDG_DATA_HOME")];
    let sys = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or("/usr/local/share:/usr/share".into());
    for d in std::env::split_paths(&sys).chain([PathBuf::from("/usr/share")]) {
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    dirs
}

fn entries(sub: &str) -> impl Iterator<Item = PathBuf> {
    let mut dirs: Vec<PathBuf> = data_dirs().into_iter().map(|d| d.join(sub)).collect();
    if sub == "icons" {
        dirs.insert(0, expand("~/.icons"));
    }
    dirs.into_iter()
        .flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
}

fn stem(p: &std::path::Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Localized value of an INI-like file (.desktop, index.theme, .colors).
pub fn ini_name(text: &str, group: &str, key: &str) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    let mut inside = false;
    for l in text.lines() {
        if l.starts_with('[') {
            inside = l.trim() == group;
            continue;
        }
        let Some((k, v)) = l.split_once('=').filter(|_| inside) else {
            continue;
        };
        let rank = match k.trim().strip_prefix(key) {
            Some("") => usize::MAX,
            Some(r) => match i18n::languages().iter().position(|x| r == format!("[{x}]")) {
                Some(i) => i,
                None => continue,
            },
            None => continue,
        };
        if best.as_ref().is_none_or(|(b, _)| rank < *b) {
            best = Some((rank, v.trim().to_string()));
        }
    }
    best.map(|(_, v)| v)
}

/// Name from a KPackage's metadata.json (or its folder name).
fn package_name(dir: &std::path::Path) -> Option<String> {
    let v: Value = serde_json::from_str(&fs::read_to_string(dir.join("metadata.json")).ok()?).ok()?;
    let p = &v["KPlugin"];
    i18n::localized("Name", |k| p[k].as_str().map(str::to_string))
}

fn builtin(name: &str, arg: &str, out: &mut BTreeMap<String, String>) -> Result<(), String> {
    let mut add = |v: String, l: String| {
        out.entry(v).or_insert(l);
    };
    let themed = |p: &PathBuf, group: &str| {
        fs::read_to_string(p.join("index.theme"))
            .ok()
            .and_then(|t| ini_name(&t, group, "Name"))
    };
    match name {
        "icon-themes" | "cursor-themes" => {
            for p in entries("icons").filter(|p| p.is_dir()) {
                let cursors = p.join("cursors").is_dir() || p.join("cursors_scalable").is_dir();
                let index = fs::read_to_string(p.join("index.theme")).unwrap_or_default();
                let icons = index.contains("\nDirectories=");
                // KDE's tools don't take the hidden ones either.
                let hidden = matches!(stem(&p).as_str(), "default" | "hicolor" | "locolor")
                    || index.lines().any(|l| l.trim() == "Hidden=true");
                if !hidden && if name == "icon-themes" { icons } else { cursors } {
                    add(stem(&p), themed(&p, "[Icon Theme]").unwrap_or_else(|| stem(&p)));
                }
            }
        }
        "color-schemes" => {
            for p in entries("color-schemes").filter(|p| p.extension().is_some_and(|x| x == "colors")) {
                let label = fs::read_to_string(&p)
                    .ok()
                    .and_then(|t| ini_name(&t, "[General]", "Name"));
                let v = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                add(v.clone(), label.unwrap_or(v));
            }
        }
        "plasma-themes" | "global-themes" | "splash-screens" | "window-switchers" => {
            let (sub, need) = match name {
                "plasma-themes" => ("plasma/desktoptheme", ""),
                "global-themes" => ("plasma/look-and-feel", "contents/defaults"),
                "splash-screens" => ("plasma/look-and-feel", "contents/splash"),
                _ => ("kwin/tabbox", ""),
            };
            for p in entries(sub).filter(|p| p.is_dir() && p.join(need).exists()) {
                add(stem(&p), package_name(&p).unwrap_or_else(|| stem(&p)));
            }
            if name == "window-switchers" {
                for p in entries("kwin-wayland/tabbox").filter(|p| p.is_dir()) {
                    add(stem(&p), package_name(&p).unwrap_or_else(|| stem(&p)));
                }
                for p in entries("plasma/look-and-feel").filter(|p| p.join("contents/windowswitcher").exists()) {
                    add(stem(&p), package_name(&p).unwrap_or_else(|| stem(&p)));
                }
            }
            if name == "splash-screens" {
                add("None".into(), "—".into());
            }
        }
        "widget-styles" => {
            add("Fusion".into(), "Fusion".into());
            let dirs = crate::fsutil::LIB_DIRS.iter();
            for p in dirs
                .flat_map(|d| {
                    fs::read_dir(PathBuf::from("/").join(d).join("qt6/plugins/styles"))
                        .into_iter()
                        .flatten()
                })
                .flatten()
            {
                let n = p
                    .file_name()
                    .to_string_lossy()
                    .trim_end_matches(".so")
                    .trim_end_matches('6')
                    .trim_start_matches("lib")
                    .to_string();
                match n.as_str() {
                    "kvantum" => {
                        add("kvantum".into(), "Kvantum".into());
                        add("kvantum-dark".into(), "Kvantum (dark)".into());
                    }
                    // Platform-theme bridges, not styles of their own.
                    n if n.starts_with("qt6ct") || n.contains("gtk") || n.contains("proxy") => {}
                    n => {
                        let mut label = n.to_string();
                        label[..1].make_ascii_uppercase();
                        add(n.into(), label);
                    }
                }
            }
        }
        "wallpapers" => {
            for p in entries("wallpapers") {
                // A package: the shell picks the size on its own.
                if p.join("contents/images").is_dir() {
                    add(
                        p.to_string_lossy().into_owned(),
                        package_name(&p).unwrap_or_else(|| stem(&p)),
                    );
                } else if p.is_dir() {
                    pictures(&p, &mut add);
                }
            }
            pictures(&expand("~/.local/share/wallpapers"), &mut add);
            pictures(&expand("$XDG_PICTURES_DIR"), &mut add);
            const NAMES: [&str; 5] = ["wallpaper", "fondo", "background", "hintergr", "sfond"];
            for p in fs::read_dir(expand("$XDG_PICTURES_DIR"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
            {
                let name = stem(&p).to_lowercase();
                if NAMES.iter().any(|n| name.contains(n)) && p.is_dir() {
                    pictures(&p, &mut add);
                }
            }
        }
        "window-frames" => {
            let tool = argv(&["libexec:kwin-applywindowdecoration", "--list-themes"]);
            for l in command::run(&tool, command::READ_TIMEOUT)?.lines() {
                // " * Breeze (theme name: Breeze - current theme for this Plasma session)"
                let Some((label, rest)) = l
                    .trim_start()
                    .strip_prefix("* ")
                    .and_then(|l| l.rsplit_once(" (theme name: "))
                else {
                    continue;
                };
                let id = rest.split(" - ").next().unwrap_or(rest).trim_end_matches(')');
                add(id.into(), label.into());
            }
        }
        "gtk-themes" => {
            for p in entries("themes").filter(|p| p.join("gtk-3.0").is_dir() || p.join("gtk-4.0").is_dir()) {
                add(stem(&p), stem(&p));
            }
        }
        "sound-themes" => {
            for p in entries("sounds").filter(|p| p.join("index.theme").exists()) {
                add(stem(&p), themed(&p, "[Sound Theme]").unwrap_or_else(|| stem(&p)));
            }
        }
        "fonts" => {
            for l in lines(&["fc-list", ":", "family"])? {
                let f = l.split(',').next().unwrap_or("").trim().replace('\\', "");
                if !f.is_empty() && !f.starts_with('.') {
                    add(f.clone(), f);
                }
            }
        }
        "timezones" => lines(&["timedatectl", "list-timezones"])?
            .into_iter()
            .for_each(|l| add(l.clone(), l.replace('_', " "))),
        "locales" => lines(&["localectl", "list-locales"])?
            .into_iter()
            .for_each(|l| add(l.clone(), l)),
        "shells" => {
            for l in fs::read_to_string("/etc/shells")
                .unwrap_or_default()
                .lines()
                .filter(|l| l.starts_with('/'))
            {
                add(l.into(), l.rsplit('/').next().unwrap_or(l).to_string() + " — " + l);
            }
        }
        "keyboard-layouts" | "keyboard-models" => {
            let want = if name == "keyboard-layouts" {
                "! layout"
            } else {
                "! model"
            };
            let text = fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst").map_err(|e| e.to_string())?;
            let body = text
                .lines()
                .skip_while(|l| l.trim() != want)
                .skip(1)
                .take_while(|l| !l.starts_with('!'));
            for (v, l) in body.filter_map(|l| l.trim().split_once(char::is_whitespace)) {
                add(v.into(), format!("{} ({v})", l.trim()));
            }
        }
        "xkb-layouts" => {
            let text = fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst").map_err(|e| e.to_string())?;
            let mut part = "";
            for l in text.lines() {
                if let Some(p) = l.strip_prefix("! ") {
                    part = p.trim();
                    continue;
                }
                let Some((id, label)) = l.trim().split_once(char::is_whitespace) else {
                    continue;
                };
                match (part, label.trim().split_once(": ")) {
                    ("layout", _) => add(id.into(), label.trim().into()),
                    ("variant", Some((of, label))) => add(format!("{of}({id})"), label.into()),
                    _ => {}
                }
            }
        }
        "dial-themes" => {
            let own = crate::data::read_folder(&expand("$DIAL_CONFIG_DIR/themes"));
            for (path, text) in own.into_iter().chain(crate::data::folder("themes")) {
                let id = PathBuf::from(path)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let doc: Option<toml::Table> = toml::from_str(&text).ok();
                let label = doc.and_then(|t| Some(t.get("name")?.as_str()?.to_string()));
                add(id.clone(), label.map_or(id, |l| crate::lang::t(&l)));
            }
        }
        "audio-sinks" | "audio-sources" => {
            let kind = name.trim_start_matches("audio-");
            let json = lines(&["pactl", "-f", "json", "list", kind])?.join("\n");
            let v: Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
            for d in v.as_array().into_iter().flatten() {
                let n = d["name"].as_str().unwrap_or_default();
                if !n.ends_with(".monitor") {
                    add(n.into(), d["description"].as_str().unwrap_or(n).into());
                }
            }
        }
        "apps" => {
            for (id, app) in desktop_apps() {
                if arg.is_empty() || app.mimes.iter().any(|m| m == arg) {
                    add(id, app.name);
                }
            }
        }
        other => return Err(format!("unknown option list '{other}'")),
    }
    Ok(())
}

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

/// Images right inside a folder; not further, home folders can be huge.
fn pictures(dir: &std::path::Path, add: &mut impl FnMut(String, String)) {
    const KINDS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "avif", "jxl"];
    for p in fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .take(400)
    {
        let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase());
        if ext.is_some_and(|x| KINDS.contains(&x.as_str())) {
            let label = p
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .replace(['_', '-'], " ");
            add(p.to_string_lossy().into_owned(), label);
        }
    }
}

fn lines(argv: &[&str]) -> Result<Vec<String>, String> {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    Ok(command::run(&argv, command::READ_TIMEOUT)?
        .lines()
        .map(str::to_string)
        .collect())
}

pub struct DesktopApp {
    pub name: String,
    pub mimes: Vec<String>,
}

/// Visible .desktop files by id ("org.kde.dolphin.desktop").
pub fn desktop_apps() -> HashMap<String, DesktopApp> {
    let mut out = HashMap::new();
    for p in entries("applications").filter(|p| p.extension().is_some_and(|x| x == "desktop")) {
        let id = stem(&p);
        if out.contains_key(&id) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&p) else {
            continue;
        };
        let doc = kconfig::parse(&text);
        let g = ["Desktop Entry".to_string()];
        if doc.get(&g, "NoDisplay") == Some("true") || doc.get(&g, "Hidden") == Some("true") {
            continue;
        }
        let Some(name) = ini_name(&text, "[Desktop Entry]", "Name") else {
            continue;
        };
        let mimes = doc
            .get(&g, "MimeType")
            .unwrap_or("")
            .split(';')
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .collect();
        out.insert(id, DesktopApp { name, mimes });
    }
    out
}
