//! What Plasma answers for while it runs: global shortcuts, virtual
//! desktops, the wallpaper and where each screen is.

use super::argv;
use crate::backend::live;
use crate::descriptor::*;
use crate::tr;

fn source(interface: &str) -> Vec<Source> {
    vec![Source {
        id: "live".into(),
        format: Format::Dbus,
        path: Some("/".into()),
        interface: Some(interface.into()),
        ..Default::default()
    }]
}

pub fn shortcuts() -> Vec<Descriptor> {
    let mut all = live::shortcuts().unwrap_or_default();
    if all.is_empty() {
        return Vec::new();
    }
    // KWin holds the ones people look for; then the ones already in use.
    all.sort_by_cached_key(|s| {
        let used = s.keys.iter().any(|k| *k != 0);
        (
            s.program != "kwin",
            s.program_name.to_lowercase(),
            !used,
            s.action_name.to_lowercase(),
            s.id(),
        )
    });
    let setting = all
        .iter()
        .map(|s| Setting {
            id: s.id(),
            key: Some(s.id()),
            title: match s.action_name.is_empty() {
                true => s.action.clone(),
                false => s.action_name.clone(),
            },
            section: Some(s.program_name.clone()),
            kind: Kind::Keys,
            default: Some(crate::keys::names(&s.default).into()),
            ..Default::default()
        })
        .collect();
    vec![Descriptor {
        app: AppInfo {
            id: "shortcuts".into(),
            name: tr!("Atajos"),
            category: Category::System,
            icon: Some("preferences-desktop-keyboard".into()),
            topic: Some("input".into()),
            page: Some(tr!("Atajos")),
            ..Default::default()
        },
        source: source(live::SHORTCUTS),
        setting,
    }]
}

pub fn desktops() -> Vec<Descriptor> {
    if live::read(live::DESKTOPS).is_err() {
        return Vec::new();
    }
    let mut source = source(live::DESKTOPS);
    source.push(Source {
        id: "kwin".into(),
        format: Format::Dbus,
        path: Some("/VirtualDesktopManager".into()),
        interface: Some("org.kde.KWin org.kde.KWin.VirtualDesktopManager".into()),
        ..Default::default()
    });
    vec![Descriptor {
        app: AppInfo {
            id: "desktops".into(),
            name: tr!("Escritorios virtuales"),
            category: Category::System,
            icon: Some("preferences-desktop-virtual".into()),
            topic: Some("desktops".into()),
            page: Some(tr!("Escritorios virtuales")),
            ..Default::default()
        },
        source,
        setting: vec![
            Setting {
                id: "names".into(),
                title: tr!("Tus escritorios"),
                description: Some(tr!("Al quitar uno, sus ventanas pasan al más cercano.")),
                kind: Kind::List,
                source: Some("live".into()),
                key: Some("names".into()),
                view: Some("desktops".into()),
                with: vec!["desktops/rows".into()],
                order: -20,
                ..Default::default()
            },
            Setting {
                id: "rows".into(),
                title: tr!("Filas"),
                description: Some(tr!("Cómo se reparten al moverse entre ellos.")),
                kind: Kind::Int,
                source: Some("kwin".into()),
                key: Some("rows".into()),
                default: Some(1.into()),
                min: Some(1.0),
                max: Some(20.0),
                order: -19,
                ..Default::default()
            },
        ],
    }]
}

pub fn wallpaper() -> Vec<Descriptor> {
    if live::read(live::WALLPAPER).is_err() {
        return Vec::new();
    }
    vec![Descriptor {
        app: AppInfo {
            id: "wallpaper".into(),
            name: tr!("Fondo de pantalla"),
            category: Category::System,
            icon: Some("preferences-desktop-wallpaper".into()),
            topic: Some("appearance".into()),
            page: Some(tr!("Fondo de pantalla")),
            ..Default::default()
        },
        source: source(live::WALLPAPER),
        setting: vec![Setting {
            id: "image".into(),
            title: tr!("Imagen"),
            description: Some(tr!("Se pone en todas las pantallas.")),
            kind: Kind::Path,
            key: Some("image".into()),
            options_from: Some(OptionsFrom::Builtin("wallpapers".into())),
            view: Some("gallery".into()),
            related: vec!["caelestia/background.wallpaperEnabled".into()],
            ..Default::default()
        }],
    }]
}

/// The place of every screen, moved together in one step.
pub fn arrangement() -> Setting {
    Setting {
        id: "arrangement".into(),
        title: tr!("Colocación"),
        description: Some(tr!("Arrastra cada pantalla a donde está de verdad.")),
        kind: Kind::String,
        read: Some(argv(&["@screens"])),
        write: Some(argv(&["@screens", "{value}"])),
        confirm: true,
        view: Some("screens".into()),
        order: -20,
        ..Default::default()
    }
}
