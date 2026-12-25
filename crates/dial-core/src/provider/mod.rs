//! Providers look at the system and produce descriptors. Each one is
//! independent and read-only; a provider that fails only loses its own apps.

mod caelestia;
mod devices;
pub mod discover;
mod gsettings;
mod kcfg;
mod kwin;
mod modules;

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

type Provider = fn() -> Vec<Descriptor>;

const ALL: &[(&str, Provider)] = &[
    ("kde", kcfg::generate),
    ("kwin", kwin::generate),
    ("gsettings", gsettings::generate),
    ("caelestia", caelestia::generate),
    ("screens", devices::screens),
    ("input", devices::input),
    ("autostart", devices::autostart),
    ("default-apps", devices::default_apps),
    ("services", devices::services),
    ("kde-modules", modules::generate),
];

/// Runs every provider in parallel. Output order follows `ALL`.
pub fn run_all() -> Vec<Descriptor> {
    std::thread::scope(|s| {
        let hs: Vec<_> = ALL
            .iter()
            .map(|(name, f)| {
                (
                    name,
                    std::thread::Builder::new()
                        .name(format!("provider-{name}"))
                        .spawn_scoped(s, f),
                )
            })
            .collect();
        hs.into_iter()
            .filter_map(|(_, h)| h.ok()?.join().ok())
            .flatten()
            .collect()
    })
}

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}
