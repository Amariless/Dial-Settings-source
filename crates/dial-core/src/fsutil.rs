use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::tr;

/// Expands a leading `~` and `$VAR` / `${VAR}`. XDG variables fall back to
/// their spec defaults when unset.
pub fn expand(input: &str) -> PathBuf {
    let home = env::var("HOME").unwrap_or_default();
    let s = if input == "~" {
        home.clone()
    } else if let Some(rest) = input.strip_prefix("~/") {
        format!("{home}/{rest}")
    } else {
        input.to_string()
    };
    PathBuf::from(expand_vars(&s))
}

/// Expands only `$VAR` and `${VAR}`, anywhere in the text.
pub fn expand_vars(s: &str) -> String {
    let home = env::var("HOME").unwrap_or_default();
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        let braced = chars.peek() == Some(&'{');
        if braced {
            chars.next();
        }
        let mut name = String::new();
        while let Some(&n) = chars.peek() {
            if n.is_ascii_alphanumeric() || n == '_' {
                name.push(n);
                chars.next();
            } else {
                break;
            }
        }
        if braced && chars.peek() == Some(&'}') {
            chars.next();
        }
        if name.is_empty() {
            out.push('$');
            continue;
        }
        out.push_str(&var_or_default(&name, &home));
    }
    out
}

fn var_or_default(name: &str, home: &str) -> String {
    match env::var(name) {
        Ok(v) if !v.is_empty() => v,
        _ => match name {
            "XDG_CONFIG_HOME" => format!("{home}/.config"),
            "XDG_DATA_HOME" => format!("{home}/.local/share"),
            "XDG_STATE_HOME" => format!("{home}/.local/state"),
            "XDG_CACHE_HOME" => format!("{home}/.cache"),
            "DIAL_CONFIG_DIR" => format!("{}/dial", var_or_default("XDG_CONFIG_HOME", home)),
            "DIAL_CACHE_DIR" => format!("{}/dial", var_or_default("XDG_CACHE_HOME", home)),
            "DIAL_STATE_DIR" => format!("{}/dial", var_or_default("XDG_STATE_HOME", home)),
            "XDG_PICTURES_DIR" => pictures_dir(home),
            _ => String::new(),
        },
    }
}

/// Its name depends on the language the account was made in.
fn pictures_dir(home: &str) -> String {
    let file = Path::new(&var_or_default("XDG_CONFIG_HOME", home)).join("user-dirs.dirs");
    let text = fs::read_to_string(file).unwrap_or_default();
    let line = text.lines().find_map(|l| l.trim().strip_prefix("XDG_PICTURES_DIR="));
    let dir = line.map(|l| l.trim_matches('"').replace("$HOME", home));
    dir.unwrap_or_else(|| format!("{home}/Pictures"))
}

/// Where distributions put libraries: Arch, Fedora and openSUSE, Debian.
pub const LIB_DIRS: [&str; 4] = [
    "usr/lib",
    "usr/lib64",
    "usr/lib/x86_64-linux-gnu",
    "usr/lib/aarch64-linux-gnu",
];

/// Finds a library or a plugin, e.g. "libfoo.so" or "qt6/plugins/x.so".
pub fn library(root: &Path, name: &str) -> Option<PathBuf> {
    let exact = LIB_DIRS.iter().map(|d| root.join(d).join(name)).find(|p| p.is_file());
    // Without the development package only "libfoo.so.2" exists.
    exact.or_else(|| {
        LIB_DIRS.iter().find_map(|d| {
            let at = root.join(d).join(name);
            let want = format!("{}.", at.file_name()?.to_str()?);
            let mut found: Vec<_> = fs::read_dir(at.parent()?).ok()?.flatten().map(|e| e.path()).collect();
            found.retain(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&want))
            });
            found.sort();
            found.into_iter().find(|p| p.is_file())
        })
    })
}

/// Finds a helper program that distributions keep out of PATH.
fn libexec(root: &Path, name: &str) -> Option<PathBuf> {
    let dirs = LIB_DIRS
        .iter()
        .flat_map(|d| [root.join(d), root.join(d).join("libexec")]);
    dirs.chain([root.join("usr/libexec")])
        .map(|d| d.join(name))
        .find(|p| is_executable(p))
}

/// Finds a program in PATH (or accepts an absolute/relative path to one).
/// "libexec:name" looks in the folders for internal programs.
pub fn which(program: &str) -> Option<PathBuf> {
    if let Some(name) = program.strip_prefix("libexec:") {
        return libexec(Path::new("/"), name);
    }
    if program.contains('/') {
        let p = expand(program);
        return p.is_file().then_some(p);
    }
    env::var_os("PATH").and_then(|paths| {
        env::split_paths(&paths)
            .map(|dir| dir.join(program))
            .find(|p| is_executable(p))
    })
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Follows symlinks so dotfile managers keep their links intact, also the
/// ones whose file doesn't exist yet.
pub fn real_target(path: &Path) -> PathBuf {
    let mut at = path.to_path_buf();
    for _ in 0..40 {
        match (fs::canonicalize(&at), fs::read_link(&at)) {
            (Ok(p), _) => return p,
            (_, Ok(to)) => at = at.parent().unwrap_or(Path::new("/")).join(to),
            _ => return at,
        }
    }
    path.to_path_buf()
}

/// Far more than any settings file.
pub const MAX_CONFIG: u64 = 16 << 20;

/// Reads a settings file. A pipe or a device may never end, and a huge file
/// is something else with that name.
pub fn read_config(path: &Path) -> io::Result<Vec<u8>> {
    let m = fs::metadata(path)?;
    if fs::canonicalize(path).is_ok_and(|p| p == Path::new("/dev/null")) {
        return Ok(Vec::new()); // the usual way of leaving a file empty
    }
    if !m.is_file() {
        return Err(io::Error::other(tr!("no es un archivo normal")));
    }
    if m.len() > MAX_CONFIG {
        return Err(io::Error::other(tr!("es demasiado grande para ser una configuración")));
    }
    fs::read(path)
}

/// Writes through a temp file in the same directory and renames it over the
/// target, so readers never see a half-written file. Keeps permissions.
pub fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    let target = real_target(path);
    let dir = target.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".{name}.dial-{}", std::process::id()));
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        if let Ok(meta) = fs::metadata(&target) {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, &target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Creates a folder only the user can enter.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

#[cfg(test)]
mod tests {
    /// Unset, a variable becomes nothing and the path starts at the root.
    #[test]
    fn dial_folders_have_a_default() {
        for v in ["DIAL_CONFIG_DIR", "DIAL_CACHE_DIR", "DIAL_STATE_DIR"] {
            let p = super::var_or_default(v, "/home/x");
            assert!(std::env::var_os(v).is_some() || p.ends_with("/dial"), "{v}: {p}");
        }
    }
}
