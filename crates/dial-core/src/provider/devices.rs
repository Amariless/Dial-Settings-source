//! Things that depend on this machine: screens, mice and keyboards, programs
//! that start with the session, default apps and systemd services.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use super::argv;
use crate::backend::{command, dbus, kconfig};
use crate::descriptor::*;
use crate::fsutil::expand;
use crate::options::{self, ini_name};
use crate::tr;

fn run(parts: &[&str]) -> Option<String> {
    command::run(&argv(parts), command::READ_TIMEOUT).ok()
}

fn opts(list: &[(&str, &str)]) -> Vec<EnumOption> {
    list.iter()
        .map(|(v, l)| EnumOption {
            value: (*v).into(),
            label: (*l).into(),
        })
        .collect()
}

fn push(list: &mut Vec<Setting>, s: Setting) -> &mut Setting {
    list.push(s);
    list.last_mut().expect("just pushed")
}

fn command_source() -> Vec<Source> {
    vec![Source {
        id: "cmd".into(),
        format: Format::Command,
        ..Default::default()
    }]
}

/// Resolution, scale, rotation... for every connected output, through the
/// same tool Plasma ships. Changes that could black out a screen need
/// confirmation and revert by themselves.
pub fn screens() -> Vec<Descriptor> {
    let read = ["kscreen-doctor", "-o"];
    let Some(text) = run(&read) else {
        return Vec::new();
    };
    let mut setting = vec![super::live::arrangement()];
    for block in text.split("Output: ").skip(1) {
        let mut head = block.lines().next().unwrap_or("").split_whitespace();
        let (Some(_), Some(name)) = (head.next(), head.next()) else {
            continue;
        };
        let field = |f: &str| {
            block
                .lines()
                .find_map(|l| l.trim().strip_prefix(f)?.strip_prefix(':'))
                .map(str::trim)
                .unwrap_or("")
        };
        if !block.lines().any(|l| l.trim() == "connected") {
            continue;
        }
        // Anchors a pattern to this output's block; colors sit between words.
        let pat = |f: &str, value: &str| Some(format!(r"(?s)Output: \S*\d+\S* \S*?{name}\b.*?{f}:\S*\s+{value}"));
        let new = |id: &str, title: &str, kind, pattern, confirm: bool| Setting {
            id: format!("{name}.{id}"),
            title: title.into(),
            section: Some(tr!("Pantalla {}", name)),
            kind,
            read: Some(argv(&read)),
            pattern,
            write: Some(argv(&["kscreen-doctor", &format!("output.{name}.{id}.{{value}}")])),
            confirm,
            ..Default::default()
        };
        let modes: Vec<EnumOption> = field("Modes")
            .split_whitespace()
            .filter_map(|m| m.split_once(':'))
            .map(|(_, m)| m.trim_end_matches(['*', '!']))
            .filter_map(|m| {
                let (size, hz) = m.split_once('@')?;
                Some(EnumOption {
                    value: m.into(),
                    label: format!("{} · {hz} Hz", size.replace('x', " × ")),
                })
            })
            .collect();
        if !modes.is_empty() {
            // The current mode is the one marked with "*".
            let p = Some(format!(
                r"(?s)Output: \S*\d+\S* \S*?{name}\b.*?Modes:.*?\d+:(\d+x\d+@[\d.]+)\S*?\*"
            ));
            push(
                &mut setting,
                new("mode", "Resolución y frecuencia", Kind::Enum, p, true),
            )
            .options = modes;
        }
        let s = push(
            &mut setting,
            new("scale", "Escala", Kind::Float, pat("Scale", r"([\d.]+)"), true),
        );
        (s.min, s.max, s.step, s.default) = (Some(0.5), Some(3.0), Some(0.05), Some(1.into()));
        s.description = Some("Tamaño de todo lo que se ve en esta pantalla.".into());
        let s = push(
            &mut setting,
            new("rotation", "Orientación", Kind::Enum, pat("Rotation", r"(\d+)"), true),
        );
        s.options = [
            ("1", "Normal"),
            ("2", "Girada a la izquierda"),
            ("4", "Invertida"),
            ("8", "Girada a la derecha"),
        ]
        .map(|(v, l)| EnumOption {
            value: v.into(),
            label: l.into(),
        })
        .to_vec();
        // Reported as a number, but written as a word.
        let script = r#"case "$1" in 1) r=none;; 2) r=left;; 4) r=inverted;; 8) r=right;; esac; exec kscreen-doctor "output.$2.rotation.$r""#;
        s.write = Some(argv(&["sh", "-c", script, "_", "{value}", name]));
        if field("Brightness control").starts_with("supported") {
            let s = push(
                &mut setting,
                new(
                    "brightness",
                    "Brillo",
                    Kind::Int,
                    pat("Brightness control", r"supported, set to (\d+)%"),
                    false,
                ),
            );
            (s.min, s.max, s.step, s.unit) = (Some(0.0), Some(100.0), Some(5.0), Some("%".into()));
        }
        if !field("Vrr").is_empty() && field("Vrr") != "incapable" {
            let s = push(
                &mut setting,
                new(
                    "vrrpolicy",
                    "Frecuencia variable (VRR)",
                    Kind::Enum,
                    pat("Vrr", r"(\w+)"),
                    false,
                ),
            );
            s.options = opts(&[("never", "Nunca"), ("always", "Siempre"), ("automatic", "Automático")]);
        }
        for (f, id, title) in [
            ("HDR", "hdr", "HDR"),
            ("Wide Color Gamut", "wcg", "Gama de color amplia"),
        ] {
            if !matches!(field(f), "" | "incapable") {
                let s = push(&mut setting, new(id, title, Kind::Bool, pat(f, r"(\w+)"), true));
                (s.on, s.off) = (Some("enabled|enable".into()), Some("disabled|disable".into()));
            }
        }
    }
    vec![Descriptor {
        app: AppInfo {
            id: "screens".into(),
            name: "Pantallas".into(),
            category: Category::System,
            icon: Some("preferences-desktop-display".into()),
            topic: Some("display".into()),
            page: Some("Monitores".into()),
            ..Default::default()
        },
        source: command_source(),
        setting,
    }]
}

/// Live per-device properties that KWin exposes (and saves by itself).
pub fn input() -> Vec<Descriptor> {
    const IFACE: &str = "org.kde.KWin org.kde.KWin.InputDevice";
    const BASE: &str = "/org/kde/KWin/InputDevice";
    let Ok(mgr) = dbus::read_all("org.kde.KWin org.kde.KWin.InputDeviceManager", BASE) else {
        return Vec::new();
    };
    let mut names: Vec<&str> = mgr
        .get("devicesSysNames")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    names.sort_by_key(|n| (n.len(), n.to_string()));

    // property, title, "supports..." flag, default property
    const TOGGLES: [(&str, &str, &str, &str); 9] = [
        (
            "naturalScroll",
            "Desplazamiento natural",
            "supportsNaturalScroll",
            "naturalScrollEnabledByDefault",
        ),
        (
            "leftHanded",
            "Para zurdos",
            "supportsLeftHanded",
            "leftHandedEnabledByDefault",
        ),
        (
            "middleEmulation",
            "Clic central con ambos botones",
            "supportsMiddleEmulation",
            "middleEmulationEnabledByDefault",
        ),
        (
            "tapToClick",
            "Tocar para hacer clic",
            "supportsTapToClick",
            "tapToClickEnabledByDefault",
        ),
        (
            "tapAndDrag",
            "Tocar y arrastrar",
            "supportsTapAndDrag",
            "tapAndDragEnabledByDefault",
        ),
        (
            "disableWhileTyping",
            "Desactivar mientras se escribe",
            "supportsDisableWhileTyping",
            "disableWhileTypingEnabledByDefault",
        ),
        (
            "scrollTwoFinger",
            "Desplazar con dos dedos",
            "supportsScrollTwoFinger",
            "scrollTwoFingerEnabledByDefault",
        ),
        (
            "scrollEdge",
            "Desplazar por el borde",
            "supportsScrollEdge",
            "scrollEdgeEnabledByDefault",
        ),
        (
            "pointerAccelerationProfileFlat",
            "Sin aceleración (perfil plano)",
            "supportsPointerAccelerationProfileFlat",
            "defaultPointerAccelerationProfileFlat",
        ),
    ];
    let mut out = Descriptor {
        app: AppInfo {
            id: "input-devices".into(),
            name: "Dispositivos de entrada".into(),
            category: Category::System,
            icon: Some("preferences-desktop-mouse".into()),
            topic: Some("input".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut seen: HashMap<String, u32> = HashMap::new();
    for sys in names {
        let path = format!("{BASE}/{sys}");
        let Ok(p) = dbus::read_all(IFACE, &path) else {
            continue;
        };
        let on = |k: &str| p.get(k).and_then(Value::as_bool).unwrap_or(false);
        let touchpad = on("touchpad");
        // Only real pointers: keyboards and virtual devices have no options.
        if on("isVirtual") || !(on("pointer") || touchpad) {
            continue;
        }
        let name = p.get("name").and_then(Value::as_str).unwrap_or(sys).trim().to_string();
        let before = out.setting.len();
        // Event numbers change on every boot; the name is stable.
        let n = seen.entry(name.clone()).or_insert(0);
        *n += 1;
        let key = if *n == 1 { name.clone() } else { format!("{name} ({n})") };
        let new = |prop: &str, title: &str, kind, default: Option<Value>| Setting {
            id: format!("{key}.{prop}"),
            title: title.into(),
            page: Some(if touchpad { "Panel táctil" } else { "Ratón" }.into()),
            section: Some(key.clone()),
            kind,
            source: Some(sys.into()),
            key: Some(prop.into()),
            default,
            ..Default::default()
        };
        if on("supportsPointerAcceleration") {
            let s = push(
                &mut out.setting,
                new(
                    "pointerAcceleration",
                    "Velocidad del puntero",
                    Kind::Float,
                    p.get("defaultPointerAcceleration").cloned(),
                ),
            );
            (s.min, s.max, s.step) = (Some(-1.0), Some(1.0), Some(0.05));
        }
        for (prop, title, flag, default) in TOGGLES {
            if on(flag) {
                push(&mut out.setting, new(prop, title, Kind::Bool, p.get(default).cloned()));
            }
        }
        if p.contains_key("scrollFactor") && out.setting.len() > before {
            out.setting.push(Setting {
                id: format!("{key}.scrollFactor"),
                title: "Velocidad de desplazamiento".into(),
                page: Some(if touchpad { "Panel táctil" } else { "Ratón" }.into()),
                section: Some(key.clone()),
                kind: Kind::Float,
                source: Some(sys.into()),
                key: Some("scrollFactor".into()),
                default: Some(1.into()),
                min: Some(0.1),
                max: Some(5.0),
                step: Some(0.1),
                ..Default::default()
            });
        }
        if out.setting.len() > before {
            out.source.push(Source {
                id: sys.into(),
                format: Format::Dbus,
                path: Some(path),
                interface: Some(IFACE.into()),
                ..Default::default()
            });
        }
    }
    vec![out]
}

/// Programs that start with the session. The user's copy of an entry hides
/// the system one, so disabling means "a copy with Hidden=true".
pub fn autostart() -> Vec<Descriptor> {
    let user = crate::fsutil::expand("$XDG_CONFIG_HOME/autostart");
    let mut files: HashMap<String, std::path::PathBuf> = HashMap::new();
    for dir in [std::path::PathBuf::from("/etc/xdg/autostart"), user] {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.ends_with(".desktop") {
                files.insert(n, e.path());
            }
        }
    }
    let g = ["Desktop Entry".to_string()];
    let mut setting: Vec<Setting> = Vec::new();
    for (id, path) in files {
        let sys = std::path::Path::new("/etc/xdg/autostart").join(&id);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let full = if sys.exists() {
            std::fs::read_to_string(&sys).unwrap_or_default()
        } else {
            text.clone()
        };
        let doc = kconfig::parse(&full);
        // Entries for other desktops never run here.
        let only = doc.get(&g, "OnlyShowIn").unwrap_or("");
        if (!only.is_empty() && !only.contains("KDE")) || doc.get(&g, "NotShowIn").is_some_and(|n| n.contains("KDE")) {
            continue;
        }
        let stem = id.trim_end_matches(".desktop").to_string();
        let name = ini_name(&full, "[Desktop Entry]", "Name").or_else(|| ini_name(&text, "[Desktop Entry]", "Name"));
        // Turning it on drops a bare "Hidden" stub, which would have no Exec.
        let script = r#"u="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/$2"; s="/etc/xdg/autostart/$2"
            mkdir -p "$(dirname "$u")"
            if [ "$1" = true ]; then
                if [ -f "$s" ] && ! grep -q '^Exec=' "$u" 2>/dev/null; then rm -f "$u"; exit 0; fi
                kwriteconfig6 --file "$u" --group "Desktop Entry" --key Hidden --delete
            else
                [ -f "$u" ] || cp "$s" "$u"
                kwriteconfig6 --file "$u" --group "Desktop Entry" --key Hidden true
            fi"#;
        setting.push(Setting {
            id: stem.clone(),
            title: name.unwrap_or(stem),
            description: ini_name(&full, "[Desktop Entry]", "Comment"),
            section: Some(
                if sys.exists() {
                    "Del sistema"
                } else {
                    "Añadidos por ti"
                }
                .into(),
            ),
            advanced: sys.exists(),
            kind: Kind::Bool,
            source: Some(id.clone()),
            group: Some(GroupPath::One(g[0].clone())),
            key: Some("Hidden".into()),
            // The file says "hidden", the script asks "on?".
            on: Some("false|true".into()),
            off: Some("true|false".into()),
            default: Some("false".into()),
            write: Some(argv(&["sh", "-c", script, "_", "{value}", &id])),
            takes_effect: TakesEffect::Session,
            ..Default::default()
        });
    }
    // The id breaks ties, so the list never changes between scans.
    setting.sort_by_cached_key(|s| (s.advanced, s.title.to_lowercase(), s.id.clone()));
    let source = setting
        .iter()
        .map(|s| {
            let id = s.source.clone().unwrap_or_default();
            Source {
                path: Some(format!("$XDG_CONFIG_HOME/autostart/{id}")),
                id,
                format: Format::Kconfig,
                ..Default::default()
            }
        })
        .collect();
    vec![Descriptor {
        app: AppInfo {
            id: "autostart".into(),
            name: "Inicio automático".into(),
            category: Category::System,
            icon: Some("system-run".into()),
            topic: Some("startup".into()),
            page: Some("Programas al iniciar".into()),
            ..Default::default()
        },
        source,
        setting,
    }]
}

pub fn default_apps() -> Vec<Descriptor> {
    const KINDS: [(&str, &str, &str); 11] = [
        ("browser", "Navegador web", "x-scheme-handler/https"),
        ("mail", "Correo", "x-scheme-handler/mailto"),
        ("files", "Administrador de archivos", "inode/directory"),
        ("text", "Editor de texto", "text/plain"),
        ("image", "Imágenes", "image/png"),
        ("video", "Videos", "video/mp4"),
        ("audio", "Música", "audio/mpeg"),
        ("pdf", "Documentos PDF", "application/pdf"),
        ("archive", "Archivos comprimidos", "application/zip"),
        ("torrent", "Torrents", "application/x-bittorrent"),
        ("phone", "Llamadas", "x-scheme-handler/tel"),
    ];
    // Formats that should follow the main one.
    let group = |id: &str| -> &'static str {
        match id {
            "browser" => "x-scheme-handler/http x-scheme-handler/https text/html application/xhtml+xml",
            "image" => "image/png image/jpeg image/webp image/gif image/bmp image/tiff image/avif",
            "video" => "video/mp4 video/x-matroska video/webm video/quicktime video/x-msvideo",
            "audio" => "audio/mpeg audio/flac audio/ogg audio/x-wav audio/mp4 audio/aac",
            "archive" => {
                "application/zip application/x-tar application/x-7z-compressed application/vnd.rar application/gzip"
            }
            _ => "",
        }
    };
    let apps = options::desktop_apps();
    let setting = KINDS
        .iter()
        .filter(|(_, _, mime)| apps.values().any(|a| a.mimes.iter().any(|m| m == mime)))
        .map(|(id, title, mime)| {
            let mut write = argv(&["xdg-mime", "default", "{value}", mime]);
            write.extend(group(id).split_whitespace().filter(|m| m != mime).map(str::to_string));
            Setting {
                id: (*id).into(),
                title: (*title).into(),
                description: (!group(id).is_empty())
                    .then(|| "Se aplica a todos los formatos comunes de este tipo.".into()),
                keywords: vec!["predeterminado".into(), "abrir con".into(), (*mime).into()],
                kind: Kind::Enum,
                read: Some(argv(&["xdg-mime", "query", "default", mime])),
                write: Some(write),
                options_from: Some(OptionsFrom::Builtin(format!("apps:{mime}"))),
                ..Default::default()
            }
        })
        .collect();
    vec![Descriptor {
        app: AppInfo {
            id: "default-apps".into(),
            name: "Aplicaciones predeterminadas".into(),
            category: Category::System,
            icon: Some("preferences-desktop-default-applications".into()),
            topic: Some("apps".into()),
            page: Some("Predeterminadas".into()),
            requires: Requires {
                commands: argv(&["xdg-mime"]),
                ..Default::default()
            },
            ..Default::default()
        },
        source: command_source(),
        setting,
    }]
}

/// (name, description) of the services that can be enabled, read from the
/// unit files: asking systemd takes a hundred times longer.
fn unit_files(dirs: &[&str]) -> BTreeMap<String, Option<String>> {
    let mut out = BTreeMap::new();
    for dir in dirs {
        for e in std::fs::read_dir(expand(dir)).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(short) = name.strip_suffix(".service").filter(|n| !n.contains('@')) else {
                continue;
            };
            // Links are aliases of another unit, or masks.
            if out.contains_key(short) || !e.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let text = std::fs::read_to_string(e.path()).unwrap_or_default();
            if text.lines().any(|l| l.trim() == "[Install]") {
                let about = text.lines().find_map(|l| l.strip_prefix("Description="));
                out.insert(short.to_string(), about.map(|d| d.trim().to_string()));
            }
        }
    }
    out
}

/// Whether /etc turns on a user service for everybody.
fn for_everyone(name: &str) -> bool {
    let file = format!("{name}.service");
    let folders = std::fs::read_dir("/etc/systemd/user").into_iter().flatten().flatten();
    folders.map(|d| d.path().join(&file)).any(|l| l.is_symlink())
}

/// Services that can be turned on and off. Anything the session or the boot
/// depends on is left out.
pub fn services() -> Vec<Descriptor> {
    const CORE: [&str; 13] = [
        "systemd-",
        "dbus",
        "getty",
        "sddm",
        "display-manager",
        "polkit",
        "user@",
        "plasma-",
        "serial-getty",
        "autovt",
        "pipewire",
        "wireplumber",
        "xdg-desktop-portal",
    ];
    const SYSTEM: &[&str] = &["/etc/systemd/system", "/usr/lib/systemd/system"];
    const USER: &[&str] = &[
        "$XDG_CONFIG_HOME/systemd/user",
        "/etc/systemd/user",
        "$XDG_DATA_HOME/systemd/user",
        "/usr/lib/systemd/user",
    ];
    if crate::fsutil::which("systemctl").is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (user, id, page) in [
        (false, "services.system", "Servicios del sistema"),
        (true, "services.user", "Servicios de tu sesión"),
    ] {
        let ctl = |rest: &[&str]| {
            let mut v = argv(&["systemctl"]);
            v.extend(user.then(|| "--user".to_string()));
            v.extend(rest.iter().map(|s| s.to_string()));
            v
        };
        let list = ctl(&["list-unit-files", "--type=service", "-o", "json"]);
        let setting: Vec<Setting> = unit_files(if user { USER } else { SYSTEM })
            .into_iter()
            .filter(|(n, _)| !CORE.iter().any(|c| n.starts_with(c)))
            .map(|(n, about)| {
                // Turned on for every user: one alone can only mask it.
                let shared = user && for_everyone(&n);
                Setting {
                    description: about.filter(|d| *d != n),
                    kind: Kind::Bool,
                    read: Some(list.clone()),
                    pattern: Some(format!(
                        r#""unit_file":"{}\.service","state":"(enabled|disabled|masked)"#,
                        n.replace('.', r"\.").replace('+', r"\+")
                    )),
                    write: Some(ctl(&["{value}", "--now", &format!("{n}.service")])),
                    on: Some(if shared { "enabled|unmask" } else { "enabled|enable" }.into()),
                    off: Some(if shared { "masked|mask" } else { "disabled|disable" }.into()),
                    auth: !user,
                    // Older versions of systemd ignore --now with unmask.
                    apply: if shared {
                        vec![
                            [
                                argv(&["@when", "true", "{value}"]),
                                ctl(&["start", &format!("{n}.service")]),
                            ]
                            .concat(),
                        ]
                    } else {
                        Vec::new()
                    },
                    // Losing these mid-session is hard to recover from.
                    confirm: matches!(n.as_str(), "NetworkManager" | "iwd"),
                    title: n.clone(),
                    id: n,
                    ..Default::default()
                }
            })
            .collect();
        if setting.is_empty() {
            continue;
        }
        out.push(Descriptor {
            app: AppInfo {
                id: id.into(),
                name: page.into(),
                category: Category::Commands,
                icon: Some("preferences-system-services".into()),
                topic: Some("startup".into()),
                page: Some(page.into()),
                ..Default::default()
            },
            source: command_source(),
            setting,
        });
    }
    out
}
