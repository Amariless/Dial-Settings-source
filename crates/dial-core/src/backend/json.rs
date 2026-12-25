//! JSON and JSONC. Values are read with the JSONC parser and edited on the
//! concrete syntax tree, so comments, order and layout survive.

use jsonc_parser::ParseOptions;
use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use serde_json::{Map, Value};

use super::split_path;

pub fn parse(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    // Plain JSON is the common case and serde is far faster.
    if let Ok(v) = serde_json::from_str(text) {
        return Ok(v);
    }
    jsonc_parser::parse_to_serde_value::<Value>(text, &ParseOptions::default()).map_err(|e| e.to_string())
}

pub fn get<'a>(doc: &'a Value, key: &str) -> Option<&'a Value> {
    split_path(key).iter().try_fold(doc, |cur, seg| match cur {
        Value::Object(m) => m.get(seg),
        Value::Array(a) => a.get(seg.parse::<usize>().ok()?),
        _ => None,
    })
}

/// Sets `key` to `value` (or removes it when `value` is None), creating
/// intermediate objects as needed. Err names the segment that blocks it.
pub fn set(doc: &mut Value, key: &str, value: Option<Value>) -> Result<(), String> {
    let segs = split_path(key);
    let (last, parents) = segs.split_last().ok_or("empty key")?;
    let mut cur = doc;
    for seg in parents {
        cur = match cur {
            Value::Object(m) => {
                if value.is_none() && !m.contains_key(seg) {
                    return Ok(());
                }
                m.entry(seg.clone()).or_insert_with(|| Value::Object(Map::new()))
            }
            Value::Array(a) => seg
                .parse::<usize>()
                .ok()
                .and_then(|i| a.get_mut(i))
                .ok_or(seg.clone())?,
            _ => return Err(seg.clone()),
        };
    }
    match (cur, value) {
        (Value::Object(m), Some(v)) => drop(m.insert(last.clone(), v)),
        (Value::Object(m), None) => drop(m.shift_remove(last)),
        (Value::Array(a), v) => {
            let i = last.parse::<usize>().map_err(|_| last.clone())?;
            match v {
                Some(v) if i < a.len() => a[i] = v,
                Some(v) if i == a.len() => a.push(v),
                None if i < a.len() => drop(a.remove(i)),
                _ => return Err(last.clone()),
            }
        }
        _ => return Err(last.clone()),
    }
    Ok(())
}

/// Returns the text with only `key` changed.
pub fn edit(text: &str, key: &str, value: Option<&Value>) -> Result<String, String> {
    let source = if text.trim().is_empty() { "{\n}\n" } else { text };
    let root = CstRootNode::parse(source, &ParseOptions::default()).map_err(|e| e.to_string())?;
    let mut obj = root.object_value().ok_or("the file is not a JSON object")?;
    let segs = split_path(key);
    for (i, seg) in segs.iter().enumerate() {
        if i + 1 == segs.len() {
            put(&obj, seg, value.map(input));
            break;
        }
        let Some(prop) = obj.get(seg) else {
            let Some(v) = value else {
                return Ok(text.to_string());
            };
            // Nothing below exists yet: build the remaining nesting at once.
            let nested = segs[i + 1..]
                .iter()
                .rev()
                .fold(input(v), |acc, s| CstInputValue::Object(vec![(s.clone(), acc)]));
            obj.append(seg, nested);
            break;
        };
        match prop.object_value() {
            Some(o) => obj = o,
            None => {
                // An array on the way: rewrite that array as a whole.
                let mut arr = prop
                    .value()
                    .and_then(|v| parse(&v.to_string()).ok())
                    .ok_or(seg.clone())?;
                let rest = segs[i + 1..]
                    .iter()
                    .map(|s| super::escape_segment(s))
                    .collect::<Vec<_>>()
                    .join(".");
                set(&mut arr, &rest, value.cloned())?;
                prop.set_value(input(&arr));
                break;
            }
        }
    }
    Ok(root.to_string())
}

fn put(obj: &CstObject, name: &str, value: Option<CstInputValue>) {
    match (obj.get(name), value) {
        (Some(p), Some(v)) => p.set_value(v),
        (Some(p), None) => p.remove(),
        (None, Some(v)) => drop(obj.append(name, v)),
        (None, None) => {}
    }
}

fn input(v: &Value) -> CstInputValue {
    match v {
        Value::Null => CstInputValue::Null,
        Value::Bool(b) => CstInputValue::Bool(*b),
        Value::Number(n) => CstInputValue::Number(n.to_string()),
        Value::String(s) => CstInputValue::String(s.clone()),
        Value::Array(a) => CstInputValue::Array(a.iter().map(input).collect()),
        Value::Object(m) => CstInputValue::Object(m.iter().map(|(k, v)| (k.clone(), input(v))).collect()),
    }
}
