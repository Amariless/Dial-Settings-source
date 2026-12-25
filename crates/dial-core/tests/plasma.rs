//! What happens when KDE is not the one Dial was written for. The systems in
//! tests/plasma are the real schemas of each version (see docs/PLASMA.md);
//! nothing here touches the user's settings, session bus or programs.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, Once};

use dial_core::guard::Lock;
use dial_core::nav::place;
use dial_core::value::plain;
use dial_core::{Engine, Error, Format, Kind, Paths, Ref, Setting};
use serde_json::{Value, json};

const VERSIONS: [&str; 4] = ["6.3.6", "6.4.5", "6.6.4", "6.8.4"];

/// The environment belongs to the whole process, so tests take turns.
static TURN: Mutex<()> = Mutex::new(());

struct Env {
    tmp: tempfile::TempDir,
    _turn: MutexGuard<'static, ()>,
}

fn tool(name: &str) -> PathBuf {
    let path = std::env::var("DIAL_TEST_PATH").unwrap();
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.exists())
        .unwrap()
}

impl Env {
    /// A disk with that version of Plasma and an empty home.
    fn new(version: &str) -> Self {
        let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        static REAL: Once = Once::new();
        let r = tmp.path();
        for d in ["root", "home/.config", "bin", "run"] {
            fs::create_dir_all(r.join(d)).unwrap();
        }
        // No test may reach the real session, whatever a setting runs.
        unsafe {
            REAL.call_once(|| std::env::set_var("DIAL_TEST_PATH", std::env::var("PATH").unwrap()));
            std::env::set_var("HOME", r.join("home"));
            std::env::set_var("XDG_CONFIG_HOME", r.join("home/.config"));
            std::env::set_var("XDG_DATA_HOME", r.join("home/.local/share"));
            std::env::set_var("XDG_CONFIG_DIRS", r.join("etc/xdg"));
            std::env::set_var("XDG_RUNTIME_DIR", r.join("run"));
            std::env::set_var("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");
            std::env::set_var("PATH", r.join("bin"));
            std::env::set_var("LC_ALL", "es_ES.UTF-8");
            for v in ["WAYLAND_DISPLAY", "DISPLAY", "LANGUAGE"] {
                std::env::remove_var(v);
            }
        }
        for t in ["kwriteconfig6", "sh"] {
            symlink(tool(t), r.join("bin").join(t)).unwrap();
        }
        let e = Env { tmp, _turn: turn };
        for t in [
            "plasma-apply-colorscheme",
            "plasma-apply-lookandfeel",
            "plasma-apply-cursortheme",
        ] {
            e.program(t, "exit 0");
        }
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/plasma/{version}.tar.xz"));
        let ok = Command::new(tool("tar"))
            .env("PATH", std::env::var("DIAL_TEST_PATH").unwrap())
            .arg("xf")
            .arg(file)
            .arg("-C")
            .arg(e.root())
            .status();
        assert!(ok.unwrap().success());
        e
    }

    fn root(&self) -> PathBuf {
        self.tmp.path().join("root")
    }

    fn program(&self, name: &str, body: &str) {
        let p = self.tmp.path().join("bin").join(name);
        let _ = fs::remove_file(&p);
        fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn config(&self, name: &str) -> PathBuf {
        self.tmp.path().join("home/.config").join(name)
    }

    fn schema(&self, name: &str) -> PathBuf {
        self.root().join("usr/share/config.kcfg").join(name)
    }

    /// Edits a schema the way a KDE release would.
    fn change(&self, name: &str, f: impl Fn(String) -> String) {
        let p = self.schema(name);
        let before = fs::read_to_string(&p).unwrap();
        let after = f(before.clone());
        assert_ne!(before, after, "the schema was not changed");
        fs::write(p, after).unwrap();
    }

    fn version(&self, v: &str) {
        let p = self.root().join("usr/share/wayland-sessions/plasma.desktop");
        fs::write(p, format!("[Desktop Entry]\nX-KDE-PluginInfo-Version={v}\n")).unwrap();
    }

    fn paths(&self) -> Paths {
        let r = self.tmp.path();
        Paths {
            descriptor_dirs: vec![r.join("desc")],
            config_dir: r.join("dial"),
            state_dir: r.join("state"),
            cache_dir: r.join("cache"),
            watch: Vec::new(),
            providers: true,
            root: self.root(),
            guardian: Vec::new(),
        }
    }

    fn engine(&self) -> Engine {
        Engine::load(self.paths())
    }
}

fn at(s: &str) -> Ref {
    Ref::parse(s).unwrap()
}

fn setting(e: &Engine, s: &str) -> Setting {
    e.snapshot().setting(&at(s)).unwrap().1.clone()
}

fn lock(e: &Engine, s: &str) -> Option<Lock> {
    setting(e, s).lock
}

fn set(e: &mut Engine, s: &str, v: Value) -> dial_core::Result<dial_core::WriteReport> {
    e.write(&at(s), Some(v))
}

fn labels(s: &Setting) -> Vec<String> {
    s.options.iter().map(|o| plain(&o.value)).collect()
}

/// Every KDE setting kept in a file, with its app.
fn all(e: &Engine) -> Vec<(Ref, Setting)> {
    let snap = e.snapshot();
    let mut out = Vec::new();
    for a in snap
        .apps
        .iter()
        .filter(|a| a.id().starts_with("kde.") || a.id().starts_with("kwin"))
    {
        out.extend(a.merged.setting.iter().map(|s| (Ref::new(a.id(), &s.id), s.clone())));
    }
    out
}

#[test]
fn every_tested_version_is_fully_usable() {
    for v in VERSIONS {
        let env = Env::new(v);
        let e = env.engine();
        let snap = e.snapshot();
        assert_eq!(snap.plasma.unwrap().to_string(), v);
        assert!(snap.problems.is_empty(), "{v}: {:?}", snap.problems);
        let all = all(&e);
        assert!(all.len() > 350, "{v}: only {} settings", all.len());
        let mut locked: Vec<String> = Vec::new();
        for (r, s) in &all {
            match &s.lock {
                None => {}
                // An older KWin has fewer options in its effects.
                Some(Lock::Gone) if s.proof.is_some() && v != "6.8.4" => {}
                Some(Lock::Tool(t)) if t.starts_with("libexec:") || t.starts_with("plasma-") => {}
                Some(l) => locked.push(format!("{}/{}: {l:?}", r.app, r.setting)),
            }
        }
        assert!(locked.is_empty(), "{v}: {locked:#?}");
        // Whatever we wrote about a choice, only real ones are offered.
        for a in &snap.apps {
            for s in &a.merged.setting {
                let Some(b) = a.base.setting(&s.id).filter(|b| !b.options.is_empty()) else {
                    continue;
                };
                let real = labels(b);
                assert!(
                    labels(s).iter().all(|o| real.contains(o)),
                    "{v}: {} {:?}",
                    s.id,
                    labels(s)
                );
                assert!(!s.options.is_empty() || s.options_from.is_some(), "{v}: {}", s.id);
            }
        }
    }
}

#[test]
fn choices_follow_the_installed_version() {
    // KDE replaced the choices of the night light between 6.4 and 6.6.
    let old = Env::new("6.4.5");
    let s = setting(&old.engine(), "kde.nightlight/NightColor.Mode");
    assert_eq!(labels(&s), ["Constant", "Automatic", "Location", "Times"]);
    drop(old);
    let new = Env::new("6.8.4");
    let mut e = new.engine();
    let s = setting(&e, "kde.nightlight/NightColor.Mode");
    assert_eq!(labels(&s), ["Constant", "DarkLight"]);
    assert!(matches!(
        set(&mut e, "kde.nightlight/NightColor.Mode", json!("Times")),
        Err(Error::Invalid(_))
    ));
}

/// Writes every setting of the oldest and the newest version, checks what
/// ends up on disk and undoes it: the file must be byte for byte the same.
#[test]
fn every_setting_goes_and_comes_back() {
    for v in ["6.3.6", "6.8.4"] {
        let env = Env::new(v);
        let mut e = env.engine();
        let mut written = 0;
        for (r, s) in all(&e) {
            let snap = e.snapshot();
            let (app, _) = snap.setting(&r).unwrap();
            let src = app.merged.source_for(&s).unwrap().clone();
            if s.lock.is_some() || s.write.is_some() || src.format != Format::Kconfig {
                continue;
            }
            let now = e.read(&r).unwrap().effective().cloned().unwrap_or(Value::Null);
            let mid = |a: Option<f64>, b: Option<f64>| match (a, b) {
                (Some(a), Some(b)) => a + ((b - a) / 2.0).floor(),
                (Some(a), None) => a + 3.0,
                (None, Some(b)) => b - 3.0,
                _ => 7.0,
            };
            let new = match s.kind {
                Kind::Bool => json!(now != json!(true)),
                Kind::Int => json!(mid(s.min, s.max) as i64),
                Kind::Float => json!(mid(s.min, s.max)),
                Kind::Enum => match s.options.iter().find(|o| o.value != now) {
                    Some(o) => o.value.clone(),
                    None => continue,
                },
                Kind::Color => json!("#102030"),
                Kind::Font => json!("Noto Sans,11,-1,5,400,0,0,0,0,0"),
                Kind::List => json!(["uno", "dos, y medio", "$HOME/tres"]),
                Kind::Path => json!("/tmp/año nuevo/$x"),
                _ => json!("  -raro = [x] \\ ñ;,"),
            };
            let file = dial_core::fsutil::expand(src.path.as_deref().unwrap());
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, "[Otro grupo]\nclave=intacta\n").unwrap();
            let before = fs::read(&file).unwrap();
            let rep = e.write(&r, Some(new.clone()));
            let rep = rep.unwrap_or_else(|x| panic!("{v} {}/{} = {new}: {x}", r.app, r.setting));
            if rep.entry.is_none() {
                continue; // it already was that way
            }
            let got = e.read(&r).unwrap().stored.unwrap();
            assert!(
                dial_core::value::same(&got, &new) || plain(&got).trim() == plain(&new).trim(),
                "{v} {}/{}: {got} != {new}",
                r.app,
                r.setting
            );
            e.undo().unwrap();
            let after = String::from_utf8(fs::read(&file).unwrap()).unwrap();
            assert_eq!(
                after.trim(),
                String::from_utf8(before).unwrap().trim(),
                "{v} {}/{}",
                r.app,
                r.setting
            );
            written += 1;
        }
        assert!(written > 300, "{v}: only {written} were tried");
    }
}

#[test]
fn a_type_that_changed_is_locked() {
    let env = Env::new("6.8.4");
    env.version("6.9.0");
    env.change("kwin.kcfg", |t| {
        t.replace(
            r#"name="BorderSnapZone" type="Int""#,
            r#"name="BorderSnapZone" type="String""#,
        )
    });
    let mut e = env.engine();
    let s = "kde.kwin/Windows.BorderSnapZone";
    assert_eq!(lock(&e, s), Some(Lock::Changed));
    assert!(matches!(set(&mut e, s, json!(20)), Err(Error::Locked(Lock::Changed))));
    assert!(!env.config("kwinrc").exists());
    // The rest of the same file is still fine.
    set(&mut e, "kde.kwin/Windows.WindowSnapZone", json!(20)).unwrap();
}

#[test]
fn a_removed_setting_stays_in_its_place_but_locked() {
    let env = Env::new("6.8.4");
    let e = env.engine();
    let was = setting(&e, "kde.kwin/Windows.FocusPolicy");
    env.version("6.9.0");
    env.change("kwin.kcfg", |t| {
        t.replace(r#"name="FocusPolicy""#, r#"name="FocusPolicyNext""#)
    });
    let mut e = env.engine();
    let s = "kde.kwin/Windows.FocusPolicy";
    assert_eq!(lock(&e, s), Some(Lock::Gone));
    let snap = e.snapshot();
    let (app, now) = snap.setting(&at(s)).unwrap();
    assert_eq!(now.title, was.title);
    let p = place(&app.merged.app, now);
    assert_eq!((p.topic.as_str(), p.page.as_str()), ("windows", "Foco"));
    assert!(matches!(
        set(&mut e, s, json!("ClickToFocus")),
        Err(Error::Locked(Lock::Gone))
    ));
    // What replaced it works, described by KDE itself.
    assert_eq!(lock(&e, "kde.kwin/Windows.FocusPolicyNext"), None);
    // An older version never had it: nothing is said about that.
    env.version("6.5.0");
    assert!(env.engine().snapshot().setting(&at(s)).is_err());
}

#[test]
fn a_schema_that_disappears_leaves_its_page() {
    let env = Env::new("6.8.4");
    env.version("6.9.0");
    fs::remove_file(env.schema("kwin.kcfg")).unwrap();
    fs::remove_file(env.schema("breeze.kcfg")).ok();
    let e = env.engine();
    assert_eq!(lock(&e, "kde.kwin/Windows.Placement"), Some(Lock::Gone));
    // Breeze is a style like any other: it may not be installed.
    assert!(e.snapshot().app("kde.breeze").is_err());
}

#[test]
fn new_choices_modules_and_files_show_up_alone() {
    let env = Env::new("6.8.4");
    env.version("6.9.0");
    env.change("kwin.kcfg", |t| {
        t.replacen(
            r#"<choice name="PlacementSmart""#,
            r#"<choice name="PlacementSpiral" value="Spiral"/><choice name="PlacementSmart""#,
            1,
        )
    });
    fs::write(
        env.schema("holograms.kcfg"),
        r#"<kcfg><kcfgfile name="hologramsrc"/><group name="Main"><entry name="Depth" type="Int"><label>Depth of the hologram</label><min>1</min><max>9</max><default>3</default></entry></group></kcfg>"#,
    )
    .unwrap();
    fs::write(
        env.root().join("usr/share/applications/kcm_holograms.desktop"),
        "[Desktop Entry]\nName=Holograms\nExec=systemsettings kcm_holograms\n",
    )
    .unwrap();
    let mut e = env.engine();
    assert!(labels(&setting(&e, "kde.kwin/Windows.Placement")).contains(&"Spiral".to_string()));
    set(&mut e, "kde.kwin/Windows.Placement", json!("Spiral")).unwrap();
    assert_eq!(setting(&e, "kde.holograms/Main.Depth").title, "Depth of the hologram");
    set(&mut e, "kde.holograms/Main.Depth", json!(5)).unwrap();
    assert!(set(&mut e, "kde.holograms/Main.Depth", json!(50)).is_err());
    assert_eq!(
        fs::read_to_string(env.config("hologramsrc")).unwrap(),
        "[Main]\nDepth=5\n"
    );
    assert_eq!(setting(&e, "kde-modules/holograms").kind, Kind::Action);
}

#[test]
fn limits_and_defaults_come_from_kde() {
    let env = Env::new("6.8.4");
    env.version("6.9.0");
    env.change("kscreenlockersettings.kcfg", |t| {
        t.replace("<default>5</default>", "<default>7</default>")
    });
    env.change("nightlightsettings.kcfg", |t| {
        t.replacen(
            r#"key="NightTemperature" type="Int">"#,
            r#"key="NightTemperature" type="Int"><max>5000</max>"#,
            1,
        )
        .replacen(
            r#"name="NightTemperature" type="Int">"#,
            r#"name="NightTemperature" type="Int"><max>5000</max>"#,
            1,
        )
    });
    let e = env.engine();
    let max = setting(&e, "kde.nightlight/NightColor.NightTemperature").max;
    assert_eq!(max, Some(5000.0));
    let changed = all(&e)
        .into_iter()
        .any(|(r, s)| r.app == "kde.kscreenlocker" && s.default == Some(json!(7)));
    assert!(changed);
}

#[test]
fn a_file_that_moved_is_followed() {
    let env = Env::new("6.8.4");
    env.version("6.9.0");
    env.change("kwin.kcfg", |t| {
        t.replace(r#"<kcfgfile arg="true" />"#, r#"<kcfgfile name="kwinnextrc"/>"#)
    });
    let mut e = env.engine();
    set(&mut e, "kde.kwin/Windows.BorderSnapZone", json!(22)).unwrap();
    assert!(env.config("kwinnextrc").exists() && !env.config("kwinrc").exists());
}

#[test]
fn kde_updated_while_dial_is_open() {
    let env = Env::new("6.8.4");
    drop(Engine::load(env.paths()));
    let mut first = env.engine();
    first.rescan(true);
    let mut e = Engine::load_cached(env.paths());
    env.change("kwin.kcfg", |t| {
        t.replace(
            r#"name="BorderSnapZone" type="Int""#,
            r#"name="BorderSnapZone" type="Bool""#,
        )
    });
    // The catalog in memory still says it is a number.
    assert_eq!(lock(&e, "kde.kwin/Windows.BorderSnapZone"), None);
    let r = set(&mut e, "kde.kwin/Windows.BorderSnapZone", json!(20));
    assert!(matches!(r, Err(Error::Locked(Lock::Changed))));
    assert!(!env.config("kwinrc").exists());
    // And the saved one is not used again.
    let e = Engine::load_cached(env.paths());
    assert_eq!(lock(&e, "kde.kwin/Windows.BorderSnapZone"), Some(Lock::Changed));
}

#[test]
fn broken_schemas_only_lose_themselves() {
    let env = Env::new("6.8.4");
    let full = all(&env.engine()).len();
    fs::write(env.schema("klipper.kcfg"), "<kcfg><group name=\"General\"><entry").unwrap();
    fs::write(env.schema("empty.kcfg"), "").unwrap();
    fs::write(env.schema("binary.kcfg"), [0xff, 0x00, 0xfe]).unwrap();
    fs::write(
        env.schema("escape.kcfg"),
        r#"<kcfg><kcfgfile name="../../.bashrc"/><group name="A"><entry name="B" type="Bool"/></group></kcfg>"#,
    )
    .unwrap();
    fs::create_dir(env.schema("folder.kcfg")).unwrap();
    let e = env.engine();
    assert!(e.snapshot().app("kde.escape").is_err());
    let n = all(&e).len();
    assert!(n < full && n > full - 40, "{n} of {full}");
}

#[test]
fn other_major_versions_are_read_only() {
    for (v, major) in [("5.27.12", 5), ("6.8.4", 7)] {
        let env = Env::new(v);
        if major == 7 {
            env.version("7.0.0");
        }
        let mut e = env.engine();
        let all = all(&e);
        assert!(all.len() > 200);
        for (r, s) in all.iter().filter(|(_, s)| s.kind != Kind::Action) {
            assert_eq!(s.lock, Some(Lock::Plasma(major)), "{}/{}", r.app, r.setting);
        }
        assert!(set(&mut e, "kde.kwin/Windows.BorderSnapZone", json!(20)).is_err());
        assert_eq!(fs::read_dir(env.config("")).unwrap().count(), 0);
    }
}

#[test]
fn a_missing_tool_locks_instead_of_failing() {
    let env = Env::new("6.8.4");
    fs::remove_file(env.tmp.path().join("bin/kwriteconfig6")).unwrap();
    fs::remove_file(env.tmp.path().join("bin/plasma-apply-colorscheme")).unwrap();
    let e = env.engine();
    assert_eq!(
        lock(&e, "kde.kwin/Windows.BorderSnapZone"),
        Some(Lock::Tool("kwriteconfig6".into()))
    );
    let color = lock(&e, "kde.colors/General.ColorScheme");
    assert_eq!(color, Some(Lock::Tool("plasma-apply-colorscheme".into())));
}

#[test]
fn odd_values_are_shown_and_come_back() {
    let env = Env::new("6.8.4");
    let odd = "[Windows]\nBorderSnapZone=mucho\nPlacement=Fractal\nClickRaise=quizá\nWindowSnapZone=-99999999999999999999\nFocusPolicy=\n";
    fs::write(env.config("kwinrc"), odd).unwrap();
    let mut e = env.engine();
    // KDE sorts the keys when it saves.
    let sorted = |t: &str| {
        let mut l: Vec<String> = t.lines().map(str::to_string).collect();
        l.sort();
        l
    };
    for (s, new) in [
        ("BorderSnapZone", json!(12)),
        ("Placement", json!("Smart")),
        ("ClickRaise", json!(false)),
        ("WindowSnapZone", json!(12)),
        ("FocusPolicy", json!("FocusUnderMouse")),
    ] {
        let s = format!("kde.kwin/Windows.{s}");
        e.read(&at(&s)).unwrap();
        set(&mut e, &s, new).unwrap();
        e.undo().unwrap();
        assert_eq!(
            sorted(&fs::read_to_string(env.config("kwinrc")).unwrap()),
            sorted(odd),
            "{s}"
        );
    }
}

#[test]
fn damaged_files_are_never_touched() {
    let env = Env::new("6.8.4");
    let mut e = env.engine();
    let s = "kde.kwin/Windows.BorderSnapZone";
    for bad in [
        &b"[Windows]\nA=1\0\0\0\n"[..],
        b"[Windows\nBorderSnapZone=4\n[Otro]\nB=2\n",
    ] {
        fs::write(env.config("kwinrc"), bad).unwrap();
        assert!(set(&mut e, s, json!(20)).is_err());
        assert_eq!(fs::read(env.config("kwinrc")).unwrap(), bad);
    }
    // Strange, but KDE understands it.
    for fine in [
        "",
        "\n\n",
        "\u{feff}[Windows]\r\nBorderSnapZone=4\r\n",
        "[Windows]\n[Windows]\nBorderSnapZone=1\nBorderSnapZone=2\n",
    ] {
        fs::write(env.config("kwinrc"), fine).unwrap();
        set(&mut e, s, json!(20)).unwrap();
        assert_eq!(e.read(&at(s)).unwrap().stored, Some(json!(20)));
    }
    fs::remove_file(env.config("kwinrc")).unwrap();
    fs::create_dir(env.config("kwinrc")).unwrap();
    assert!(set(&mut e, s, json!(21)).is_err());
}

#[test]
fn a_file_it_cannot_write_is_reported() {
    let env = Env::new("6.8.4");
    fs::write(env.config("kwinrc"), "[Windows]\nBorderSnapZone=4\n").unwrap();
    fs::set_permissions(env.config("kwinrc"), fs::Permissions::from_mode(0o444)).unwrap();
    let mut e = env.engine();
    let r = set(&mut e, "kde.kwin/Windows.BorderSnapZone", json!(20));
    assert!(r.is_err());
    assert_eq!(
        e.read(&at("kde.kwin/Windows.BorderSnapZone")).unwrap().stored,
        Some(json!(4))
    );
    assert!(
        e.history.last_undoable().is_none(),
        "nothing changed, so nothing to undo"
    );
}

/// If KDE's own tool lies, breaks the file or dies halfway, the file goes
/// back to how it was.
#[test]
fn a_bad_write_is_taken_back() {
    let env = Env::new("6.8.4");
    let mut e = env.engine();
    let good = "[Otro]\nimportante=sí\n\n[Windows]\nBorderSnapZone=4\n";
    for bad in [
        "exit 0",
        r#"echo "[Windows]\nBorderSnapZone=20" > "$XDG_CONFIG_HOME/kwinrc""#,
        r#": > "$XDG_CONFIG_HOME/kwinrc"; exit 3"#,
        r#"rm "$XDG_CONFIG_HOME/kwinrc""#,
    ] {
        fs::write(env.config("kwinrc"), good).unwrap();
        env.program("kwriteconfig6", bad);
        // "rm" is not in the test's PATH on purpose: give it.
        let _ = symlink(tool("rm"), env.tmp.path().join("bin/rm"));
        assert!(
            set(&mut e, "kde.kwin/Windows.BorderSnapZone", json!(20)).is_err(),
            "{bad}"
        );
        assert_eq!(fs::read_to_string(env.config("kwinrc")).unwrap(), good, "{bad}");
    }
}

#[test]
fn home_in_a_value_is_not_broken() {
    let env = Env::new("6.8.4");
    fs::write(
        env.config("kwinrc"),
        "[Wayland]\nInputMethod[$e]=$HOME/teclado.desktop\n",
    )
    .unwrap();
    let mut e = env.engine();
    set(&mut e, "kde.kwin/Wayland.InputMethod", json!("$HOME/otro.desktop")).unwrap();
    let home = env.tmp.path().join("home");
    let text = fs::read_to_string(env.config("kwinrc")).unwrap();
    assert!(text.contains(&format!("{}/otro.desktop", home.display())), "{text}");
}

#[test]
fn a_wrong_edit_of_the_user_cannot_store_nonsense() {
    let env = Env::new("6.8.4");
    let dir = env.tmp.path().join("dial/overlays");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("kde.kwin.toml"),
        "[settings.\"Windows.BorderSnapZone\"]\nlabels = { muchos = \"Muchos\" }\n[settings.\"Windows.ClickRaise\"]\ntype = \"string\"\n",
    )
    .unwrap();
    let mut e = env.engine();
    assert!(set(&mut e, "kde.kwin/Windows.BorderSnapZone", json!("muchos")).is_err());
    assert!(set(&mut e, "kde.kwin/Windows.ClickRaise", json!("tal vez")).is_err());
    assert!(!env.config("kwinrc").exists());
}

#[test]
fn undescribed_files_need_permission() {
    let env = Env::new("6.8.4");
    fs::write(env.config("mirc"), "[A]\nb=1\n").unwrap();
    let mut e = env.engine();
    e.rescan(true);
    let s = "file.mirc/mirc:A/b";
    let id = all_ids(&e, "file.mirc");
    assert_eq!(lock(&e, s), Some(Lock::Undescribed), "{id:?}");
    assert!(set(&mut e, s, json!(2)).is_err());
    let mut ov = e.snapshot().app("file.mirc").unwrap().overlay.clone();
    ov.app.editable = Some(true);
    e.save_overlay("file.mirc", ov).unwrap();
    set(&mut e, s, json!(2)).unwrap();
    assert_eq!(fs::read_to_string(env.config("mirc")).unwrap(), "[A]\nb=2\n");
}

fn all_ids(e: &Engine, app: &str) -> Vec<String> {
    let snap = e.snapshot();
    snap.app(app)
        .map(|a| a.merged.setting.iter().map(|s| s.id.clone()).collect())
        .unwrap_or_default()
}

/// The change killed the session, and Dial with it, before the answer.
#[test]
fn an_unconfirmed_change_goes_back_after_a_crash() {
    let env = Env::new("6.8.4");
    fs::create_dir_all(env.tmp.path().join("desc")).unwrap();
    let state = env.tmp.path().join("screen");
    fs::write(&state, "60").unwrap();
    let text = format!(
        "[app]\nid=\"s\"\nname=\"S\"\n[[source]]\nid=\"c\"\nformat=\"command\"\n[[setting]]\nid=\"hz\"\ntitle=\"Hz\"\ntype=\"int\"\nconfirm=true\nread=[\"cat\",\"{0}\"]\nwrite=[\"sh\",\"-c\",\"echo $1 > {0}\",\"_\",\"{{value}}\"]\n",
        state.display()
    );
    fs::write(env.tmp.path().join("desc/s.toml"), text).unwrap();
    symlink(tool("cat"), env.tmp.path().join("bin/cat")).unwrap();
    let mut e = env.engine();
    assert!(set(&mut e, "s/hz", json!(500)).unwrap().confirm);
    drop(e);
    // Someone else starts within the time: it isn't theirs to revert.
    assert!(env.engine().recover().is_none());
    let note = env.tmp.path().join("state/pending.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&note).unwrap()).unwrap();
    v["id"] = json!(1_700_000_000_000_000_000u64);
    fs::write(&note, v.to_string()).unwrap();
    let mut e = env.engine();
    assert_eq!(e.recover(), Some(at("s/hz")));
    assert_eq!(fs::read_to_string(&state).unwrap().trim(), "60");
    assert!(!note.exists() && e.recover().is_none());
}

/// A global theme rewrites colors, icons and more: undoing it brings back
/// each one, not just the name of the theme.
#[test]
fn undoing_a_theme_restores_what_it_replaced() {
    let env = Env::new("6.8.4");
    fs::write(
        env.config("kdeglobals"),
        "[General]\nColorScheme=MisColores\n\n[KDE]\nLookAndFeelPackage=viejo\nwidgetStyle=Fusion\n",
    )
    .unwrap();
    let k = |g: &str, k: &str| format!("kwriteconfig6 --file kdeglobals --group {g} --key {k}");
    env.program(
        "plasma-apply-lookandfeel",
        &format!(
            "{} \"$2\"; {} DelTema; {} Breeze",
            k("KDE", "LookAndFeelPackage"),
            k("General", "ColorScheme"),
            k("KDE", "widgetStyle")
        ),
    );
    env.program(
        "plasma-apply-colorscheme",
        &format!("{} \"$1\"", k("General", "ColorScheme")),
    );
    fs::create_dir_all(env.tmp.path().join("home/.local/share/plasma/look-and-feel/nuevo")).unwrap();
    let mut e = env.engine();
    let theme = "kde.landingpage_kdeglobals/KDE.LookAndFeelPackage";
    // Any theme will do: the list of installed ones is not what is tested.
    let mut ov = e.snapshot().app("kde.landingpage_kdeglobals").unwrap().overlay.clone();
    ov.settings.entry("KDE.LookAndFeelPackage".into()).or_default().kind = Some(Kind::String);
    e.save_overlay("kde.landingpage_kdeglobals", ov).unwrap();
    set(&mut e, theme, json!("nuevo")).unwrap();
    assert!(
        fs::read_to_string(env.config("kdeglobals"))
            .unwrap()
            .contains("DelTema")
    );
    e.undo().unwrap();
    let text = fs::read_to_string(env.config("kdeglobals")).unwrap();
    for want in [
        "ColorScheme=MisColores",
        "LookAndFeelPackage=viejo",
        "widgetStyle=Fusion",
    ] {
        assert!(text.contains(want), "{want}\n{text}");
    }
}
