//! User configuration (`%APPDATA%\DynamicIsland\config.json`) and logging.
//!
//! Every field is optional in the file; missing keys use defaults. The app
//! re-reads the file about every 2 seconds, so edits apply live.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// (label, hex) palettes shown in the tray menu. No purple, by design.
pub const PET_COLORS: [(&str, &str); 6] = [
    ("Snow", "#F2F2F2"), ("Mint", "#7DFFB2"), ("Sky", "#4CC9F0"),
    ("Sunset", "#FF9F1C"), ("Rose", "#FF5C8A"), ("Gold", "#FFD60A"),
];
pub const ACCENTS: [(&str, &str); 6] = [
    ("Acid Lime", "#C6FF00"), ("Cyan", "#00F0FF"), ("Signal Orange", "#FF5A1F"),
    ("Mint", "#00FF9C"), ("Hot Pink", "#FF2E88"), ("Red", "#FF3B30"),
];

/// (label, config value) timezone presets for the tray menu. Any `UTC±H[:MM]` also works in config.json.
pub const TIMEZONES: [(&str, &str); 9] = [
    ("System (auto)", "system"),
    ("WIB · Jakarta, Palembang (UTC+7)", "WIB"),
    ("WITA · Makassar, Bali (UTC+8)", "WITA"),
    ("WIT · Jayapura (UTC+9)", "WIT"),
    ("UTC", "UTC"),
    ("Mecca / Riyadh (UTC+3)", "UTC+3"),
    ("Dubai (UTC+4)", "UTC+4"),
    ("Singapore / Kuala Lumpur (UTC+8)", "UTC+8"),
    ("Cairo (UTC+2)", "UTC+2"),
];

/// (name, latitude, longitude) cities for prayer times.
pub const CITIES: [(&str, f64, f64); 10] = [
    ("Palembang", -2.9761, 104.7754),
    ("Jakarta", -6.2088, 106.8456),
    ("Bandung", -6.9175, 107.6191),
    ("Yogyakarta", -7.7956, 110.3695),
    ("Surabaya", -7.2575, 112.7521),
    ("Medan", 3.5952, 98.6722),
    ("Makassar", -5.1477, 119.4327),
    ("Jayapura", -2.5337, 140.7181),
    ("Kuala Lumpur", 3.1390, 101.6869),
    ("Mecca", 21.3891, 39.8579),
];

/// Quick timer lengths in the tray menu, minutes.
pub const QUICK_TIMERS: [u32; 6] = [5, 10, 15, 30, 45, 60];

/// All tweakable settings. Sizes are logical pixels (scaled by DPI).
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    /// Neon accent (equalizer, progress, play button, rim light).
    pub accent: String,
    /// "cat", "blob" or "ghost".
    pub pet: String,
    pub pet_color: String,
    pub width_collapsed: f32,
    pub height_collapsed: f32,
    pub width_expanded: f32,
    pub height_expanded: f32,
    pub corner_radius: f32,
    /// 0..1: how translucent/glossy the glass is.
    pub glass: f32,
    /// 0..1 drop shadow strength.
    pub shadow: f32,
    /// Gap between the screen top and the pill. 0 = flush, notch style.
    pub top_offset: f32,
    pub spring_stiffness: f32,
    pub spring_damping: f32,
    pub hover_delay_ms: u32,
    pub collapse_delay_ms: u32,
    pub show_pet: bool,
    pub show_date: bool,
    pub show_equalizer: bool,
    pub show_art: bool,
    pub use_24h: bool,
    pub show_seconds: bool,
    pub sleep_after_secs: f32,

    // ---- peek size (volume / battery / notifications) ----
    pub width_peek: f32,
    pub height_peek: f32,

    // ---- timezone: "system", "WIB", "WITA", "WIT", "UTC", "UTC+7", "+05:30" ... ----
    pub timezone: String,

    // ---- timer / pomodoro (minutes) ----
    pub pomodoro_focus_mins: u32,
    pub pomodoro_short_break_mins: u32,
    pub pomodoro_long_break_mins: u32,
    /// Every Nth focus session is followed by the long break.
    pub pomodoro_long_break_every: u32,
    /// Start the next focus/break automatically.
    pub pomodoro_auto_next: bool,

    // ---- battery ----
    pub battery_peek: bool,
    pub battery_low_percent: u8,

    // ---- volume ----
    /// Show the island volume HUD when the volume or mute changes.
    pub volume_hud: bool,
    /// Also hide the default Windows volume popup (best effort, see README).
    pub hide_windows_volume_osd: bool,

    // ---- music ----
    /// Pet dances to whatever the PC is playing.
    pub pet_follow_music: bool,

    // ---- look: "black" (pure Dynamic Island black) or "glass" ----
    pub style: String,
    /// Global shortcut that expands / collapses the island ("" = off).
    pub hotkey: String,
    /// Hide the island while a game / video / presentation is fullscreen.
    pub fullscreen_autohide: bool,
    /// Camera / microphone in-use dots.
    pub privacy_indicator: bool,
    /// Peek at text you just copied (off by default: it shows clipboard text on screen).
    pub clipboard_peek: bool,
    /// Caps Lock / Num Lock peek.
    pub lock_keys_peek: bool,
    /// Internet connected / lost peek.
    pub network_peek: bool,
    /// Apps pinned on the Dock page (file paths), also filled by drag & drop.
    pub pinned: Vec<String>,
    /// Apps whose Windows notifications are not mirrored (names as shown in the island).
    pub muted_apps: Vec<String>,
    /// Show "Ashar 12m" in the collapsed pill when a prayer is this close (0 = off).
    pub prayer_countdown_mins: u32,
    /// Extra reminders.
    pub water_reminder: bool,
    pub water_every_mins: u32,
    pub sunnah_dhuha: bool,
    pub sunnah_tahajud: bool,
    /// Remind the evening before Monday / Thursday fasting.
    pub sunnah_fasting: bool,
    /// "auto" (Hijri calendar) | "on" | "off": sahur + iftar notifications.
    pub ramadan_mode: String,
    pub sahur_before_mins: u32,

    // ---- synced lyrics (downloaded from LRCLIB / NetEase; sends artist + title) ----
    pub lyrics: bool,
    /// Also show the current line in the collapsed pill while playing.
    pub lyrics_in_pill: bool,
    /// Grow the collapsed island (bigger text, wider and taller) to fit the current lyric line.
    pub lyrics_grow: bool,
    /// Lyric text size in the pill when `lyrics_grow` is on.
    pub lyrics_font_size: f32,
    /// Extra pill height (px) while lyrics are showing.
    pub lyrics_grow_height: f32,
    /// Added to the playback position: positive = lyrics appear earlier.
    pub lyrics_offset_ms: i32,
    /// Tried in order: "lrclib", "netease".
    pub lyrics_sources: Vec<String>,

    // ---- Windows notifications (browser, chat apps...) shown on the island ----
    pub mirror_system_notifications: bool,
    /// Log every popup-like window to island.log (helps tune detection).
    pub mirror_debug: bool,

    // ---- notification sounds: preset name, "none", or a path to a .wav ----
    pub notif_sound: String,
    /// 0..1, applies to the built-in synthesized sounds.
    pub notif_volume: f32,
    /// Per-category overrides; empty = use `notif_sound`.
    pub sound_timer: String,
    pub sound_reminder: String,
    pub sound_prayer: String,
    pub sound_battery: String,

    // ---- reminders ----
    pub stand_reminder: bool,
    pub stand_every_mins: u32,
    pub sleep_reminder: bool,
    pub sleep_every_mins: u32,
    /// Late window in the chosen timezone; 23 -> 5 wraps midnight.
    pub sleep_from_hour: u8,
    pub sleep_until_hour: u8,

    // ---- prayer times ----
    pub prayer_enabled: bool,
    pub city: String,
    pub latitude: f64,
    pub longitude: f64,
    /// kemenag | mwl | ummalqura | egypt | isna | karachi
    pub prayer_method: String,
    /// Hanafi Asr (later shadow length).
    pub prayer_hanafi: bool,
    /// Minutes added to each prayer (ihtiyat).
    pub prayer_adjust_mins: i32,
    /// Notify at the prayer time.
    pub prayer_notify: bool,
    /// Also notify N minutes before (0 = off).
    pub prayer_remind_before_mins: u32,
    /// "id" = Subuh, Dzuhur, Ashar, Maghrib, Isya; "en" = Fajr, Dhuhr, Asr, Maghrib, Isha.
    pub prayer_names: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            accent: "#C6FF00".into(),
            pet: "cat".into(),
            pet_color: "#F2F2F2".into(),
            width_collapsed: 200.0,
            height_collapsed: 36.0,
            width_expanded: 420.0,
            height_expanded: 156.0,
            corner_radius: 26.0,
            glass: 0.6,
            shadow: 0.6,
            top_offset: 0.0,
            spring_stiffness: 320.0,
            spring_damping: 23.0,
            hover_delay_ms: 120,
            collapse_delay_ms: 350,
            show_pet: true,
            show_date: true,
            show_equalizer: true,
            show_art: true,
            use_24h: true,
            show_seconds: false,
            sleep_after_secs: 45.0,
            width_peek: 300.0,
            height_peek: 46.0,
            timezone: "system".into(),
            pomodoro_focus_mins: 25,
            pomodoro_short_break_mins: 5,
            pomodoro_long_break_mins: 15,
            pomodoro_long_break_every: 4,
            pomodoro_auto_next: true,
            battery_peek: true,
            battery_low_percent: 20,
            volume_hud: true,
            hide_windows_volume_osd: true,
            pet_follow_music: true,
            style: "black".into(),
            hotkey: "Win+Alt+I".into(),
            fullscreen_autohide: true,
            privacy_indicator: true,
            clipboard_peek: false,
            lock_keys_peek: true,
            network_peek: true,
            pinned: Vec::new(),
            muted_apps: Vec::new(),
            prayer_countdown_mins: 30,
            water_reminder: false,
            water_every_mins: 90,
            sunnah_dhuha: false,
            sunnah_tahajud: false,
            sunnah_fasting: false,
            ramadan_mode: "auto".into(),
            sahur_before_mins: 30,
            lyrics: true,
            lyrics_in_pill: true,
            lyrics_grow: true,
            lyrics_font_size: 15.0,
            lyrics_grow_height: 12.0,
            lyrics_offset_ms: 0,
            lyrics_sources: vec!["lrclib".into(), "netease".into()],
            mirror_system_notifications: true,
            mirror_debug: false,
            notif_sound: "chime".into(),
            notif_volume: 0.7,
            sound_timer: String::new(),
            sound_reminder: String::new(),
            sound_prayer: String::new(),
            sound_battery: String::new(),
            stand_reminder: true,
            stand_every_mins: 120,
            sleep_reminder: true,
            sleep_every_mins: 30,
            sleep_from_hour: 23,
            sleep_until_hour: 5,
            prayer_enabled: false,
            city: "Palembang".into(),
            latitude: -2.9761,
            longitude: 104.7754,
            prayer_method: "kemenag".into(),
            prayer_hanafi: false,
            prayer_adjust_mins: 0,
            prayer_notify: true,
            prayer_remind_before_mins: 10,
            prayer_names: "id".into(),
        }
    }
}

/// Parses `#RRGGBB` (the `#` is optional).
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

impl Config {
    pub fn accent_rgb(&self) -> [u8; 3] {
        parse_hex(&self.accent).unwrap_or([198, 255, 0])
    }
    /// Clamps values so a bad config can never break the layout.
    pub fn sanitize(&mut self) {
        self.width_collapsed = self.width_collapsed.clamp(120.0, 400.0);
        self.height_collapsed = self.height_collapsed.clamp(24.0, 80.0);
        self.width_expanded = self.width_expanded.clamp(320.0, 700.0).max(self.width_collapsed + 40.0);
        self.height_expanded = self.height_expanded.clamp(140.0, 320.0).max(self.height_collapsed + 40.0);
        self.corner_radius = self.corner_radius.clamp(8.0, 60.0);
        self.glass = self.glass.clamp(0.0, 1.0);
        self.shadow = self.shadow.clamp(0.0, 1.0);
        self.top_offset = self.top_offset.clamp(0.0, 200.0);
        self.spring_stiffness = self.spring_stiffness.clamp(80.0, 900.0);
        self.spring_damping = self.spring_damping.clamp(8.0, 70.0);
        self.hover_delay_ms = self.hover_delay_ms.clamp(10, 2000);
        self.collapse_delay_ms = self.collapse_delay_ms.clamp(10, 5000);
        self.sleep_after_secs = self.sleep_after_secs.clamp(5.0, 3600.0);
        self.width_peek = self.width_peek.clamp(self.width_collapsed + 20.0, self.width_expanded);
        self.height_peek = self.height_peek.clamp(self.height_collapsed + 4.0, (self.height_expanded - 20.0).max(self.height_collapsed + 4.0));
        self.pomodoro_focus_mins = self.pomodoro_focus_mins.clamp(1, 180);
        self.pomodoro_short_break_mins = self.pomodoro_short_break_mins.clamp(1, 60);
        self.pomodoro_long_break_mins = self.pomodoro_long_break_mins.clamp(1, 120);
        self.pomodoro_long_break_every = self.pomodoro_long_break_every.clamp(1, 12);
        self.battery_low_percent = self.battery_low_percent.clamp(5, 50);
        self.notif_volume = self.notif_volume.clamp(0.0, 1.0);
        self.stand_every_mins = self.stand_every_mins.clamp(5, 600);
        self.sleep_every_mins = self.sleep_every_mins.clamp(5, 240);
        self.sleep_from_hour = self.sleep_from_hour.min(23);
        self.sleep_until_hour = self.sleep_until_hour.min(23);
        self.latitude = self.latitude.clamp(-66.0, 66.0);
        self.longitude = self.longitude.clamp(-180.0, 180.0);
        self.prayer_adjust_mins = self.prayer_adjust_mins.clamp(-30, 30);
        self.prayer_remind_before_mins = self.prayer_remind_before_mins.min(120);
        self.water_every_mins = self.water_every_mins.clamp(10, 480);
        self.sahur_before_mins = self.sahur_before_mins.min(120);
        self.prayer_countdown_mins = self.prayer_countdown_mins.min(180);
        self.pinned.truncate(8);
        self.lyrics_offset_ms = self.lyrics_offset_ms.clamp(-5000, 5000);
        self.lyrics_font_size = self.lyrics_font_size.clamp(10.0, 28.0);
        self.lyrics_grow_height = self.lyrics_grow_height.clamp(0.0, 30.0);
    }

    /// Sound name for a category (`""` falls back to `notif_sound`).
    pub fn sound_or_default<'a>(&'a self, specific: &'a str) -> &'a str {
        if specific.trim().is_empty() {
            &self.notif_sound
        } else {
            specific
        }
    }
}

/// `%APPDATA%\DynamicIsland` (falls back to the working directory).
pub fn config_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join("DynamicIsland"))
        .unwrap_or_else(|| PathBuf::from("."))
}
pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

/// Loads the config; writes defaults if missing; never fails (logs and uses defaults).
pub fn load() -> Config {
    let path = config_path();
    let mut cfg = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<Config>(&text).unwrap_or_else(|e| {
            log_line(&format!("config parse error, using defaults: {e}"));
            Config::default()
        }),
        Err(_) => {
            let c = Config::default();
            if let Err(e) = c.save() {
                log_line(&format!("could not write default config: {e}"));
            }
            c
        }
    };
    cfg.sanitize();
    cfg
}

impl Config {
    /// Writes the config as pretty JSON.
    pub fn save(&self) -> Result<(), String> {
        std::fs::create_dir_all(config_dir()).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(config_path(), text).map_err(|e| e.to_string())
    }
}

/// Appends a line to `island.log` (best effort, never panics).
pub fn log_line(msg: &str) {
    use std::io::Write;
    let _ = std::fs::create_dir_all(config_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(config_dir().join("island.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hex() {
        assert_eq!(parse_hex("#C6FF00"), Some([198, 255, 0]));
        assert_eq!(parse_hex("zzz"), None);
    }
    #[test]
    fn sanitize_clamps() {
        let mut c = Config { width_expanded: 10.0, glass: 9.0, ..Config::default() };
        c.sanitize();
        assert!(c.width_expanded >= c.width_collapsed + 40.0);
        assert_eq!(c.glass, 1.0);
    }
    #[test]
    fn new_keys_default_when_missing() {
        let c: Config = serde_json::from_str(r##"{"accent":"#00F0FF","pet":"ghost"}"##).unwrap();
        assert_eq!(c.timezone, "system");
        assert_eq!(c.pomodoro_focus_mins, 25);
        assert_eq!(c.stand_every_mins, 120);
        assert!(!c.prayer_enabled);
    }
    #[test]
    fn sanitize_new_values() {
        let mut c = Config { pomodoro_focus_mins: 0, battery_low_percent: 99, notif_volume: 4.0, width_peek: 9999.0, ..Config::default() };
        c.sanitize();
        assert_eq!(c.pomodoro_focus_mins, 1);
        assert_eq!(c.battery_low_percent, 50);
        assert_eq!(c.notif_volume, 1.0);
        assert!(c.width_peek <= c.width_expanded);
    }
    #[test]
    fn sound_fallback() {
        let c = Config { sound_prayer: "bell".into(), ..Config::default() };
        assert_eq!(c.sound_or_default(&c.sound_prayer), "bell");
        assert_eq!(c.sound_or_default(&c.sound_timer), "chime");
    }
    #[test]
    fn partial_json_uses_defaults() {
        let c: Config = serde_json::from_str(r##"{"accent":"#00F0FF"}"##).unwrap();
        assert_eq!(c.accent, "#00F0FF");
        assert_eq!(c.height_collapsed, 36.0);
    }
}
