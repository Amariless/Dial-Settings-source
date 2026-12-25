//! Topic icons: the shipped line icons (data/icons, replaceable with files
//! of the same name in ~/.config/dial/icons), else the system's icon theme.

use std::path::PathBuf;

use dial_core::backend::kconfig;
use dial_core::data;
use dial_core::fsutil::expand;
use dial_core::options::data_dirs;
use slint::Image;

const DEFAULT: &str = "dial";

/// The image and whether it's a line icon, to be tinted. `name` is a shipped
/// icon, one of the icon theme or a path.
pub fn load(name: &str) -> (Image, bool) {
    let line = |name: &str| {
        let own = expand("$DIAL_CONFIG_DIR/icons").join(format!("{name}.svg"));
        let svg = std::fs::read_to_string(own).ok();
        let svg = svg.or_else(|| data::text(&format!("icons/{name}.svg")))?;
        Image::load_from_svg_data(svg.as_bytes()).ok()
    };
    if let Some(i) = line(name) {
        return (i, true);
    }
    let file = match name.starts_with('/') || name.starts_with('~') {
        true => Some(expand(name)),
        false => find(name),
    };
    match file.and_then(|p| Image::load_from_path(&p).ok()) {
        Some(i) => (i, false),
        None => (line(DEFAULT).unwrap_or_default(), true),
    }
}

/// Follows only the two layouts icon themes use (apps/48 and 48x48/apps).
fn find(name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let globals = std::fs::read_to_string(expand("$XDG_CONFIG_HOME/kdeglobals")).unwrap_or_default();
    let current = kconfig::parse(&globals)
        .get(&["Icons".to_string()], "Theme")
        .unwrap_or("breeze")
        .to_string();
    let sizes = ["48", "64", "32", "scalable", "24", "22"];
    let kinds = ["apps", "preferences", "devices", "categories", "mimetypes", "actions"];
    let dirs = data_dirs();
    for theme in [current.as_str(), "breeze", "hicolor"] {
        for dir in &dirs {
            let base = dir.join("icons").join(theme);
            if !base.is_dir() {
                continue;
            }
            for (size, kind) in sizes.iter().flat_map(|s| kinds.iter().map(move |k| (s, k))) {
                for sub in [
                    format!("{kind}/{size}"),
                    format!("{size}x{size}/{kind}"),
                    format!("{size}/{kind}"),
                ] {
                    let hit = ["svg", "png"]
                        .iter()
                        .map(|x| base.join(&sub).join(format!("{name}.{x}")))
                        .find(|p| p.exists());
                    if hit.is_some() {
                        return hit;
                    }
                }
            }
        }
    }
    None
}
