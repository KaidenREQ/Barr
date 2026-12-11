//! Mirrors Windows toast notifications (browser, chat apps, ...) onto the island.
//!
//! Windows gives unpackaged desktop apps no notification-listener API, so this
//! watches for the toast *window* (small, visible, glued to the right screen
//! edge, owned by the shell) and reads its text through UI Automation.
//! Best effort: set `mirror_debug` in config.json to log every window that
//! looks like a popup, so the detection can be tuned for a given Windows build.
use std::collections::HashMap;

use island_core::config::log_line;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_TextControlTypeId};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowRect, IsWindowVisible};

struct Cand {
    hwnd: HWND,
    rect: RECT,
    class: String,
}

unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> BOOL {
    let v = &mut *(l.0 as *mut Vec<Cand>);
    if IsWindowVisible(h).as_bool() {
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_ok() {
            let (w, hgt) = (r.right - r.left, r.bottom - r.top);
            if (200..=560).contains(&w) && (40..=340).contains(&hgt) {
                let mut cls = [0u16; 96];
                let n = GetClassNameW(h, &mut cls).max(0) as usize;
                v.push(Cand { hwnd: h, rect: r, class: String::from_utf16_lossy(&cls[..n.min(96)]) });
            }
        }
    }
    BOOL(1)
}

pub struct ToastWatch {
    uia: Option<IUIAutomation>,
    /// Window handle -> texts already announced for it.
    seen: HashMap<isize, Vec<String>>,
    logged: HashMap<isize, ()>,
}

impl ToastWatch {
    /// Call after COM is initialized on this thread.
    pub fn new() -> ToastWatch {
        let uia: windows::core::Result<IUIAutomation> = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) };
        if let Err(e) = &uia {
            log_line(&format!("UI Automation unavailable, system notifications won't be mirrored: {e}"));
        }
        ToastWatch { uia: uia.ok(), seen: HashMap::new(), logged: HashMap::new() }
    }

    fn texts(&self, hwnd: HWND) -> Option<Vec<String>> {
        let uia = self.uia.as_ref()?;
        unsafe {
            let root = uia.ElementFromHandle(hwnd).ok()?;
            let cond = uia.CreateTrueCondition().ok()?;
            let all = root.FindAll(TreeScope_Descendants, &cond).ok()?;
            let mut out: Vec<String> = Vec::new();
            for i in 0..all.Length().ok()? {
                let Ok(e) = all.GetElement(i) else { continue };
                if e.CurrentControlType().ok() != Some(UIA_TextControlTypeId) {
                    continue;
                }
                let name = e.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                let name = name.trim().to_string();
                if !name.is_empty() && !out.contains(&name) {
                    out.push(name);
                }
            }
            Some(out)
        }
    }

    /// Returns the text lines of every newly appeared toast (app name first, then title, then body).
    pub fn scan(&mut self, screen_w: i32, debug: bool) -> Vec<Vec<String>> {
        let mut cands: Vec<Cand> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut cands as *mut Vec<Cand> as isize));
        }
        // Toasts hug the right screen edge.
        cands.retain(|c| c.rect.right >= screen_w - 90 && c.rect.right <= screen_w + 20);
        let live: Vec<isize> = cands.iter().map(|c| c.hwnd.0 as isize).collect();
        self.seen.retain(|k, _| live.contains(k));
        self.logged.retain(|k, _| live.contains(k));

        let mut found = Vec::new();
        for c in &cands {
            let key = c.hwnd.0 as isize;
            let shellish = matches!(c.class.as_str(), "Windows.UI.Core.CoreWindow" | "XamlExplorerHostIslandWindow" | "NativeHWNDHost" | "ApplicationFrameWindow");
            if debug && !self.logged.contains_key(&key) {
                self.logged.insert(key, ());
                log_line(&format!(
                    "popup candidate: class={} rect=({},{})-({},{}) shell_class={}",
                    c.class, c.rect.left, c.rect.top, c.rect.right, c.rect.bottom, shellish
                ));
            }
            if !shellish {
                continue;
            }
            let Some(texts) = self.texts(c.hwnd) else { continue };
            if texts.is_empty() {
                continue; // not populated yet (or not a toast): try again next scan
            }
            if self.seen.get(&key) != Some(&texts) {
                if debug {
                    log_line(&format!("toast texts: {texts:?}"));
                }
                self.seen.insert(key, texts.clone());
                found.push(texts);
            }
        }
        found
    }
}

// ---------- primary source: the Windows notification database ----------

use island_core::toastxml;
use rusqlite::{types::ValueRef, Connection, OpenFlags};
use std::path::PathBuf;

/// Follows `%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db`, where Windows
/// records the toast of every app (also while Focus Assist hides the banner).
/// The file is undocumented but stable since Windows 10. It is read from a private copy.
pub struct WpnWatch {
    src: PathBuf,
    tmp: PathBuf,
    last_id: i64,
    stamp: Option<(std::time::SystemTime, u64)>,
    fails: u32,
    /// Too many read errors: the caller should fall back to the window watcher.
    pub failed: bool,
}

impl WpnWatch {
    pub fn new() -> Option<WpnWatch> {
        let src = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Microsoft\\Windows\\Notifications\\wpndatabase.db");
        if !src.exists() {
            log_line("notification database not found, using the window watcher");
            return None;
        }
        let tmp = std::env::temp_dir().join("dynamic-island-wpn");
        Some(WpnWatch { src, tmp, last_id: -1, stamp: None, fails: 0, failed: false })
    }

    fn side(&self, ext: &str) -> PathBuf {
        let mut s = self.src.clone().into_os_string();
        s.push(ext);
        PathBuf::from(s)
    }

    fn stamp(&self) -> Option<(std::time::SystemTime, u64)> {
        let (a, b) = (std::fs::metadata(&self.src).ok()?, std::fs::metadata(self.side("-wal")).ok());
        let t = [a.modified().ok(), b.as_ref().and_then(|m| m.modified().ok())].into_iter().flatten().max()?;
        Some((t, a.len() + b.map_or(0, |m| m.len())))
    }

    fn read_new(&mut self) -> Result<Vec<(String, Vec<String>)>, String> {
        std::fs::create_dir_all(&self.tmp).map_err(|e| e.to_string())?;
        let dst = self.tmp.join("wpn.db");
        std::fs::copy(&self.src, &dst).map_err(|e| format!("copy db: {e}"))?;
        for ext in ["-wal", "-shm"] {
            let to = self.tmp.join(format!("wpn.db{ext}"));
            if std::fs::copy(self.side(ext), &to).is_err() {
                let _ = std::fs::remove_file(&to);
            }
        }
        let c = Connection::open_with_flags(&dst, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(|e| e.to_string())?;
        let max: i64 = c.query_row("SELECT IFNULL(MAX(Id),0) FROM Notification", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        if self.last_id < 0 {
            self.last_id = max; // first read: don't replay old notifications
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let mut st = c
            .prepare("SELECT n.Id, h.PrimaryId, n.Payload FROM Notification n LEFT JOIN NotificationHandler h ON n.HandlerId = h.RecordId WHERE n.Id > ?1 ORDER BY n.Id")
            .map_err(|e| e.to_string())?;
        let mut rows = st.query([self.last_id]).map_err(|e| e.to_string())?;
        while let Some(r) = rows.next().map_err(|e| e.to_string())? {
            let app: String = r.get::<_, Option<String>>(1).map_err(|e| e.to_string())?.unwrap_or_default();
            let bytes: Vec<u8> = match r.get_ref(2).map_err(|e| e.to_string())? {
                ValueRef::Blob(b) | ValueRef::Text(b) => b.to_vec(),
                _ => continue,
            };
            let xml = toastxml::decode_payload(&bytes);
            if !toastxml::is_toast(&xml) {
                continue;
            }
            let t = toastxml::texts(&xml);
            if !t.is_empty() {
                out.push((toastxml::friendly_app(&app), t));
            }
        }
        self.last_id = max.max(self.last_id);
        Ok(out)
    }

    /// New toasts since the last call: (app name, [title, body lines...]).
    pub fn poll(&mut self) -> Vec<(String, Vec<String>)> {
        let st = self.stamp();
        if st.is_some() && st == self.stamp {
            return Vec::new();
        }
        match self.read_new() {
            Ok(v) => {
                self.stamp = st;
                self.fails = 0;
                v
            }
            Err(e) => {
                self.fails += 1;
                if self.fails == 1 {
                    log_line(&format!("notification database read failed: {e}"));
                }
                if self.fails >= 5 {
                    self.failed = true;
                }
                Vec::new()
            }
        }
    }
}
