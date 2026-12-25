//! Every System Settings module as a searchable button, so things that need
//! a full editor (printers, window rules, shortcuts, users) stay reachable.

use super::argv;
use crate::backend::kconfig;
use crate::descriptor::*;
use crate::options::ini_name;

pub fn generate() -> Vec<Descriptor> {
    let mut setting = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir("/usr/share/applications")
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
        if exec.is_empty() || crate::fsutil::which(&exec[0]).is_none() {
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
            name: "Módulos de KDE".into(),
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
