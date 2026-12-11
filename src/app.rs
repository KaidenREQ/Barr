//! Window creation, message loop, animation timers and app state.
//!
//! Rendering is CPU-side (see `render.rs`) and pushed to a layered window with
//! `UpdateLayeredWindow` (per-pixel alpha). The frame timer only runs fast while
//! something animates; fully idle it ticks 4x/second.
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use island_core::autostart::Autostart;
use std::collections::{HashMap, HashSet};
use island_core::hijri;
use island_core::lyrics_parse as lrc;
use island_core::hotkey;
use island_core::store::State;
use island_core::battery::{BatteryEvent, BatteryWatch, PowerStatus};
use island_core::clock::{self, LocalTime};
use island_core::notice::{Notice, NoticeKind, NoticeQueue};
use island_core::prayer::{self, PrayerEventKind, PrayerNotifier, PrayerParams};
use island_core::reminder::{ReminderCfg, ReminderKind, Reminders};
use island_core::rhythm::Rhythm;
use island_core::timer::{self, Phase, Timer, TimerCfg, TimerEvent};
use island_core::tz::{self, Tz};
use island_core::config::{self, log_line, parse_hex, Config, ACCENTS, CITIES, PET_COLORS, QUICK_TIMERS, TIMEZONES};
use island_core::pet::{Pet, PetKind, PetState};
use island_core::prayer::METHODS;
use island_core::sound::PRESETS;
use island_core::spring::Spring;
use island_core::track::TrackInfo;
use tiny_skia::Pixmap;
use windows::core::{w, Error as WinError, Result as WinResult, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::audio::{self, Audio};
use crate::media::{self, MediaShared, WM_MEDIA};
use crate::lyrics::Lyrics;
use crate::privacy;
use crate::sys;
use crate::toast::{ToastWatch, WpnWatch};
use crate::render::{self, DockCell, Fonts, Hud, PageData, PrayerView, Scene, TimerView, PAD, PAGES};
use crate::tray::{self, MenuState};
use crate::winreg_key::WinRunKey;

const T_FRAME: usize = 1;
const T_HOVER: usize = 2;
const T_COLLAPSE: usize = 3;
const T_CFG: usize = 4;
const T_AUDIO: usize = 5;
const T_OSD: usize = 6;
const T_POWER: usize = 7;
const T_TOAST: usize = 8;
const T_SYS: usize = 9;
const WM_LBUTTONDOWN_: u32 = 0x0201;
const WM_RBUTTONUP_: u32 = 0x0205;
const WM_MOUSEWHEEL_: u32 = 0x020A;
const WM_MOUSEHWHEEL_: u32 = 0x020E;
const WM_DROPFILES_: u32 = 0x0233;
const WM_HOTKEY_: u32 = 0x0312;
const WM_CLIPBOARD_: u32 = 0x031D;
const WM_MOUSELEAVE_: u32 = 0x02A3;

fn pixmap(w: i32, h: i32) -> WinResult<Pixmap> {
    Pixmap::new(w.max(1) as u32, h.max(1) as u32).ok_or_else(|| WinError::from(E_OUTOFMEMORY))
}

/// 32-bit top-down DIB selected into a memory DC; target of `UpdateLayeredWindow`.
struct Surface {
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

impl Surface {
    fn new(w: i32, h: i32) -> WinResult<Surface> {
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(screen);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut bits, HANDLE::default(), 0);
            ReleaseDC(None, screen);
            let bmp = match bmp {
                Ok(b) if !bits.is_null() => b,
                Ok(_) => return Err(WinError::from(E_FAIL)),
                Err(e) => {
                    let _ = DeleteDC(mem);
                    return Err(e);
                }
            };
            let old = SelectObject(mem, HGDIOBJ(bmp.0));
            Ok(Surface { mem, bmp, old, bits: bits as *mut u8, w, h })
        }
    }

    /// Copies the pixmap (premultiplied RGBA) into the DIB (premultiplied BGRA) and shows it.
    fn present(&self, hwnd: HWND, x: i32, y: i32, pm: &Pixmap) -> WinResult<()> {
        let src = pm.data();
        if pm.width() as i32 != self.w || pm.height() as i32 != self.h {
            return Err(WinError::from(E_FAIL));
        }
        unsafe {
            let dst = std::slice::from_raw_parts_mut(self.bits, src.len());
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }
            let pos = POINT { x, y };
            let size = SIZE { cx: self.w, cy: self.h };
            let zero = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            UpdateLayeredWindow(hwnd, HDC::default(), Some(&pos), Some(&size), self.mem, Some(&zero), COLORREF(0), Some(&blend), ULW_ALPHA)
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(HGDIOBJ(self.bmp.0));
            let _ = DeleteDC(self.mem);
        }
    }
}

/// What the peek pill is currently showing (data is read live at render time).
enum HudKind {
    Volume,
    Battery,
    Notice(NoticeKind, String),
    Clip(String),
    Key(&'static str, bool),
    Privacy(String, bool),
    Net(bool),
}

struct App {
    hwnd: HWND,
    cfg: Config,
    cfg_mtime: Option<SystemTime>,
    scale: f32,
    pos: (i32, i32),
    surf: Option<Surface>,
    main: Pixmap,
    content: Pixmap,
    spring: Spring,
    bump: Spring,
    pet: Pet,
    pet_over: bool,
    fonts: Fonts,
    shared: Arc<Mutex<MediaShared>>,
    track: Option<TrackInfo>,
    art: Option<Pixmap>,
    autostart: Autostart<WinRunKey>,
    icon: HICON,
    taskbar_msg: u32,
    start: Instant,
    last_frame: f32,
    last_sec: u8,
    timer_ms: u32,
    hovering: bool,
    visible: bool,
    dirty: bool,
    // ---- new features ----
    tz: Tz,
    audio: Audio,
    toast: ToastWatch,
    wpn: Option<WpnWatch>,
    lyrics: Lyrics,
    lyric_idx: Option<usize>,
    lyric_at: f32,
    /// Extra collapsed width / height for lyrics, in units of 100 px (so the shared spring thresholds work).
    lw_sp: Spring,
    lh_sp: Spring,
    // ---- pages, dock, shelf, indicators ----
    page: usize,
    page_sp: Spring,
    press: Option<(i32, i32, bool)>,
    swiping: bool,
    wheel_acc: f32,
    wheel_at: f32,
    icons: HashMap<String, Pixmap>,
    icon_tried: HashSet<String>,
    state: State,
    running: Vec<sys::RunApp>,
    auto_hidden: bool,
    mic: Option<String>,
    cam: Option<String>,
    sys_n: u32,
    last_keys: (bool, bool),
    keys_primed: bool,
    net: sys::Net,
    net_online: Option<bool>,
    clip_last: String,
    recent_apps: Vec<String>,
    drag_over: bool,
    ramadan: bool,
    rhythm: Rhythm,
    last_audio: f32,
    music_on: bool,
    audio_ms: u32,
    vol: f32,
    muted: bool,
    vol_primed: bool,
    vol_gen: u32,
    osd_left: u32,
    power: PowerStatus,
    bat_watch: BatteryWatch,
    timer: Timer,
    reminders: Reminders,
    prayer_n: PrayerNotifier,
    prayer_view: Option<PrayerView>,
    notices: NoticeQueue,
    notice_seen: bool,
    hud: Option<(HudKind, f32)>,
    svc_sec: u8,
}

fn now_local() -> LocalTime {
    let st = unsafe { GetLocalTime() };
    LocalTime { year: st.wYear, month: st.wMonth as u8, day: st.wDay as u8, weekday: st.wDayOfWeek as u8, hour: st.wHour as u8, minute: st.wMinute as u8, second: st.wSecond as u8 }
}

fn dist(ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    ((ax - bx).powi(2) + (ay - by).powi(2)).sqrt()
}

impl App {
    fn new(hwnd: HWND) -> WinResult<App> {
        let cfg = config::load();
        let start = Instant::now();
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        let icon = tray::make_icon(cfg.accent_rgb())?;
        let mut app = App {
            hwnd,
            cfg_mtime: std::fs::metadata(config::config_path()).and_then(|m| m.modified()).ok(),
            scale: 1.0,
            pos: (0, 0),
            surf: None,
            main: pixmap(1, 1)?,
            content: pixmap(1, 1)?,
            spring: Spring::new(0.0),
            bump: Spring::new(0.0),
            pet: Pet::new(PetKind::from_name(&cfg.pet), cfg.sleep_after_secs, 0.0),
            pet_over: false,
            fonts: Fonts::load(),
            shared: Arc::new(Mutex::new(MediaShared::default())),
            track: None,
            art: None,
            autostart: Autostart::new(WinRunKey, "DynamicIslandRust", &exe),
            icon,
            taskbar_msg: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            start,
            last_frame: 0.0,
            last_sec: 255,
            timer_ms: 250,
            hovering: false,
            visible: true,
            dirty: true,
            tz: tz::parse_tz(&cfg.timezone).unwrap_or(Tz::System),
            audio: Audio::new(),
            toast: ToastWatch::new(),
            wpn: WpnWatch::new(),
            lyrics: Lyrics::new(),
            lyric_idx: None,
            lyric_at: 0.0,
            lw_sp: Spring::new(0.0),
            lh_sp: Spring::new(0.0),
            page: 0,
            page_sp: Spring::new(0.0),
            press: None,
            swiping: false,
            wheel_acc: 0.0,
            wheel_at: -10.0,
            icons: HashMap::new(),
            icon_tried: HashSet::new(),
            state: State::load(),
            running: Vec::new(),
            auto_hidden: false,
            mic: None,
            cam: None,
            sys_n: 0,
            last_keys: (false, false),
            keys_primed: false,
            net: sys::Net::new(),
            net_online: None,
            clip_last: String::new(),
            recent_apps: Vec::new(),
            drag_over: false,
            ramadan: false,
            rhythm: Rhythm::new(),
            last_audio: 0.0,
            music_on: false,
            audio_ms: 80,
            vol: 0.0,
            muted: false,
            vol_primed: false,
            vol_gen: 0,
            osd_left: 0,
            power: PowerStatus { has_battery: false, ac: true, percent: 100 },
            bat_watch: BatteryWatch::new(),
            timer: Timer::new(),
            reminders: Reminders::new(0.0, tz::unix_now() as u64 ^ 0x9E37_79B9_7F4A_7C15),
            prayer_n: PrayerNotifier::new(),
            prayer_view: None,
            notices: NoticeQueue::new(),
            notice_seen: false,
            hud: None,
            svc_sec: 255,
            cfg,
        };
        app.relayout()?;
        Ok(app)
    }

    fn now(&self) -> f32 {
        self.start.elapsed().as_secs_f32()
    }

    /// Recomputes DPI scale, canvas size and screen position (also on monitor/DPI change).
    fn relayout(&mut self) -> WinResult<()> {
        unsafe {
            let dpi = GetDpiForWindow(self.hwnd);
            self.scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
            let cw = ((self.cfg.width_expanded + 2.0 * PAD) * self.scale).ceil() as i32;
            let ch = ((self.cfg.height_expanded + PAD) * self.scale).ceil() as i32;
            let main = pixmap(cw, ch)?;
            let content = pixmap(cw, ch)?;
            let surf = Surface::new(cw, ch)?;
            let sw = GetSystemMetrics(SM_CXSCREEN);
            self.pos = ((sw - cw) / 2, (self.cfg.top_offset * self.scale) as i32);
            self.main = main;
            self.content = content;
            self.surf = Some(surf);
        }
        self.dirty = true;
        Ok(())
    }

    fn start_services(&mut self) {
        if !tray::add(self.hwnd, self.icon) {
            log_line("tray icon could not be added");
        }
        media::spawn(self.hwnd.0 as isize, self.shared.clone());
        unsafe {
            SetTimer(self.hwnd, T_FRAME, self.timer_ms, None);
            SetTimer(self.hwnd, T_CFG, 2000, None);
            SetTimer(self.hwnd, T_AUDIO, self.audio_ms, None);
            SetTimer(self.hwnd, T_POWER, 3000, None);
            SetTimer(self.hwnd, T_TOAST, 400, None);
            SetTimer(self.hwnd, T_SYS, 200, None);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        sys::accept_drops(self.hwnd);
        sys::listen_clipboard(self.hwnd);
        self.setup_hotkey();
        self.kick();
        self.on_power();
    }

    fn set_timer(&mut self, ms: u32) {
        if self.timer_ms != ms {
            unsafe { SetTimer(self.hwnd, T_FRAME, ms, None) };
            self.timer_ms = ms;
        }
    }

    /// Mark dirty and run the frame timer fast.
    fn kick(&mut self) {
        self.dirty = true;
        self.set_timer(16);
    }

    fn frame(&mut self) {
        let now = self.now();
        let dt = (now - self.last_frame).clamp(0.0, 0.05);
        self.last_frame = now;
        self.spring.step(dt, self.cfg.spring_stiffness, self.cfg.spring_damping);
        self.bump.step(dt, self.cfg.spring_stiffness, self.cfg.spring_damping);
        // Critically damped so the pill glides to each new line without bouncing.
        let crit = 2.0 * self.cfg.spring_stiffness.sqrt();
        self.lw_sp.step(dt, self.cfg.spring_stiffness, crit);
        self.lh_sp.step(dt, self.cfg.spring_stiffness, crit);
        if !self.swiping {
            self.page_sp.step(dt, self.cfg.spring_stiffness, self.cfg.spring_damping);
        }
        self.pet.tick(now);
        let lt = self.local();
        self.tick_services(&lt);
        self.update_lyric();
        if let Some((_, until)) = &self.hud {
            if now > *until {
                self.hud = None;
                self.update_bump();
                self.dirty = true;
            }
        }
        if self.spring.x > 0.9 && !self.notices.is_empty() {
            self.notice_seen = true;
        }
        if !self.visible || self.auto_hidden {
            self.set_timer(1000);
            return;
        }
        if self.spring.x > 0.1 {
            self.ensure_icons();
        }
        let sec_changed = lt.second != self.last_sec;
        self.last_sec = lt.second;
        let animating = !self.spring.settled() || !self.bump.settled() || !self.lw_sp.settled() || !self.lh_sp.settled() || !self.page_sp.settled() || self.swiping;
        let playing = self.track.as_ref().map_or(false, |t| t.playing);
        let lively = self.music_on || self.hud.is_some() || !self.notices.is_empty();
        let lyric_live = playing && !self.lyrics.lines.is_empty();
        let ambient = lyric_live || (self.cfg.show_pet && self.pet.state != PetState::Sleep) || (playing && self.cfg.show_equalizer) || self.rhythm.active() || lively;
        if animating || ambient || sec_changed || self.dirty {
            self.render(&lt);
            self.dirty = false;
        }
        let want = if animating {
            16
        } else if ambient {
            if self.spring.x > 0.5 || lively { 33 } else { 66 }
        } else {
            250
        };
        self.set_timer(want);
    }

    fn render(&mut self, lt: &LocalTime) {
        let Some(surf) = self.surf.as_ref() else { return };
        let time = clock::format_time(lt, self.cfg.use_24h, self.cfg.show_seconds);
        let date = clock::format_date(lt);
        let progress = self.track.as_ref().map_or(0.0, |t| t.progress());
        let now64 = self.now64();
        let timer = self.timer.phase().map(|ph| TimerView {
            label: ph.label(),
            text: timer::format_clock(self.timer.remaining(now64)),
            frac: self.timer.frac(now64),
            running: self.timer.running(),
            brk: matches!(ph, Phase::ShortBreak | Phase::LongBreak),
        });
        let hud = self.hud.as_ref().map(|(k, _)| match k {
            HudKind::Volume => Hud::Volume { level: self.vol, muted: self.muted },
            HudKind::Battery => Hud::Battery {
                percent: self.power.percent,
                charging: self.power.ac,
                low: !self.power.ac && self.power.percent <= self.cfg.battery_low_percent,
            },
            HudKind::Notice(kind, title) => Hud::Notice { kind: *kind, title: title.clone() },
            HudKind::Clip(t) => Hud::Clip { text: t.clone() },
            HudKind::Key(l, on) => Hud::Key { label: *l, on: *on },
            HudKind::Privacy(l, c) => Hud::Privacy { label: l.clone(), camera: *c },
            HudKind::Net(o) => Hud::Net { online: *o },
        });
        let lyric = self.lyric_idx.and_then(|i| self.lyrics.lines.get(i)).map(|l| l.text.as_str()).filter(|t| !t.is_empty());
        let lyric_fade = ((self.now() - self.lyric_at) / 0.25).clamp(0.0, 1.0);
        let pages = build_pages(&self.icons, &self.cfg, &self.state, &self.running, self.spring.x, lt);
        let sc = Scene {
            cfg: &self.cfg,
            p: self.spring.x.max(0.0),
            b: self.bump.x,
            t: self.start.elapsed().as_secs_f32(),
            time: &time,
            date: &date,
            track: self.track.as_ref(),
            progress,
            art: self.art.as_ref(),
            pet: &self.pet,
            scale: self.scale,
            fonts: &self.fonts,
            accent: self.cfg.accent_rgb(),
            pet_color: parse_hex(&self.cfg.pet_color).unwrap_or([242, 242, 242]),
            hud,
            notice: self.notices.current(),
            pending: self.notices.len(),
            timer,
            prayer: self.prayer_view.as_ref(),
            level: self.rhythm.level,
            beat: self.rhythm.beat,
            live: self.rhythm.active(),
            page_pos: self.page_sp.x,
            pages: &pages,
            dragging: self.drag_over,
            lyric,
            lyric_fade,
            lyric_w: self.lw_sp.x * 100.0,
            lyric_h: self.lh_sp.x * 100.0,
            mic: self.mic.is_some(),
            cam: self.cam.is_some(),
            xoff: std::cell::Cell::new(0.0),
        };
        render::draw(&sc, &mut self.main, &mut self.content);
        if let Err(e) = surf.present(self.hwnd, self.pos.0, self.pos.1, &self.main) {
            log_line(&format!("present failed: {e}"));
        }
    }

    // ---- time, timer, services ----

    fn now64(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    /// Local time in the chosen timezone.
    fn local(&self) -> LocalTime {
        match self.tz {
            Tz::System => now_local(),
            Tz::Fixed(off) => tz::civil_from_unix(tz::unix_now(), off),
        }
    }

    /// Current UTC offset in seconds for the chosen timezone.
    fn tz_offset(&self, lt: &LocalTime) -> i32 {
        match self.tz {
            Tz::Fixed(off) => off,
            Tz::System => tz::offset_of_local(lt, tz::unix_now()),
        }
    }

    fn timer_cfg(&self) -> TimerCfg {
        TimerCfg {
            focus: self.cfg.pomodoro_focus_mins as f64 * 60.0,
            short: self.cfg.pomodoro_short_break_mins as f64 * 60.0,
            long: self.cfg.pomodoro_long_break_mins as f64 * 60.0,
            long_every: self.cfg.pomodoro_long_break_every,
            auto_next: self.cfg.pomodoro_auto_next,
        }
    }

    /// Once per second (also while hidden): timer, reminders, prayer times.
    fn tick_services(&mut self, lt: &LocalTime) {
        if lt.second == self.svc_sec {
            return;
        }
        self.svc_sec = lt.second;
        let now = self.now64();
        let tcfg = self.timer_cfg();
        if let Some(TimerEvent::Finished { phase, next, .. }) = self.timer.tick(now, &tcfg) {
            if phase == Phase::Focus {
                let day = tz::days_from_civil(lt.year as i32, lt.month as u32, lt.day as u32);
                self.state.stats.add_focus(day, self.cfg.pomodoro_focus_mins);
                self.state.save();
            }
            let (title, body) = match phase {
                Phase::Focus => (
                    "Focus session done".to_string(),
                    if next == Some(Phase::LongBreak) {
                        format!("Great work. Take a long break ({} min).", self.cfg.pomodoro_long_break_mins)
                    } else {
                        format!("Nice. Take a short break ({} min).", self.cfg.pomodoro_short_break_mins)
                    },
                ),
                Phase::ShortBreak | Phase::LongBreak => ("Break is over".to_string(), "Back to focus. You've got this.".to_string()),
                Phase::Countdown => ("Timer finished".to_string(), "Your countdown reached zero.".to_string()),
            };
            self.notify(NoticeKind::Timer, title, body);
        }
        let rc = ReminderCfg {
            stand: self.cfg.stand_reminder,
            stand_every_secs: self.cfg.stand_every_mins as f64 * 60.0,
            sleep: self.cfg.sleep_reminder,
            sleep_every_secs: self.cfg.sleep_every_mins as f64 * 60.0,
            late_from: self.cfg.sleep_from_hour,
            late_until: self.cfg.sleep_until_hour,
            water: self.cfg.water_reminder,
            water_every_secs: self.cfg.water_every_mins as f64 * 60.0,
        };
        if let Some(r) = self.reminders.tick(now, lt.hour, &rc) {
            let kind = match r.kind {
                ReminderKind::Stand => NoticeKind::Stand,
                ReminderKind::Sleep => NoticeKind::Sleep,
                ReminderKind::Water => NoticeKind::Water,
            };
            self.notify(kind, r.title.to_string(), r.body.to_string());
        }
        self.tick_prayer(lt);
    }

    fn tick_prayer(&mut self, lt: &LocalTime) {
        if !self.cfg.prayer_enabled {
            self.ramadan = false;
            return;
        }
        let off = self.tz_offset(lt) as f64 / 3600.0;
        let c = &self.cfg;
        let params = PrayerParams::new(c.latitude, c.longitude, off, &c.prayer_method, c.prayer_hanafi, c.prayer_adjust_mins);
        let id = c.prayer_names.eq_ignore_ascii_case("id");
        let (notify, before, city) = (c.prayer_notify, c.prayer_remind_before_mins, c.city.clone());
        let (dhuha, tahajud, fasting, sahur_before) = (c.sunnah_dhuha, c.sunnah_tahajud, c.sunnah_fasting, c.sahur_before_mins);
        let (y, m, d) = (lt.year as i32, lt.month as u32, lt.day as u32);
        let ramadan = hijri::is_ramadan(&c.ramadan_mode, y, m, d);
        self.ramadan = ramadan;
        let today = prayer::compute(y, m, d, &params);
        let day_key = tz::days_from_civil(y, m, d);
        let now_h = lt.hour as f64 + lt.minute as f64 / 60.0 + lt.second as f64 / 3600.0;
        if notify {
            for ev in self.prayer_n.check(day_key, &today, now_h, before) {
                let name = ev.prayer.name(id);
                let hm = prayer::fmt_hm(ev.time_h);
                let iftar = ramadan && ev.prayer == prayer::Prayer::Maghrib;
                let (title, body) = match ev.kind {
                    PrayerEventKind::Now if iftar => (
                        if id { "Waktunya berbuka puasa".to_string() } else { "Time to break your fast".to_string() },
                        format!("Maghrib {hm} · {city}"),
                    ),
                    PrayerEventKind::Now => (if id { format!("Waktu {name}") } else { format!("{name} time") }, format!("{hm} · {city}")),
                    PrayerEventKind::Before(mn) => (
                        if id { format!("{name} {mn} menit lagi") } else { format!("{name} in {mn} min") },
                        format!("{hm} · {city}"),
                    ),
                };
                self.notify(NoticeKind::Prayer, title, body);
            }
            // Extras: sahur, Dhuha, Tahajud, evening before Monday / Thursday fasting.
            if ramadan && self.prayer_n.once(day_key, 13, today.fajr - sahur_before as f64 / 60.0, now_h) {
                let t = if id { "Waktunya sahur" } else { "Time for suhoor" };
                self.notify(NoticeKind::Prayer, t.into(), format!("Subuh {} · {city}", prayer::fmt_hm(today.fajr)));
            }
            if dhuha && self.prayer_n.once(day_key, 10, prayer::dhuha_time(&today), now_h) {
                let t = if id { "Waktu sholat Dhuha" } else { "Time for Duha prayer" };
                self.notify(NoticeKind::Prayer, t.into(), city.clone());
            }
            if tahajud && self.prayer_n.once(day_key, 11, prayer::tahajud_time(&today), now_h) {
                let t = if id { "Sepertiga malam terakhir" } else { "Last third of the night" };
                let b = if id { "Waktu terbaik untuk Tahajud" } else { "A good time for Tahajud" };
                self.notify(NoticeKind::Prayer, t.into(), b.into());
            }
            if fasting && (lt.weekday == 0 || lt.weekday == 3) && self.prayer_n.once(day_key, 12, today.isha, now_h) {
                let day = match (lt.weekday, id) {
                    (0, true) => "Senin",
                    (0, false) => "Monday",
                    (_, true) => "Kamis",
                    (_, false) => "Thursday",
                };
                let t = if id { format!("Besok puasa sunnah {day}") } else { format!("Tomorrow: {day} fast") };
                let b = if id { "Jangan lupa niat dan sahur." } else { "Remember your intention and suhoor." };
                self.notify(NoticeKind::Prayer, t, b.into());
            }
        }
        let (ty, tm, td) = tz::civil_from_days(day_key + 1);
        let tomorrow = prayer::compute(ty, tm, td, &params);
        let (p, t, mins) = prayer::upcoming(&today, &tomorrow, now_h);
        let name = p.name(id);
        let pname = if ramadan && p == prayer::Prayer::Maghrib { if id { "Buka" } else { "Iftar" } } else { name };
        let left = mins.ceil() as i64;
        let short_left = if left >= 60 { format!("{}h{:02}", left / 60, left % 60) } else { format!("{left}m") };
        self.prayer_view = Some(PrayerView {
            short: format!("{pname} {}", prayer::fmt_hm(t)),
            full: format!("Next: {name} {} · in {}", prayer::fmt_hm(t), prayer::fmt_in(mins)),
            soon: mins <= 60.0,
            pill: format!("{pname} {short_left}"),
            mins: mins as f32,
        });
    }

    // ---- notifications, HUD ----

    /// Queues a notification: sound, peek, pet alert, bigger pill until read.
    fn notify(&mut self, kind: NoticeKind, title: String, body: String) {
        self.notify_ex(kind, title, body, true);
    }

    /// `sound = false` for mirrored Windows toasts (Windows already played its own sound).
    fn notify_ex(&mut self, kind: NoticeKind, title: String, body: String, sound: bool) {
        let now = self.now();
        let specific = match kind {
            NoticeKind::Timer => self.cfg.sound_timer.as_str(),
            NoticeKind::Stand | NoticeKind::Sleep | NoticeKind::Water => self.cfg.sound_reminder.as_str(),
            NoticeKind::Prayer => self.cfg.sound_prayer.as_str(),
            NoticeKind::Info => "",
        };
        let snd = self.cfg.sound_or_default(specific).to_string();
        if sound {
            audio::play_sound(&snd, self.cfg.notif_volume);
        }
        self.notices.push(Notice { kind, title: title.clone(), body });
        self.notice_seen = false;
        self.hud = Some((HudKind::Notice(kind, title), now + 4.5));
        self.update_notice_state();
    }

    fn dismiss_notice(&mut self) {
        self.notices.dismiss();
        self.notice_seen = false;
        self.update_notice_state();
    }

    fn update_notice_state(&mut self) {
        let now = self.now();
        self.pet.set_alert(!self.notices.is_empty(), now);
        self.update_bump();
        self.kick();
    }

    /// Peek size: full while a HUD shows, slightly bigger while a notification waits.
    fn update_bump(&mut self) {
        self.bump.target = if self.hud.is_some() {
            1.0
        } else if !self.notices.is_empty() {
            0.3
        } else {
            0.0
        };
    }

    fn show_volume(&mut self, now: f32) {
        self.hud = Some((HudKind::Volume, now + 1.6));
        if self.cfg.hide_windows_volume_osd {
            audio::hide_system_volume_osd();
            self.osd_left = 40;
            unsafe { SetTimer(self.hwnd, T_OSD, 40, None) };
        }
        self.update_bump();
        self.kick();
    }

    fn set_audio_timer(&mut self, ms: u32) {
        if self.audio_ms != ms {
            unsafe { SetTimer(self.hwnd, T_AUDIO, ms, None) };
            self.audio_ms = ms;
        }
    }

    /// Samples volume / mute / output peak. Fast while music plays or a HUD is up.
    fn on_audio(&mut self) {
        let now = self.now();
        let dt = (now - self.last_audio).clamp(0.001, 0.25);
        self.last_audio = now;
        let sample = self.audio.read();
        let mut peak = 0.0;
        if let Some(s) = sample {
            peak = s.peak;
            if self.audio.generation != self.vol_gen {
                self.vol_gen = self.audio.generation;
                self.vol_primed = false; // new output device: don't flash a HUD for its level
            }
            let changed = (s.volume - self.vol).abs() > 0.004 || s.muted != self.muted;
            if self.vol_primed && changed && self.visible && self.cfg.volume_hud {
                self.vol = s.volume;
                self.muted = s.muted;
                self.show_volume(now);
            }
            self.vol = s.volume;
            self.muted = s.muted;
            self.vol_primed = true;
        }
        self.rhythm.update(peak, dt);
        let playing = self.track.as_ref().map_or(false, |t| t.playing);
        let on = self.cfg.pet_follow_music && (self.rhythm.active() || (sample.is_none() && playing));
        if on != self.music_on {
            self.music_on = on;
            self.pet.set_music(on, now);
            self.kick();
        }
        let ms = if self.rhythm.active() || self.hud.is_some() {
            33
        } else if self.cfg.volume_hud {
            80
        } else {
            200
        };
        self.set_audio_timer(ms);
    }

    /// Mirrors Windows notifications from every app onto the island.
    fn on_toast(&mut self) {
        if !self.cfg.mirror_system_notifications {
            return;
        }
        // (app, title, body)
        let mut items: Vec<(String, String, String)> = Vec::new();
        if self.wpn.as_ref().map_or(false, |w| w.failed) {
            log_line("notification database unreadable, falling back to the window watcher");
            self.wpn = None;
        }
        if let Some(w) = self.wpn.as_mut() {
            for (app, texts) in w.poll() {
                let title = texts[0].clone();
                items.push((app, title, texts[1..].join(" ")));
            }
        } else {
            let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
            for texts in self.toast.scan(sw, self.cfg.mirror_debug) {
                // The window shows: app name, title, body lines.
                let app = texts[0].clone();
                let (title, body) = if texts.len() == 1 { (app.clone(), String::new()) } else { (texts[1].clone(), texts[2..].join(" ")) };
                items.push((app, title, body));
            }
        }
        for (app, title, body) in items {
            if !self.recent_apps.iter().any(|a| a.eq_ignore_ascii_case(&app)) {
                self.recent_apps.insert(0, app.clone());
                self.recent_apps.truncate(8);
            }
            if self.cfg.muted_apps.iter().any(|m| m.eq_ignore_ascii_case(&app)) {
                continue;
            }
            let body = if body.is_empty() { app } else { format!("{body} · {app}") };
            self.notify_ex(NoticeKind::Info, title, body, false);
        }
    }

    /// Battery check (every 3 s): plug-in / unplug / low peek.
    fn on_power(&mut self) {
        let Some(ps) = audio::power_status() else { return };
        self.power = ps;
        if let Some(ev) = self.bat_watch.update(ps, self.cfg.battery_low_percent) {
            if !self.cfg.battery_peek {
                return;
            }
            let now = self.now();
            self.hud = Some((HudKind::Battery, now + 3.8));
            if matches!(ev, BatteryEvent::Low(_)) {
                let snd = self.cfg.sound_or_default(&self.cfg.sound_battery).to_string();
                audio::play_sound(&snd, self.cfg.notif_volume);
            }
            self.update_bump();
            self.kick();
        }
    }

    // ---- pages, icons, dock ----

    /// Loads a few missing shell icons per frame (pinned, shelf, running).
    fn ensure_icons(&mut self) {
        let mut want: Vec<String> = self.cfg.pinned.clone();
        want.extend(self.state.shelf.iter().cloned());
        want.extend(self.running.iter().map(|r| r.exe.clone()));
        let mut loaded = 0;
        for p in want {
            if loaded >= 3 {
                break;
            }
            if self.icons.contains_key(&p) || self.icon_tried.contains(&p) {
                continue;
            }
            self.icon_tried.insert(p.clone());
            if let Some(pm) = sys::icon_pixmap(&p) {
                self.icons.insert(p, pm);
            }
            loaded += 1;
        }
    }

    /// Files dropped on the island: apps pin to the Dock, everything else goes on the Shelf.
    fn on_drop(&mut self, h: usize) {
        let paths = sys::drop_paths(h);
        let (mut pinned, mut shelved) = (0, 0);
        for p in paths {
            let lower = p.to_ascii_lowercase();
            let is_app = [".exe", ".lnk", ".url", ".bat", ".cmd", ".appref-ms"].iter().any(|e| lower.ends_with(e));
            if is_app {
                if self.cfg.pinned.len() < 8 && !self.cfg.pinned.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                    self.cfg.pinned.push(p);
                    pinned += 1;
                }
            } else if self.state.add_shelf(&p) {
                shelved += 1;
            }
        }
        let now = self.now();
        if pinned > 0 {
            self.save_cfg();
            self.set_page(2);
            self.peek(HudKind::Notice(NoticeKind::Info, "Pinned to Dock".into()), 2.5);
        } else if shelved > 0 {
            self.state.save();
            self.set_page(3);
            self.peek(HudKind::Notice(NoticeKind::Info, "Added to Shelf".into()), 2.5);
        }
        self.drag_over = false;
        self.spring.target = 1.0;
        let _ = now;
        unsafe {
            SetTimer(self.hwnd, T_COLLAPSE, 3500, None);
        }
        self.kick();
    }

    fn on_hotkey(&mut self) {
        if self.spring.target > 0.5 {
            self.spring.target = 0.0;
        } else {
            self.spring.target = 1.0;
            unsafe {
                SetTimer(self.hwnd, T_COLLAPSE, 7000, None);
            }
        }
        self.kick();
    }

    fn setup_hotkey(&mut self) {
        sys::unregister_hotkey(self.hwnd);
        if self.cfg.hotkey.trim().is_empty() {
            return;
        }
        match hotkey::parse(&self.cfg.hotkey) {
            Some((m, vk)) => {
                if !sys::register_hotkey(self.hwnd, m, vk) {
                    log_line(&format!("hotkey {} is taken by another app", self.cfg.hotkey));
                }
            }
            None => log_line(&format!("invalid hotkey in config: {}", self.cfg.hotkey)),
        }
    }

    fn on_clipboard(&mut self) {
        if !self.cfg.clipboard_peek {
            return;
        }
        if let Some(t) = sys::read_clipboard_text(self.hwnd) {
            if t != self.clip_last {
                self.clip_last = t.clone();
                let one: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
                self.peek(HudKind::Clip(one.chars().take(60).collect()), 2.2);
            }
        }
    }

    /// Shows a peek for `secs` seconds.
    fn peek(&mut self, kind: HudKind, secs: f32) {
        let now = self.now();
        self.hud = Some((kind, now + secs));
        self.update_bump();
        self.kick();
    }

    /// App names for the "muted apps" menu: recently seen first, then muted ones.
    fn app_list(&self) -> Vec<String> {
        let mut v = self.recent_apps.clone();
        for m in &self.cfg.muted_apps {
            if !v.iter().any(|a| a.eq_ignore_ascii_case(m)) {
                v.push(m.clone());
            }
        }
        v.truncate(8);
        v
    }

    fn cursor_over_island(&self, sx: i32, sy: i32) -> bool {
        let (w, h) = render::pill_size(&self.cfg, self.bump.x, self.spring.x, self.lw_sp.x * 100.0, self.lh_sp.x * 100.0);
        let cw = self.cfg.width_expanded + 2.0 * PAD;
        let x0 = self.pos.0 as f32 + (cw - w) / 2.0 * self.scale;
        let (x1, y1) = (x0 + w * self.scale, self.pos.1 as f32 + h * self.scale + 6.0);
        let (fx, fy) = (sx as f32, sy as f32);
        fx >= x0 - 6.0 && fx <= x1 + 6.0 && fy >= self.pos.1 as f32 - 6.0 && fy <= y1
    }

    /// 5 Hz housekeeping: fullscreen, lock keys, camera/mic, network, running apps, drag-over.
    fn on_sys(&mut self) {
        if self.lyrics.poll() {
            self.lyric_idx = None;
            self.kick();
        }
        self.sys_n = self.sys_n.wrapping_add(1);
        let n = self.sys_n;
        // Fullscreen app in front: hide until it ends.
        if n % 5 == 0 {
            let want = self.cfg.fullscreen_autohide && sys::fullscreen_busy();
            if want != self.auto_hidden {
                self.auto_hidden = want;
                if self.visible {
                    unsafe {
                        let _ = ShowWindow(self.hwnd, if want { SW_HIDE } else { SW_SHOWNOACTIVATE });
                    }
                }
                self.kick();
            }
        }
        if self.auto_hidden || !self.visible {
            return;
        }
        if self.cfg.lock_keys_peek {
            let (caps, num) = sys::lock_keys();
            if self.keys_primed {
                if caps != self.last_keys.0 {
                    self.peek(HudKind::Key("Caps Lock", caps), 1.6);
                } else if num != self.last_keys.1 {
                    self.peek(HudKind::Key("Num Lock", num), 1.6);
                }
            }
            self.last_keys = (caps, num);
            self.keys_primed = true;
        }
        if self.cfg.privacy_indicator && n % 10 == 0 {
            let (m, c) = (privacy::active_app("microphone"), privacy::active_app("webcam"));
            let cam_started = c.is_some() && self.cam.is_none();
            let mic_started = m.is_some() && self.mic.is_none();
            if cam_started {
                self.peek(HudKind::Privacy(c.clone().unwrap_or_default(), true), 2.5);
            } else if mic_started {
                self.peek(HudKind::Privacy(m.clone().unwrap_or_default(), false), 2.5);
            }
            if m != self.mic || c != self.cam {
                self.mic = m;
                self.cam = c;
                self.kick();
            }
        } else if !self.cfg.privacy_indicator && (self.mic.is_some() || self.cam.is_some()) {
            self.mic = None;
            self.cam = None;
            self.kick();
        }
        if self.cfg.network_peek && n % 15 == 7 {
            if let Some(on) = self.net.online() {
                if let Some(prev) = self.net_online {
                    if prev != on {
                        self.peek(HudKind::Net(on), 2.5);
                    }
                }
                self.net_online = Some(on);
            }
        }
        if self.spring.x > 0.5 && self.page == 2 && n % 8 == 0 {
            self.running = sys::running_apps(self.hwnd);
            self.kick();
        }
        // A file is being dragged (button held, not on our own window) over the island: open the drop zone.
        let down = sys::lbutton_down();
        if down && self.press.is_none() {
            if let Some((cx, cy)) = sys::cursor_pos() {
                if self.cursor_over_island(cx, cy) {
                    if !self.drag_over {
                        self.drag_over = true;
                        self.spring.target = 1.0;
                        unsafe {
                            let _ = KillTimer(self.hwnd, T_COLLAPSE);
                        }
                    }
                    self.kick();
                } else if self.drag_over {
                    self.drag_over = false;
                    unsafe {
                        SetTimer(self.hwnd, T_COLLAPSE, 800, None);
                    }
                    self.kick();
                }
            }
        } else if self.drag_over && !down {
            // Released without a drop (or the drop is being processed).
            self.drag_over = false;
            unsafe {
                SetTimer(self.hwnd, T_COLLAPSE, 1500, None);
            }
            self.kick();
        }
    }

    // ---- input ----

    fn pet_hit(&self, lx: f32, ly: f32) -> bool {
        if !self.cfg.show_pet {
            return false;
        }
        let (cx, cy, r) = if self.spring.x > 0.5 {
            render::pet_spot_expanded(&self.cfg)
        } else {
            render::pet_spot_collapsed(&self.cfg, self.bump.x, self.spring.x, self.lw_sp.x * 100.0, self.lh_sp.x * 100.0)
        };
        dist(lx, ly, cx, cy) <= r + 6.0
    }

    fn on_mouse_move(&mut self, x: i32, y: i32) {
        let now = self.now();
        if !self.hovering {
            self.hovering = true;
            unsafe {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut tme);
                let _ = KillTimer(self.hwnd, T_COLLAPSE);
                SetTimer(self.hwnd, T_HOVER, self.cfg.hover_delay_ms.max(10), None);
            }
        }
        // Horizontal drag = swipe between pages.
        if let Some((px, py, moved)) = self.press {
            let dx = (x - px) as f32 / self.scale;
            let moved = moved || dx.abs() > 8.0;
            self.press = Some((px, py, moved));
            if moved && self.spring.x > 0.8 && self.notices.is_empty() {
                self.swiping = true;
                self.page_sp.x = (self.page as f32 - dx / self.cfg.width_expanded).clamp(-0.25, PAGES as f32 - 0.75);
                self.kick();
            }
        }
        let over = self.pet_hit(x as f32 / self.scale, y as f32 / self.scale);
        if over != self.pet_over {
            self.pet_over = over;
            if over { self.pet.hover(now) } else { self.pet.leave(now) }
            self.kick();
        }
    }

    fn on_mouse_leave(&mut self) {
        let now = self.now();
        self.hovering = false;
        if self.pet_over {
            self.pet_over = false;
            self.pet.leave(now);
        }
        unsafe {
            let _ = KillTimer(self.hwnd, T_HOVER);
            SetTimer(self.hwnd, T_COLLAPSE, self.cfg.collapse_delay_ms.max(10), None);
        }
        self.kick();
    }

    fn on_down(&mut self, x: i32, y: i32) {
        self.press = Some((x, y, false));
        unsafe {
            SetCapture(self.hwnd);
        }
    }

    /// Button released: finish a swipe, or treat it as a click.
    fn on_up(&mut self, x: i32, y: i32) {
        unsafe {
            let _ = ReleaseCapture();
        }
        let Some((px, _, moved)) = self.press.take() else {
            self.on_click(x, y);
            return;
        };
        if moved && self.swiping {
            let dx = (x - px) as f32 / self.scale;
            let mut p = self.page as i32;
            if dx < -45.0 {
                p += 1;
            } else if dx > 45.0 {
                p -= 1;
            }
            self.swiping = false;
            self.set_page(p.clamp(0, PAGES as i32 - 1) as usize);
            return;
        }
        self.swiping = false;
        self.on_click(x, y);
    }

    fn set_page(&mut self, p: usize) {
        self.page = p.min(PAGES - 1);
        self.page_sp.target = self.page as f32;
        if self.page == 2 {
            self.running = sys::running_apps(self.hwnd);
        }
        self.kick();
    }

    /// Wheel / touchpad scroll flips pages while expanded.
    fn on_wheel(&mut self, delta: i16) {
        let now = self.now();
        if self.spring.x < 0.8 || !self.notices.is_empty() {
            return;
        }
        if now - self.wheel_at > 0.6 {
            self.wheel_acc = 0.0;
        }
        self.wheel_acc += delta as f32;
        self.wheel_at = now;
        if self.wheel_acc.abs() >= 80.0 {
            let dir = if self.wheel_acc > 0.0 { 1i32 } else { -1 };
            self.wheel_acc = 0.0;
            self.wheel_at = now + 0.35; // cooldown so one swipe flips one page
            self.set_page((self.page as i32 + dir).clamp(0, PAGES as i32 - 1) as usize);
        }
    }

    fn on_click(&mut self, x: i32, y: i32) {
        let (lx, ly) = (x as f32 / self.scale, y as f32 / self.scale);
        let now = self.now();
        if self.pet_hit(lx, ly) {
            self.pet.click(now);
            self.kick();
            return;
        }
        if self.spring.x <= 0.8 {
            self.spring.target = 1.0;
            self.kick();
            return;
        }
        if !self.notices.is_empty() {
            self.dismiss_notice();
            return;
        }
        if let Some(i) = render::dots_hit(&self.cfg, lx, ly) {
            self.set_page(i);
            return;
        }
        if (self.page_sp.x - self.page as f32).abs() > 0.25 {
            return; // mid-slide
        }
        match self.page {
            0 => {
                if self.timer.active() {
                    let (x0, y0, x1, y1) = render::timer_chip_rect(&self.cfg);
                    if lx >= x0 && lx <= x1 && ly >= y0 && ly <= y1 {
                        let n = self.now64();
                        self.timer.toggle(n);
                        self.kick();
                        return;
                    }
                }
                if self.track.is_some() {
                    let (pv, pl, nx) = render::control_centers(&self.cfg);
                    if dist(lx, ly, pv.0, pv.1) <= 20.0 {
                        media::prev(&self.shared);
                    } else if dist(lx, ly, pl.0, pl.1) <= 20.0 {
                        media::play_pause(&self.shared);
                    } else if dist(lx, ly, nx.0, nx.1) <= 20.0 {
                        media::next(&self.shared);
                    }
                }
            }
            1 => {
                let n = self.now64();
                match render::tools_hit(lx, ly) {
                    Some(0) => {
                        let c = self.timer_cfg();
                        self.timer.start_pomodoro(n, &c);
                    }
                    Some(1) => self.timer.toggle(n),
                    Some(2) => self.timer.stop(),
                    _ => return,
                }
                self.kick();
            }
            2 => {
                if let Some((row, i)) = render::dock_hit(lx, ly) {
                    if row == 0 {
                        if let Some(p) = self.cfg.pinned.get(i).cloned() {
                            let name = base_name(&p, true).to_lowercase();
                            match self.running.iter().find(|r| base_name(&r.exe, true).to_lowercase() == name) {
                                Some(r) => sys::activate(r.hwnd),
                                None => sys::launch(&p),
                            }
                        }
                    } else if let Some(r) = self.running.get(i) {
                        sys::activate(r.hwnd);
                    }
                }
            }
            _ => {
                if let Some(i) = render::shelf_hit(lx, ly) {
                    if let Some(p) = self.state.shelf.get(i) {
                        sys::launch(p);
                    }
                }
            }
        }
    }

    /// Right click: remove a pinned app or a shelf item.
    fn on_rclick(&mut self, x: i32, y: i32) {
        if self.spring.x <= 0.8 || (self.page_sp.x - self.page as f32).abs() > 0.25 {
            return;
        }
        let (lx, ly) = (x as f32 / self.scale, y as f32 / self.scale);
        match self.page {
            2 => {
                if let Some((0, i)) = render::dock_hit(lx, ly) {
                    if i < self.cfg.pinned.len() {
                        self.cfg.pinned.remove(i);
                        self.save_cfg();
                    }
                }
            }
            3 => {
                if let Some(i) = render::shelf_hit(lx, ly) {
                    if i < self.state.shelf.len() {
                        self.state.shelf.remove(i);
                        self.state.save();
                        self.kick();
                    }
                }
            }
            _ => {}
        }
    }

    fn on_timer(&mut self, id: usize) {
        match id {
            T_FRAME => self.frame(),
            T_HOVER => {
                unsafe { let _ = KillTimer(self.hwnd, T_HOVER); }
                if self.hovering {
                    self.spring.target = 1.0;
                    self.kick();
                }
            }
            T_COLLAPSE => {
                unsafe { let _ = KillTimer(self.hwnd, T_COLLAPSE); }
                if !self.hovering {
                    self.spring.target = 0.0;
                    // A notice that was shown on the expanded page counts as read.
                    if self.notice_seen {
                        self.notices.dismiss();
                        self.notice_seen = false;
                        self.update_notice_state();
                    }
                    self.kick();
                }
            }
            T_CFG => {
                self.check_config();
                unsafe {
                    // Stay above other topmost windows.
                    let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            T_AUDIO => self.on_audio(),
            T_POWER => self.on_power(),
            T_TOAST => self.on_toast(),
            T_SYS => self.on_sys(),
            T_OSD => {
                audio::hide_system_volume_osd();
                self.osd_left = self.osd_left.saturating_sub(1);
                if self.osd_left == 0 {
                    unsafe { let _ = KillTimer(self.hwnd, T_OSD); }
                }
            }
            _ => {}
        }
    }

    /// Called when SMTC state changed.
    fn on_media(&mut self) {
        let new = {
            let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.track.clone()
        };
        let changed = match (&self.track, &new) {
            (Some(a), Some(b)) => !a.same_track(b),
            (None, Some(_)) => true,
            _ => false,
        };
        if changed {
            self.art = new.as_ref().and_then(|t| t.art.as_ref()).and_then(|rgba| art_pixmap(rgba));
            // Peek: briefly expand on a new track while playing.
            if new.as_ref().map_or(false, |t| t.playing) && !self.hovering {
                self.spring.target = 1.0;
                unsafe { SetTimer(self.hwnd, T_COLLAPSE, 2600, None) };
            }
        }
        if changed || (self.track.is_none() && new.is_some()) {
            self.request_lyrics(new.as_ref());
        }
        self.track = new;
        self.kick();
    }

    /// Starts the lyrics download for a track (or clears them).
    fn request_lyrics(&mut self, t: Option<&island_core::track::TrackInfo>) {
        match t {
            Some(t) if self.cfg.lyrics && !t.title.is_empty() => {
                self.lyrics.request(&t.artist, &t.title, &t.album, t.duration, self.cfg.lyrics_sources.clone());
            }
            _ => self.lyrics.clear(),
        }
        self.lyric_idx = None;
    }

    /// Picks the lyric line for the current playback position.
    fn update_lyric(&mut self) {
        let idx = if self.cfg.lyrics && !self.lyrics.lines.is_empty() {
            let off = self.cfg.lyrics_offset_ms as f64 / 1000.0;
            self.track.as_ref().and_then(|t| lrc::current(&self.lyrics.lines, (t.position_now() + off) as f32))
        } else {
            None
        };
        if idx != self.lyric_idx {
            self.lyric_idx = idx;
            self.lyric_at = self.now();
            self.dirty = true;
        }
        // Size the collapsed pill to the line being sung.
        let playing = self.track.as_ref().map_or(false, |t| t.playing);
        let grow = self.cfg.lyrics && self.cfg.lyrics_in_pill && self.cfg.lyrics_grow && playing && !self.lyrics.lines.is_empty();
        if grow {
            self.lh_sp.target = self.cfg.lyrics_grow_height / 100.0;
            let line = self.lyric_idx.and_then(|i| self.lyrics.lines.get(i)).map(|l| l.text.as_str()).filter(|t| !t.is_empty());
            if let Some(text) = line {
                let size = render::lyric_pill_size(&self.cfg);
                let tw = render::measure_text(&self.fonts, false, text, size, self.scale);
                let (wc, max) = (self.cfg.width_collapsed, self.cfg.width_expanded - 60.0);
                // Room for the pet on the left and the dots / equalizer on the right.
                let total = (tw + 112.0).clamp(wc, max.max(wc));
                self.lw_sp.target = (total - wc) / 100.0;
            }
        } else {
            self.lw_sp.target = 0.0;
            self.lh_sp.target = 0.0;
        }
    }

    // ---- config / tray ----

    fn check_config(&mut self) {
        let m = std::fs::metadata(config::config_path()).and_then(|m| m.modified()).ok();
        if m != self.cfg_mtime {
            self.cfg_mtime = m;
            let old = (self.cfg.width_expanded, self.cfg.height_expanded, self.cfg.top_offset);
            self.cfg = config::load();
            self.apply_cfg(old);
        }
    }

    fn apply_cfg(&mut self, old: (f32, f32, f32)) {
        self.cfg_changed();
        if old != (self.cfg.width_expanded, self.cfg.height_expanded, self.cfg.top_offset) {
            if let Err(e) = self.relayout() {
                log_line(&format!("relayout failed: {e}"));
            }
        }
        self.kick();
    }

    /// Re-derives everything that depends on config values.
    fn cfg_changed(&mut self) {
        self.pet.kind = PetKind::from_name(&self.cfg.pet);
        self.pet.sleep_after = self.cfg.sleep_after_secs;
        self.tz = tz::parse_tz(&self.cfg.timezone).unwrap_or(Tz::System);
        if !self.cfg.pet_follow_music && self.music_on {
            self.music_on = false;
            let now = self.now();
            self.pet.set_music(false, now);
        }
        if !self.cfg.prayer_enabled {
            self.prayer_view = None;
        }
        self.svc_sec = 255; // refresh clock-dependent services immediately
        self.setup_hotkey();
    }

    fn save_cfg(&mut self) {
        if let Err(e) = self.cfg.save() {
            log_line(&format!("config save failed: {e}"));
        }
        self.cfg_mtime = std::fs::metadata(config::config_path()).and_then(|m| m.modified()).ok();
        self.cfg_changed();
        self.kick();
    }

    fn menu_state(&self) -> MenuState {
        MenuState {
            visible: self.visible,
            pet: self.pet.kind,
            pet_color: self.cfg.pet_color.clone(),
            accent: self.cfg.accent.clone(),
            autostart: self.autostart.is_enabled().unwrap_or(false),
            timer_active: self.timer.active(),
            timer_running: self.timer.running(),
            stand: self.cfg.stand_reminder,
            sleep: self.cfg.sleep_reminder,
            prayer: self.cfg.prayer_enabled,
            hanafi: self.cfg.prayer_hanafi,
            city: self.cfg.city.clone(),
            method: self.cfg.prayer_method.clone(),
            tz: self.cfg.timezone.clone(),
            sound: self.cfg.notif_sound.clone(),
            volume_hud: self.cfg.volume_hud,
            hide_osd: self.cfg.hide_windows_volume_osd,
            battery_peek: self.cfg.battery_peek,
            dance: self.cfg.pet_follow_music,
            mirror: self.cfg.mirror_system_notifications,
            lyrics: self.cfg.lyrics,
            lyrics_pill: self.cfg.lyrics_in_pill,
            lyrics_grow: self.cfg.lyrics_grow,
            style_black: self.cfg.style.eq_ignore_ascii_case("black"),
            fs_hide: self.cfg.fullscreen_autohide,
            privacy: self.cfg.privacy_indicator,
            clip: self.cfg.clipboard_peek,
            lock: self.cfg.lock_keys_peek,
            net: self.cfg.network_peek,
            water: self.cfg.water_reminder,
            dhuha: self.cfg.sunnah_dhuha,
            tahajud: self.cfg.sunnah_tahajud,
            fasting: self.cfg.sunnah_fasting,
            ramadan: self.cfg.ramadan_mode.clone(),
            apps: self.app_list().into_iter().map(|a| { let m = self.cfg.muted_apps.iter().any(|x| x.eq_ignore_ascii_case(&a)); (a, m) }).collect(),
        }
    }

    fn handle_cmd(&mut self, cmd: u32) {
        match cmd {
            tray::CMD_TOGGLE => self.toggle_visible(),
            c if (tray::CMD_PET..tray::CMD_PET + 3).contains(&c) => {
                self.cfg.pet = PetKind::ALL[(c - tray::CMD_PET) as usize].name().into();
                self.save_cfg();
            }
            c if (tray::CMD_PET_COLOR..tray::CMD_PET_COLOR + 6).contains(&c) => {
                self.cfg.pet_color = PET_COLORS[(c - tray::CMD_PET_COLOR) as usize].1.into();
                self.save_cfg();
            }
            c if (tray::CMD_ACCENT..tray::CMD_ACCENT + 6).contains(&c) => {
                self.cfg.accent = ACCENTS[(c - tray::CMD_ACCENT) as usize].1.into();
                self.save_cfg();
            }
            tray::CMD_AUTOSTART => {
                if let Err(e) = self.autostart.toggle() {
                    log_line(&format!("autostart toggle failed: {e}"));
                }
            }
            tray::CMD_POMO => {
                let (n, c) = (self.now64(), self.timer_cfg());
                self.timer.start_pomodoro(n, &c);
                self.kick();
            }
            tray::CMD_TIMER_PAUSE => {
                let n = self.now64();
                self.timer.toggle(n);
                self.kick();
            }
            tray::CMD_TIMER_STOP => {
                self.timer.stop();
                self.kick();
            }
            c if (tray::CMD_QUICK..tray::CMD_QUICK + QUICK_TIMERS.len() as u32).contains(&c) => {
                let mins = QUICK_TIMERS[(c - tray::CMD_QUICK) as usize];
                let n = self.now64();
                self.timer.start_countdown(mins as f64 * 60.0, n);
                self.kick();
            }
            tray::CMD_STAND => {
                self.cfg.stand_reminder = !self.cfg.stand_reminder;
                self.save_cfg();
            }
            tray::CMD_SLEEP => {
                self.cfg.sleep_reminder = !self.cfg.sleep_reminder;
                self.save_cfg();
            }
            tray::CMD_PRAYER => {
                self.cfg.prayer_enabled = !self.cfg.prayer_enabled;
                self.save_cfg();
            }
            tray::CMD_HANAFI => {
                self.cfg.prayer_hanafi = !self.cfg.prayer_hanafi;
                self.save_cfg();
            }
            c if (tray::CMD_CITY..tray::CMD_CITY + CITIES.len() as u32).contains(&c) => {
                let (name, lat, lon) = CITIES[(c - tray::CMD_CITY) as usize];
                self.cfg.city = name.into();
                self.cfg.latitude = lat;
                self.cfg.longitude = lon;
                self.save_cfg();
            }
            c if (tray::CMD_METHOD..tray::CMD_METHOD + METHODS.len() as u32).contains(&c) => {
                self.cfg.prayer_method = METHODS[(c - tray::CMD_METHOD) as usize].0.into();
                self.save_cfg();
            }
            c if (tray::CMD_TZ..tray::CMD_TZ + TIMEZONES.len() as u32).contains(&c) => {
                self.cfg.timezone = TIMEZONES[(c - tray::CMD_TZ) as usize].1.into();
                self.save_cfg();
            }
            c if (tray::CMD_SOUND..tray::CMD_SOUND + PRESETS.len() as u32).contains(&c) => {
                self.cfg.notif_sound = PRESETS[(c - tray::CMD_SOUND) as usize].0.into();
                self.save_cfg();
                audio::play_sound(&self.cfg.notif_sound, self.cfg.notif_volume); // preview
            }
            tray::CMD_TEST => self.notify(NoticeKind::Info, "Test notification".into(), "This is how a notification looks and sounds. Click to dismiss it.".into()),
            tray::CMD_VOLHUD => {
                self.cfg.volume_hud = !self.cfg.volume_hud;
                self.save_cfg();
            }
            tray::CMD_HIDE_OSD => {
                self.cfg.hide_windows_volume_osd = !self.cfg.hide_windows_volume_osd;
                self.save_cfg();
            }
            tray::CMD_BATPEEK => {
                self.cfg.battery_peek = !self.cfg.battery_peek;
                self.save_cfg();
            }
            tray::CMD_LYRICS => {
                self.cfg.lyrics = !self.cfg.lyrics;
                self.save_cfg();
                let t = self.track.clone();
                self.lyrics.clear();
                self.request_lyrics(t.as_ref());
            }
            tray::CMD_LYRICS_GROW => {
                self.cfg.lyrics_grow = !self.cfg.lyrics_grow;
                self.save_cfg();
            }
            tray::CMD_LYRICS_PILL => {
                self.cfg.lyrics_in_pill = !self.cfg.lyrics_in_pill;
                self.save_cfg();
            }
            tray::CMD_STYLE => {
                let black = self.cfg.style.eq_ignore_ascii_case("black");
                self.cfg.style = if black { "glass".into() } else { "black".into() };
                self.save_cfg();
            }
            tray::CMD_FSHIDE => {
                self.cfg.fullscreen_autohide = !self.cfg.fullscreen_autohide;
                self.save_cfg();
            }
            tray::CMD_PRIV => {
                self.cfg.privacy_indicator = !self.cfg.privacy_indicator;
                self.save_cfg();
            }
            tray::CMD_CLIP => {
                self.cfg.clipboard_peek = !self.cfg.clipboard_peek;
                self.save_cfg();
            }
            tray::CMD_LOCK => {
                self.cfg.lock_keys_peek = !self.cfg.lock_keys_peek;
                self.save_cfg();
            }
            tray::CMD_NET => {
                self.cfg.network_peek = !self.cfg.network_peek;
                self.save_cfg();
            }
            tray::CMD_WATER => {
                self.cfg.water_reminder = !self.cfg.water_reminder;
                self.save_cfg();
            }
            tray::CMD_DHUHA => {
                self.cfg.sunnah_dhuha = !self.cfg.sunnah_dhuha;
                self.save_cfg();
            }
            tray::CMD_TAHAJUD => {
                self.cfg.sunnah_tahajud = !self.cfg.sunnah_tahajud;
                self.save_cfg();
            }
            tray::CMD_FASTING => {
                self.cfg.sunnah_fasting = !self.cfg.sunnah_fasting;
                self.save_cfg();
            }
            tray::CMD_RAMADAN => {
                self.cfg.ramadan_mode = match self.cfg.ramadan_mode.to_ascii_lowercase().as_str() {
                    "auto" => "on",
                    "on" => "off",
                    _ => "auto",
                }
                .into();
                self.save_cfg();
            }
            tray::CMD_NOTE_ADD => {
                let added = sys::read_clipboard_text(self.hwnd).map_or(false, |t| self.state.add_note(&t));
                if added {
                    self.state.save();
                }
                let msg = if added { "Note saved from clipboard" } else { "Clipboard has no text" };
                self.peek(HudKind::Notice(NoticeKind::Info, msg.into()), 2.5);
            }
            tray::CMD_NOTE_CLEAR => {
                self.state.notes.clear();
                self.state.save();
                self.kick();
            }
            tray::CMD_SHELF_CLEAR => {
                self.state.shelf.clear();
                self.state.save();
                self.kick();
            }
            tray::CMD_PINS_CLEAR => {
                self.cfg.pinned.clear();
                self.save_cfg();
            }
            c if (tray::CMD_APP_MUTE..tray::CMD_APP_MUTE + 8).contains(&c) => {
                if let Some(app) = self.app_list().get((c - tray::CMD_APP_MUTE) as usize).cloned() {
                    if let Some(pos) = self.cfg.muted_apps.iter().position(|m| m.eq_ignore_ascii_case(&app)) {
                        self.cfg.muted_apps.remove(pos);
                    } else {
                        self.cfg.muted_apps.push(app);
                    }
                    self.save_cfg();
                }
            }
            tray::CMD_MIRROR => {
                self.cfg.mirror_system_notifications = !self.cfg.mirror_system_notifications;
                self.save_cfg();
            }
            tray::CMD_DANCE => {
                self.cfg.pet_follow_music = !self.cfg.pet_follow_music;
                self.save_cfg();
            }
            tray::CMD_CONFIG => unsafe {
                let path = tray::wide(&config::config_path().display().to_string());
                ShellExecuteW(HWND::default(), w!("open"), PCWSTR(path.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
            },
            tray::CMD_EXIT => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            _ => {}
        }
    }

    fn toggle_visible(&mut self) {
        self.visible = !self.visible;
        unsafe {
            let show = self.visible && !self.auto_hidden;
            let _ = ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        self.kick();
    }
}

/// Data for the Dock / Shelf / Tools pages (borrows only the fields it needs, so drawing can still borrow the pixmaps mutably).
fn build_pages<'a>(icons: &'a HashMap<String, Pixmap>, cfg: &Config, state: &State, running: &[sys::RunApp], expanded: f32, lt: &LocalTime) -> PageData<'a> {
    let mut pd = PageData { icons, pinned: Vec::new(), running: Vec::new(), shelf: Vec::new(), stats: String::new(), note: state.notes.first().cloned() };
    if expanded < 0.02 {
        return pd;
    }
    let run_names: Vec<String> = running.iter().map(|r| base_name(&r.exe, true).to_lowercase()).collect();
    pd.pinned = cfg
        .pinned
        .iter()
        .map(|p| DockCell { label: base_name(p, true), icon: Some(p.clone()), active: run_names.contains(&base_name(p, true).to_lowercase()) })
        .collect();
    pd.running = running.iter().map(|r| DockCell { label: r.title.clone(), icon: Some(r.exe.clone()), active: false }).collect();
    pd.shelf = state.shelf.iter().map(|p| DockCell { label: base_name(p, false), icon: Some(p.clone()), active: false }).collect();
    let day = tz::days_from_civil(lt.year as i32, lt.month as u32, lt.day as u32);
    let (n, mins) = state.stats.today(day);
    pd.stats = format!("Today: {n} focus session{} · {mins} min · streak {}", if n == 1 { "" } else { "s" }, state.stats.streak(day));
    pd
}

/// File name of a path: with extension (`stem = false`) or without.
fn base_name(p: &str, stem: bool) -> String {
    let path = std::path::Path::new(p);
    let n = if stem { path.file_stem() } else { path.file_name() };
    n.and_then(|s| s.to_str()).unwrap_or(p).to_string()
}

/// Converts straight RGBA bytes (128x128) into a premultiplied pixmap.
fn art_pixmap(rgba: &[u8]) -> Option<Pixmap> {
    if rgba.len() != 128 * 128 * 4 {
        return None;
    }
    let mut pm = Pixmap::new(128, 128)?;
    for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
        let a = s[3] as u32;
        d[0] = (s[0] as u32 * a / 255) as u8;
        d[1] = (s[1] as u32 * a / 255) as u8;
        d[2] = (s[2] as u32 * a / 255) as u8;
        d[3] = s[3];
    }
    Some(pm)
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
        match msg {
            WM_TIMER => (*ptr).on_timer(wp.0),
            WM_MOUSEMOVE => (*ptr).on_mouse_move(x, y),
            WM_MOUSELEAVE_ => (*ptr).on_mouse_leave(),
            WM_LBUTTONDOWN_ => (*ptr).on_down(x, y),
            WM_LBUTTONUP => (*ptr).on_up(x, y),
            WM_RBUTTONUP_ => (*ptr).on_rclick(x, y),
            WM_MOUSEWHEEL_ => (*ptr).on_wheel(-(((wp.0 >> 16) & 0xFFFF) as u16 as i16)),
            WM_MOUSEHWHEEL_ => (*ptr).on_wheel(((wp.0 >> 16) & 0xFFFF) as u16 as i16),
            WM_DROPFILES_ => (*ptr).on_drop(wp.0),
            WM_HOTKEY_ => (*ptr).on_hotkey(),
            WM_CLIPBOARD_ => (*ptr).on_clipboard(),
            WM_MEDIA => (*ptr).on_media(),
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                if let Err(e) = (*ptr).relayout() {
                    log_line(&format!("relayout failed: {e}"));
                }
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            tray::WM_TRAY => {
                let ev = (lp.0 & 0xFFFF) as u32;
                if ev == WM_RBUTTONUP {
                    // Re-borrow around the blocking menu: it pumps messages into this proc.
                    let st = (*ptr).menu_state();
                    let cmd = tray::show_menu(hwnd, &st);
                    (*ptr).handle_cmd(cmd);
                } else if ev == WM_LBUTTONUP {
                    (*ptr).toggle_visible();
                }
            }
            WM_DESTROY => {
                tray::remove(hwnd);
                PostQuitMessage(0);
            }
            m if m == (*ptr).taskbar_msg && m != 0 => {
                let _ = tray::add(hwnd, (*ptr).icon);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

/// Creates the overlay and runs the message loop until exit.
pub fn run() -> WinResult<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _guard = CreateMutexW(None, BOOL(0), w!("Local\\DynamicIslandRustSingleton"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        let hinst = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = w!("DynamicIslandWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("Dynamic Island"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            hinst,
            None,
        )?;
        let app = Box::into_raw(Box::new(App::new(hwnd)?));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
        (*app).start_services();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(app));
    }
    Ok(())
}
