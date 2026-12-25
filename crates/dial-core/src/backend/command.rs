//! Runs programs. Commands are argv arrays and never go through a shell, so
//! a value can't inject extra commands.

use std::io::Read;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::dbus;
use crate::tr;

pub const PLACEHOLDER: &str = "{value}";
pub const READ_TIMEOUT: Duration = Duration::from_secs(8);
/// Long enough for a polkit password prompt.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(120);

/// Trimmed stdout, or stderr as the error. Killed after `timeout`.
pub fn run(argv: &[String], timeout: Duration) -> Result<String, String> {
    let (prog, args) = argv.split_first().ok_or("empty command")?;
    match (prog.as_str(), args) {
        ("@dbus", [service, path, method, rest @ ..]) => {
            return dbus::call(service, path, method, rest).map(|()| String::new());
        }
        ("@signal", [path, name, rest @ ..]) => {
            return dbus::signal(path, name, rest).map(|()| String::new());
        }
        ("@screens", [want]) => return run(&super::screens::arguments(want)?, timeout),
        // "@when true ...": only for one of the two values of a switch.
        ("@when", [want, got, rest @ ..]) => {
            return if want == got {
                run(rest, timeout)
            } else {
                Ok(String::new())
            };
        }
        _ => {}
    }
    let mut cmd = Command::new(program(prog));
    // Output is parsed, so it can't depend on the user's language.
    cmd.args(args).env("LC_ALL", "C.UTF-8").env_remove("LANGUAGE");
    let (status, out, err) = output(cmd, prog, timeout)?;
    if status.success() {
        return Ok(plain_text(&out).trim().to_string());
    }
    let said = [err.trim(), out.trim()].into_iter().find(|m| !m.is_empty());
    Err(said.map_or_else(|| format!("{prog}: {status}"), str::to_string))
}

/// Runs it to the end, or stops it and everything it started: a password
/// dialog left behind could still make the change after we said it failed.
pub fn output(mut cmd: Command, name: &str, timeout: Duration) -> Result<(ExitStatus, String, String), String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{name}: {e}"))?;
    // Drain both pipes on threads so a chatty program can't block on them.
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let status = wait(&mut child, timeout).ok_or_else(|| tr!("{}: sin respuesta en {} s", name, timeout.as_secs()))?;
    Ok((status, out.text(), err.text()))
}

fn program(name: &str) -> std::path::PathBuf {
    match name.starts_with("libexec:") {
        true => crate::fsutil::which(name).unwrap_or_else(|| name.into()),
        false => name.into(),
    }
}

/// Some tools print colors even into a pipe.
fn plain_text(s: &str) -> String {
    let mut parts = s.split("\x1b[");
    let first = parts.next().unwrap_or_default().to_string();
    parts.fold(first, |out, p| {
        out + p
            .split_once(|c: char| c.is_ascii_alphabetic())
            .map_or("", |(_, rest)| rest)
    })
}

struct Drain {
    said: Arc<Mutex<Vec<u8>>>,
    thread: std::thread::JoinHandle<()>,
}

impl Drain {
    /// For a program that ended. The pipe stays open if it left another one
    /// running, so this doesn't wait for its end more than a moment.
    fn text(self) -> String {
        let start = Instant::now();
        while !self.thread.is_finished() && start.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_micros(200));
        }
        String::from_utf8_lossy(&self.said.lock().unwrap()).into_owned()
    }
}

fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> Drain {
    let said = Arc::new(Mutex::new(Vec::new()));
    let to = said.clone();
    let thread = std::thread::spawn(move || {
        let Some(mut pipe) = pipe else { return };
        let mut part = [0; 8192];
        loop {
            match pipe.read(&mut part) {
                Ok(n) if n > 0 => to.lock().unwrap().extend_from_slice(&part[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                _ => return,
            }
        }
    });
    Drain { said, thread }
}

/// `pid` and everything below it.
fn family(pid: u32) -> Vec<String> {
    let parent = |p: &std::path::Path| {
        let stat = std::fs::read_to_string(p.join("stat")).ok()?;
        // "pid (name) state parent": the name may have anything inside.
        stat.rsplit_once(") ")?.1.split(' ').nth(1)?.parse::<u32>().ok()
    };
    let all: Vec<(u32, u32)> = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, parent(&e.path())?)))
        .collect();
    let mut out = vec![pid];
    let mut i = 0;
    while let Some(p) = out.get(i).copied() {
        out.extend(all.iter().filter(|(_, up)| *up == p).map(|(c, _)| *c));
        i += 1;
    }
    out.iter().map(u32::to_string).collect()
}

fn wait(child: &mut Child, timeout: Duration) -> Option<std::process::ExitStatus> {
    let start = Instant::now();
    let mut nap = Duration::from_micros(500);
    loop {
        if let Ok(Some(s)) = child.try_wait() {
            return Some(s);
        }
        if start.elapsed() > timeout {
            // Only what runs as the user: something already made root goes on.
            let all = family(child.id());
            let _ = Command::new("kill")
                .arg("-KILL")
                .args(all)
                .stderr(Stdio::null())
                .status();
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(20));
    }
}

/// Starts a program detached from us (actions such as opening another app).
pub fn launch(argv: &[String]) -> Result<(), String> {
    let (prog, args) = argv.split_first().ok_or("empty command")?;
    let mut child = Command::new(program(prog))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{prog}: {e}"))?;
    // Reap it when it ends so it doesn't stay as a zombie.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Like `launch`, in a group of its own: it outlives us and our terminal.
pub fn launch_apart(argv: &[String]) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let (prog, args) = argv.split_first().ok_or("empty command")?;
    let mut cmd = Command::new(prog);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.process_group(0).spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Expands a leading `~` in the template, then inserts the value. `$` is left
/// alone so `sh -c` scripts can use "$1", and the value is never expanded.
pub fn prepare(argv: &[String], value: Option<&str>) -> Vec<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    argv.iter()
        .map(|a| {
            let a = match a.strip_prefix("~/") {
                Some(rest) => format!("{home}/{rest}"),
                None => a.clone(),
            };
            match value {
                Some(v) => a.replace(PLACEHOLDER, v),
                None => a,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_removed() {
        assert_eq!(
            plain_text("\x1b[01;32mScale: \x1b[0;0m1.5\nno color"),
            "Scale: 1.5\nno color"
        );
        assert_eq!(plain_text("plain"), "plain");
    }

    #[test]
    fn stuck_programs_are_killed() {
        let start = Instant::now();
        let r = run(&["sleep".into(), "30".into()], Duration::from_millis(100));
        assert!(r.is_err() && start.elapsed() < Duration::from_secs(5));
    }
}
