//! Files shipped with the app (`data/`), embedded in the binary. Set
//! DIAL_DATA_DIR to read them from disk while working on them.

use include_dir::{Dir, include_dir};

static DATA: Dir = include_dir!("$CARGO_MANIFEST_DIR/../../data");

fn on_disk() -> Option<std::path::PathBuf> {
    std::env::var_os("DIAL_DATA_DIR").map(Into::into)
}

pub fn text(path: &str) -> Option<String> {
    match on_disk() {
        Some(d) => std::fs::read_to_string(d.join(path)).ok(),
        None => DATA.get_file(path)?.contents_utf8().map(str::to_string),
    }
}

/// (name, text) of every `.toml` in a folder, sorted by name.
pub fn folder(dir: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = match on_disk() {
        Some(d) => read_folder(&d.join(dir)),
        None => DATA
            .get_dir(dir)
            .into_iter()
            .flat_map(|d| d.files())
            .filter_map(|f| Some((f.path().to_string_lossy().into_owned(), f.contents_utf8()?.to_string())))
            .collect(),
    };
    out.retain(|(n, _)| n.ends_with(".toml"));
    out.sort();
    out
}

pub fn read_folder(dir: &std::path::Path) -> Vec<(String, String)> {
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .filter_map(|p| Some((p.to_string_lossy().into_owned(), std::fs::read_to_string(&p).ok()?)))
        .collect();
    out.sort();
    out
}
