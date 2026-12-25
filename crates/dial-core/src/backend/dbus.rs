//! D-Bus properties on the session bus, over one shared connection.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::Value;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value as Z};

const PROPS: &str = "org.freedesktop.DBus.Properties";

fn bus() -> Result<&'static Connection, String> {
    static BUS: OnceLock<Result<Connection, String>> = OnceLock::new();
    BUS.get_or_init(|| Connection::session().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(Clone::clone)
}

/// Splits "service interface".
pub fn split(target: &str) -> (&str, &str) {
    target.split_once(' ').unwrap_or((target, target))
}

pub fn read_all(target: &str, path: &str) -> Result<HashMap<String, Value>, String> {
    let (service, iface) = split(target);
    let p = Proxy::new(bus()?, service, path, PROPS).map_err(|e| e.to_string())?;
    let all: HashMap<String, OwnedValue> = p.call("GetAll", &(iface)).map_err(|e| e.to_string())?;
    Ok(all.into_iter().map(|(k, v)| (k, to_json(&v))).collect())
}

pub fn write(target: &str, path: &str, prop: &str, value: &Value) -> Result<(), String> {
    let (service, iface) = split(target);
    let p = Proxy::new(bus()?, service, path, PROPS).map_err(|e| e.to_string())?;
    let cur: OwnedValue = p.call("Get", &(iface, prop)).map_err(|e| e.to_string())?;
    let new = like(&cur, value).ok_or_else(|| format!("{value} no encaja en esta propiedad"))?;
    p.call::<_, _, ()>("Set", &(iface, prop, new))
        .map_err(|e| e.to_string())
}

fn to_json(v: &Z) -> Value {
    match v {
        Z::Bool(b) => (*b).into(),
        Z::U8(n) => (*n).into(),
        Z::I16(n) => (*n).into(),
        Z::U16(n) => (*n).into(),
        Z::I32(n) => (*n).into(),
        Z::U32(n) => (*n).into(),
        Z::I64(n) => (*n).into(),
        Z::U64(n) => (*n).into(),
        Z::F64(n) => (*n).into(),
        Z::Str(s) => s.as_str().into(),
        Z::ObjectPath(s) => s.as_str().into(),
        Z::Value(inner) => to_json(inner),
        Z::Array(a) => a.iter().map(to_json).collect::<Vec<_>>().into(),
        _ => Value::Null,
    }
}

/// `v` converted to the same D-Bus type as `cur`.
fn like(cur: &Z, v: &Value) -> Option<Z<'static>> {
    Some(match cur {
        Z::Bool(_) => Z::Bool(v.as_bool()?),
        Z::U8(_) => Z::U8(v.as_u64()?.try_into().ok()?),
        Z::I16(_) => Z::I16(v.as_i64()?.try_into().ok()?),
        Z::U16(_) => Z::U16(v.as_u64()?.try_into().ok()?),
        Z::I32(_) => Z::I32(v.as_i64()?.try_into().ok()?),
        Z::U32(_) => Z::U32(v.as_u64()?.try_into().ok()?),
        Z::I64(_) => Z::I64(v.as_i64()?),
        Z::U64(_) => Z::U64(v.as_u64()?),
        Z::F64(_) => Z::F64(v.as_f64()?),
        Z::Str(_) => Z::Str(v.as_str()?.to_string().into()),
        _ => return None,
    })
}
