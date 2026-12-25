//! TOML files, edited with toml_edit so comments, spacing and order survive.

use serde_json::{Map, Value};
use toml_edit::{DocumentMut, Item, TableLike};

use super::split_path;

fn document(text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>().map_err(|e| e.to_string())
}

/// Whole document as JSON, so lookups share the JSON path logic.
pub fn parse(text: &str) -> Result<Value, String> {
    Ok(item_to_json(document(text)?.as_item()).unwrap_or(Value::Object(Map::new())))
}

/// Returns the text with only `key` changed.
pub fn edit(text: &str, key: &str, value: Option<&Value>) -> Result<String, String> {
    let mut doc = document(text)?;
    let segs = split_path(key);
    let (last, parents) = segs.split_last().ok_or("empty key")?;
    let mut table: &mut dyn TableLike = doc.as_table_mut();
    for seg in parents {
        if value.is_none() && !table.contains_key(seg) {
            return Ok(text.to_string());
        }
        let entry = table.entry(seg).or_insert_with(|| {
            let mut t = toml_edit::Table::new();
            t.set_implicit(true);
            Item::Table(t)
        });
        table = entry.as_table_like_mut().ok_or_else(|| seg.clone())?;
    }
    match value {
        None => drop(table.remove(last)),
        Some(v) => {
            let mut new = json_to_value(v).ok_or("TOML no puede guardar un valor nulo")?;
            // Replace the value in place so the key (and the comments
            // attached to it) stays; keep the value's own spacing/comment.
            if let Some(Item::Value(old)) = table.get_mut(last) {
                *new.decor_mut() = old.decor().clone();
                *old = new;
            } else {
                table.insert(last, Item::Value(new));
            }
        }
    }
    Ok(doc.to_string())
}

fn item_to_json(item: &Item) -> Option<Value> {
    match item {
        Item::None => None,
        Item::Value(v) => Some(value_to_json(v)),
        Item::Table(t) => Some(Value::Object(
            t.iter()
                .filter_map(|(k, v)| Some((k.to_string(), item_to_json(v)?)))
                .collect(),
        )),
        Item::ArrayOfTables(a) => Some(Value::Array(
            a.iter().filter_map(|t| item_to_json(&Item::Table(t.clone()))).collect(),
        )),
    }
}

fn value_to_json(v: &toml_edit::Value) -> Value {
    use toml_edit::Value as T;
    match v {
        T::String(s) => Value::String(s.value().clone()),
        T::Integer(i) => Value::from(*i.value()),
        T::Float(f) => serde_json::Number::from_f64(*f.value())
            .map(Value::Number)
            .unwrap_or(Value::Null),
        T::Boolean(b) => Value::Bool(*b.value()),
        T::Datetime(d) => Value::String(d.value().to_string()),
        T::Array(a) => Value::Array(a.iter().map(value_to_json).collect()),
        T::InlineTable(t) => Value::Object(
            t.iter()
                .map(|(k, v)| (k.to_string(), value_to_json(v)))
                .collect::<Map<_, _>>(),
        ),
    }
}

fn json_to_value(v: &Value) -> Option<toml_edit::Value> {
    Some(match v {
        Value::Null => return None,
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.into(),
            None => n.as_f64()?.into(),
        },
        Value::String(s) => s.as_str().into(),
        Value::Array(a) => {
            let mut arr = toml_edit::Array::new();
            for x in a {
                arr.push(json_to_value(x)?);
            }
            arr.into()
        }
        Value::Object(m) => {
            let mut t = toml_edit::InlineTable::new();
            for (k, x) in m {
                t.insert(k, json_to_value(x)?);
            }
            t.into()
        }
    })
}
