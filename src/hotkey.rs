//! Parses hotkey strings such as `Win+Alt+I` or `Ctrl+Shift+F9`.

pub const MOD_ALT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;
pub const MOD_WIN: u32 = 8;

/// (modifier flags, virtual-key code). `None` for empty / invalid / modifier-less strings.
pub fn parse(s: &str) -> Option<(u32, u32)> {
    let mut mods = 0;
    let mut key = None;
    for part in s.split('+').map(|p| p.trim()).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "win" | "windows" | "super" => mods |= MOD_WIN,
            k => {
                if key.is_some() {
                    return None;
                }
                let b = k.as_bytes();
                key = match b {
                    [c @ b'a'..=b'z'] => Some((*c - b'a' + b'A') as u32),
                    [c @ b'0'..=b'9'] => Some(*c as u32),
                    [b'f', rest @ ..] => std::str::from_utf8(rest).ok().and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)).map(|n| 0x6F + n),
                    _ => None,
                };
                key?;
            }
        }
    }
    if mods == 0 {
        return None;
    }
    key.map(|k| (mods, k))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses() {
        assert_eq!(parse("Win+Alt+I"), Some((MOD_WIN | MOD_ALT, b'I' as u32)));
        assert_eq!(parse("ctrl + shift + F9"), Some((MOD_CONTROL | MOD_SHIFT, 0x78)));
        assert_eq!(parse("Alt+5"), Some((MOD_ALT, b'5' as u32)));
    }
    #[test]
    fn rejects() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("I"), None);
        assert_eq!(parse("Win+Alt"), None);
        assert_eq!(parse("Win+A+B"), None);
        assert_eq!(parse("Win+Foo"), None);
        assert_eq!(parse("Win+F99"), None);
    }
}
