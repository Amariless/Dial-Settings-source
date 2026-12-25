//! Providers look at the system and produce descriptors. Each one is
//! independent and read-only; a provider that fails only loses its own apps.

mod caelestia;
pub mod devices;
pub mod discover;
mod gsettings;
pub(crate) mod kcfg;
mod kwin;
mod live;
pub mod modules;

use std::path::Path;
use std::sync::LazyLock;

use crate::descriptor::Descriptor;
use crate::i18n::Catalog;

/// KDE's catalogs, loaded the first time a provider needs them.
static KDE: LazyLock<Catalog> = LazyLock::new(|| {
    const PREFIXES: [&str; 14] = [
        "kcm",
        "kwin",
        "plasma",
        "krunner",
        "klipper",
        "kscreenlocker",
        "ksmserver",
        "baloo",
        "konsole",
        "spectacle",
        "gwenview",
        "kcalc",
        "breeze",
        "systemsettings",
    ];
    const NAMES: [&str; 9] = [
        "powerdevil",
        "powerdevilprofilesconfig",
        "freespacenotifier",
        "kwallet6-kcm",
        "bluedevil",
        "libkworkspace",
        "partitionmanager",
        "ffmpegthumbs",
        "kio6_thumbnail",
    ];
    Catalog::load(|n| PREFIXES.iter().any(|p| n.starts_with(p)) || NAMES.contains(&n))
});

type Provider = fn(&Path) -> Vec<Descriptor>;

/// The flag marks the ones that read `root`; the rest ask the running
/// system and make no sense for another one.
const ALL: &[(&str, bool, Provider)] = &[
    ("kde", true, kcfg::generate),
    ("kwin", true, kwin::generate),
    ("gsettings", false, |_| gsettings::generate()),
    ("caelestia", false, |_| caelestia::generate()),
    ("screens", false, |_| devices::screens()),
    ("input", false, |_| devices::input()),
    ("shortcuts", false, |_| live::shortcuts()),
    ("desktops", false, |_| live::desktops()),
    ("wallpaper", false, |_| live::wallpaper()),
    ("autostart", false, |_| devices::autostart()),
    ("default-apps", false, |_| devices::default_apps()),
    ("services", false, |_| devices::services()),
    ("kde-modules", true, modules::generate),
];

/// Runs every provider in parallel. Output order follows `ALL`.
pub fn run_all(root: &Path) -> Vec<Descriptor> {
    std::thread::scope(|s| {
        let hs: Vec<_> = ALL
            .iter()
            .filter(|(_, disk, _)| *disk || root == Path::new("/"))
            .map(|(name, _, f)| {
                (
                    name,
                    std::thread::Builder::new()
                        .name(format!("provider-{name}"))
                        .spawn_scoped(s, move || f(root)),
                )
            })
            .collect();
        hs.into_iter()
            .filter_map(|(_, h)| h.ok()?.join().ok())
            .flatten()
            // Page names and the like are written in Spanish, as in data/.
            .map(|mut d| {
                d.translate();
                d
            })
            .collect()
    })
}

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}
