//! One module per storage format. Text formats edit the original text and
//! never re-serialize the whole file; `engine` re-parses every edit and
//! refuses to save when anything besides the target key changed.

pub mod command;
pub mod dbus;
pub mod gsettings;
pub mod json;
pub mod kconfig;
pub mod lines;
pub mod live;
pub mod screens;
pub mod toml;
pub mod yaml;

/// Splits a dotted key path; `\.` is a literal dot inside a name.
pub fn split_path(key: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut it = key.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' if it.peek() == Some(&'.') => {
                it.next();
                out.last_mut().unwrap().push('.');
            }
            '.' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out.retain(|s| !s.is_empty());
    out
}

/// Inverse of [`split_path`] for one segment.
pub fn escape_segment(name: &str) -> String {
    name.replace('.', "\\.")
}
