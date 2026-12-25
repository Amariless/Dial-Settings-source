//! Where each screen is, as one value: "DP-1 0,0 2560x1440 1; HDMI-1 2560,0
//! 1920x1080 2; eDP-1 off". The last number is the order of importance: 1 is
//! the main one. Written in a single step, as KScreen asks.

use crate::tr;

#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub name: String,
    pub on: bool,
    pub at: (i32, i32),
    /// As the desktop sees it: scaled and rotated.
    pub size: (i32, i32),
    pub rank: u32,
}

fn pair(t: &str, by: char) -> Option<(i32, i32)> {
    let (a, b) = t.split_once(by)?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

pub fn parse(text: &str) -> Option<Vec<Screen>> {
    let one = |t: &str| {
        let p: Vec<&str> = t.split_whitespace().collect();
        // It becomes part of an argument.
        let name = p.first().filter(|n| !n.contains('.'))?.to_string();
        Some(match p.as_slice() {
            [_, "off"] => Screen {
                name,
                on: false,
                at: (0, 0),
                size: (0, 0),
                rank: 0,
            },
            [_, at, size, rank] => Screen {
                name,
                on: true,
                at: pair(at, ',')?,
                size: pair(size, 'x')?,
                rank: rank.parse().ok()?,
            },
            _ => return None,
        })
    };
    text.split(';').map(|t| one(t.trim())).collect()
}

pub fn text(all: &[Screen]) -> String {
    let one = |s: &Screen| match s.on {
        false => format!("{} off", s.name),
        true => format!("{} {},{} {}x{} {}", s.name, s.at.0, s.at.1, s.size.0, s.size.1, s.rank),
    };
    all.iter().map(one).collect::<Vec<_>>().join("; ")
}

/// Out of what `kscreen-doctor -o` prints.
pub fn from_doctor(out: &str) -> Vec<Screen> {
    let block = |b: &str| {
        let name = b.split_whitespace().nth(1)?.to_string();
        let lines: Vec<&str> = b.lines().map(str::trim).collect();
        if !lines.contains(&"connected") {
            return None;
        }
        let field = |f: &str| lines.iter().find_map(|l| l.strip_prefix(f));
        let mut place = field("Geometry:")?.split_whitespace();
        Some(Screen {
            name,
            // The only screen says "disable unsupported" instead of "enabled".
            on: !lines.contains(&"disabled"),
            at: pair(place.next()?, ',')?,
            size: pair(place.next()?, 'x')?,
            rank: field("priority ").and_then(|p| p.trim().parse().ok()).unwrap_or(0),
        })
    };
    let mut all: Vec<Screen> = out.split("Output: ").skip(1).filter_map(block).collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

/// The arguments for kscreen-doctor, or why it can't be done.
pub fn arguments(want: &str) -> Result<Vec<String>, String> {
    let all = parse(want).ok_or_else(|| tr!("No se entiende la colocación de las pantallas"))?;
    if !all.iter().any(|s| s.on) {
        return Err(tr!("Tiene que quedar al menos una pantalla encendida"));
    }
    let mut out = vec!["kscreen-doctor".to_string()];
    for s in &all {
        let n = &s.name;
        if !s.on {
            out.push(format!("output.{n}.disable"));
            continue;
        }
        out.push(format!("output.{n}.enable"));
        out.push(format!("output.{n}.position.{},{}", s.at.0, s.at.1));
        if s.rank > 0 {
            out.push(format!("output.{n}.priority.{}", s.rank));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: &str = "Output: 1 DP-3 0914\n\tenabled\n\tconnected\n\tpriority 2\n\tGeometry: 3440,487 1920x1080\n\
        Output: 2 DP-2 b77b\n\tenabled\n\tconnected\n\tpriority 1\n\tGeometry: 0,0 3440x1440\n\
        Output: 3 HDMI-1\n\tdisabled\n\tconnected\n\tpriority 0\n\tGeometry: 0,0 0x0\n\
        Output: 4 DP-9\n\tdisabled\n\tdisconnected\n\tGeometry: 0,0 0x0\n";

    #[test]
    fn read_and_written_back() {
        let t = text(&from_doctor(OUT));
        assert_eq!(t, "DP-2 0,0 3440x1440 1; DP-3 3440,487 1920x1080 2; HDMI-1 off");
        assert_eq!(text(&parse(&t).unwrap()), t);
        let a = arguments(&t).unwrap();
        assert!(a.contains(&"output.DP-3.position.3440,487".into()) && a.contains(&"output.HDMI-1.disable".into()));
        assert!(arguments("DP-2 off; DP-3 off").is_err());
        assert!(arguments("DP-2 0,0").is_err());
    }
}
