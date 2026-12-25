//! Conversions between what a backend stores and the typed value a setting
//! shows. Text backends (KConfig, INI, commands) need parsing; the others
//! already carry types.

use serde_json::{Number, Value};

use crate::descriptor::{EnumOption, Format, Kind, Setting};
use crate::tr;

/// Stored value -> value to show.
pub fn decode(s: &Setting, format: Format, raw: Value) -> Value {
    let v = match raw {
        Value::String(t) => from_text(s, format, &t),
        v => match s.kind {
            Kind::Enum => find_option(&s.options, &v).map_or(v, |o| o.value.clone()),
            Kind::Raw => Value::String(v.to_string()),
            _ => v,
        },
    };
    match (s.factor, v.as_f64()) {
        (Some(f), Some(n)) => number(n * f),
        _ => v,
    }
}

fn from_text(s: &Setting, format: Format, text: &str) -> Value {
    let t = text.trim();
    match s.kind {
        Kind::Bool => {
            // A bare flag: being there is what counts.
            if s.on.as_deref() == Some("") {
                return (t != "false").into();
            }
            let side = |o: &Option<String>| o.as_deref().map(|w| w.split('|').next().unwrap_or(w).to_string());
            if side(&s.on).is_some_and(|w| w.eq_ignore_ascii_case(t)) {
                return true.into();
            }
            if side(&s.off).is_some_and(|w| w.eq_ignore_ascii_case(t)) {
                return false.into();
            }
            match t.to_ascii_lowercase().as_str() {
                // With only one of the two words declared, the rest is the other.
                _ if s.on.is_some() != s.off.is_some() => s.off.is_some().into(),
                "true" | "1" | "yes" | "on" => true.into(),
                "false" | "0" | "no" | "off" | "" => false.into(),
                _ => text.into(),
            }
        }
        Kind::Int => t
            .parse::<i64>()
            .map(Value::from)
            .ok()
            // Out of range stays as text, to be able to put it back.
            .or_else(|| {
                t.parse::<f64>()
                    .ok()
                    .filter(|f| f.abs() < 9e15)
                    .map(|f| (f.round() as i64).into())
            })
            .unwrap_or_else(|| text.into()),
        Kind::Float => t
            .parse::<f64>()
            .ok()
            .and_then(Number::from_f64)
            .map_or_else(|| text.into(), Value::Number),
        Kind::Enum => match s.options.iter().find(|o| plain(&o.value) == t) {
            Some(o) => o.value.clone(),
            // KDE stores choices by name but also accepts their position.
            None if format == Format::Kconfig => t
                .parse::<usize>()
                .ok()
                .and_then(|i| s.options.get(i))
                .map_or_else(|| text.into(), |o| o.value.clone()),
            None => text.into(),
        },
        Kind::List if format != Format::Json => split_list(t).into(),
        Kind::Color if format == Format::Kconfig => color_to_hex(t).map_or_else(|| text.into(), Value::from),
        _ => text.into(),
    }
}

/// Value to show -> value to store. `decode(encode(v)) == v`.
pub fn encode(s: &Setting, format: Format, v: &Value) -> Value {
    let mut v = v.clone();
    if let (Some(f), Some(n)) = (s.factor, v.as_f64()) {
        let raw = n / f;
        v = number(if (raw - raw.round()).abs() < 1e-6 {
            raw.round()
        } else {
            raw
        });
    }
    if s.kind == Kind::Raw
        && let Value::String(t) = &v
    {
        v = serde_json::from_str(t).unwrap_or_else(|_| v.clone());
    }
    if matches!(
        format,
        Format::Json | Format::Toml | Format::Yaml | Format::Dbus | Format::Gsettings
    ) {
        return v;
    }
    Value::String(match (&v, s.kind) {
        // Bare flags have no word; the writer turns these into a line or none.
        (Value::Bool(b), _) if s.on.as_deref() == Some("") => b.to_string(),
        (Value::Bool(b), _) => {
            let (word, plain) = if *b { (&s.on, "true") } else { (&s.off, "false") };
            word.as_deref()
                .map_or(plain, |w| w.split('|').next_back().unwrap_or(w))
                .to_string()
        }
        (Value::Array(a), _) => a
            .iter()
            .map(|x| plain(x).replace(',', "\\,"))
            .collect::<Vec<_>>()
            .join(","),
        (Value::String(t), Kind::Color) if format == Format::Kconfig => hex_to_rgb(t).unwrap_or_else(|| t.clone()),
        _ => plain(&v),
    })
}

/// Plain text of a value: strings unquoted, whole floats as "1".
pub fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Number(n) => number(n.as_f64().unwrap_or(0.0)).to_string(),
        Value::Array(a) => a.iter().map(plain).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// Whole numbers become integers, so "1" never turns into "1.0".
fn number(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9e15 {
        return (f as i64).into();
    }
    // Drop the noise of unit conversions (0.30000000000000004).
    let r = (f * 1e9).round() / 1e9;
    Number::from_f64(r).map_or(Value::Null, Value::Number)
}

/// Equal for the user: 1 and 1.0, or "#FFF000" and "#fff000".
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => (x.as_f64().unwrap_or(0.0) - y.as_f64().unwrap_or(0.0)).abs() < 1e-9,
        (Value::String(x), Value::String(y)) if x.starts_with('#') => x.eq_ignore_ascii_case(y),
        _ => a == b,
    }
}

pub fn find_option<'a>(options: &'a [EnumOption], v: &Value) -> Option<&'a EnumOption> {
    options
        .iter()
        .find(|o| same(&o.value, v))
        .or_else(|| options.iter().find(|o| plain(&o.value) == plain(v)))
        // KWin also writes the frame "Breeze" as "@breeze".
        .or_else(|| {
            let name = v.as_str()?.strip_prefix('@')?;
            options.iter().find(|o| plain(&o.value).eq_ignore_ascii_case(name))
        })
}

/// Checks and normalizes a value coming from the UI, the CLI or a script.
/// `options` are the resolved ones (static or found on this machine).
pub fn validate(s: &Setting, options: &[EnumOption], v: Value) -> Result<Value, String> {
    let ranged = |f: f64| match (s.min, s.max) {
        (Some(m), _) if f < m => Err(tr!("{} es menor que el mínimo ({})", f, m)),
        (_, Some(m)) if f > m => Err(tr!("{} es mayor que el máximo ({})", f, m)),
        _ if !f.is_finite() => Err(tr!("no es un número finito")),
        _ => Ok(number(f)),
    };
    let as_number = |v: &Value| match v {
        Value::Number(n) => n.as_f64(),
        Value::String(t) => t.trim().replace(',', ".").parse().ok(),
        _ => None,
    };
    match s.kind {
        Kind::Bool => match &v {
            Value::Bool(_) => Ok(v),
            _ => match plain(&v).to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "on" => Ok(true.into()),
                "false" | "0" | "no" | "off" => Ok(false.into()),
                other => Err(tr!("«{}» no es true ni false", other)),
            },
        },
        Kind::Int => {
            let f = as_number(&v)
                .filter(|f| f.fract() == 0.0)
                .ok_or_else(|| tr!("{} no es un número entero", v))?;
            ranged(f)
        }
        Kind::Float => ranged(as_number(&v).ok_or_else(|| tr!("{} no es un número", v))?),
        Kind::Enum => find_option(options, &v)
            .map(|o| o.value.clone())
            .ok_or_else(|| tr!("«{}» no es una de las opciones", plain(&v))),
        Kind::Color => {
            let t = plain(&v);
            let hex = t.strip_prefix('#').unwrap_or("");
            if matches!(hex.len(), 3 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                Ok(t.into())
            } else {
                color_to_hex(&t)
                    .map(Value::from)
                    .ok_or_else(|| tr!("«{}» no es un color", t))
            }
        }
        Kind::List => match v {
            Value::Array(_) => Ok(v),
            _ => Ok(split_list(&plain(&v)).into()),
        },
        Kind::Raw => {
            let t = plain(&v);
            serde_json::from_str::<Value>(&t).map_err(|e| e.to_string())?;
            Ok(t.into())
        }
        Kind::Keys => {
            let t = plain(&v);
            let codes = crate::keys::codes(&t).ok_or_else(|| tr!("«{}» no es un atajo de teclado", t))?;
            Ok(crate::keys::names(&codes).into())
        }
        Kind::String | Kind::Path | Kind::Font => Ok(plain(&v).into()),
        Kind::Info | Kind::Action => Err(tr!("esta entrada no se puede cambiar")),
    }
}

/// Comma-separated list with `\,` as a literal comma.
pub fn split_list(t: &str) -> Vec<String> {
    if t.trim().is_empty() {
        return Vec::new();
    }
    let mut out = vec![String::new()];
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' if it.peek() == Some(&',') => {
                it.next();
                out.last_mut().unwrap().push(',');
            }
            ',' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out.iter_mut().for_each(|s| *s = s.trim().to_string());
    out
}

/// "r,g,b[,a]" (KDE) or "#AARRGGBB" (Qt) -> "#rrggbb[aa]".
pub fn color_to_hex(t: &str) -> Option<String> {
    let t = t.trim();
    if let Some(h) = t.strip_prefix('#') {
        let ok = h.chars().all(|c| c.is_ascii_hexdigit());
        return match h.len() {
            8 if ok => Some(format!("#{}{}", &h[2..], &h[..2]).to_lowercase()),
            3 | 6 if ok => Some(t.to_lowercase()),
            _ => None,
        };
    }
    let p: Option<Vec<u8>> = t.split(',').map(|x| x.trim().parse().ok()).collect();
    match p?.as_slice() {
        [r, g, b] | [r, g, b, 255] => Some(format!("#{r:02x}{g:02x}{b:02x}")),
        [r, g, b, a] => Some(format!("#{r:02x}{g:02x}{b:02x}{a:02x}")),
        _ => None,
    }
}

/// "#rrggbb[aa]" -> "r,g,b[,a]".
fn hex_to_rgb(t: &str) -> Option<String> {
    let h = t.strip_prefix('#')?;
    let h: String = if h.len() == 3 {
        h.chars().flat_map(|c| [c, c]).collect()
    } else {
        h.into()
    };
    let b: Option<Vec<String>> = (0..h.len() / 2)
        .map(|i| {
            u8::from_str_radix(h.get(i * 2..i * 2 + 2)?, 16)
                .ok()
                .map(|n| n.to_string())
        })
        .collect();
    b.filter(|b| b.len() >= 3).map(|b| b.join(","))
}
