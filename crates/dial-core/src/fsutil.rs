use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Expands a leading `~` and `$VAR` / `${VAR}`. XDG variables fall back to
/// their spec defaults when unset.
pub fn expand(input: &str) -> PathBuf {
    let home = env::var("HOME").unwrap_or_default();
    let mut s = if input == "~" {
        home.clone()
    } else if let Some(rest) = input.strip_prefix("~/") {
        format!("{home}/{rest}")
    } else {
        input.to_string()
    };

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
    s = out;
    PathBuf::from(s)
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
            _ => String::new(),
        },
    }
}

/// Finds a program in PATH (or accepts an absolute/relative path to one).
pub fn which(program: &str) -> Option<PathBuf> {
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

/// Follows symlinks so dotfile managers keep their links intact.
pub fn real_target(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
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
