//! Messages reach the window as they are, so they speak its language.

use std::path::PathBuf;

use crate::guard::Lock;
use crate::tr;

#[derive(Debug)]
pub enum Error {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Parse {
        path: PathBuf,
        msg: String,
    },
    UnknownApp(String),
    UnknownSetting(String),
    NoSource(String),
    Edit {
        path: PathBuf,
        msg: String,
    },
    /// Fixed by the administrator in the file itself.
    Immutable(String),
    /// Dial won't change it on this machine.
    Locked(Lock),
    Command {
        cmd: String,
        msg: String,
    },
    Invalid(String),
    NothingToUndo,
}

pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&match self {
            Error::Io { path, source } => format!("{}: {source}", path.display()),
            Error::Parse { path, msg } => tr!("{}: no se entiende: {}", path.display(), msg),
            Error::UnknownApp(a) => tr!("no existe la aplicación «{}»", a),
            Error::UnknownSetting(s) => tr!("no existe el ajuste «{}»", s),
            Error::NoSource(s) => tr!("el ajuste «{}» no dice de dónde sale", s),
            Error::Edit { path, msg } => format!("{}: {msg}", path.display()),
            Error::Immutable(s) => tr!("{} lo fija el administrador del sistema", s),
            Error::Locked(l) => l.to_string(),
            Error::Command { cmd, msg } => tr!("falló «{}»: {}", cmd, msg),
            Error::Invalid(m) => m.clone(),
            Error::NothingToUndo => tr!("no hay nada que deshacer"),
        })
    }
}

impl std::error::Error for Error {}

impl Error {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
        }
    }
}
