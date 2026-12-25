//! The real program, with a home of its own and no session to talk to.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

fn dial(home: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_dial"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
        .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn home() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let desc = dir.path().join(".config/dial/descriptors");
    fs::create_dir_all(&desc).unwrap();
    fs::write(dir.path().join("v"), "uno").unwrap();
    let text = r#"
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
read = ["cat", "~/v"]
write = ["sh", "-c", "printf %s \"$1\" > \"$HOME/v\"", "_", "{value}"]
"#;
    fs::write(desc.join("x.toml"), text).unwrap();
    dir
}

/// Nobody answers a question that a terminal never asked: the next window
/// to open took the change back, days later.
#[test]
fn a_risky_change_from_the_terminal_stays() {
    let home = home();
    dial(home.path(), &["set", "x/v", "dos"]);
    assert!(!home.path().join(".local/state/dial/pending.json").exists());
    dial(home.path(), &["guard"]);
    assert_eq!(fs::read_to_string(home.path().join("v")).unwrap(), "dos");
    dial(home.path(), &["undo"]);
    assert_eq!(fs::read_to_string(home.path().join("v")).unwrap(), "uno");
}

/// The window died with the question open.
#[test]
fn the_guard_reverts_what_nobody_answered() {
    let home = home();
    dial(home.path(), &["set", "x/v", "dos"]);
    let state = home.path().join(".local/state/dial");
    let line = fs::read_to_string(state.join("journal.jsonl")).unwrap();
    let note = state.join("pending.json");
    fs::write(&note, line).unwrap();
    let f = fs::File::options().write(true).open(&note).unwrap();
    f.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
    dial(home.path(), &["guard"]);
    assert_eq!(fs::read_to_string(home.path().join("v")).unwrap(), "uno");
    assert!(!note.exists());
}
