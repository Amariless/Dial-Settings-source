//! YAML. Existing scalars in block mappings can be edited in place; anything
//! else is reported as unsupported instead of risking the file's layout.

use serde_json::Value;

use super::split_path;

pub fn parse(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    serde_yaml_ng::from_str(text).map_err(|e| e.to_string())
}

pub fn edit(text: &str, key: &str, value: Option<&Value>) -> Result<String, String> {
    const UNSUPPORTED: &str = "this YAML value can only be changed in a text editor";
    let value = value.ok_or(UNSUPPORTED)?;
    if value.is_array() || value.is_object() {
        return Err(UNSUPPORTED.into());
    }
    let scalar = serde_json::to_string(value).map_err(|e| e.to_string())?;
    let segs = split_path(key);
    let mut depth = 0;
    let mut indents: Vec<usize> = Vec::new();
    let mut out = String::with_capacity(text.len() + scalar.len());
    let mut done = false;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let trimmed = body.trim_start();
        let indent = body.len() - trimmed.len();
        if done || trimmed.is_empty() || trimmed.starts_with('#') {
            out.push_str(line);
            continue;
        }
        // Leaving a matched block without finding the key: step back out.
        while depth > 0 && indent <= indents[depth - 1] {
            depth -= 1;
            indents.pop();
        }
        let hit = trimmed.split_once(':').filter(|(k, rest)| {
            k.trim().trim_matches(['"', '\'']) == segs[depth] && (rest.is_empty() || rest.starts_with(' '))
        });
        match hit {
            Some((k, rest)) if depth + 1 == segs.len() => {
                let rest = rest.trim();
                if rest.is_empty() || rest.starts_with(['|', '>', '[', '{', '&', '*', '!']) {
                    return Err(UNSUPPORTED.into());
                }
                // Whatever follows the value (spaces and comment) stays.
                let end = match rest.chars().next() {
                    Some(q @ ('"' | '\'')) => rest[1..].rfind(q).map_or(rest.len(), |i| i + 2),
                    _ => rest.find(" #").map_or(rest.len(), |i| rest[..i].trim_end().len()),
                };
                let comment = &rest[end..];
                out.push_str(&format!(
                    "{}{k}: {scalar}{comment}{}",
                    &body[..indent],
                    &line[body.len()..]
                ));
                done = true;
            }
            Some((_, rest)) if rest.trim().is_empty() || rest.trim().starts_with('#') => {
                indents.push(indent);
                depth += 1;
                out.push_str(line);
            }
            _ => out.push_str(line),
        }
    }
    if done { Ok(out) } else { Err(UNSUPPORTED.into()) }
}
