//! Tabular (Kuwaiti algorithm) Hijri date. Accurate to about ±1 day: Indonesia
//! decides the month start by moon sighting, so Ramadan "auto" can be a day off;
//! use `ramadan_mode: "on"`/`"off"` to override.
use crate::tz::days_from_civil;

/// (year, month 1..=12, day) for a Gregorian date.
pub fn from_civil(y: i32, m: u32, d: u32) -> (i32, u32, u32) {
    let jdn = days_from_civil(y, m, d) + 2_440_588;
    let mut l = jdn - 1_948_440 + 10_632;
    let n = (l - 1) / 10_631;
    l = l - 10_631 * n + 354;
    let j = ((10_985 - l) / 5_316) * ((50 * l) / 17_719) + (l / 5_670) * ((43 * l) / 15_238);
    l = l - ((30 - j) / 15) * ((17_719 * j) / 50) - (j / 16) * ((15_238 * j) / 43) + 29;
    let month = (24 * l) / 709;
    let day = l - (709 * month) / 24;
    let year = 30 * n + j - 30;
    (year as i32, month as u32, day as u32)
}

/// `mode`: "on" | "off" | anything else = auto (Hijri month 9).
pub fn is_ramadan(mode: &str, y: i32, m: u32, d: u32) -> bool {
    match mode.trim().to_ascii_lowercase().as_str() {
        "on" => true,
        "off" => false,
        _ => from_civil(y, m, d).1 == 9,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_dates() {
        // 1 Muharram 1447 is around 26-27 June 2025; Ramadan 1447 starts around 18-19 Feb 2026.
        let (y, m, _) = from_civil(2025, 6, 28);
        assert_eq!((y, m), (1447, 1));
        assert_eq!(from_civil(2026, 3, 5).1, 9);
        assert_eq!(from_civil(2026, 4, 5).1, 10);
        assert_eq!(from_civil(2026, 12, 6).1, 6);
    }
    #[test]
    fn modes() {
        assert!(is_ramadan("on", 2026, 12, 6));
        assert!(!is_ramadan("off", 2026, 3, 5));
        assert!(is_ramadan("auto", 2026, 3, 5));
    }
}
