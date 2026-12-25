//! What surrounds the settings: the title bar, the size of the window, the
//! welcome, the language and the notice of a new version.

use dial_core::descriptor::OptionsFrom;
use dial_core::fsutil::expand;
use slint::winit_030::WinitWindowAccessor;

use super::*;

/// The first ones offered; the rest of the themes follow.
const FIRST: [&str; 4] = ["sistema", "claro", "oscuro", "colores"];
const RELEASES: &str = "Amariless/Dial-Settings";

/// The user's buttons in KDE's order. Only the ones this window can have.
fn buttons() -> [Vec<SharedString>; 2] {
    let doc = dial_core::reader::kde_file("kwinrc");
    let group = ["org.kde.kdecoration2".to_string()];
    let side = |key: &str, default: &str| {
        let letters = doc.get(&group, key).unwrap_or(default);
        let known = letters.chars().filter(|c| "MIAX_".contains(*c));
        known.map(|c| c.to_string().into()).collect::<Vec<SharedString>>()
    };
    let mut both = [side("ButtonsOnLeft", "MSE"), side("ButtonsOnRight", "HIAX")];
    // Without KDE's shortcuts at hand there must be a way out.
    if !both.iter().flatten().any(|b| b == "X") {
        both[1].push("X".into());
    }
    both
}

/// Dial's texts, Slint's and KDE's, in the chosen language.
pub(super) fn speak(code: &str) {
    let code = lang::select(Some(code));
    // Option lists carry translated labels.
    dial_core::options::clear_cache();
    let name = if code == "es" {
        String::new()
    } else {
        format!("dial-{code}")
    };
    let _ = slint::select_bundled_translation(&name);
}

/// Its presence says that the welcome was already seen.
pub(super) fn welcomed() -> std::path::PathBuf {
    expand("$DIAL_STATE_DIR/welcomed")
}

impl Ui {
    pub(super) fn dress(&self) {
        let [l, r] = buttons();
        self.win.set_bar_left(ModelRc::new(VecModel::from(l)));
        self.win.set_bar_right(ModelRc::new(VecModel::from(r)));
        self.win.set_own_bar(self.prefs.titlebar != "system");
        self.round();
    }

    /// Corners, only while nothing else frames the window. Runs at every
    /// step of a resize.
    pub(super) fn round(&self) {
        let own = self.win.get_own_bar() && !self.win.window().is_maximized();
        let theme = self.win.global::<crate::Theme>();
        theme.set_corner(if own { theme.get_radius() } else { 0.0 });
    }

    pub(super) fn window(&mut self, button: &str) {
        let w = self.win.window();
        match button {
            "I" => w.set_minimized(true),
            "A" => w.set_maximized(!w.is_maximized()),
            _ => drop(self.win.hide()),
        }
    }

    /// The first size suits a big screen: on a small one it would not fit.
    pub(super) fn fit(&self) -> bool {
        let w = self.win.window();
        let room = w.with_winit_window(|w| {
            let m = w.current_monitor().or_else(|| w.available_monitors().next())?;
            Some(m.size().to_logical::<f32>(m.scale_factor()))
        });
        let Some(room) = room.flatten().filter(|r| r.width > 0.0) else {
            return false;
        };
        let now = w.size().to_logical(w.scale_factor());
        // Some of the height belongs to panels.
        let best = slint::LogicalSize::new(now.width.min(room.width * 0.94), now.height.min(room.height * 0.86));
        if best != now {
            w.set_size(best);
        }
        true
    }

    // ---- welcome ----

    fn welcome_themes() -> Vec<String> {
        let from = OptionsFrom::Builtin("dial-themes".into());
        let all = dial_core::options::cached(&from);
        let mut ids: Vec<String> = all.iter().map(|o| plain(&o.value)).collect();
        // Without Caelestia its theme is only one more dark one.
        ids.retain(|id| id != "caelestia" || theme::caelestia_scheme().exists());
        ids.sort_by_key(|id| FIRST.iter().position(|f| f == id).unwrap_or(FIRST.len()));
        ids
    }

    pub(super) fn show_welcome(&self) {
        let from = OptionsFrom::Builtin("dial-themes".into());
        let names = dial_core::options::cached(&from);
        let ids = Self::welcome_themes();
        let tiles: Vec<crate::Tile> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let label = names
                    .iter()
                    .find(|o| plain(&o.value) == *id)
                    .map_or(id.as_str(), |o| &o.label);
                let mut t = crate::Tile {
                    label: label.into(),
                    index: i as i32,
                    ..Default::default()
                };
                if let Some(c) = theme::sample(id) {
                    [t.window, t.view, t.ink, t.accent, t.header] = c;
                }
                t
            })
            .collect();
        let at = ids.iter().position(|id| *id == self.prefs.theme).unwrap_or(0);
        self.win.set_welcome_themes(ModelRc::new(VecModel::from(tiles)));
        self.win.set_welcome_theme(at as i32);
        let mut languages: Vec<SharedString> = vec!["".into()];
        languages.extend(lang::LANGUAGES.iter().map(|(_, name)| SharedString::from(*name)));
        let at = lang::LANGUAGES.iter().position(|(c, _)| *c == self.prefs.language);
        self.win.set_languages(ModelRc::new(VecModel::from(languages)));
        self.win.set_language(at.map_or(0, |i| i as i32 + 1));
        self.win.set_welcoming(true);
    }

    pub(super) fn welcome(&mut self, what: &str, i: usize) {
        let mut set = |id: &str, v: &str| self.write(Ref::new("dial", id), Some(v.into()));
        match what {
            "theme" => {
                if let Some(id) = Self::welcome_themes().get(i) {
                    set("theme", id);
                    self.win.set_welcome_theme(i as i32);
                }
            }
            "language" => {
                let code = i.checked_sub(1).and_then(|i| lang::LANGUAGES.get(i));
                set("language", code.map_or("auto", |(c, _)| c));
                self.win.set_language(i as i32);
            }
            "titlebar" => set("titlebar", if i == 0 { "own" } else { "system" }),
            _ => {
                self.win.set_welcoming(false);
                // Not in dial.toml: the service may be writing there now.
                let _ = dial_core::fsutil::atomic_write(&welcomed(), b"");
            }
        }
    }

    // ---- new versions ----

    /// Asks once a day, in its own time, and says nothing if it can't.
    pub(super) fn look_for_update(&self) {
        if !self.prefs.updates {
            return;
        }
        std::thread::spawn(|| {
            let file = expand("$DIAL_CACHE_DIR/latest");
            let day = Duration::from_secs(24 * 3600);
            let fresh = file
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|e| e < day));
            if !fresh {
                let url = format!("https://api.github.com/repos/{RELEASES}/releases/latest");
                // Any of the two is in every distribution; carrying a whole
                // TLS library for one question a day is not worth it.
                let ask = [["curl", "-fsSL", "-m", "10"], ["wget", "-qO-", "-T", "10"]];
                let answer = ask.iter().find_map(|a| {
                    let argv: Vec<String> = a.iter().map(|s| s.to_string()).chain([url.clone()]).collect();
                    dial_core::backend::command::run(&argv, Duration::from_secs(12)).ok()
                });
                let doc: Option<Value> = answer.and_then(|t| serde_json::from_str(&t).ok());
                // Without an answer, what was known stays and it asks again.
                if let Some(tag) = doc.as_ref().and_then(|d| d["tag_name"].as_str()) {
                    let _ = dial_core::fsutil::atomic_write(&file, tag.as_bytes());
                }
            }
            let tag = std::fs::read_to_string(&file).unwrap_or_default();
            if newer(&tag, env!("CARGO_PKG_VERSION")) {
                let v: SharedString = tag.trim().trim_start_matches('v').into();
                let _ = slint::invoke_from_event_loop(move || with(move |u| u.win.set_update(v)));
            }
        });
    }
}

pub(super) fn open_releases() {
    let url = format!("https://github.com/{RELEASES}/releases/latest");
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

/// Whether `tag` ("v1.2.0") comes after `now`.
fn newer(tag: &str, now: &str) -> bool {
    let parts = |t: &str| {
        let t = t.trim().trim_start_matches('v');
        t.split('.').map(|p| p.parse::<u32>().ok()).collect::<Option<Vec<_>>>()
    };
    match (parts(tag), parts(now)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions_compare_by_number() {
        use super::newer;
        assert!(newer("v1.10.0", "1.9.3"));
        assert!(newer("1.0.1", "1.0.0"));
        assert!(!newer("v1.0.0", "1.0.0"));
        assert!(!newer("", "1.0.0"));
        assert!(!newer("latest", "1.0.0"));
    }
}
