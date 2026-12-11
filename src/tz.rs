//! Timezone handling without OS tables: "system" or a fixed UTC offset.
//! Also civil-date math (days <-> y/m/d) used by the prayer-time code.
use crate::clock::LocalTime;

/// Which clock the island shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tz {
    /// Windows' own local time (follows DST).
    System,
    /// Fixed offset from UTC in seconds.
    Fixed(i32),
}

/// Days since 1970-01-01 for a civil date (proleptic Gregorian).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = (if m <= 2 { y - 1 } else { y }) as i64;
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12; // March = 0
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Inverse of `days_from_civil`.
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((y + if m <= 2 { 1 } else { 0 }) as i32, m as u32, d as u32)
}

/// Current Unix time in seconds.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Broken-down time for `unix` shifted by `offset_secs`.
pub fn civil_from_unix(unix: i64, offset_secs: i32) -> LocalTime {
    let t = unix + offset_secs as i64;
    let days = t.div_euclid(86400);
    let sod = t.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    LocalTime {
        year: y as u16,
        month: m as u8,
        day: d as u8,
        weekday: (days + 4).rem_euclid(7) as u8, // 1970-01-01 was a Thursday
        hour: (sod / 3600) as u8,
        minute: ((sod % 3600) / 60) as u8,
        second: (sod % 60) as u8,
    }
}

/// Offset (seconds, rounded to 15 min) between a local reading and the matching Unix time.
pub fn offset_of_local(lt: &LocalTime, unix: i64) -> i32 {
    let local = days_from_civil(lt.year as i32, lt.month as u32, lt.day as u32) * 86400
        + lt.hour as i64 * 3600
        + lt.minute as i64 * 60
        + lt.second as i64;
    let diff = local - unix;
    ((diff as f64 / 900.0).round() as i64 * 900) as i32
}

/// Parses `system`, `WIB`/`WITA`/`WIT`, `UTC`, `UTC+7`, `+07:00`, `GMT-5`, `+0530`, `5.5` ...
pub fn parse_tz(s: &str) -> Option<Tz> {
    let t = s.trim().to_ascii_lowercase();
    match t.as_str() {
        "" | "system" | "auto" | "local" => return Some(Tz::System),
        "wib" => return Some(Tz::Fixed(7 * 3600)),
        "wita" => return Some(Tz::Fixed(8 * 3600)),
        "wit" => return Some(Tz::Fixed(9 * 3600)),
        "utc" | "gmt" | "z" => return Some(Tz::Fixed(0)),
        _ => {}
    }
    let t = t.strip_prefix("utc").or_else(|| t.strip_prefix("gmt")).unwrap_or(t.as_str());
    let (sign, rest) = match t.chars().next()? {
        '+' => (1i32, &t[1..]),
        '-' => (-1i32, &t[1..]),
        c if c.is_ascii_digit() => (1i32, t),
        _ => return None,
    };
    let secs: i32 = if let Some((h, m)) = rest.split_once(':') {
        let (h, m) = (h.parse::<i32>().ok()?, m.parse::<i32>().ok()?);
        if !(0..60).contains(&m) {
            return None;
        }
        h * 3600 + m * 60
    } else if rest.contains('.') {
        (rest.parse::<f32>().ok()? * 3600.0).round() as i32
    } else if rest.len() > 2 {
        let (h, m) = rest.split_at(rest.len() - 2);
        let (h, m) = (h.parse::<i32>().ok()?, m.parse::<i32>().ok()?);
        if !(0..60).contains(&m) {
            return None;
        }
        h * 3600 + m * 60
    } else {
        rest.parse::<i32>().ok()? * 3600
    };
    let secs = sign * secs;
    if (-12 * 3600..=14 * 3600).contains(&secs) {
        Some(Tz::Fixed(secs))
    } else {
        None
    }
}

/// `UTC+7`, `UTC+5:30`, `UTC-3`.
pub fn fmt_offset(secs: i32) -> String {
    let sign = if secs < 0 { '-' } else { '+' };
    let a = secs.abs();
    let (h, m) = (a / 3600, (a % 3600) / 60);
    if m == 0 {
        format!("UTC{sign}{h}")
    } else {
        format!("UTC{sign}{h}:{m:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn civil_roundtrip() {
        for z in [-800_000i64, -1, 0, 1, 19_000, 20_793, 50_000] {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y, m, d), z);
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(20_793), (2026, 12, 6));
    }
    #[test]
    fn unix_to_local() {
        // 2026-12-06 00:00:00 UTC is a Sunday; +7h => 07:00 same day.
        let base = 20_793 * 86400;
        let t = civil_from_unix(base, 7 * 3600);
        assert_eq!((t.year, t.month, t.day, t.weekday, t.hour), (2026, 12, 6, 0, 7));
        let t = civil_from_unix(base, -5 * 3600);
        assert_eq!((t.day, t.hour, t.weekday), (5, 19, 6));
    }
    #[test]
    fn offset_detect() {
        let base = 20_793 * 86400 + 12 * 3600 + 34;
        let lt = civil_from_unix(base, 19_800);
        assert_eq!(offset_of_local(&lt, base + 1), 19_800);
    }
    #[test]
    fn parse() {
        assert_eq!(parse_tz("system"), Some(Tz::System));
        assert_eq!(parse_tz("WIB"), Some(Tz::Fixed(25_200)));
        assert_eq!(parse_tz("UTC+7"), Some(Tz::Fixed(25_200)));
        assert_eq!(parse_tz("+05:30"), Some(Tz::Fixed(19_800)));
        assert_eq!(parse_tz("GMT-5"), Some(Tz::Fixed(-18_000)));
        assert_eq!(parse_tz("+0530"), Some(Tz::Fixed(19_800)));
        assert_eq!(parse_tz("5.5"), Some(Tz::Fixed(19_800)));
        assert_eq!(parse_tz("utc+15"), None);
        assert_eq!(parse_tz("mars"), None);
    }
    #[test]
    fn offset_text() {
        assert_eq!(fmt_offset(25_200), "UTC+7");
        assert_eq!(fmt_offset(19_800), "UTC+5:30");
        assert_eq!(fmt_offset(-10_800), "UTC-3");
    }
}
