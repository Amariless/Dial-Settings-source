//! Line-based formats: generic INI (`[section]`, `key=value`) and flat
//! `key value` files (kitty, mpv, ...). Only the edited line is touched.

use std::collections::HashMap;

pub type Doc = HashMap<(String, String), String>;

struct Line<'a> {
    key: &'a str,
    value: &'a str,
    /// Byte offset of the value inside the line.
    at: usize,
}

fn split(line: &str, ini: bool) -> Option<Line<'_>> {
    let t = line.trim_start();
    if t.is_empty() || t.starts_with(['#', ';']) || t.starts_with('[') {
        return None;
    }
    let lead = line.len() - t.len();
    let cut = match t.find('=') {
        // "key = value", or an INI value that itself contains spaces.
        Some(i) if ini || !t[..i].trim_end().contains(char::is_whitespace) => i,
        _ if ini => {
            return Some(Line {
                key: t.trim_end(),
                value: "",
                at: line.trim_end().len(),
            });
        } // bare flag
        _ => t.find(char::is_whitespace).unwrap_or(t.trim_end().len()),
    };
    let rest = t.get(cut + 1..).unwrap_or("");
    let value = rest.trim_start();
    Some(Line {
        key: t[..cut].trim_end(),
        value: value.trim_end(),
        at: lead + t.len() - value.len(),
    })
}

fn section(line: &str) -> Option<&str> {
    line.trim().strip_prefix('[')?.split_once(']').map(|(s, _)| s.trim())
}

pub fn parse(text: &str, ini: bool) -> Doc {
    let mut doc = Doc::new();
    let mut sec = "";
    for line in text.lines() {
        if ini && let Some(s) = section(line) {
            sec = s;
        } else if let Some(l) = split(line, ini) {
            // A bare INI flag ("Color" in pacman.conf) reads as "true".
            let v = if ini && l.value.is_empty() && !line.contains('=') {
                "true"
            } else {
                l.value
            };
            doc.insert((sec.to_string(), l.key.to_string()), v.to_string());
        }
    }
    doc
}

/// Returns the text with one key set, or removed when `value` is None.
/// With `flag`, true is written as a bare key and false removes the line.
pub fn edit(text: &str, ini: bool, sec: &str, key: &str, value: Option<&str>, flag: bool) -> String {
    let value = match value {
        Some("false") if flag => None,
        v => v,
    };
    let mut out: Vec<String> = Vec::new();
    let mut cur = "";
    let mut done = false;
    let mut insert_at = if sec.is_empty() { Some(0) } else { None };
    for line in text.lines() {
        if ini && let Some(s) = section(line) {
            cur = s;
        }
        let in_sec = !ini || cur == sec;
        match split(line, ini).filter(|l| in_sec && l.key == key) {
            Some(_) if done || value.is_none() => continue,
            Some(l) => {
                out.push(if flag {
                    line.to_string()
                } else if line.contains('=') || !ini {
                    let sep = if l.at == line.len() && !line.ends_with([' ', '=']) {
                        " "
                    } else {
                        ""
                    };
                    format!("{}{sep}{}", &line[..l.at], value.unwrap_or_default())
                } else {
                    format!("{key}={}", value.unwrap_or_default())
                });
                done = true;
            }
            None => out.push(line.to_string()),
        }
        if in_sec && !line.trim().is_empty() {
            insert_at = Some(out.len());
        }
    }
    if let Some(v) = value.filter(|_| !done) {
        // Match the separator style already used in the file.
        let spaced = text.contains(" = ");
        let new = match (flag, ini) {
            (true, _) => key.to_string(),
            (_, true) if spaced => format!("{key} = {v}"),
            (_, true) => format!("{key}={v}"),
            _ if text
                .lines()
                .any(|l| !l.trim_start().starts_with('#') && l.contains('=')) =>
            {
                format!("{key}={v}")
            }
            _ => format!("{key} {v}"),
        };
        match insert_at {
            Some(i) => out.insert(i, new),
            None => {
                if out.last().is_some_and(|l| !l.trim().is_empty()) {
                    out.push(String::new());
                }
                out.push(format!("[{sec}]"));
                out.push(new);
            }
        }
    }
    let mut s = out.join("\n");
    if !s.is_empty() && (text.is_empty() || text.ends_with('\n')) {
        s.push('\n');
    }
    s
}
