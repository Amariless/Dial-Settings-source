//! Every System Settings module as a searchable button, so things that need
//! a full editor (printers, window rules, shortcuts, users) stay reachable.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use super::argv;
use crate::backend::kconfig;
use crate::descriptor::*;
use crate::options::ini_name;

/// Whether this version of KDE has that page. Remembered: it is asked for
/// every row on screen.
pub fn exists(page: &str) -> bool {
    static SEEN: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());
    let look = || {
        let plugin =
            |d: &str| crate::fsutil::library(Path::new("/"), &format!("qt6/plugins/plasma/kcms/{d}/{page}.so"));
        Path::new("/usr/share/applications")
            .join(format!("{page}.desktop"))
            .exists()
            || ["systemsettings", "systemsettings_qwidgets"]
                .iter()
                .any(|d| plugin(d).is_some())
    };
    *SEEN.lock().unwrap().entry(page.into()).or_insert_with(look)
}

/// The program and arguments that open one of KDE's own pages, if this
/// version has it. Without a page: System Settings itself.
pub fn open(page: Option<&str>) -> Option<Vec<String>> {
    let page = page.filter(|p| exists(p));
    let bin = ["systemsettings", "kcmshell6"].into_iter().find(|b| {
        // The second one can only show a page.
        crate::fsutil::which(b).is_some() && (*b == "systemsettings" || page.is_some())
    })?;
    Some([bin].into_iter().chain(page).map(str::to_string).collect())
}

pub fn generate(root: &Path) -> Vec<Descriptor> {
    let mut setting = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(root.join("usr/share/applications"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    for p in files {
        let Some(stem) = p
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| s.starts_with("kcm_") && !s.starts_with("kcm_mobile"))
        else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let g = "[Desktop Entry]";
        let Some(name) = ini_name(&text, g, "Name") else {
            continue;
        };
        let doc = kconfig::parse(&text);
        let entry = ["Desktop Entry".to_string()];
        let exec: Vec<String> = doc
            .get(&entry, "Exec")
            .unwrap_or("")
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if exec.is_empty() {
            continue;
        }
        let words = ini_name(&text, g, "X-KDE-Keywords")
            .or_else(|| ini_name(&text, g, "Keywords"))
            .unwrap_or_default();
        setting.push(Setting {
            id: stem.trim_start_matches("kcm_").into(),
            title: name,
            description: ini_name(&text, g, "Comment"),
            keywords: words
                .split([',', ';'])
                .map(|w| w.trim().to_string())
                .filter(|w| !w.is_empty())
                .collect(),
            kind: Kind::Action,
            write: Some(exec),
            ..Default::default()
        });
    }
    if setting.is_empty() {
        return Vec::new();
    }
    setting.sort_by_cached_key(|s: &Setting| s.title.to_lowercase());
    vec![Descriptor {
        app: AppInfo {
            id: "kde-modules".into(),
            name: crate::tr!("Módulos de KDE"),
            category: Category::System,
            icon: Some("systemsettings".into()),
            topic: Some("kde-modules".into()),
            requires: Requires {
                commands: argv(&["systemsettings"]),
                ..Default::default()
            },
            ..Default::default()
        },
        source: Vec::new(),
        setting,
    }]
}
