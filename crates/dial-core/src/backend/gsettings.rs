//! GSettings through the `gsettings` tool: one call reads a whole schema.

use std::collections::HashMap;

use serde_json::Value;

use super::command;

pub fn read_schema(schema: &str) -> Result<HashMap<String, Value>, String> {
    let out = command::run(
        &["gsettings".into(), "list-recursively".into(), schema.into()],
        command::READ_TIMEOUT,
    )?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let mut p = l.splitn(3, ' ');
            let (s, k, v) = (p.next()?, p.next()?, p.next()?);
            (s == schema).then(|| (k.to_string(), parse(v)))
        })
        .collect())
}

pub fn write(schema: &str, key: &str, value: Option<&Value>) -> Result<(), String> {
    let mut argv = vec!["gsettings".into(), "reset".into(), schema.into(), key.into()];
    if let Some(v) = value {
        argv[1] = "set".into();
        argv.push(render(v));
    }
    command::run(&argv, command::WRITE_TIMEOUT).map(drop)
}

/// GVariant text to JSON for the types settings use: booleans, numbers,
/// strings and string arrays. Anything else stays as its text.
pub fn parse(text: &str) -> Value {
    let mut t = text.trim();
    if let Some(r) = t.strip_prefix('@') {
        t = r.split_once(' ').map_or(r, |(_, v)| v);
    }
    for p in [
        "uint32 ", "int32 ", "int64 ", "uint64 ", "byte ", "double ", "int16 ", "uint16 ",
    ] {
        t = t.strip_prefix(p).unwrap_or(t);
    }
    if t == "true" || t == "false" {
        return Value::Bool(t == "true");
    }
    if let Ok(i) = t.parse::<i64>() {
        return i.into();
    }
    if let Ok(f) = t.parse::<f64>() {
        return f.into();
    }
    if let Some(inner) = t.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
        let items = strings(inner);
        if inner.trim().is_empty() || !items.is_empty() {
            return items.into();
        }
    }
    match t.chars().next() {
        Some('\'' | '"') => strings(t).into_iter().next().map_or_else(|| text.into(), Value::from),
        _ => text.into(),
    }
}

/// Every quoted string in `t`, unescaped. Empty if it has other content.
fn strings(t: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = t.chars();
    while let Some(q) = it.next() {
        match q {
            '\'' | '"' => {
                let mut s = String::new();
                while let Some(c) = it.next() {
                    match c {
                        '\\' => match it.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(e) => s.push(e),
                            None => {}
                        },
                        c if c == q => break,
                        c => s.push(c),
                    }
                }
                out.push(s);
            }
            ',' | ' ' => {}
            _ => return Vec::new(),
        }
    }
    out
}

pub fn render(v: &Value) -> String {
    match v {
        Value::String(s) => format!(
            "'{}'",
            s.replace('\\', "\\\\").replace('\'', "\\'").replace('\n', "\\n")
        ),
        Value::Array(a) => format!("[{}]", a.iter().map(render).collect::<Vec<_>>().join(", ")),
        other => other.to_string(),
    }
}
