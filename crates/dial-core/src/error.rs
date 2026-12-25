//! Messages reach the window as they are, so they speak its language.

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{path}: no se entiende: {msg}")]
    Parse { path: PathBuf, msg: String },
    #[error("no existe la aplicación «{0}»")]
    UnknownApp(String),
    #[error("no existe el ajuste «{0}»")]
    UnknownSetting(String),
    #[error("el ajuste «{0}» no dice de dónde sale")]
    NoSource(String),
    #[error("{path}: {msg}")]
    Edit { path: PathBuf, msg: String },
    #[error("{0} lo fija el administrador del sistema")]
    Locked(String),
    #[error("falló «{cmd}»: {msg}")]
    Command { cmd: String, msg: String },
    #[error("{0}")]
    Invalid(String),
    #[error("los archivos del sistema necesitan el ayudante de Dial: ejecuta install.sh una vez")]
    NoHelper,
    #[error("no hay nada que deshacer")]
    NothingToUndo,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
        }
    }
}
