//! Parts of Plasma that are asked and told through calls instead of keys in
//! a file: global shortcuts, virtual desktops and the wallpaper. Writing
//! their files by hand would be undone by the program that owns them.
//!
//! Each one is a D-Bus source whose interface starts with "@".

use std::collections::HashMap;

use serde_json::{Map, Value};
use zbus::blocking::Proxy;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value as Z};

use super::dbus::{bus, to_json};
use crate::keys;
use crate::tr;

pub const SHORTCUTS: &str = "org.kde.kglobalaccel @shortcuts";
pub const DESKTOPS: &str = "org.kde.KWin @desktops";
pub const WALLPAPER: &str = "org.kde.plasmashell @wallpaper";

type Table = HashMap<String, Value>;

fn text(e: zbus::Error) -> String {
    e.to_string()
}

pub fn read(target: &str) -> Result<Table, String> {
    match target {
        SHORTCUTS => Ok(shortcuts()?
            .into_iter()
            .map(|s| (s.id(), keys::names(&s.keys).into()))
            .collect()),
        DESKTOPS => {
            let names: Vec<Value> = desktops()?.into_iter().map(|(_, n)| n.into()).collect();
            Ok(HashMap::from([("names".to_string(), names.into())]))
        }
        WALLPAPER => Ok(HashMap::from([("image".to_string(), wallpaper()?.into())])),
        _ => Err(format!("unknown source '{target}'")),
    }
}

pub fn write(target: &str, key: &str, value: &Value) -> Result<(), String> {
    let plain = crate::value::plain(value);
    match target {
        SHORTCUTS => set_shortcut(key, &plain),
        DESKTOPS => set_desktops(value),
        WALLPAPER => set_wallpaper(&plain),
        _ => Err(format!("unknown source '{target}'")),
    }
}

// ---- shortcuts ----

const ACCEL: (&str, &str, &str) = ("org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel");

pub struct Shortcut {
    /// The program, as KDE identifies it: "kwin", "org.kde.dolphin.desktop".
    pub program: String,
    pub program_name: String,
    pub action: String,
    pub action_name: String,
    pub keys: Vec<i32>,
    pub default: Vec<i32>,
}

impl Shortcut {
    pub fn id(&self) -> String {
        format!("{}/{}", self.program, self.action)
    }

    fn address(&self) -> Vec<&str> {
        vec![&self.program, &self.action, &self.program_name, &self.action_name]
    }
}

pub fn shortcuts() -> Result<Vec<Shortcut>, String> {
    type Info = (String, String, String, String, String, String, Vec<i32>, Vec<i32>);
    let accel = Proxy::new(bus()?, ACCEL.0, ACCEL.1, ACCEL.2).map_err(text)?;
    let all: Vec<OwnedObjectPath> = accel.call("allComponents", &()).map_err(text)?;
    let mut out = Vec::new();
    for path in all {
        let p = Proxy::new(bus()?, ACCEL.0, path, "org.kde.kglobalaccel.Component").map_err(text)?;
        let list: Vec<Info> = p.call("allShortcutInfos", &()).map_err(text)?;
        out.extend(list.into_iter().map(|i| Shortcut {
            action: i.0,
            action_name: i.1,
            program: i.2,
            program_name: i.3,
            keys: i.6,
            default: i.7,
        }));
    }
    Ok(out)
}

fn set_shortcut(id: &str, value: &str) -> Result<(), String> {
    type Sequence = (Vec<i32>,);
    let new = keys::codes(value).ok_or_else(|| tr!("«{}» no es un atajo de teclado", value))?;
    let all = shortcuts()?;
    let s = all
        .iter()
        .find(|s| s.id() == id)
        .ok_or_else(|| tr!("Esa acción ya no existe"))?;
    let accel = Proxy::new(bus()?, ACCEL.0, ACCEL.1, ACCEL.2).map_err(text)?;
    let now: Vec<Sequence> = accel.call("shortcutKeys", &(s.address())).map_err(text)?;
    if now.iter().any(|(k,)| k.iter().skip(1).any(|k| *k != 0)) {
        return Err(tr!("Este atajo son varias pulsaciones seguidas; cámbialo en KDE"));
    }
    if let Some((k, by)) = new.iter().find_map(|k| {
        let by = all.iter().find(|o| o.id() != id && o.keys.contains(k));
        by.map(|o| (*k, o))
    }) {
        return Err(tr!(
            "«{}» ya lo usa «{}» ({})",
            keys::name(k),
            by.action_name,
            by.program_name
        ));
    }
    let list: Vec<Sequence> = new.iter().map(|k| (vec![*k, 0, 0, 0],)).collect();
    // The call that KDE's own page makes: it tells the program as well.
    accel
        .call::<_, _, ()>("setForeignShortcutKeys", &(s.address(), list))
        .map_err(text)?;
    let got = shortcuts()?.into_iter().find(|s| s.id() == id).map(|s| s.keys);
    let got: Vec<i32> = got.unwrap_or_default().into_iter().filter(|k| *k != 0).collect();
    match got == new {
        true => Ok(()),
        false => Err(tr!("KDE no aceptó ese atajo")),
    }
}

// ---- virtual desktops ----

const MANAGER: (&str, &str, &str) = (
    "org.kde.KWin",
    "/VirtualDesktopManager",
    "org.kde.KWin.VirtualDesktopManager",
);

/// (id, name) in order.
fn desktops() -> Result<Vec<(String, String)>, String> {
    let p = Proxy::new(bus()?, MANAGER.0, MANAGER.1, "org.freedesktop.DBus.Properties").map_err(text)?;
    let v: OwnedValue = p.call("Get", &(MANAGER.2, "desktops")).map_err(text)?;
    let Value::Array(list) = to_json(&v) else {
        return Err("unexpected answer".into());
    };
    let field = |d: &Value, i: usize| d.get(i).and_then(Value::as_str).map(str::to_string);
    list.iter()
        .map(|d| Some((field(d, 1)?, field(d, 2)?)))
        .collect::<Option<_>>()
        .ok_or_else(|| "unexpected answer".into())
}

fn set_desktops(want: &Value) -> Result<(), String> {
    let want: Vec<String> = want.as_array().into_iter().flatten().map(crate::value::plain).collect();
    if !(1..=20).contains(&want.len()) {
        return Err(tr!("Tiene que haber entre 1 y 20 escritorios"));
    }
    let now = desktops()?;
    let p = Proxy::new(bus()?, MANAGER.0, MANAGER.1, MANAGER.2).map_err(text)?;
    for (i, name) in want.iter().enumerate() {
        match now.get(i) {
            Some((_, old)) if old == name => {}
            Some((id, _)) => p.call::<_, _, ()>("setDesktopName", &(id, name)).map_err(text)?,
            None => p.call::<_, _, ()>("createDesktop", &(i as u32, name)).map_err(text)?,
        }
    }
    // From the end, so the windows inside move to the closest one left.
    for (id, _) in now.iter().skip(want.len()).rev() {
        p.call::<_, _, ()>("removeDesktop", &(id)).map_err(text)?;
    }
    Ok(())
}

// ---- wallpaper ----

const SHELL: (&str, &str, &str) = ("org.kde.plasmashell", "/PlasmaShell", "org.kde.PlasmaShell");
const PICTURE: &str = "org.kde.image";

/// The settings of the wallpaper of each screen.
fn screens() -> Result<Vec<Map<String, Value>>, String> {
    let p = Proxy::new(bus()?, SHELL.0, SHELL.1, SHELL.2).map_err(text)?;
    let mut out = Vec::new();
    for i in 0..16u32 {
        match p.call::<_, _, HashMap<String, OwnedValue>>("wallpaper", &(i)) {
            Ok(m) if !m.is_empty() => {
                let keep = |k: &String| !k.ends_with("Default") && k != "PreviewImage";
                let all = m.into_iter().filter(|(k, _)| keep(k)).map(|(k, v)| (k, to_json(&v)));
                out.push(all.filter(|(_, v)| !v.is_null()).collect());
            }
            Ok(_) => break,
            Err(e) if out.is_empty() => return Err(text(e)),
            Err(_) => break,
        }
    }
    if out.is_empty() {
        return Err(tr!("Plasma aún no tiene ninguna pantalla preparada"));
    }
    Ok(out)
}

/// A path when every screen shows the same picture. Otherwise, everything
/// needed to put each screen back as it was, as JSON.
fn wallpaper() -> Result<String, String> {
    let all = screens()?;
    let of = |m: &Map<String, Value>| match m.get("wallpaperPlugin").and_then(Value::as_str) {
        Some(PICTURE) => m.get("Image").and_then(Value::as_str).map(str::to_string),
        _ => None,
    };
    let first = all.first().and_then(of);
    Ok(match first.filter(|f| all.iter().all(|m| of(m).as_ref() == Some(f))) {
        Some(f) => f.trim_start_matches("file://").trim_end_matches('/').to_string(),
        None => serde_json::to_string(&all).unwrap_or_default(),
    })
}

fn set_wallpaper(value: &str) -> Result<(), String> {
    let p = Proxy::new(bus()?, SHELL.0, SHELL.1, SHELL.2).map_err(text)?;
    let set = |i: usize, plugin: &str, params: HashMap<&str, Z>| {
        p.call::<_, _, ()>("setWallpaper", &(plugin, params, i as u32))
            .map_err(text)
    };
    if value.starts_with('[') {
        let all: Vec<Map<String, Value>> = serde_json::from_str(value).map_err(|e| e.to_string())?;
        for (i, m) in all.iter().enumerate() {
            let plugin = m.get("wallpaperPlugin").and_then(Value::as_str).unwrap_or(PICTURE);
            let params = m.iter().filter(|(k, _)| *k != "wallpaperPlugin");
            set(
                i,
                plugin,
                params.filter_map(|(k, v)| Some((k.as_str(), variant(v)?))).collect(),
            )?;
        }
        return Ok(());
    }
    let file = crate::fsutil::expand(value);
    // Until the first change it has none, and that has to be a way back too.
    let url = match value {
        "" => String::new(),
        _ if !file.exists() => return Err(tr!("No existe «{}»", value)),
        _ => format!("file://{}", file.display()),
    };
    for i in 0..screens()?.len() {
        set(i, PICTURE, HashMap::from([("Image", Z::from(url.clone()))]))?;
    }
    Ok(())
}

fn variant(v: &Value) -> Option<Z<'static>> {
    Some(match v {
        Value::Bool(b) => Z::Bool(*b),
        Value::Number(n) => match n.as_i64().and_then(|n| i32::try_from(n).ok()) {
            Some(n) => Z::I32(n),
            None => Z::F64(n.as_f64()?),
        },
        Value::String(s) => Z::from(s.clone()),
        // A color is a structure with one number.
        Value::Array(a) if a.len() == 1 && a[0].is_u64() => {
            let n = u32::try_from(a[0].as_u64()?).ok()?;
            Z::from(zbus::zvariant::StructureBuilder::new().add_field(n).build().ok()?)
        }
        Value::Array(a) => Z::from(a.iter().map(crate::value::plain).collect::<Vec<String>>()),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As a list, Plasma took a plain color for black when undoing.
    #[test]
    fn a_color_goes_back_as_it_came() {
        let same = |z: Z| variant(&to_json(&z)).unwrap().value_signature() == z.value_signature();
        let color = zbus::zvariant::StructureBuilder::new()
            .add_field(4280130035u32)
            .build()
            .unwrap();
        assert!(same(Z::from(color)));
        assert!(same(Z::from(vec!["a".to_string()])) && same(Z::I32(2)) && same(Z::Bool(true)));
    }
}
