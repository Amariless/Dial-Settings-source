//! Runs programs. Commands are argv arrays and never go through a shell, so
//! a value can't inject extra commands.

use std::io::Read;
use std::process::{Child, Command, Stdio};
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
    let mut child = Command::new(program(prog))
        .args(args)
        // Output is parsed, so it can't depend on the user's language.
        .env("LC_ALL", "C.UTF-8")
        .env_remove("LANGUAGE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{prog}: {e}"))?;
    // Drain both pipes on threads so a chatty program can't block on them.
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let status = wait(&mut child, timeout).ok_or_else(|| tr!("{}: sin respuesta en {} s", prog, timeout.as_secs()))?;
    if status.success() {
        return Ok(plain_text(&out.join().unwrap_or_default()).trim().to_string());
    }
    let said = |h: std::thread::JoinHandle<String>| h.join().unwrap_or_default().trim().to_string();
    let msg = Some(said(err)).filter(|m| !m.is_empty()).unwrap_or_else(|| said(out));
    Err(if msg.is_empty() {
        format!("{prog}: {status}")
    } else {
        msg
    })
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

fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    })
}

fn wait(child: &mut Child, timeout: Duration) -> Option<std::process::ExitStatus> {
    let start = Instant::now();
    let mut nap = Duration::from_micros(500);
    loop {
        if let Ok(Some(s)) = child.try_wait() {
            return Some(s);
        }
        if start.elapsed() > timeout {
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
