//! `dial-helper PATH GROUP KEY [VALUE]`, started with pkexec.
//!
//! Runs as root, so it trusts nothing it is given: only the files, keys and
//! values listed in ALLOWED are accepted. Without VALUE the key is removed.

#[path = "../../dial-core/src/backend/lines.rs"]
#[allow(dead_code)]
mod lines;

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, ExitCode};

use Rule::*;

enum Rule {
    /// The key alone on its line; "true" adds it and "false" removes it.
    Flag,
    Int(i64, i64),
    One(&'static [&'static str]),
    /// Package names and globs separated by spaces.
    Packages,
    /// "500M", "2G"…
    Size,
}

struct File {
    path: &'static str,
    ini: bool,
    group: &'static str,
    keys: &'static [(&'static str, Rule)],
    /// Run afterwards; {key} and {value} are replaced.
    apply: &'static [&'static str],
}

const POWER: &[&str] = &["ignore", "poweroff", "reboot", "suspend", "hibernate", "lock"];

const ALLOWED: &[File] = &[
    File {
        path: "/etc/pacman.conf",
        ini: true,
        group: "options",
        keys: &[
            ("ParallelDownloads", Int(1, 50)),
            ("Color", Flag),
            ("ILoveCandy", Flag),
            ("VerbosePkgLists", Flag),
            ("CheckSpace", Flag),
            ("DisableDownloadTimeout", Flag),
            ("IgnorePkg", Packages),
        ],
        apply: &[],
    },
    File {
        path: "/etc/sysctl.d/99-dial.conf",
        ini: true,
        group: "",
        keys: &[
            ("vm.swappiness", Int(0, 200)),
            ("vm.vfs_cache_pressure", Int(0, 1000)),
            ("vm.dirty_ratio", Int(1, 90)),
            ("vm.dirty_background_ratio", Int(1, 90)),
            ("kernel.sysrq", Int(0, 511)),
        ],
        apply: &["/usr/bin/sysctl", "-q", "{key}={value}"],
    },
    File {
        path: "/etc/systemd/logind.conf.d/99-dial.conf",
        ini: true,
        group: "Login",
        keys: &[
            ("HandlePowerKey", One(POWER)),
            ("HandleLidSwitch", One(POWER)),
            ("KillUserProcesses", One(&["yes", "no"])),
        ],
        apply: &[],
    },
    File {
        path: "/etc/systemd/journald.conf.d/99-dial.conf",
        ini: true,
        group: "Journal",
        keys: &[("SystemMaxUse", Size)],
        apply: &[],
    },
];

impl Rule {
    fn accepts(&self, v: &str) -> bool {
        match self {
            Flag => v == "true" || v == "false",
            Int(min, max) => v
                .parse::<i64>()
                .is_ok_and(|n| n.to_string() == v && (*min..=*max).contains(&n)),
            One(list) => list.contains(&v),
            Packages => v.len() < 2000 && v.chars().all(|c| c.is_ascii_alphanumeric() || " @._+-*".contains(c)),
            Size => {
                let digits = v.strip_suffix(['K', 'M', 'G', 'T']).unwrap_or(v);
                !digits.is_empty() && digits.len() < 12 && digits.bytes().all(|b| b.is_ascii_digit())
            }
        }
    }
}

/// The file entry and the new text, or why it was refused.
fn plan(
    path: &str,
    group: &str,
    key: &str,
    value: Option<&str>,
    before: &str,
) -> Result<(&'static File, String), String> {
    let file = ALLOWED
        .iter()
        .find(|f| f.path == path && f.group == group)
        .ok_or_else(|| format!("{path} [{group}] is not on the list of files Dial may change"))?;
    let (key, rule) = file
        .keys
        .iter()
        .find(|(k, _)| *k == key)
        .ok_or_else(|| format!("{path}: '{key}' is not allowed"))?;
    // Clearing a text setting is the same as removing it.
    let value = value.filter(|v| !v.is_empty());
    if let Some(v) = value.filter(|v| !rule.accepts(v)) {
        return Err(format!("{key}: '{v}' is not a valid value"));
    }
    let after = lines::edit(before, file.ini, group, key, value, matches!(rule, Flag));
    // Nothing but this key may change.
    let addr = (group.to_string(), key.to_string());
    let without = |text: &str| {
        let mut d = lines::parse(text, file.ini);
        d.remove(&addr);
        d
    };
    if without(before) != without(&after) {
        return Err(format!("{path}: the edit would touch other settings"));
    }
    Ok((file, after))
}

/// Replaces the file in one step, keeping its permissions, with a backup of
/// the original the first time.
fn save(path: &Path, text: &str) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let old = match fs::symlink_metadata(path) {
        Ok(m) if !m.is_file() => return Err(io::Error::other("not a regular file")),
        Ok(m) => Some(m),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // Our own drop-ins need no backup: deleting them restores everything.
    let backup = dir.join(format!("{name}.before-dial"));
    if old.is_some() && !name.starts_with("99-dial") && !backup.exists() {
        fs::copy(path, &backup)?;
    }
    let tmp = dir.join(format!(".{name}.dial-{}", std::process::id()));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let done = f.write_all(text.as_bytes()).and_then(|()| {
        f.set_permissions(fs::Permissions::from_mode(
            old.as_ref().map_or(0o644, |m| m.mode() & 0o777),
        ))?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    });
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (path, group, key, value) = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [p, g, k] => (p, g, k, None),
        [p, g, k, v] => (p, g, k, Some(v)),
        _ => return Err("usage: dial-helper PATH GROUP KEY [VALUE]".into()),
    };
    let before = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{path}: {e}")),
    };
    let (file, after) = plan(path, group, key, value, &before)?;
    if after != before {
        save(Path::new(path), &after).map_err(|e| format!("{path}: {e}"))?;
    }
    if let (Some((prog, args)), Some(v)) = (file.apply.split_first(), value) {
        let args = args.iter().map(|a| a.replace("{key}", key).replace("{value}", v));
        let ok = Command::new(prog)
            .args(args)
            .env_clear()
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return Err(format!("{key} was saved but will only apply after a restart"));
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACMAN: &str = "/etc/pacman.conf";
    const TEXT: &str =
        "# top\n[options]\nColor\nParallelDownloads = 5\n#CheckSpace\n\n[core]\nInclude = /etc/mirrors\n";

    #[test]
    fn edits_only_the_key() {
        let (_, t) = plan(PACMAN, "options", "ParallelDownloads", Some("8"), TEXT).unwrap();
        assert_eq!(t, TEXT.replace("= 5", "= 8"));
        let (_, t) = plan(PACMAN, "options", "Color", Some("false"), TEXT).unwrap();
        assert_eq!(t, TEXT.replace("Color\n", ""));
        let (_, t) = plan(PACMAN, "options", "ILoveCandy", Some("true"), TEXT).unwrap();
        assert!(t.contains("\nILoveCandy\n") && t.find("ILoveCandy") < t.find("[core]"));
    }

    #[test]
    fn refuses_anything_not_listed() {
        for (p, g, k, v) in [
            ("/etc/shadow", "", "root", "x"),
            ("/etc/../etc/pacman.conf", "options", "Color", "true"),
            (PACMAN, "options", "SigLevel", "Never"),
            (PACMAN, "core", "Color", "true"),
            (PACMAN, "options", "ParallelDownloads", "5\nSigLevel = Never"),
            (PACMAN, "options", "ParallelDownloads", "99"),
            (PACMAN, "options", "IgnorePkg", "a\nXferCommand = /tmp/x"),
            ("/etc/sysctl.d/99-dial.conf", "", "kernel.core_pattern", "|/tmp/x"),
            (
                "/etc/systemd/journald.conf.d/99-dial.conf",
                "Journal",
                "SystemMaxUse",
                "1G;x",
            ),
        ] {
            assert!(plan(p, g, k, Some(v), TEXT).is_err(), "{p} {k} {v}");
        }
    }

    #[test]
    fn creates_drop_ins() {
        let (_, t) = plan(
            "/etc/systemd/journald.conf.d/99-dial.conf",
            "Journal",
            "SystemMaxUse",
            Some("500M"),
            "",
        )
        .unwrap();
        assert_eq!(t.trim(), "[Journal]\nSystemMaxUse=500M");
        let (_, t) = plan("/etc/sysctl.d/99-dial.conf", "", "vm.swappiness", Some("150"), "").unwrap();
        assert!(
            t.contains("vm.swappiness") && t.contains('=') && t.contains("150"),
            "{t}"
        );
    }

    #[test]
    fn save_keeps_mode_and_backup() {
        let dir = std::env::temp_dir().join(format!("dial-helper-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.conf");
        fs::write(&f, "old").unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o640)).unwrap();
        save(&f, "new").unwrap();
        save(&f, "newer").unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "newer");
        assert_eq!(fs::read_to_string(dir.join("x.conf.before-dial")).unwrap(), "old");
        assert_eq!(fs::metadata(&f).unwrap().mode() & 0o777, 0o640);
        fs::remove_dir_all(&dir).unwrap();
    }
}
