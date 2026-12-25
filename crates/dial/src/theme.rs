//! Theme files -> the `Theme` global of the window. The format is explained
//! in data/themes/colores.toml.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use dial_core::backend::kconfig;
use dial_core::fsutil::expand;
use dial_core::reader::kde_text;
use dial_core::{data, tr, value};
use serde::Deserialize;
use slint::{Color, ComponentHandle};

use crate::previews::find_file;
use crate::{MainWindow, Theme};

/// Has everything; the others only say what they change.
const BASE: &str = "colores";
const DEFAULT: &str = "sistema";

/// What the user chose in Dial's own page (~/.config/dial/dial.toml).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: String,
    pub scale: f32,
    pub motion: bool,
    pub nav: String,
    pub rows: String,
    pub toggle: String,
    pub density: String,
    pub accent: String,
    pub advanced: bool,
    /// "own" or "system".
    pub titlebar: String,
    pub language: String,
    pub updates: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            theme: DEFAULT.into(),
            scale: 100.0,
            motion: true,
            nav: "auto".into(),
            rows: "auto".into(),
            toggle: "auto".into(),
            density: "auto".into(),
            accent: String::new(),
            advanced: false,
            titlebar: "own".into(),
            language: "auto".into(),
            updates: true,
        }
    }
}

impl Prefs {
    pub fn load() -> Self {
        let text = std::fs::read_to_string(expand("$DIAL_CONFIG_DIR/dial.toml")).unwrap_or_default();
        toml::from_str(&text).unwrap_or_default()
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct File {
    #[allow(dead_code)]
    name: String,
    #[allow(dead_code)]
    description: String,
    extends: Option<String>,
    light: Option<String>,
    dark: Option<String>,
    colors: BTreeMap<String, String>,
    r#type: Type,
    shape: Shape,
    space: Space,
    layout: Layout,
    motion: Motion,
}

macro_rules! section {
    ($name:ident { $($f:ident $(= $key:literal)?: $t:ty),* $(,)? }) => {
        #[derive(Debug, Default, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct $name { $( $(#[serde(rename = $key)])? $f: Option<$t>, )* }
        impl $name {
            fn over(self, base: Self) -> Self {
                $name { $( $f: self.$f.or(base.$f), )* }
            }
        }
    };
}
section!(Type { font: String, size: f32, title_weight = "title-weight": i32 });
section!(Shape { radius: f32, control_radius = "control-radius": f32, line_width = "line-width": f32 });
section!(Space {
    density: f32,
    measure: f32,
    sidebar: f32
});
section!(Layout {
    nav: String,
    rows: String,
    toggle: String
});
section!(Motion { ms: i64 });

impl File {
    fn over(self, base: File) -> File {
        let mut colors = base.colors;
        colors.extend(self.colors);
        File {
            name: self.name,
            description: self.description,
            extends: None,
            light: None,
            dark: None,
            colors,
            r#type: self.r#type.over(base.r#type),
            shape: self.shape.over(base.shape),
            space: self.space.over(base.space),
            layout: self.layout.over(base.layout),
            motion: self.motion.over(base.motion),
        }
    }
}

pub fn user_dir() -> PathBuf {
    expand("$DIAL_CONFIG_DIR/themes")
}

pub fn caelestia_scheme() -> PathBuf {
    expand("$XDG_STATE_HOME/caelestia/scheme.json")
}

/// The theme with everything it inherits. Errors name the file at fault.
fn load(id: &str) -> Result<File, String> {
    let mut chain: Vec<File> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut next = Some(id.to_string());
    while let Some(id) = next.take() {
        if seen.contains(&id) {
            break;
        }
        let file = format!("{id}.toml");
        let text = std::fs::read_to_string(user_dir().join(&file))
            .ok()
            .or_else(|| data::text(&format!("themes/{file}")))
            .ok_or_else(|| tr!("No existe el tema «{}»", id))?;
        let t: File = toml::from_str(&text).map_err(|e| tr!("Tema «{}»: {}", id, e.message()))?;
        if let (Some(light), Some(dark)) = (&t.light, &t.dark) {
            next = Some(if desktop_is_dark() { dark } else { light }.clone());
            seen.push(id);
            continue;
        }
        if id != BASE {
            next = Some(t.extends.clone().unwrap_or(BASE.into()));
        }
        seen.push(id);
        chain.push(t);
    }
    let base = chain.pop().unwrap_or_default();
    Ok(chain.into_iter().rev().fold(base, |base, t| t.over(base)))
}

type Rgb = [f32; 3];

/// Resolves color expressions against the schemes of the system.
struct Palette {
    defs: BTreeMap<String, String>,
    kde: kconfig::KDoc,
    caelestia: HashMap<String, String>,
}

impl Palette {
    fn color(&self, name: &str) -> Rgb {
        self.defs
            .get(name)
            .and_then(|e| self.eval(e, 0))
            .unwrap_or([0.5, 0.5, 0.5])
    }

    fn eval(&self, expr: &str, depth: u8) -> Option<Rgb> {
        // A theme that refers to itself must not hang the app.
        if depth > 12 {
            return None;
        }
        split(expr, '|').into_iter().find_map(|e| self.one(e.trim(), depth))
    }

    fn one(&self, e: &str, depth: u8) -> Option<Rgb> {
        let call = |name: &str| e.strip_prefix(name)?.strip_suffix(')');
        if let Some(args) = call("mix(") {
            let a = split(args, ',');
            let [x, y, t] = a.as_slice() else { return None };
            let (x, y) = (self.eval(x, depth + 1)?, self.eval(y, depth + 1)?);
            return Some(mix(x, y, t.trim().parse().ok()?));
        }
        if let Some(a) = call("ink(") {
            let c = self.eval(a, depth + 1)?;
            let (black, white) = ([0.04; 3], [1.0; 3]);
            return Some(if contrast(c, black) >= contrast(c, white) {
                black
            } else {
                white
            });
        }
        if let Some(k) = e.strip_prefix("kde:") {
            let (set, key) = k.split_once('.')?;
            let group = [format!("Colors:{set}")];
            return parse(self.kde.get(&group, key)?);
        }
        if let Some(k) = e.strip_prefix("caelestia:") {
            return parse(&format!("#{}", self.caelestia.get(k)?));
        }
        if e.starts_with('#') {
            return parse(e);
        }
        self.eval(self.defs.get(e)?, depth + 1)
    }
}

/// Splits outside parentheses.
fn split(s: &str, at: char) -> Vec<&str> {
    let (mut out, mut depth, mut from) = (Vec::new(), 0, 0);
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c == at && depth == 0 => {
                out.push(&s[from..i]);
                from = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[from..]);
    out
}

pub fn parse(t: &str) -> Option<Rgb> {
    let hex = value::color_to_hex(t)?;
    let h = hex.trim_start_matches('#');
    let h: String = match h.len() {
        3 => h.chars().flat_map(|c| [c, c]).collect(),
        _ => h.into(),
    };
    let part = |i: usize| Some(u8::from_str_radix(h.get(i..i + 2)?, 16).ok()? as f32 / 255.0);
    Some([part(0)?, part(2)?, part(4)?])
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0))
}

fn luminance(c: Rgb) -> f32 {
    let l = c.map(|x| match x {
        x if x <= 0.04045 => x / 12.92,
        x => ((x + 0.055) / 1.055).powf(2.4),
    });
    0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
}

fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Pushes a text color towards black or white until it reads well on every
/// background. Schemes from wallpapers often come out too faint.
fn readable(c: Rgb, on: &[Rgb], want: f32) -> Rgb {
    let worst = |c: Rgb| on.iter().map(|b| contrast(c, *b)).fold(f32::MAX, f32::min);
    let to = match on.iter().map(|b| luminance(*b)).sum::<f32>() / on.len() as f32 {
        l if l > 0.18 => [0.0; 3],
        _ => [1.0; 3],
    };
    (0..=20)
        .map(|i| mix(c, to, i as f32 / 20.0))
        .find(|c| worst(*c) >= want)
        .unwrap_or(to)
}

fn slint_color(c: Rgb) -> Color {
    let [r, g, b] = c.map(|x| (x * 255.0).round() as u8);
    Color::from_rgb_u8(r, g, b)
}

/// (family, size in px) of a Qt font description.
fn qt_font(t: &str) -> Option<(String, f32)> {
    let mut p = t.split(',');
    let family = p.next()?.to_string();
    let points: f32 = p.next()?.trim().parse().ok()?;
    Some((family, (points * 96.0 / 72.0).round()))
}

/// kdeglobals, with its colors. Plasma leaves them out until another scheme
/// is chosen: then they are the ones of the scheme that the theme names.
pub fn desktop() -> kconfig::KDoc {
    let text = kde_text("kdeglobals");
    let kde = kconfig::parse(&text);
    if kde.get(&["Colors:Window".into()], "BackgroundNormal").is_some() {
        return kde;
    }
    let scheme = |d: &kconfig::KDoc, g: &[&str]| {
        let group: Vec<String> = g.iter().map(|g| g.to_string()).collect();
        d.get(&group, "ColorScheme").map(str::to_string)
    };
    let of_theme = || {
        let id = kde.get(&["KDE".into()], "LookAndFeelPackage")?;
        let file = find_file(&format!("plasma/look-and-feel/{id}/contents/defaults"))?;
        let doc = kconfig::parse(&std::fs::read_to_string(file).ok()?);
        scheme(&doc, &["kdeglobals", "General"])
    };
    let name = scheme(&kde, &["General"]).or_else(of_theme);
    let colors = |n: &str| std::fs::read_to_string(find_file(&format!("color-schemes/{n}.colors"))?).ok();
    let base = name.and_then(|n| colors(&n)).or_else(|| colors("BreezeLight"));
    kconfig::parse(&format!("{}\n{text}", base.unwrap_or_default()))
}

fn desktop_is_dark() -> bool {
    let window = desktop()
        .get(&["Colors:Window".to_string()], "BackgroundNormal")
        .and_then(parse);
    window.is_some_and(|c| luminance(c) < 0.18)
}

fn palette(defs: BTreeMap<String, String>) -> Palette {
    let scheme: Option<serde_json::Value> = std::fs::read_to_string(caelestia_scheme())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let caelestia = scheme
        .as_ref()
        .and_then(|v| v["colours"].as_object())
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
        .collect();
    Palette {
        defs,
        kde: desktop(),
        caelestia,
    }
}

/// The colors of a theme, to show it before choosing it.
pub fn sample(id: &str) -> Option<[Color; 5]> {
    let p = palette(load(id).ok()?.colors);
    Some(["bg", "surface", "text", "accent", "panel"].map(|c| slint_color(p.color(c))))
}

/// Applies the theme in use. On error the window keeps what it had.
pub fn apply(win: &MainWindow, prefs: &Prefs) -> Result<(), String> {
    let (t, res) = match load(&prefs.theme) {
        Ok(t) => (t, Ok(())),
        Err(e) if prefs.theme != DEFAULT => (load(DEFAULT)?, Err(e)),
        Err(e) => return Err(e),
    };
    let mut p = palette(t.colors);
    if parse(&prefs.accent).is_some() {
        p.defs.insert("accent".into(), prefs.accent.clone());
        p.defs.insert("on-accent".into(), "ink(accent)".into());
    }

    let g = win.global::<Theme>();
    let (bg, panel, surface, raised) = (p.color("bg"), p.color("panel"), p.color("surface"), p.color("raised"));
    let text = readable(p.color("text"), &[bg, panel, surface], 7.0);
    let dim = readable(p.color("dim"), &[bg, panel, surface], 4.5);
    let accent = p.color("accent");
    g.set_bg(slint_color(bg));
    g.set_panel(slint_color(panel));
    g.set_surface(slint_color(surface));
    g.set_raised(slint_color(raised));
    g.set_line(slint_color(p.color("line")));
    g.set_text(slint_color(text));
    g.set_dim(slint_color(dim));
    g.set_accent(slint_color(accent));
    g.set_on_accent(slint_color(readable(p.color("on-accent"), &[accent], 4.5)));
    g.set_danger(slint_color(readable(p.color("danger"), &[bg, surface], 4.5)));

    let general = ["General".to_string()];
    let system = p
        .kde
        .get(&general, "font")
        .and_then(qt_font)
        .unwrap_or(("Noto Sans".into(), 13.0));
    let font = t.r#type.font.filter(|f| f != "system").unwrap_or(system.0);
    let size = t.r#type.size.filter(|s| *s > 0.0).unwrap_or(system.1);
    g.set_font(font.into());
    g.set_size((size * prefs.scale.clamp(60.0, 250.0) / 100.0).round());
    g.set_title_weight(t.r#type.title_weight.unwrap_or(600));

    g.set_radius(t.shape.radius.unwrap_or(10.0));
    g.set_control_radius(t.shape.control_radius.unwrap_or(6.0));
    g.set_line_width(t.shape.line_width.unwrap_or(1.0));
    g.set_density(match prefs.density.as_str() {
        "compact" => 0.8,
        "normal" => 1.0,
        "roomy" => 1.25,
        _ => t.space.density.unwrap_or(1.0).clamp(0.5, 2.0),
    });
    g.set_measure(t.space.measure.unwrap_or(840.0));
    g.set_sidebar(t.space.sidebar.unwrap_or(240.0));

    let pick = |mine: &String, theme: Option<String>, default: &str| match mine.as_str() {
        "auto" | "" => theme.unwrap_or(default.into()).into(),
        _ => mine.into(),
    };
    g.set_nav(pick(&prefs.nav, t.layout.nav, "sidebar"));
    g.set_rows(pick(&prefs.rows, t.layout.rows, "cards"));
    g.set_toggle(pick(&prefs.toggle, t.layout.toggle, "switch"));
    // Plasma's "no animations" also counts.
    let still = p.kde.get(&["KDE".to_string()], "AnimationDurationFactor") == Some("0");
    let ms = t.motion.ms.unwrap_or(140).clamp(0, 600);
    g.set_motion(if prefs.motion && !still { ms } else { 0 });
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette(defs: &[(&str, &str)]) -> Palette {
        Palette {
            defs: defs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
            kde: kconfig::parse("[Colors:Window]\nBackgroundNormal=255,0,0\n"),
            caelestia: HashMap::new(),
        }
    }

    #[test]
    fn expressions() {
        let p = palette(&[
            ("bg", "caelestia:nope | kde:Window.BackgroundNormal | #000"),
            ("half", "mix(bg, #000000, 0.5)"),
            ("ink", "ink(#ffffff)"),
            ("loop", "loop"),
        ]);
        assert_eq!(p.color("bg"), [1.0, 0.0, 0.0]);
        assert_eq!(p.color("half"), [0.5, 0.0, 0.0]);
        assert!(p.color("ink")[0] < 0.1);
        assert_eq!(p.color("loop"), [0.5; 3]);
    }

    #[test]
    fn faint_text_is_fixed() {
        let bg = parse("#343f44").unwrap();
        let c = readable(parse("#6a7478").unwrap(), &[bg], 4.5);
        assert!(contrast(c, bg) >= 4.5);
    }

    #[test]
    fn shipped_themes_load() {
        for (path, _) in data::folder("themes") {
            let id = path.trim_start_matches("themes/").trim_end_matches(".toml").to_string();
            let t = load(&id).unwrap();
            for c in [
                "bg",
                "panel",
                "surface",
                "raised",
                "line",
                "text",
                "dim",
                "accent",
                "on-accent",
                "danger",
            ] {
                assert!(t.colors.contains_key(c), "{id}: {c}");
            }
        }
    }
}
