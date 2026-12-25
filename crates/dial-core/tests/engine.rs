//! Whole-engine tests on throwaway files. Nothing here reads or writes the
//! user's real settings.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use dial_core::service::{Event, Request, Service};
use dial_core::{Engine, Overlay, Paths, Reading, Ref, Result, SettingPatch, WriteReport};
use serde_json::{Value, json};

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Env {
    fn new() -> Self {
        // Nothing here may talk to the real session.
        static ALONE: std::sync::Once = std::sync::Once::new();
        ALONE.call_once(|| unsafe {
            std::env::set_var("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");
            std::env::set_var("LC_ALL", "es_ES.UTF-8");
            std::env::remove_var("LANGUAGE");
        });
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        Env { _tmp: tmp, root }
    }

    fn path(&self, p: &str) -> PathBuf {
        self.root.join(p)
    }

    fn file(&self, p: &str, text: &str) -> PathBuf {
        let path = self.path(p);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    /// Writes a descriptor; `@` in it is replaced with the temp root.
    fn descriptor(&self, name: &str, text: &str) {
        self.file(
            &format!("desc/{name}.toml"),
            &text.replace('@', self.root.to_str().unwrap()),
        );
    }

    fn paths(&self) -> Paths {
        Paths {
            descriptor_dirs: vec![self.path("desc")],
            config_dir: self.path("config"),
            state_dir: self.path("state"),
            cache_dir: self.path("cache"),
            watch: Vec::new(),
            providers: false,
            root: "/".into(),
            guardian: Vec::new(),
        }
    }

    fn engine(&self) -> Engine {
        Engine::load(self.paths())
    }
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap()
}

fn at(s: &str) -> Ref {
    Ref::parse(s).unwrap()
}

fn get(e: &Engine, s: &str) -> Reading {
    e.read(&at(s)).unwrap()
}

fn stored(e: &Engine, s: &str) -> Option<Value> {
    get(e, s).stored
}

fn set(e: &mut Engine, s: &str, v: Value) -> Result<WriteReport> {
    e.write(&at(s), Some(v))
}

/// One descriptor with a single file source and the given settings.
fn one(format: &str, file: &str, settings: &str) -> String {
    format!(
        "[app]\nid = \"a\"\nname = \"App\"\n[[source]]\nid = \"f\"\nformat = \"{format}\"\npath = \"@/{file}\"\n{settings}"
    )
}

const SHELL_JSON: &str = r#"{
    "bar": {
        "persistent": true,
        "dock": {
            "iconSize": 60
        },
        "scale": 0.85
    },
    "ai": {
        "provider": "ollama",
        "note": "acentos ñ y \"comillas\""
    }
}
"#;

fn json_env() -> Env {
    let env = Env::new();
    env.file("shell.json", SHELL_JSON);
    env.descriptor(
        "shell",
        r#"
[app]
id = "shell"
name = "Shell"
category = "projects"

[[source]]
id = "main"
format = "json"
path = "@/shell.json"

[[setting]]
id = "persistent"
title = "Persistent bar"
type = "bool"
key = "bar.persistent"
page = "Bar"

[[setting]]
id = "icon"
title = "Dock icon size"
type = "int"
key = "bar.dock.iconSize"
min = 16
max = 128
default = 48
page = "Bar"

[[setting]]
id = "provider"
title = "Provider"
type = "enum"
key = "ai.provider"
options = [{ value = "ollama", label = "Ollama" }, { value = "claude", label = "Claude" }]

[[setting]]
id = "new"
title = "Not in the file yet"
type = "string"
key = "extra.deep.value"
default = "x"
"#,
    );
    env
}

#[test]
fn writing_the_same_value_does_not_touch_the_file() {
    let env = json_env();
    let mut e = env.engine();
    assert!(e.snapshot().problems.is_empty(), "{:?}", e.snapshot().problems);
    let rep = set(&mut e, "shell/persistent", json!(true)).unwrap();
    assert!(rep.entry.is_none());
    assert_eq!(read(&env.path("shell.json")), SHELL_JSON);
}

#[test]
fn json_write_changes_only_one_line_and_undo_restores() {
    let env = json_env();
    let mut e = env.engine();
    set(&mut e, "shell/icon", json!(72)).unwrap();
    assert_eq!(read(&env.path("shell.json")), SHELL_JSON.replace("60", "72"));
    assert_eq!(stored(&e, "shell/icon"), Some(json!(72)));
    e.undo().unwrap();
    assert_eq!(read(&env.path("shell.json")), SHELL_JSON);
    // Nothing left to undo: the undo entry itself is not undoable.
    assert!(e.undo().is_err());
}

#[test]
fn settings_changed_together_are_undone_together() {
    let env = json_env();
    let mut e = env.engine();
    let all = |icon: i64| {
        vec![
            (at("shell/persistent"), Some(json!(false))),
            (at("shell/icon"), Some(json!(icon))),
            (at("shell/new"), Some(json!("y"))),
        ]
    };
    e.write_all(all(72)).unwrap();
    assert_eq!(stored(&e, "shell/icon"), Some(json!(72)));
    assert_eq!(stored(&e, "shell/new"), Some(json!("y")));
    e.undo().unwrap();
    assert_eq!(stored(&e, "shell/persistent"), Some(json!(true)));
    assert_eq!(stored(&e, "shell/icon"), Some(json!(60)));
    assert_eq!(stored(&e, "shell/new"), None);
    assert!(e.undo().is_err());
    // One of them can't be written: none stays.
    assert!(e.write_all(all(9000)).is_err());
    assert_eq!(stored(&e, "shell/persistent"), Some(json!(true)));
}

#[test]
fn jsonc_keeps_comments_and_trailing_commas() {
    let env = Env::new();
    let text = "{\n  // size in px\n  \"size\": 10, /* ok */\n  \"list\": [1, 2,],\n}\n";
    env.file("a.jsonc", text);
    env.descriptor(
        "a",
        &one("json", "a.jsonc", "[[setting]]\nid=\"size\"\ntitle=\"S\"\ntype=\"int\"\nkey=\"size\"\n[[setting]]\nid=\"n\"\ntitle=\"N\"\ntype=\"bool\"\nkey=\"deep.new\"\n"),
    );
    let mut e = env.engine();
    set(&mut e, "a/size", json!(12)).unwrap();
    assert_eq!(read(&env.path("a.jsonc")), text.replace("10", "12"));
    set(&mut e, "a/n", json!(true)).unwrap();
    let t = read(&env.path("a.jsonc"));
    assert!(t.contains("// size in px") && t.contains("/* ok */"), "{t}");
    assert_eq!(stored(&e, "a/n"), Some(json!(true)));
}

#[test]
fn json_creates_missing_path_and_reset_removes_it() {
    let env = json_env();
    let mut e = env.engine();
    let before = get(&e, "shell/new");
    assert_eq!((before.stored.clone(), before.effective()), (None, Some(&json!("x"))));
    assert!(!before.modified());
    set(&mut e, "shell/new", json!("hola")).unwrap();
    assert!(get(&e, "shell/new").modified());
    e.write(&at("shell/new"), None).unwrap();
    assert_eq!(stored(&e, "shell/new"), None);
}

#[test]
fn validation_rejects_bad_values() {
    let env = json_env();
    let mut e = env.engine();
    for (s, v) in [
        ("icon", json!(500)),
        ("icon", json!("abc")),
        ("provider", json!("gpt")),
        ("persistent", json!("maybe")),
    ] {
        assert!(set(&mut e, &format!("shell/{s}"), v.clone()).is_err(), "{s} {v}");
    }
    assert_eq!(read(&env.path("shell.json")), SHELL_JSON);
    // Strings from the UI are coerced.
    set(&mut e, "shell/icon", json!("64")).unwrap();
    set(&mut e, "shell/persistent", json!("false")).unwrap();
    assert_eq!(
        read(&env.path("shell.json")),
        SHELL_JSON
            .replace("60", "64")
            .replace("\"persistent\": true", "\"persistent\": false")
    );
}

#[test]
fn journal_and_snapshot_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let env = json_env();
    let mut e = env.engine();
    set(&mut e, "shell/icon", json!(80)).unwrap();
    let entry = e.history.entries()[0].clone();
    assert_eq!((entry.old, entry.new), (Some(json!(60)), Some(json!(80))));
    assert_eq!(read(entry.snapshot.as_ref().unwrap()), SHELL_JSON);
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&env.path("state/journal.jsonl")), 0o600);
    assert_eq!(mode(entry.snapshot.unwrap().parent().unwrap()), 0o700);
}

#[test]
fn symlinked_config_keeps_its_link() {
    let env = json_env();
    let real = env.file("dotfiles/shell.json", SHELL_JSON);
    fs::remove_file(env.path("shell.json")).unwrap();
    std::os::unix::fs::symlink(&real, env.path("shell.json")).unwrap();
    let mut e = env.engine();
    set(&mut e, "shell/icon", json!(90)).unwrap();
    assert!(fs::symlink_metadata(env.path("shell.json")).unwrap().is_symlink());
    assert!(read(&real).contains("\"iconSize\": 90"));
}

#[test]
fn broken_files_are_never_written() {
    let env = json_env();
    env.file("shell.json", "{ \"bar\": ");
    let mut e = env.engine();
    assert!(set(&mut e, "shell/icon", json!(70)).is_err());
    assert_eq!(read(&env.path("shell.json")), "{ \"bar\": ");
}

#[test]
fn toml_keeps_comments() {
    let env = Env::new();
    let text = "# my config\n[ui]\n# size in px\nsize = 10 # inline\nscale = 1.5\n";
    env.file("a.toml", text);
    env.descriptor(
        "a",
        &one("toml", "a.toml", "[[setting]]\nid=\"size\"\ntitle=\"S\"\ntype=\"int\"\nkey=\"ui.size\"\n[[setting]]\nid=\"scale\"\ntitle=\"S\"\ntype=\"float\"\nkey=\"ui.scale\"\n[[setting]]\nid=\"n\"\ntitle=\"N\"\ntype=\"bool\"\nkey=\"new.flag\"\n"),
    );
    let mut e = env.engine();
    set(&mut e, "a/size", json!(12)).unwrap();
    // A float stays a float even when whole.
    set(&mut e, "a/scale", json!(2)).unwrap();
    assert_eq!(
        read(&env.path("a.toml")),
        text.replace("= 10", "= 12").replace("1.5", "2.0")
    );
    set(&mut e, "a/n", json!(true)).unwrap();
    assert_eq!(stored(&e, "a/n"), Some(json!(true)));
}

#[test]
fn yaml_edits_scalars_in_place() {
    let env = Env::new();
    let text = "# top\nui:\n  size: 10  # px\n  name: \"a: b\"\nlist:\n  - x\n";
    env.file("a.yml", text);
    env.descriptor(
        "a",
        &one("yaml", "a.yml", "[[setting]]\nid=\"size\"\ntitle=\"S\"\ntype=\"int\"\nkey=\"ui.size\"\n[[setting]]\nid=\"name\"\ntitle=\"N\"\ntype=\"string\"\nkey=\"ui.name\"\n"),
    );
    let mut e = env.engine();
    set(&mut e, "a/size", json!(12)).unwrap();
    assert_eq!(read(&env.path("a.yml")), text.replace("10", "12"));
    // Text that YAML would read as something else must survive.
    set(&mut e, "a/name", json!("yes: #1")).unwrap();
    assert_eq!(stored(&e, "a/name"), Some(json!("yes: #1")));
    assert!(read(&env.path("a.yml")).contains("# px"));
}

#[test]
fn ini_flags_and_values() {
    let env = Env::new();
    let text = "# top\n[options]\nColor\nJobs = 5\n\n[repo]\nJobs = 1\n";
    env.file("a.conf", text);
    env.descriptor(
        "a",
        &one("ini", "a.conf", "[[setting]]\nid=\"color\"\ntitle=\"C\"\ntype=\"bool\"\ngroup=\"options\"\nkey=\"Color\"\non=\"\"\ndefault=false\n[[setting]]\nid=\"candy\"\ntitle=\"C\"\ntype=\"bool\"\ngroup=\"options\"\nkey=\"Candy\"\non=\"\"\ndefault=false\n[[setting]]\nid=\"jobs\"\ntitle=\"J\"\ntype=\"int\"\ngroup=\"options\"\nkey=\"Jobs\"\n"),
    );
    let mut e = env.engine();
    assert_eq!(stored(&e, "a/color"), Some(json!(true)));
    assert_eq!(get(&e, "a/candy").effective(), Some(&json!(false)));
    set(&mut e, "a/jobs", json!(9)).unwrap();
    assert_eq!(read(&env.path("a.conf")), text.replace("Jobs = 5", "Jobs = 9"));
    set(&mut e, "a/color", json!(false)).unwrap();
    set(&mut e, "a/candy", json!(true)).unwrap();
    let t = read(&env.path("a.conf"));
    assert!(
        !t.contains("Color") && t.find("Candy").unwrap() < t.find("[repo]").unwrap(),
        "{t}"
    );
    assert_eq!(stored(&e, "a/candy"), Some(json!(true)));
}

#[test]
fn keyvalue_files_keep_their_style() {
    let env = Env::new();
    env.file("kitty.conf", "# fonts\nfont_size 11.0\nfont_family  Hack Nerd Font\n");
    env.descriptor(
        "a",
        &one("keyvalue", "kitty.conf", "[[setting]]\nid=\"size\"\ntitle=\"S\"\ntype=\"float\"\nkey=\"font_size\"\n[[setting]]\nid=\"fam\"\ntitle=\"F\"\ntype=\"string\"\nkey=\"font_family\"\n"),
    );
    let mut e = env.engine();
    assert_eq!(stored(&e, "a/fam"), Some(json!("Hack Nerd Font")));
    set(&mut e, "a/size", json!(12.5)).unwrap();
    assert_eq!(
        read(&env.path("kitty.conf")),
        "# fonts\nfont_size 12.5\nfont_family  Hack Nerd Font\n"
    );
}

#[test]
fn kconfig_parsing() {
    use dial_core::backend::kconfig::{Lookup, parse};
    let doc = parse(
        "top=1\n[Compositing]\nEnabled=true\nName[es]=Hola\nName=Hello\nPath[$e]=$HOME/x\nGone[$d]\nFixed[$i]=3\n\n[Tiling][abc]\npadding=4\nTxt=\\sa\\tb\\\\c\n",
    );
    let g = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let c = g(&["Compositing"]);
    let t = g(&["Tiling", "abc"]);
    let val = |g: &[String], k: &str| match doc.lookup(g, k) {
        Lookup::Value(v) => Some(v.to_string()),
        _ => None,
    };
    assert_eq!(val(&[], "top").as_deref(), Some("1"));
    assert_eq!(val(&c, "Enabled").as_deref(), Some("true"));
    assert_eq!(val(&c, "Name").as_deref(), Some("Hello"));
    assert_eq!(val(&t, "padding").as_deref(), Some("4"));
    assert_eq!(val(&t, "Txt").as_deref(), Some(" a\tb\\c"));
    assert!(matches!(doc.lookup(&c, "Gone"), Lookup::Deleted));
    assert!(doc.is_locked(&c, "Fixed") && !doc.is_locked(&c, "Enabled"));
}

const KDE: &str = r#"
[[setting]]
id = "blur"
title = "Blur"
type = "bool"
group = "Plugins"
key = "blurEnabled"
default = true
[[setting]]
id = "pad"
title = "Padding"
type = "int"
group = ["Tiling", "x"]
key = "padding"
[[setting]]
id = "label"
title = "Label"
type = "string"
group = "Plugins"
key = "label"
"#;

#[test]
fn kconfig_write_and_undo() {
    if dial_core::fsutil::which("kwriteconfig6").is_none() {
        return eprintln!("kwriteconfig6 not installed; skipping");
    }
    let env = Env::new();
    env.file("testrc", "[Plugins]\nblurEnabled=false\n\n[Tiling][x]\npadding=4\n");
    env.descriptor("a", &one("kconfig", "testrc", KDE));
    let mut e = env.engine();
    set(&mut e, "a/blur", json!(true)).unwrap();
    set(&mut e, "a/pad", json!(8)).unwrap();
    set(&mut e, "a/label", json!("--looks like a flag")).unwrap();
    assert_eq!(stored(&e, "a/blur"), Some(json!(true)));
    assert_eq!(stored(&e, "a/pad"), Some(json!(8)));
    assert_eq!(stored(&e, "a/label"), Some(json!("--looks like a flag")));
    for _ in 0..3 {
        e.undo().unwrap();
    }
    assert_eq!(stored(&e, "a/blur"), Some(json!(false)));
    assert_eq!(stored(&e, "a/pad"), Some(json!(4)));
    assert_eq!(stored(&e, "a/label"), None);
}

#[test]
fn locked_kconfig_keys_are_refused() {
    let env = Env::new();
    env.file("testrc", "[Plugins]\nblurEnabled[$i]=false\n");
    env.descriptor("a", &one("kconfig", "testrc", KDE));
    let mut e = env.engine();
    assert!(get(&e, "a/blur").locked);
    assert!(matches!(
        set(&mut e, "a/blur", json!(true)),
        Err(dial_core::Error::Immutable(_))
    ));
}

#[test]
fn system_files_fill_in_missing_keys() {
    let env = Env::new();
    env.file("sys.conf", "[L]\nkey=poweroff\n");
    env.descriptor(
        "a",
        &one("ini", "user.conf", "fallback = [\"@/sys.conf\"]\n[[setting]]\nid=\"k\"\ntitle=\"K\"\ntype=\"string\"\ngroup=\"L\"\nkey=\"key\"\ndefault=\"x\"\n"),
    );
    let mut e = env.engine();
    let r = get(&e, "a/k");
    assert_eq!((r.stored.clone(), r.effective()), (None, Some(&json!("poweroff"))));
    set(&mut e, "a/k", json!("lock")).unwrap();
    assert_eq!(read(&env.path("sys.conf")), "[L]\nkey=poweroff\n");
    assert_eq!(stored(&e, "a/k"), Some(json!("lock")));
}

fn command_env() -> (Env, PathBuf) {
    let env = Env::new();
    let store = env.file("store.txt", "state: enabled\n");
    env.descriptor(
        "cmd",
        &r#"
[app]
id = "cmd"
name = "Cmd"
category = "commands"
[[source]]
id = "cmd"
format = "command"
[[setting]]
id = "text"
title = "Text"
type = "string"
read = ["cat", "@/text.txt"]
write = ["sh", "-c", "printf %s \"$1\" > \"$2\"", "_", "{value}", "@/text.txt"]
[[setting]]
id = "switch"
title = "Switch"
type = "bool"
read = ["cat", "STORE"]
pattern = "state: (\\w+)"
write = ["sh", "-c", "echo \"state: ${1}d\" > \"$2\"", "_", "{value}", "STORE"]
on = "enabled|enable"
off = "disabled|disable"
default = true
confirm = true
"#
        .replace("STORE", store.to_str().unwrap()),
    );
    env.file("text.txt", "balanced");
    (env, store)
}

#[test]
fn command_values_never_reach_a_shell() {
    let (env, _) = command_env();
    let mut e = env.engine();
    let evil = format!("x; touch {}/pwned $(id)", env.root.display());
    set(&mut e, "cmd/text", json!(evil)).unwrap();
    assert!(!env.path("pwned").exists());
    assert_eq!(read(&env.path("text.txt")), evil);
    e.undo().unwrap();
    assert_eq!(read(&env.path("text.txt")), "balanced");
}

#[test]
fn command_words_for_on_and_off() {
    let (env, store) = command_env();
    let mut e = env.engine();
    assert_eq!(stored(&e, "cmd/switch"), Some(json!(true)));
    let rep = set(&mut e, "cmd/switch", json!(false)).unwrap();
    assert!(rep.confirm);
    assert_eq!(read(&store), "state: disabled\n");
    // Resetting a command means running it with the default.
    e.write(&at("cmd/switch"), None).unwrap();
    assert_eq!(read(&store), "state: enabled\n");
}

fn wait_for<T>(rx: &Receiver<Event>, mut f: impl FnMut(Event) -> Option<T>) -> T {
    loop {
        let e = rx.recv_timeout(Duration::from_secs(20)).expect("the service answers");
        if let Some(v) = f(e) {
            return v;
        }
    }
}

#[test]
fn risky_changes_are_reverted_unless_confirmed() {
    let (env, store) = command_env();
    let (tx, rx) = channel();
    let s = Service::start(env.paths(), move |e| drop(tx.send(e)));
    let ask = |e| match e {
        Event::ConfirmNeeded { .. } => Some(()),
        _ => None,
    };
    let done = |e| match e {
        Event::ConfirmDone { reverted } => Some(reverted),
        _ => None,
    };
    s.send(Request::Write(at("cmd/switch"), Some(json!(false))));
    wait_for(&rx, ask);
    assert_eq!(read(&store), "state: disabled\n");
    s.send(Request::Confirm(false));
    assert!(wait_for(&rx, done));
    assert_eq!(read(&store), "state: enabled\n");

    s.send(Request::Write(at("cmd/switch"), Some(json!(false))));
    wait_for(&rx, ask);
    s.send(Request::Confirm(true));
    assert!(!wait_for(&rx, done));
    assert_eq!(read(&store), "state: disabled\n");

    // Closing the window with the question open also goes back.
    s.send(Request::Write(at("cmd/switch"), Some(json!(true))));
    wait_for(&rx, ask);
    drop(s);
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while read(&store) != "state: disabled\n" {
        assert!(std::time::Instant::now() < end, "{}", read(&store));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn outside_changes_are_noticed() {
    let env = json_env();
    let (tx, rx) = channel();
    let _s = Service::start(env.paths(), move |e| drop(tx.send(e)));
    wait_for(&rx, |e| matches!(e, Event::Ready).then_some(()));
    fs::write(env.path("new.json"), SHELL_JSON.replace("60", "61")).unwrap();
    fs::rename(env.path("new.json"), env.path("shell.json")).unwrap();
    wait_for(&rx, |e| matches!(e, Event::FilesChanged).then_some(()));
}

#[test]
fn missing_requirements_mark_app_unavailable() {
    let env = Env::new();
    let app = "[app]\nid = \"ID\"\nname = \"Ghost\"\nrequires = REQ\n";
    env.descriptor(
        "g",
        &app.replace("ID", "g")
            .replace("REQ", r#"{ files = ["@/nope"], commands = ["not-a-real-program"] }"#),
    );
    env.descriptor(
        "h",
        &app.replace("ID", "h").replace("REQ", r#"{ probe = [["false"]] }"#),
    );
    env.descriptor("i", &app.replace("ID", "i").replace("REQ", r#"{ probe = [["true"]] }"#));
    let s = env.engine().snapshot();
    assert_eq!(s.app("g").unwrap().missing.len(), 2);
    assert!(!s.app("h").unwrap().available());
    assert!(s.app("i").unwrap().available());
}

#[test]
fn user_overlay_survives_a_reload() {
    let env = json_env();
    let mut e = env.engine();
    let mut ov = Overlay::default();
    ov.settings.insert(
        "icon".into(),
        SettingPatch {
            title: Some("Tamaño de iconos".into()),
            order: Some(-1),
            section: Some("Mía".into()),
            ..Default::default()
        },
    );
    ov.settings.insert(
        "provider".into(),
        SettingPatch {
            hidden: Some(true),
            ..Default::default()
        },
    );
    ov.setting.push(
        dial_core::Descriptor::from_toml(
            "[app]\nid='x'\nname='x'\n[[setting]]\nid='scale'\ntitle='Scale'\ntype='float'\nsource='main'\nkey='bar.scale'\n",
        )
        .unwrap()
        .setting
        .remove(0),
    );
    e.save_overlay("shell", ov).unwrap();

    let e = env.engine();
    let snap = e.snapshot();
    let app = snap.app("shell").unwrap();
    let ids: Vec<_> = app.visible().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["persistent", "icon", "new", "scale"]);
    assert_eq!(app.merged.setting("icon").unwrap().title, "Tamaño de iconos");
    assert_eq!(app.base.setting("icon").unwrap().title, "Dock icon size");
    assert_eq!(stored(&e, "shell/scale"), Some(json!(0.85)));
    // Saving an empty overlay goes back to the original.
    let mut e = e;
    e.save_overlay("shell", Overlay::default()).unwrap();
    assert!(!env.path("config/overlays/shell.toml").exists());
    assert_eq!(e.snapshot().app("shell").unwrap().visible().count(), 4);
}

#[test]
fn navigation_nests_and_orders() {
    let env = Env::new();
    let s = |id: &str, extra: &str| {
        format!("[[setting]]\nid=\"{id}\"\ntitle=\"{id}\"\ntype=\"bool\"\nkey=\"{id}\"\n{extra}\n")
    };
    let app = |id: &str, settings: String| {
        one("json", "x.json", &settings).replace("id = \"a\"", &format!("id = \"{id}\"\ntopic = \"t\""))
    };
    env.descriptor(
        "a",
        &app(
            "a",
            s("child", "depends=\"parent\"")
                + &s("parent", "")
                + &s("grandchild", "depends=\"child\"")
                + &s("last", "section=\"S\""),
        ),
    );
    env.descriptor(
        "b",
        &app(
            "b",
            s("top", "order=-5") + &s("other", "section=\"S\"") + &s("far", "page=\"P2\""),
        ),
    );
    env.file(
        "config/nav.toml",
        "[[group]]\nid='g'\ntitle='G'\n[[topic]]\nid='empty'\ntitle='E'\ngroup='g'\n[[topic]]\nid='t'\ntitle='T'\ngroup='g'\npages=['P2']\n",
    );
    let snap = env.engine().snapshot();
    assert_eq!(snap.nav.topics.len(), 1, "empty topics are hidden");
    let t = &snap.nav.topics[0];
    assert_eq!(
        t.pages.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(),
        ["P2", "General"]
    );
    let show: Vec<_> = t.pages[1]
        .sections
        .iter()
        .map(|s| {
            (
                s.title.as_deref().unwrap_or(""),
                s.items
                    .iter()
                    .map(|i| format!("{}{}", i.depth, i.at.setting))
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        })
        .collect();
    assert_eq!(
        show,
        [
            ("", "0top 0parent 1child 2grandchild".to_string()),
            ("S", "0last 0other".to_string())
        ]
    );
    assert_eq!(snap.nav.locate(&at("b/far")), Some((0, 0)));
}

#[test]
fn the_same_key_is_shown_once() {
    let env = Env::new();
    let s = "[[setting]]\nid=\"k\"\ntitle=\"K\"\ntype=\"bool\"\nkey=\"k\"\n";
    env.descriptor("1", &one("json", "x.json", s));
    env.descriptor("2", &one("json", "x.json", s).replace("id = \"a\"", "id = \"b\""));
    let snap = env.engine().snapshot();
    let n: usize = snap.apps.iter().map(|a| a.visible().count()).sum();
    assert_eq!(n, 1);
}

#[test]
fn descriptor_problems_are_reported() {
    let d = dial_core::Descriptor::from_toml(
        "[app]\nid='bad'\nname='Bad'\n[[source]]\nid='a'\nformat='json'\n[[source]]\nid='b'\nformat='command'\n\
         [[setting]]\nid='s'\ntitle='S'\ntype='enum'\nkey='k'\n[[setting]]\nid='s'\ntitle='S2'\ntype='int'\nsource='b'\nmin=5\nmax=1\n",
    )
    .unwrap();
    let p = d.problems();
    for want in [
        "needs a path",
        "needs `source`",
        "duplicate id",
        "need `read`",
        "min is greater",
    ] {
        assert!(p.iter().any(|m| m.contains(want)), "{want}: {p:?}");
    }
    let err = dial_core::Descriptor::from_toml("[app]\nid='a'\nname='a'\ncolour='red'\n").unwrap_err();
    assert!(err.to_string().contains("colour"));
}

#[test]
fn search_ignores_accents_and_case() {
    let env = json_env();
    let mut e = env.engine();
    let mut ov = Overlay::default();
    ov.settings.insert(
        "icon".into(),
        SettingPatch {
            title: Some("Tamaño del icono".into()),
            ..Default::default()
        },
    );
    e.save_overlay("shell", ov).unwrap();
    let ids = |e: &Engine, q: &str| {
        e.snapshot()
            .search(q, 50)
            .into_iter()
            .map(|r| r.setting)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&e, "TAMANO icono"), ["icon"]);
    assert_eq!(ids(&e, "shell").len(), 4);
    assert!(ids(&e, "   ").is_empty());
}

/// The shipped data must be sound: this catches typos in nav, curation and
/// descriptors without depending on what is installed here.
#[test]
fn shipped_data_is_valid() {
    use dial_core::{Descriptor, data};
    let topics = data::text("nav.toml").unwrap();
    for (file, text) in data::folder("descriptors") {
        let d = Descriptor::from_toml(&text).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert!(d.problems().is_empty(), "{file}: {:?}", d.problems());
        let topic = d.app.topic.clone().expect("shipped descriptors name a topic");
        assert!(
            topics.contains(&format!("id = \"{topic}\"")),
            "{file}: unknown topic {topic}"
        );
    }
    let mut seen = std::collections::HashSet::new();
    for (file, text) in data::folder("curated") {
        let apps: std::collections::HashMap<String, Overlay> =
            toml::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"));
        for (app, ov) in apps {
            let places = ov
                .settings
                .values()
                .filter_map(|p| p.topic.clone())
                .chain(ov.app.topic.clone());
            for t in places {
                assert!(topics.contains(&format!("id = \"{t}\"")), "{file}: unknown topic {t}");
            }
            assert!(seen.insert(app.clone()), "{app} is curated twice");
        }
    }
}

/// A command that can only set: going back runs `unset`, not the default.
#[test]
fn a_command_can_take_its_value_away() {
    let env = Env::new();
    env.descriptor(
        "x",
        r#"
[app]
id = "x"
name = "X"
[[source]]
id = "c"
format = "command"
[[setting]]
id = "v"
title = "V"
type = "string"
default = "nada"
read = ["sh", "-c", "cat @/v 2>/dev/null || true"]
write = ["sh", "-c", "printf %s \"$1\" > @/v", "_", "{value}"]
unset = ["rm", "@/v"]
"#,
    );
    let mut e = env.engine();
    e.write(&at("x/v"), Some(json!("algo"))).unwrap();
    assert_eq!(read(&env.path("v")), "algo");
    e.undo().unwrap();
    assert!(!env.path("v").exists());
}

/// Turning a program off at startup once wrote the opposite.
#[test]
fn autostart_switch_says_what_the_script_asks() {
    for d in dial_core::provider::devices::autostart() {
        for s in &d.setting {
            assert_eq!(
                (s.on.as_deref(), s.off.as_deref()),
                (Some("false|true"), Some("true|false"))
            );
        }
    }
}

/// A tool that changes the value and then fails must leave a way back.
#[test]
fn a_command_that_fails_halfway_can_be_undone() {
    let env = Env::new();
    env.descriptor(
        "x",
        r#"
[app]
id = "x"
name = "X"
[[source]]
id = "c"
format = "command"
[[setting]]
id = "half"
title = "V"
type = "string"
read = ["cat", "@/v"]
write = ["sh", "-c", "printf %s \"$1\" | cut -c1-3 > @/v; test \"$1\" = uno", "_", "{value}"]
[[setting]]
id = "none"
title = "N"
type = "string"
read = ["cat", "@/v"]
write = ["false", "{value}"]
"#,
    );
    std::fs::write(env.path("v"), "uno").unwrap();
    let mut e = env.engine();
    assert!(e.write(&at("x/none"), Some(json!("dos"))).is_err());
    let w = e.write(&at("x/half"), Some(json!("cuatro"))).unwrap();
    assert!(w.entry.is_some() && !w.warnings.is_empty());
    assert_eq!(read(&env.path("v")).trim(), "cua");
    e.undo().unwrap();
    assert_eq!(read(&env.path("v")).trim(), "uno");
}

/// A journal nobody can write to, as on a full disk. Never a device such as
/// /dev/full: reading it doesn't end.
fn block_journal(env: &Env) {
    let _ = fs::remove_file(env.path("state/journal.jsonl"));
    fs::create_dir_all(env.path("state/journal.jsonl")).unwrap();
}

/// Said to have failed, so it can't stay changed with nothing to undo.
#[test]
fn a_change_that_cannot_be_noted_goes_back() {
    let (env, store) = command_env();
    block_journal(&env);
    let mut e = env.engine();
    assert!(set(&mut e, "cmd/text", json!("other")).is_err());
    assert_eq!(read(&env.path("text.txt")), "balanced");
    assert!(set(&mut e, "cmd/switch", json!(false)).is_err());
    assert_eq!(read(&store), "state: enabled\n");
    assert!(!env.path("state/pending.json").exists());
}

/// Going back matters more than writing it down.
#[test]
fn undoing_works_with_a_full_disk() {
    let (env, _) = command_env();
    let mut e = env.engine();
    let id = set(&mut e, "cmd/text", json!("other")).unwrap().entry.unwrap();
    fs::rename(env.path("state/journal.jsonl"), env.path("state/kept")).unwrap();
    block_journal(&env);
    let (_, rep) = e.undo_entry(id).unwrap();
    assert!(!rep.warnings.is_empty());
    assert_eq!(read(&env.path("text.txt")), "balanced");
}

/// The computer died while the last line was being written.
#[test]
fn a_cut_journal_loses_only_its_last_line() {
    let env = json_env();
    let mut e = env.engine();
    set(&mut e, "shell/icon", json!(70)).unwrap();
    set(&mut e, "shell/new", json!("año")).unwrap();
    let journal = env.path("state/journal.jsonl");
    let mut bytes = fs::read(&journal).unwrap();
    // In the middle of the "ñ".
    let cut = bytes.windows(2).position(|w| w == "ñ".as_bytes()).unwrap() + 1;
    bytes.truncate(cut);
    fs::write(&journal, bytes).unwrap();
    let mut e = env.engine();
    assert_eq!(e.history.entries().len(), 1);
    set(&mut e, "shell/persistent", json!(false)).unwrap();
    let mut e = env.engine();
    assert_eq!(e.history.entries().len(), 2);
    e.undo().unwrap();
    e.undo().unwrap();
    assert_eq!(stored(&e, "shell/icon"), Some(json!(60)));
}

/// A link of a dotfile manager whose file isn't there yet.
#[test]
fn a_link_to_a_missing_file_stays_a_link() {
    let env = json_env();
    fs::remove_file(env.path("shell.json")).unwrap();
    fs::create_dir_all(env.path("dots")).unwrap();
    std::os::unix::fs::symlink("dots/shell.json", env.path("shell.json")).unwrap();
    let mut e = env.engine();
    set(&mut e, "shell/icon", json!(70)).unwrap();
    assert!(env.path("shell.json").is_symlink());
    assert!(read(&env.path("dots/shell.json")).contains("70"));
}

/// Changes inside the folder a link points to are changes too.
#[test]
fn outside_changes_through_a_link_are_noticed() {
    let env = json_env();
    fs::create_dir_all(env.path("dots")).unwrap();
    fs::rename(env.path("shell.json"), env.path("dots/real.json")).unwrap();
    std::os::unix::fs::symlink("dots/real.json", env.path("shell.json")).unwrap();
    let (tx, rx) = channel();
    let _s = Service::start(env.paths(), move |e| drop(tx.send(e)));
    wait_for(&rx, |e| matches!(e, Event::Ready).then_some(()));
    fs::write(env.path("dots/real.json"), SHELL_JSON.replace("60", "61")).unwrap();
    wait_for(&rx, |e| matches!(e, Event::FilesChanged).then_some(()));
}

/// The session died with a risky change on, and the way back failed the
/// first time (no session to talk to): the note has to survive it.
#[test]
fn a_failed_recovery_is_tried_again() {
    let env = Env::new();
    env.file("v", "uno");
    env.descriptor(
        "x",
        r#"
[app]
id = "x"
name = "X"
[[source]]
id = "c"
format = "command"
[[setting]]
id = "v"
title = "V"
type = "string"
confirm = true
read = ["cat", "@/v"]
write = ["sh", "-c", "test ! -e @/down && printf %s \"$1\" > @/v", "_", "{value}"]
"#,
    );
    set(&mut env.engine(), "x/v", json!("dos")).unwrap();
    long_ago(&env.path("state/pending.json"));
    env.file("down", "");
    env.engine().recover();
    assert_eq!(read(&env.path("v")), "dos");
    fs::remove_file(env.path("down")).unwrap();
    env.engine().recover();
    assert_eq!(read(&env.path("v")), "uno");
    assert!(!env.path("state/pending.json").exists());
}

fn long_ago(note: &Path) {
    let mut e: Value = serde_json::from_str(&read(note)).unwrap();
    e["id"] = json!(1_700_000_000_000_000_000u64);
    fs::write(note, e.to_string()).unwrap();
    let f = fs::File::options().write(true).open(note).unwrap();
    f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
}

/// Someone still typing the password: the change isn't on yet, so there is
/// nothing to go back from.
#[test]
fn a_change_still_being_made_is_not_recovered() {
    let env = Env::new();
    env.file("v", "uno");
    env.descriptor(
        "x",
        r#"
[app]
id = "x"
name = "X"
[[source]]
id = "c"
format = "command"
[[setting]]
id = "v"
title = "V"
type = "string"
confirm = true
read = ["cat", "@/v"]
write = ["sh", "-c", "echo \"$1\" >> @/log; while test ! -e @/typed; do sleep 0.02; done; printf %s \"$1\" > @/v", "_", "{value}"]
"#,
    );
    std::thread::scope(|sc| {
        let asking = sc.spawn(|| set(&mut env.engine(), "x/v", json!("dos")).unwrap());
        while !env.path("log").exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        long_ago(&env.path("state/pending.json"));
        let guard = sc.spawn(|| env.engine().recover().is_some());
        std::thread::sleep(Duration::from_millis(500));
        env.file("typed", "");
        assert!(asking.join().unwrap().confirm);
        assert!(!guard.join().unwrap());
    });
    assert_eq!(read(&env.path("log")), "dos\n");
    assert_eq!(read(&env.path("v")), "dos");
    // The time to answer starts now.
    assert!(env.engine().recover().is_none());
    assert_eq!(read(&env.path("v")), "dos");
}

/// Several at once with a risky one first: also asks.
#[test]
fn risky_changes_ask_when_made_together() {
    let (env, store) = command_env();
    let (tx, rx) = channel();
    let s = Service::start(env.paths(), move |e| drop(tx.send(e)));
    s.send(Request::WriteAll(vec![
        (at("cmd/switch"), Some(json!(false))),
        (at("cmd/text"), Some(json!("other"))),
    ]));
    wait_for(&rx, |e| match e {
        Event::ConfirmNeeded { .. } => Some(()),
        Event::Ready => panic!("never asked"),
        _ => None,
    });
    s.send(Request::Confirm(false));
    wait_for(&rx, |e| matches!(e, Event::ConfirmDone { .. }).then_some(()));
    assert_eq!(read(&store), "state: enabled\n");
    assert_eq!(read(&env.path("text.txt")), "balanced");
}

/// Runs apart, so a hang fails instead of stopping every other test.
fn within<T: Send + 'static>(seconds: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = channel();
    std::thread::spawn(move || tx.send(f()));
    rx.recv_timeout(Duration::from_secs(seconds)).expect("it hangs")
}

/// A pipe where a file should be: reading it waits forever.
#[test]
fn what_is_not_a_file_is_refused() {
    let pipe = |p: PathBuf| {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let _ = fs::remove_file(&p);
        assert!(std::process::Command::new("mkfifo").arg(p).status().unwrap().success());
    };
    let env = json_env();
    pipe(env.path("shell.json"));
    let mut e = env.engine();
    within(5, move || {
        assert!(e.read(&at("shell/icon")).is_err());
        assert!(set(&mut e, "shell/icon", json!(70)).is_err());
    });
    let env = json_env();
    pipe(env.path("state/journal.jsonl"));
    let mut e = env.engine();
    assert!(within(5, move || set(&mut e, "shell/icon", json!(70)).is_err()));
    assert_eq!(read(&env.path("shell.json")), SHELL_JSON);
}

/// No settings file is this big. A hole, so it takes no disk.
#[test]
fn huge_files_are_not_loaded() {
    let env = json_env();
    let hole = |p: &Path| {
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_len(200 << 20)
            .unwrap()
    };
    hole(&env.path("shell.json"));
    let mut e = env.engine();
    let said = e.read(&at("shell/icon")).unwrap_err().to_string();
    assert!(said.contains("grande"), "{said}");
    assert!(set(&mut e, "shell/icon", json!(70)).is_err());
    assert!(!env.path("state/snapshots").exists(), "copied it");
}

/// A service that is on for the next start but failed to start now.
#[test]
fn a_complaint_of_a_tool_that_did_save_is_told() {
    let env = Env::new();
    env.file("v", "uno");
    env.descriptor(
        "x",
        r#"
[app]
id = "x"
name = "X"
[[source]]
id = "c"
format = "command"
[[setting]]
id = "v"
title = "V"
type = "string"
read = ["cat", "@/v"]
write = ["sh", "-c", "printf %s \"$1\" > @/v; echo did not start >&2; exit 1", "_", "{value}"]
"#,
    );
    let rep = set(&mut env.engine(), "x/v", json!("dos")).unwrap();
    assert!(rep.entry.is_some());
    assert!(
        rep.warnings.iter().any(|w| w.contains("did not start")),
        "{:?}",
        rep.warnings
    );
}

/// kscreen-doctor says yes to a screen that isn't there.
#[test]
fn a_tool_that_does_nothing_is_told() {
    let env = Env::new();
    env.file("v", "uno");
    env.descriptor(
        "x",
        "[app]\nid = \"x\"\nname = \"X\"\n[[source]]\nid = \"c\"\nformat = \"command\"\n[[setting]]\nid = \"v\"\ntitle = \"V\"\ntype = \"string\"\nread = [\"cat\", \"@/v\"]\nwrite = [\"true\", \"{value}\"]\n",
    );
    let rep = set(&mut env.engine(), "x/v", json!("dos")).unwrap();
    assert!(rep.warnings.iter().any(|w| w.contains("uno")), "{:?}", rep.warnings);
}
