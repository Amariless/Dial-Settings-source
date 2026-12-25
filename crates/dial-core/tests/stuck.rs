//! Programs and services that never answer, or fail halfway. Apart from the
//! other tests because PATH and the session bus belong to the whole process:
//! both are replaced here by throwaway ones.

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use dial_core::backend::{command, kconfig};
use dial_core::{Engine, Paths, Ref};
use serde_json::json;

struct Bus(#[allow(dead_code)] Child);

/// A bus of our own, gone with the test.
fn alone() -> &'static Path {
    static ROOT: OnceLock<(tempfile::TempDir, Mutex<Bus>)> = OnceLock::new();
    let (dir, _) = ROOT.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let fake = bin.join("kwriteconfig6");
        fs::write(&fake, "#!/bin/sh\nexec sleep 60\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let mut bus = Command::new("dbus-daemon")
            .args(["--session", "--print-address", "--nofork", "--nopidfile"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon is installed");
        let mut address = String::new();
        BufReader::new(bus.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        // The bus must not outlive a test that panics.
        let (me, it) = (std::process::id(), bus.id());
        let watch = format!("while kill -0 {me} 2>/dev/null; do sleep 1; done; kill {it}");
        #[allow(clippy::zombie_processes)] // it ends after us
        Command::new("sh")
            .args(["-c", &watch])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        unsafe {
            std::env::set_var("PATH", path);
            std::env::set_var("DBUS_SESSION_BUS_ADDRESS", address.trim());
            std::env::set_var("LC_ALL", "es_ES.UTF-8");
        }
        (dir, Mutex::new(Bus(bus)))
    });
    dir.path()
}

fn soon<T: Send + 'static>(limit: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(f()));
    rx.recv_timeout(Duration::from_secs(limit)).expect("it hangs")
}

fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|w| w.to_string()).collect()
}

fn running(mark: &str) -> bool {
    let all = Command::new("ps").args(["-eo", "args"]).output().unwrap();
    String::from_utf8_lossy(&all.stdout).lines().any(|l| l.trim() == mark)
}

/// Something it left in the background still holds its output.
#[test]
fn a_program_that_leaves_another_behind_ends() {
    alone();
    let out = soon(5, || {
        let argv = words(&["sh", "-c", "sleep 31.7 & echo done"]);
        command::run(&argv, Duration::from_secs(20))
    });
    assert_eq!(out.unwrap(), "done");
}

/// Late, a password dialog must not still be able to make the change.
#[test]
fn what_a_stuck_program_started_stops_too() {
    alone();
    let argv = words(&["sh", "-c", "sleep 32.9; echo late"]);
    assert!(command::run(&argv, Duration::from_millis(300)).is_err());
    std::thread::sleep(Duration::from_millis(200));
    assert!(!running("sleep 32.9"));
}

#[test]
fn kde_saving_forever_is_given_up() {
    let file = alone().join("somerc");
    fs::write(&file, "[A]\nb=1\n").unwrap();
    let at = file.clone();
    let done = soon(20, move || kconfig::write(&at, &["A".into()], "b", Some("2")));
    assert!(done.is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "[A]\nb=1\n");
}

fn engine(at: &Path, interface: &str) -> Engine {
    fs::create_dir_all(at.join("desc")).unwrap();
    let text = format!(
        r#"
[app]
id = "x"
name = "X"
[[source]]
id = "d"
format = "dbus"
interface = "{interface}"
path = "/x"
[[setting]]
id = "v"
title = "V"
type = "int"
key = "Level"
"#
    );
    fs::write(at.join("desc/x.toml"), text).unwrap();
    let dir = |n: &str| -> PathBuf { at.join(n) };
    Engine::load(Paths {
        descriptor_dirs: vec![dir("desc")],
        config_dir: dir("config"),
        state_dir: dir("state"),
        cache_dir: dir("cache"),
        watch: Vec::new(),
        providers: false,
        root: "/".into(),
        guardian: Vec::new(),
    })
}

#[test]
fn a_service_that_never_answers_is_given_up() {
    let at = alone().join("mute");
    // Owns the name and reads nothing.
    let _mute = zbus::blocking::connection::Builder::session()
        .unwrap()
        .name("test.Mute")
        .unwrap()
        .build()
        .unwrap();
    let e = engine(&at, "test.Mute test.Mute");
    let start = Instant::now();
    assert!(soon(25, move || e.read(&Ref::new("x", "v"))).is_err());
    assert!(start.elapsed() < Duration::from_secs(20));
}

struct Half(i32);

/// Changes and then says it failed.
#[zbus::interface(name = "test.Half")]
impl Half {
    #[zbus(property)]
    fn level(&self) -> i32 {
        self.0
    }
    #[zbus(property)]
    fn set_level(&mut self, v: i32) -> zbus::Result<()> {
        let odd = v % 2 == 1;
        self.0 = v;
        match odd {
            true => Err(zbus::Error::Failure("halfway".into())),
            false => Ok(()),
        }
    }
}

#[test]
fn a_service_that_fails_halfway_can_be_undone() {
    let at = alone().join("half");
    let _half = zbus::blocking::connection::Builder::session()
        .unwrap()
        .serve_at("/x", Half(4))
        .unwrap()
        .name("test.Half")
        .unwrap()
        .build()
        .unwrap();
    let mut e = engine(&at, "test.Half test.Half");
    let r = Ref::new("x", "v");
    let rep = e.write(&r, Some(json!(7))).unwrap();
    assert!(rep.entry.is_some() && !rep.warnings.is_empty());
    e.undo().unwrap();
    assert_eq!(e.read(&r).unwrap().stored, Some(json!(4)));
}
