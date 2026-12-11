//! Offline prayer times (PrayTimes.org-style astronomical calculation).
//! No network: needs latitude, longitude and a UTC offset. All times are
//! hours of the local day (e.g. 12.05 = 12:03).

/// (config key, menu label)
pub const METHODS: [(&str, &str); 6] = [
    ("kemenag", "Kemenag Indonesia (20° / 18°)"),
    ("mwl", "Muslim World League (18° / 17°)"),
    ("ummalqura", "Umm al-Qura (18.5° / 90 min)"),
    ("egypt", "Egyptian Authority (19.5° / 17.5°)"),
    ("isna", "ISNA (15° / 15°)"),
    ("karachi", "Karachi (18° / 18°)"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prayer {
    Fajr,
    Dhuhr,
    Asr,
    Maghrib,
    Isha,
}

impl Prayer {
    pub const ALL: [Prayer; 5] = [Prayer::Fajr, Prayer::Dhuhr, Prayer::Asr, Prayer::Maghrib, Prayer::Isha];
    pub fn index(self) -> usize {
        self as usize
    }
    /// `indonesian` = Subuh, Dzuhur, Ashar, Maghrib, Isya; otherwise Fajr, Dhuhr, Asr, Maghrib, Isha.
    pub fn name(self, indonesian: bool) -> &'static str {
        match (self, indonesian) {
            (Prayer::Fajr, true) => "Subuh",
            (Prayer::Dhuhr, true) => "Dzuhur",
            (Prayer::Asr, true) => "Ashar",
            (Prayer::Maghrib, _) => "Maghrib",
            (Prayer::Isha, true) => "Isya",
            (Prayer::Fajr, false) => "Fajr",
            (Prayer::Dhuhr, false) => "Dhuhr",
            (Prayer::Asr, false) => "Asr",
            (Prayer::Isha, false) => "Isha",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PrayerParams {
    pub lat: f64,
    pub lon: f64,
    /// UTC offset in hours (7.0 = WIB).
    pub tz_hours: f64,
    pub fajr_angle: f64,
    pub isha_angle: f64,
    /// Isha = Maghrib + N minutes (Umm al-Qura) instead of an angle.
    pub isha_after_maghrib: Option<f64>,
    /// 1 = Shafi'i/Maliki/Hanbali, 2 = Hanafi.
    pub asr_factor: f64,
    /// Added to the five prayers (not sunrise).
    pub adjust_mins: f64,
}

impl PrayerParams {
    pub fn new(lat: f64, lon: f64, tz_hours: f64, method: &str, hanafi: bool, adjust_mins: i32) -> Self {
        let (fajr_angle, isha_angle, isha_after) = match method.trim().to_ascii_lowercase().as_str() {
            "mwl" => (18.0, 17.0, None),
            "ummalqura" => (18.5, 0.0, Some(90.0)),
            "egypt" => (19.5, 17.5, None),
            "isna" => (15.0, 15.0, None),
            "karachi" => (18.0, 18.0, None),
            _ => (20.0, 18.0, None), // kemenag (default)
        };
        Self {
            lat,
            lon,
            tz_hours,
            fajr_angle,
            isha_angle,
            isha_after_maghrib: isha_after,
            asr_factor: if hanafi { 2.0 } else { 1.0 },
            adjust_mins: adjust_mins as f64,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Times {
    pub fajr: f64,
    pub sunrise: f64,
    pub dhuhr: f64,
    pub asr: f64,
    pub maghrib: f64,
    pub isha: f64,
}

impl Times {
    pub fn get(&self, p: Prayer) -> f64 {
        match p {
            Prayer::Fajr => self.fajr,
            Prayer::Dhuhr => self.dhuhr,
            Prayer::Asr => self.asr,
            Prayer::Maghrib => self.maghrib,
            Prayer::Isha => self.isha,
        }
    }
}

fn dsin(d: f64) -> f64 {
    d.to_radians().sin()
}
fn dcos(d: f64) -> f64 {
    d.to_radians().cos()
}
fn dtan(d: f64) -> f64 {
    d.to_radians().tan()
}
fn fix_angle(a: f64) -> f64 {
    a.rem_euclid(360.0)
}
fn fix_hour(h: f64) -> f64 {
    h.rem_euclid(24.0)
}

fn julian(mut y: i32, mut m: u32, d: u32) -> f64 {
    if m <= 2 {
        y -= 1;
        m += 12;
    }
    let a = (y as f64 / 100.0).floor();
    let b = 2.0 - a + (a / 4.0).floor();
    (365.25 * (y as f64 + 4716.0)).floor() + (30.6001 * (m as f64 + 1.0)).floor() + d as f64 + b - 1524.5
}

/// (declination degrees, equation of time hours)
fn sun_position(jd: f64) -> (f64, f64) {
    let d = jd - 2_451_545.0;
    let g = fix_angle(357.529 + 0.985_600_28 * d);
    let q = fix_angle(280.459 + 0.985_647_36 * d);
    let l = fix_angle(q + 1.915 * dsin(g) + 0.020 * dsin(2.0 * g));
    let e = 23.439 - 0.000_000_36 * d;
    let ra = fix_hour((dcos(e) * dsin(l)).atan2(dcos(l)).to_degrees() / 15.0);
    let decl = (dsin(e) * dsin(l)).asin().to_degrees();
    (decl, q / 15.0 - ra)
}

fn midday(jd: f64, t: f64) -> f64 {
    fix_hour(12.0 - sun_position(jd + t).1)
}

/// Time the sun is `angle` degrees below the horizon (negative = above).
fn angle_time(jd: f64, lat: f64, angle: f64, t: f64, ccw: bool) -> f64 {
    let decl = sun_position(jd + t).0;
    let noon = midday(jd, t);
    let v = ((-dsin(angle) - dsin(decl) * dsin(lat)) / (dcos(decl) * dcos(lat))).acos().to_degrees() / 15.0;
    noon + if ccw { -v } else { v }
}

fn asr_time(jd: f64, lat: f64, factor: f64, t: f64) -> f64 {
    let decl = sun_position(jd + t).0;
    let angle = -((1.0 / (factor + dtan((lat - decl).abs()))).atan().to_degrees());
    angle_time(jd, lat, angle, t, false)
}

/// Prayer times for a civil date. Values can be NaN at extreme latitudes.
pub fn compute(year: i32, month: u32, day: u32, p: &PrayerParams) -> Times {
    let jd = julian(year, month, day) - p.lon / (15.0 * 24.0);
    let rise_set = 0.833;
    let fajr = angle_time(jd, p.lat, p.fajr_angle, 5.0 / 24.0, true);
    let sunrise = angle_time(jd, p.lat, rise_set, 6.0 / 24.0, true);
    let dhuhr = midday(jd, 12.0 / 24.0);
    let asr = asr_time(jd, p.lat, p.asr_factor, 13.0 / 24.0);
    let maghrib = angle_time(jd, p.lat, rise_set, 18.0 / 24.0, false);
    let isha_raw = match p.isha_after_maghrib {
        Some(_) => maghrib, // offset added after the timezone shift below
        None => angle_time(jd, p.lat, p.isha_angle, 18.0 / 24.0, false),
    };
    let shift = p.tz_hours - p.lon / 15.0;
    let adj = p.adjust_mins / 60.0;
    let mut t = Times {
        fajr: fajr + shift + adj,
        sunrise: sunrise + shift,
        dhuhr: dhuhr + shift + adj,
        asr: asr + shift + adj,
        maghrib: maghrib + shift + adj,
        isha: isha_raw + shift + adj,
    };
    if let Some(m) = p.isha_after_maghrib {
        t.isha += m / 60.0;
    }
    t
}

/// `HH:MM` (rounded to the nearest minute), `--:--` for NaN.
pub fn fmt_hm(h: f64) -> String {
    if !h.is_finite() {
        return "--:--".into();
    }
    let total = (fix_hour(h) * 60.0).round() as i64 % 1440;
    format!("{:02}:{:02}", total / 60, total % 60)
}

/// `42 min`, `1h 05m`.
pub fn fmt_in(mins: f64) -> String {
    let m = mins.max(0.0).ceil() as i64;
    if m >= 60 {
        format!("{}h {:02}m", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

/// Dhuha prayer reminder time: 30 min after sunrise.
pub fn dhuha_time(t: &Times) -> f64 {
    t.sunrise + 0.5
}

/// Start of the last third of the night (Tahajud), as hours after midnight.
pub fn tahajud_time(t: &Times) -> f64 {
    let night = (24.0 - t.maghrib) + t.fajr;
    t.maghrib + night * 2.0 / 3.0 - 24.0
}

/// Next prayer after `now_h`: (prayer, its time in hours, minutes until it).
/// After Isha it returns tomorrow's Fajr.
pub fn upcoming(today: &Times, tomorrow: &Times, now_h: f64) -> (Prayer, f64, f64) {
    for p in Prayer::ALL {
        let t = today.get(p);
        if t.is_finite() && t > now_h {
            return (p, t, (t - now_h) * 60.0);
        }
    }
    let t = tomorrow.fajr;
    (Prayer::Fajr, t, (24.0 - now_h + t) * 60.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrayerEventKind {
    /// N minutes before.
    Before(u32),
    /// It is time.
    Now,
}

#[derive(Clone, Copy, Debug)]
pub struct PrayerEvent {
    pub prayer: Prayer,
    pub kind: PrayerEventKind,
    pub time_h: f64,
}

/// Fires each prayer notification once per day, only while it is "current"
/// (a 2-minute window), so starting the app late never replays old prayers.
#[derive(Default)]
pub struct PrayerNotifier {
    fired: Vec<(i64, u8, u8)>,
}

impl PrayerNotifier {
    pub fn new() -> Self {
        Self::default()
    }

    /// One-shot event at `time_h` (2-minute window), identified by `slot` (use >= 10).
    pub fn once(&mut self, day_key: i64, slot: u8, time_h: f64, now_h: f64) -> bool {
        self.fired.retain(|f| f.0 == day_key);
        if !time_h.is_finite() || now_h < time_h || now_h >= time_h + 2.0 / 60.0 || self.fired.contains(&(day_key, slot, 2)) {
            return false;
        }
        self.fired.push((day_key, slot, 2));
        true
    }

    pub fn check(&mut self, day_key: i64, times: &Times, now_h: f64, before_mins: u32) -> Vec<PrayerEvent> {
        self.fired.retain(|f| f.0 == day_key);
        let window = 2.0 / 60.0;
        let mut out = Vec::new();
        for p in Prayer::ALL {
            let t = times.get(p);
            if !t.is_finite() {
                continue;
            }
            let i = p.index() as u8;
            if now_h >= t && now_h < t + window && !self.fired.contains(&(day_key, i, 0)) {
                self.fired.push((day_key, i, 0));
                out.push(PrayerEvent { prayer: p, kind: PrayerEventKind::Now, time_h: t });
            }
            if before_mins > 0 {
                let bt = t - before_mins as f64 / 60.0;
                if now_h >= bt && now_h < (bt + window).min(t) && !self.fired.contains(&(day_key, i, 1)) {
                    self.fired.push((day_key, i, 1));
                    out.push(PrayerEvent { prayer: p, kind: PrayerEventKind::Before(before_mins), time_h: t });
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palembang(method: &str) -> PrayerParams {
        PrayerParams::new(-2.9761, 104.7754, 7.0, method, false, 0)
    }

    #[test]
    fn ordering_and_ranges() {
        let t = compute(2026, 12, 6, &palembang("kemenag"));
        assert!(t.fajr < t.sunrise && t.sunrise < t.dhuhr && t.dhuhr < t.asr && t.asr < t.maghrib && t.maghrib < t.isha);
        // Near the equator in December: sunrise ~05:45-06:15, Dhuhr ~11:40-12:10.
        assert!((5.6..6.3).contains(&t.sunrise), "sunrise {}", fmt_hm(t.sunrise));
        assert!((11.6..12.2).contains(&t.dhuhr), "dhuhr {}", fmt_hm(t.dhuhr));
        assert!((17.4..18.4).contains(&t.maghrib), "maghrib {}", fmt_hm(t.maghrib));
    }

    #[test]
    fn mecca_equinox_noon() {
        // Mecca, 2026-03-20: Dhuhr is about 12:28 local (UTC+3).
        let p = PrayerParams::new(21.3891, 39.8579, 3.0, "ummalqura", false, 0);
        let t = compute(2026, 3, 20, &p);
        assert!((12.3..12.6).contains(&t.dhuhr), "dhuhr {}", fmt_hm(t.dhuhr));
        // Umm al-Qura: Isha is exactly 90 min after Maghrib.
        assert!((t.isha - t.maghrib - 1.5).abs() < 1e-9);
    }

    #[test]
    fn hanafi_asr_is_later() {
        let a = compute(2026, 12, 6, &palembang("kemenag"));
        let mut p = palembang("kemenag");
        p.asr_factor = 2.0;
        let b = compute(2026, 12, 6, &p);
        assert!(b.asr > a.asr + 0.3);
    }

    #[test]
    fn timezone_shifts_times() {
        let a = compute(2026, 12, 6, &palembang("kemenag"));
        let mut p = palembang("kemenag");
        p.tz_hours = 8.0;
        let b = compute(2026, 12, 6, &p);
        assert!((b.dhuhr - a.dhuhr - 1.0).abs() < 1e-9);
    }

    #[test]
    fn adjust_minutes() {
        let a = compute(2026, 12, 6, &palembang("kemenag"));
        let mut p = palembang("kemenag");
        p.adjust_mins = 2.0;
        let b = compute(2026, 12, 6, &p);
        assert!((b.fajr - a.fajr - 2.0 / 60.0).abs() < 1e-9);
        assert!((b.sunrise - a.sunrise).abs() < 1e-9);
    }

    #[test]
    fn formatting() {
        assert_eq!(fmt_hm(11.999), "12:00");
        assert_eq!(fmt_hm(4.5), "04:30");
        assert_eq!(fmt_hm(f64::NAN), "--:--");
        assert_eq!(fmt_in(42.2), "43 min");
        assert_eq!(fmt_in(65.0), "1h 05m");
    }

    #[test]
    fn upcoming_wraps_to_tomorrow() {
        let t = compute(2026, 12, 6, &palembang("kemenag"));
        let (p, _, mins) = upcoming(&t, &t, 5.0);
        assert_eq!(p, Prayer::Dhuhr);
        assert!(mins > 0.0);
        let (p, _, mins) = upcoming(&t, &t, 23.5);
        assert_eq!(p, Prayer::Fajr);
        assert!(mins > 4.0 * 60.0 && mins < 8.0 * 60.0);
    }

    #[test]
    fn sunnah_times() {
        let t = compute(2026, 12, 6, &palembang("kemenag"));
        assert!((dhuha_time(&t) - t.sunrise - 0.5).abs() < 1e-9);
        let th = tahajud_time(&t);
        // Night ~10.3 h, so the last third starts around 00:50.
        assert!((0.3..2.0).contains(&th), "tahajud {}", fmt_hm(th));
        let mut n = PrayerNotifier::new();
        assert!(!n.once(1, 10, 6.0, 5.9));
        assert!(n.once(1, 10, 6.0, 6.01));
        assert!(!n.once(1, 10, 6.0, 6.02));
        assert!(n.once(2, 10, 6.0, 6.0));
    }

    #[test]
    fn notifier_fires_once_in_window() {
        let t = Times { fajr: 4.5, sunrise: 6.0, dhuhr: 12.0, asr: 15.0, maghrib: 18.0, isha: 19.0 };
        let mut n = PrayerNotifier::new();
        assert!(n.check(100, &t, 11.0, 10).is_empty());
        let ev = n.check(100, &t, 11.0 + 51.0 / 60.0, 10);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].kind, PrayerEventKind::Before(10));
        assert_eq!(ev[0].prayer, Prayer::Dhuhr);
        assert!(n.check(100, &t, 11.0 + 52.0 / 60.0, 10).is_empty());
        let ev = n.check(100, &t, 12.0 + 0.5 / 60.0, 10);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].kind, PrayerEventKind::Now);
        assert!(n.check(100, &t, 12.0 + 1.0 / 60.0, 10).is_empty());
        // Next day it fires again; a stale launch long after the time stays quiet.
        assert_eq!(n.check(101, &t, 12.0, 0).len(), 1);
        assert!(n.check(102, &t, 14.0, 10).is_empty());
    }
}
