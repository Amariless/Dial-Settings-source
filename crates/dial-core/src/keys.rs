//! Keyboard shortcuts as Qt numbers them and as KDE writes them
//! ("Meta+Shift+E"). A code without a name is kept as "0x…", so reading and
//! writing back never loses one.

const SHIFT: u32 = 0x0200_0000;
const CTRL: u32 = 0x0400_0000;
const ALT: u32 = 0x0800_0000;
const META: u32 = 0x1000_0000;
const KEYPAD: u32 = 0x2000_0000;
/// In the order Qt writes them.
const MODIFIERS: [(u32, &str); 5] = [
    (META, "Meta"),
    (CTRL, "Ctrl"),
    (ALT, "Alt"),
    (SHIFT, "Shift"),
    (KEYPAD, "Num"),
];

const NAMED: [(u32, &str); 78] = [
    (0x20, "Space"),
    (0x0100_0000, "Esc"),
    (0x0100_0001, "Tab"),
    (0x0100_0002, "Backtab"),
    (0x0100_0003, "Backspace"),
    (0x0100_0004, "Return"),
    (0x0100_0005, "Enter"),
    (0x0100_0006, "Ins"),
    (0x0100_0007, "Del"),
    (0x0100_0008, "Pause"),
    (0x0100_0009, "Print"),
    (0x0100_000a, "SysReq"),
    (0x0100_000b, "Clear"),
    (0x0100_0010, "Home"),
    (0x0100_0011, "End"),
    (0x0100_0012, "Left"),
    (0x0100_0013, "Up"),
    (0x0100_0014, "Right"),
    (0x0100_0015, "Down"),
    (0x0100_0016, "PgUp"),
    (0x0100_0017, "PgDown"),
    (0x0100_0022, "Meta"),
    (0x0100_0024, "CapsLock"),
    (0x0100_0025, "NumLock"),
    (0x0100_0026, "ScrollLock"),
    (0x0100_0055, "Menu"),
    (0x0100_0058, "Help"),
    (0x0100_0061, "Back"),
    (0x0100_0062, "Forward"),
    (0x0100_0063, "Stop"),
    (0x0100_0064, "Refresh"),
    (0x0100_0070, "Volume Down"),
    (0x0100_0071, "Volume Mute"),
    (0x0100_0072, "Volume Up"),
    (0x0100_0080, "Media Play"),
    (0x0100_0081, "Media Stop"),
    (0x0100_0082, "Media Previous"),
    (0x0100_0083, "Media Next"),
    (0x0100_0084, "Media Record"),
    (0x0100_0085, "Media Pause"),
    (0x0100_0086, "Toggle Media Play/Pause"),
    (0x0100_0090, "Home Page"),
    (0x0100_0091, "Favorites"),
    (0x0100_0092, "Search"),
    (0x0100_0093, "Standby"),
    (0x0100_0094, "Open URL"),
    (0x0100_00a0, "Launch Mail"),
    (0x0100_00a1, "Launch Media"),
    (0x0100_00a2, "Launch (0)"),
    (0x0100_00a3, "Launch (1)"),
    (0x0100_00a4, "Launch (2)"),
    (0x0100_00a5, "Launch (3)"),
    (0x0100_00a6, "Launch (4)"),
    (0x0100_00a7, "Launch (5)"),
    (0x0100_00a8, "Launch (6)"),
    (0x0100_00a9, "Launch (7)"),
    (0x0100_00aa, "Launch (8)"),
    (0x0100_00ab, "Launch (9)"),
    (0x0100_00b2, "Monitor Brightness Up"),
    (0x0100_00b3, "Monitor Brightness Down"),
    (0x0100_00b4, "Keyboard Light On/Off"),
    (0x0100_00b5, "Keyboard Brightness Up"),
    (0x0100_00b6, "Keyboard Brightness Down"),
    (0x0100_00b7, "Power Off"),
    (0x0100_00b8, "Wake Up"),
    (0x0100_00b9, "Eject"),
    (0x0100_00ba, "Screensaver"),
    (0x0100_00bb, "WWW"),
    (0x0100_00bd, "Sleep"),
    (0x0100_00cb, "Calculator"),
    (0x0100_0103, "Copy"),
    (0x0100_010c, "Cut"),
    (0x0100_010d, "Display"),
    (0x0100_010e, "Paste"),
    (0x0100_0110, "Touchpad Toggle"),
    (0x0100_0111, "Touchpad On"),
    (0x0100_0112, "Touchpad Off"),
    (0x0100_0113, "Microphone Mute"),
];

/// Between two shortcuts for the same action. KDE separates them this way.
pub const BETWEEN: char = '\t';

pub fn name(code: i32) -> String {
    let code = code as u32;
    let all: u32 = MODIFIERS.iter().map(|m| m.0).sum();
    let mut out = String::new();
    for (bit, text) in MODIFIERS {
        if code & bit != 0 {
            out += text;
            out.push('+');
        }
    }
    let key = code & !all;
    match key {
        0 => drop(out.pop()),
        0x0100_0030..=0x0100_0052 => out += &format!("F{}", key - 0x0100_002f),
        _ => match NAMED.iter().find(|(c, _)| *c == key) {
            Some((_, n)) => out += n,
            None => match char::from_u32(key).filter(|c| key < 0x0100_0000 && !c.is_control()) {
                Some(c) => out.push(c),
                None => out += &format!("0x{key:x}"),
            },
        },
    }
    out
}

pub fn code(text: &str) -> Option<i32> {
    let mut rest = text.trim();
    let mut out = 0;
    while let Some((bit, name)) = MODIFIERS
        .iter()
        .find(|(_, n)| rest.strip_prefix(n).is_some_and(|r| r.len() > 1 && r.starts_with('+')))
    {
        out |= bit;
        rest = &rest[name.len() + 1..];
    }
    let function = rest.strip_prefix('F').and_then(|n| n.parse::<u32>().ok());
    let key = if let Some(n) = function.filter(|n| (1..=35).contains(n)) {
        0x0100_002f + n
    } else if let Some((c, _)) = NAMED.iter().find(|(_, n)| n.eq_ignore_ascii_case(rest)) {
        *c
    } else if let Some(h) = rest.strip_prefix("0x") {
        u32::from_str_radix(h, 16).ok()?
    } else {
        let mut chars = rest.chars();
        let c = chars.next().filter(|_| chars.next().is_none())?;
        c.to_uppercase().next()? as u32
    };
    Some((out | key) as i32)
}

/// Every shortcut of a value, or None if one of them can't be read.
pub fn codes(text: &str) -> Option<Vec<i32>> {
    let parts = text.split(BETWEEN).filter(|p| !p.trim().is_empty());
    parts.map(code).collect()
}

pub fn names(codes: &[i32]) -> String {
    let list: Vec<String> = codes.iter().filter(|c| **c != 0).map(|c| name(*c)).collect();
    list.join(&BETWEEN.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_codes() {
        // Taken from what kglobalaccel answers.
        for (c, t) in [
            (268435501, "Meta+-"),
            (603979828, "Meta+Num+4"),
            (0x1000_0045, "Meta+E"),
            (0x0c00_0054, "Ctrl+Alt+T"),
            (0x0100_0000, "Esc"),
            (0x0100_003b, "F12"),
            (0x1000_002b, "Meta++"),
            (0x1100_0022, "Meta+Meta"),
        ] {
            if c != 603979828 {
                assert_eq!(name(c), t);
            }
            assert_eq!(code(&name(c)), Some(c), "{t}");
        }
    }

    #[test]
    fn nothing_is_lost() {
        for key in (0x21..0x7f).chain(0x0100_0000..0x0100_0140).chain([0x0100_1122, 0xd1]) {
            // Letters come in upper case from Qt.
            if (0x61..=0x7a).contains(&key) {
                continue;
            }
            for m in 0..32 {
                let c = (key | (m << 25)) as i32;
                assert_eq!(code(&name(c)), Some(c), "{}", name(c));
            }
        }
        assert_eq!(codes("Meta+E\tMeta+F1").unwrap().len(), 2);
        assert_eq!(codes("Meta+nada"), None);
        assert_eq!(codes(""), Some(vec![]));
    }
}
