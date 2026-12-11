//! Tray icon and right-click menu.
use island_core::config::{ACCENTS, CITIES, PET_COLORS, QUICK_TIMERS, TIMEZONES};
use island_core::prayer::METHODS;
use island_core::sound::PRESETS;
use island_core::pet::PetKind;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Tray callback message.
pub const WM_TRAY: u32 = WM_APP + 1;

pub const CMD_TOGGLE: u32 = 1;
pub const CMD_PET: u32 = 10; // +0..2
pub const CMD_PET_COLOR: u32 = 20; // +0..5
pub const CMD_ACCENT: u32 = 40; // +0..5
pub const CMD_AUTOSTART: u32 = 60;
pub const CMD_CONFIG: u32 = 61;
pub const CMD_EXIT: u32 = 99;
pub const CMD_POMO: u32 = 100;
pub const CMD_TIMER_PAUSE: u32 = 101;
pub const CMD_TIMER_STOP: u32 = 102;
pub const CMD_QUICK: u32 = 110; // +0..5
pub const CMD_STAND: u32 = 120;
pub const CMD_SLEEP: u32 = 121;
pub const CMD_PRAYER: u32 = 130;
pub const CMD_HANAFI: u32 = 131;
pub const CMD_CITY: u32 = 140; // +0..9
pub const CMD_METHOD: u32 = 160; // +0..5
pub const CMD_TZ: u32 = 180; // +0..8
pub const CMD_SOUND: u32 = 200; // +0..8
pub const CMD_TEST: u32 = 230;
pub const CMD_VOLHUD: u32 = 231;
pub const CMD_BATPEEK: u32 = 232;
pub const CMD_DANCE: u32 = 233;
pub const CMD_HIDE_OSD: u32 = 234;
pub const CMD_MIRROR: u32 = 235;
pub const CMD_LYRICS: u32 = 260;
pub const CMD_LYRICS_PILL: u32 = 261;
pub const CMD_LYRICS_GROW: u32 = 262;
pub const CMD_STYLE: u32 = 240;
pub const CMD_FSHIDE: u32 = 241;
pub const CMD_PRIV: u32 = 242;
pub const CMD_CLIP: u32 = 243;
pub const CMD_LOCK: u32 = 244;
pub const CMD_NET: u32 = 245;
pub const CMD_WATER: u32 = 246;
pub const CMD_DHUHA: u32 = 247;
pub const CMD_TAHAJUD: u32 = 248;
pub const CMD_FASTING: u32 = 249;
pub const CMD_RAMADAN: u32 = 250;
pub const CMD_NOTE_ADD: u32 = 251;
pub const CMD_NOTE_CLEAR: u32 = 252;
pub const CMD_SHELF_CLEAR: u32 = 253;
pub const CMD_PINS_CLEAR: u32 = 254;
pub const CMD_APP_MUTE: u32 = 300; // +0..7

/// What the menu needs to show check marks.
pub struct MenuState {
    pub visible: bool,
    pub pet: PetKind,
    pub pet_color: String,
    pub accent: String,
    pub autostart: bool,
    pub timer_active: bool,
    pub timer_running: bool,
    pub stand: bool,
    pub sleep: bool,
    pub prayer: bool,
    pub hanafi: bool,
    pub city: String,
    pub method: String,
    pub tz: String,
    pub sound: String,
    pub volume_hud: bool,
    pub hide_osd: bool,
    pub battery_peek: bool,
    pub dance: bool,
    pub mirror: bool,
    pub lyrics: bool,
    pub lyrics_pill: bool,
    pub lyrics_grow: bool,
    pub style_black: bool,
    pub fs_hide: bool,
    pub privacy: bool,
    pub clip: bool,
    pub lock: bool,
    pub net: bool,
    pub water: bool,
    pub dhuha: bool,
    pub tahajud: bool,
    pub fasting: bool,
    pub ramadan: String,
    /// (app name, muted) for recently seen notification sources.
    pub apps: Vec<(String, bool)>,
}

/// UTF-16, NUL-terminated.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Draws a 16x16 accent-colored dot as the tray icon.
pub fn make_icon(accent: [u8; 3]) -> windows::core::Result<HICON> {
    let n = 16usize;
    let mut xor = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 - 7.5, y as f32 - 7.5);
            if (dx * dx + dy * dy).sqrt() <= 6.8 {
                let i = (y * n + x) * 4;
                xor[i..i + 4].copy_from_slice(&[accent[2], accent[1], accent[0], 255]);
            }
        }
    }
    let and = vec![0u8; n * n / 8];
    unsafe {
        let hinst = HINSTANCE(GetModuleHandleW(None)?.0);
        CreateIcon(hinst, n as i32, n as i32, 1, 32, and.as_ptr(), xor.as_ptr())
    }
}

/// Adds the tray icon. Returns false on failure (logged by caller).
pub fn add(hwnd: HWND, icon: HICON) -> bool {
    unsafe {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: icon,
            ..Default::default()
        };
        for (i, c) in "Dynamic Island".encode_utf16().enumerate() {
            nid.szTip[i] = c;
        }
        Shell_NotifyIconW(NIM_ADD, &nid).as_bool()
    }
}

/// Removes the tray icon.
pub fn remove(hwnd: HWND) {
    unsafe {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn item(menu: HMENU, id: u32, text: &str, checked: bool) {
    item_en(menu, id, text, checked, true);
}

fn item_en(menu: HMENU, id: u32, text: &str, checked: bool, enabled: bool) {
    let t = wide(text);
    let mut flags = if checked { MF_STRING | MF_CHECKED } else { MF_STRING };
    if !enabled {
        flags = flags | MF_GRAYED;
    }
    unsafe {
        let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(t.as_ptr()));
    }
}

fn submenu(menu: HMENU, sub: HMENU, text: &str) {
    let t = wide(text);
    unsafe {
        let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(t.as_ptr()));
    }
}

/// Shows the menu at the cursor and returns the chosen command id (0 = none).
pub fn show_menu(hwnd: HWND, st: &MenuState) -> u32 {
    unsafe {
        let mk = || CreatePopupMenu();
        let (Ok(menu), Ok(muted), Ok(extras), Ok(pets), Ok(colors), Ok(accents), Ok(timer), Ok(remind), Ok(prayer), Ok(cities), Ok(methods), Ok(tzs), Ok(notif), Ok(sounds)) =
            (mk(), mk(), mk(), mk(), mk(), mk(), mk(), mk(), mk(), mk(), mk(), mk(), mk(), mk())
        else {
            return 0;
        };
        item(menu, CMD_TOGGLE, if st.visible { "Hide island" } else { "Show island" }, false);

        // Timer
        item(timer, CMD_POMO, "Start Pomodoro", false);
        item_en(timer, CMD_TIMER_PAUSE, if st.timer_running { "Pause" } else { "Resume" }, false, st.timer_active);
        item_en(timer, CMD_TIMER_STOP, "Stop", false, st.timer_active);
        let _ = AppendMenuW(timer, MF_SEPARATOR, 0, PCWSTR::null());
        for (i, m) in QUICK_TIMERS.iter().enumerate() {
            item(timer, CMD_QUICK + i as u32, &format!("{m} min countdown"), false);
        }
        submenu(menu, timer, "Timer / Pomodoro");

        // Reminders
        item(remind, CMD_STAND, "Stand-up reminder", st.stand);
        item(remind, CMD_SLEEP, "Late-night sleep reminder", st.sleep);
        item(remind, CMD_WATER, "Drink water reminder", st.water);
        submenu(menu, remind, "Reminders");

        // Prayer times
        item(prayer, CMD_PRAYER, "Show prayer times", st.prayer);
        item(prayer, CMD_HANAFI, "Hanafi Asr", st.hanafi);
        item(prayer, CMD_DHUHA, "Dhuha reminder", st.dhuha);
        item(prayer, CMD_TAHAJUD, "Tahajud reminder (last third of night)", st.tahajud);
        item(prayer, CMD_FASTING, "Monday / Thursday fasting reminder", st.fasting);
        let ram = match st.ramadan.to_ascii_lowercase().as_str() {
            "on" => "Ramadan mode: on (click to switch)",
            "off" => "Ramadan mode: off (click to switch)",
            _ => "Ramadan mode: auto (click to switch)",
        };
        item(prayer, CMD_RAMADAN, ram, st.ramadan.eq_ignore_ascii_case("on"));
        for (i, (name, _, _)) in CITIES.iter().enumerate() {
            item(cities, CMD_CITY + i as u32, name, name.eq_ignore_ascii_case(&st.city));
        }
        for (i, (key, label)) in METHODS.iter().enumerate() {
            item(methods, CMD_METHOD + i as u32, label, key.eq_ignore_ascii_case(&st.method));
        }
        submenu(prayer, cities, "Location");
        submenu(prayer, methods, "Method");
        submenu(menu, prayer, "Prayer times");

        // Timezone
        for (i, (label, value)) in TIMEZONES.iter().enumerate() {
            item(tzs, CMD_TZ + i as u32, label, value.eq_ignore_ascii_case(st.tz.trim()));
        }
        submenu(menu, tzs, "Timezone");

        // Notifications, sounds, HUDs
        for (i, (key, label)) in PRESETS.iter().enumerate() {
            item(sounds, CMD_SOUND + i as u32, label, key.eq_ignore_ascii_case(st.sound.trim()));
        }
        submenu(notif, sounds, "Notification sound");
        item(notif, CMD_TEST, "Test notification", false);
        let _ = AppendMenuW(notif, MF_SEPARATOR, 0, PCWSTR::null());
        item(notif, CMD_MIRROR, "Show Windows notifications", st.mirror);
        item(notif, CMD_VOLHUD, "Volume HUD", st.volume_hud);
        item(notif, CMD_HIDE_OSD, "Hide Windows volume popup", st.hide_osd);
        item(notif, CMD_BATPEEK, "Battery peek", st.battery_peek);
        item(notif, CMD_LYRICS, "Synced lyrics (downloads from the internet)", st.lyrics);
        item(notif, CMD_LYRICS_PILL, "Lyrics in the collapsed pill", st.lyrics_pill);
        item(notif, CMD_LYRICS_GROW, "Grow island to fit lyrics", st.lyrics_grow);
        item(notif, CMD_LOCK, "Caps / Num Lock peek", st.lock);
        item(notif, CMD_NET, "Internet connected / lost peek", st.net);
        item(notif, CMD_CLIP, "Clipboard peek (shows copied text)", st.clip);
        item(notif, CMD_PRIV, "Camera / microphone dot", st.privacy);
        item(notif, CMD_FSHIDE, "Hide in fullscreen", st.fs_hide);
        if st.apps.is_empty() {
            item_en(muted, 0, "No notifications seen yet", false, false);
        }
        for (i, (name, is_muted)) in st.apps.iter().enumerate() {
            item(muted, CMD_APP_MUTE + i as u32, name, *is_muted);
        }
        submenu(notif, muted, "Muted apps (checked = muted)");
        item(notif, CMD_DANCE, "Pet dances to music", st.dance);
        submenu(menu, notif, "Notifications & HUD");

        item(extras, CMD_NOTE_ADD, "Save clipboard as note", false);
        item(extras, CMD_NOTE_CLEAR, "Clear notes", false);
        let _ = AppendMenuW(extras, MF_SEPARATOR, 0, PCWSTR::null());
        item(extras, CMD_SHELF_CLEAR, "Clear shelf", false);
        item(extras, CMD_PINS_CLEAR, "Unpin all apps", false);
        submenu(menu, extras, "Notes, shelf & dock");
        item(menu, CMD_STYLE, "Pure black style", st.style_black);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        for (i, k) in PetKind::ALL.iter().enumerate() {
            item(pets, CMD_PET + i as u32, k.label(), *k == st.pet);
        }
        for (i, (name, hex)) in PET_COLORS.iter().enumerate() {
            item(colors, CMD_PET_COLOR + i as u32, name, hex.eq_ignore_ascii_case(&st.pet_color));
        }
        for (i, (name, hex)) in ACCENTS.iter().enumerate() {
            item(accents, CMD_ACCENT + i as u32, name, hex.eq_ignore_ascii_case(&st.accent));
        }
        submenu(menu, pets, "Pet");
        submenu(menu, colors, "Pet color");
        submenu(menu, accents, "Accent color");
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        item(menu, CMD_AUTOSTART, "Start with Windows", st.autostart);
        item(menu, CMD_CONFIG, "Edit settings (config.json)", false);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        item(menu, CMD_EXIT, "Exit", false);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd); // required so the menu closes when clicking elsewhere
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, None);
        let _ = PostMessageW(hwnd, WM_NULL, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
        let _ = DestroyMenu(menu); // destroys submenus too
        cmd.0 as u32
    }
}
