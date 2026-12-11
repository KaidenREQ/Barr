//! Assorted Win32 helpers: fullscreen detection, lock keys, network state, clipboard,
//! global hotkey, drag & drop, app icons, running windows, launching files.
use std::ffi::c_void;

use island_core::config::log_line;
use tiny_skia::Pixmap;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{BOOL, CloseHandle, HGLOBAL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NetworkListManager};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, VK_CAPITAL, VK_LBUTTON, VK_NUMLOCK};
use windows::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, SHGetFileInfoW, SHQueryUserNotificationState, ShellExecuteW, HDROP, QUNS_BUSY,
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---------- state polling ----------

/// A fullscreen game / video / presentation is in front.
pub fn fullscreen_busy() -> bool {
    unsafe { matches!(SHQueryUserNotificationState(), Ok(s) if s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE) }
}

/// (Caps Lock on, Num Lock on)
pub fn lock_keys() -> (bool, bool) {
    unsafe { (GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0, GetKeyState(VK_NUMLOCK.0 as i32) & 1 != 0) }
}

pub fn lbutton_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

pub fn cursor_pos() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p).ok().map(|_| (p.x, p.y)) }
}

pub struct Net {
    nlm: Option<INetworkListManager>,
}

impl Net {
    /// COM must already be initialized on this thread.
    pub fn new() -> Net {
        let made: windows::core::Result<INetworkListManager> = unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) };
        let nlm = made.ok();
        if nlm.is_none() {
            log_line("network list manager unavailable");
        }
        Net { nlm }
    }
    pub fn online(&self) -> Option<bool> {
        unsafe { self.nlm.as_ref()?.IsConnectedToInternet().ok().map(|b| b.as_bool()) }
    }
}

// ---------- clipboard ----------

pub fn listen_clipboard(hwnd: HWND) {
    unsafe {
        if let Err(e) = AddClipboardFormatListener(hwnd) {
            log_line(&format!("clipboard listener failed: {e}"));
        }
    }
}

/// Current clipboard text (first 400 chars), or None (empty, non-text, busy, or flagged as sensitive).
pub fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        // Password managers mark their copies so history tools skip them; so do we.
        let fmt = RegisterClipboardFormatW(PCWSTR(wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr()));
        if fmt != 0 && IsClipboardFormatAvailable(fmt).is_ok() {
            return None;
        }
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(hwnd).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        if !opened {
            return None;
        }
        let mut out = None;
        if let Ok(h) = GetClipboardData(13) {
            // 13 = CF_UNICODETEXT
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                let mut v = Vec::new();
                let mut i = 0;
                while i < 400 {
                    let c = *p.add(i);
                    if c == 0 {
                        break;
                    }
                    v.push(c);
                    i += 1;
                }
                out = Some(String::from_utf16_lossy(&v));
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        out.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }
}

// ---------- hotkey, drag & drop ----------

pub fn register_hotkey(hwnd: HWND, mods: u32, vk: u32) -> bool {
    unsafe { RegisterHotKey(hwnd, 1, HOT_KEY_MODIFIERS(mods | 0x4000), vk).is_ok() }
}
pub fn unregister_hotkey(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, 1);
    }
}

pub fn accept_drops(hwnd: HWND) {
    unsafe { DragAcceptFiles(hwnd, BOOL(1)) }
}

/// Paths of a WM_DROPFILES handle (and releases it).
pub fn drop_paths(h: usize) -> Vec<String> {
    let hd = HDROP(h as *mut c_void);
    let mut out = Vec::new();
    unsafe {
        let n = DragQueryFileW(hd, 0xFFFF_FFFF, None);
        for i in 0..n {
            let len = DragQueryFileW(hd, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let got = DragQueryFileW(hd, i, Some(&mut buf)) as usize;
            if got > 0 {
                out.push(String::from_utf16_lossy(&buf[..got]));
            }
        }
        DragFinish(hd);
    }
    out
}

/// Opens a file / folder / app / URL with its default handler.
pub fn launch(path: &str) {
    unsafe {
        let p = wide(path);
        let _ = ShellExecuteW(HWND::default(), PCWSTR::null(), PCWSTR(p.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

// ---------- icons ----------

/// The shell icon of a file or app as a 32x32 premultiplied pixmap.
pub fn icon_pixmap(path: &str) -> Option<Pixmap> {
    unsafe {
        let w = wide(path);
        let mut fi = SHFILEINFOW::default();
        let r = SHGetFileInfoW(
            PCWSTR(w.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut fi as *mut SHFILEINFOW),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if r == 0 || fi.hIcon.is_invalid() {
            return None;
        }
        let hicon = fi.hIcon;
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(screen);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 32,
                biHeight: -32,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut bits, windows::Win32::Foundation::HANDLE::default(), 0);
        ReleaseDC(None, screen);
        let mut result = None;
        if let Ok(bmp) = bmp {
            if !bits.is_null() {
                let old = SelectObject(mem, HGDIOBJ(bmp.0));
                let _ = DrawIconEx(mem, 0, 0, hicon, 32, 32, 0, HBRUSH::default(), DI_NORMAL);
                let src = std::slice::from_raw_parts(bits as *const u8, 32 * 32 * 4);
                let has_alpha = src.chunks_exact(4).any(|p| p[3] != 0);
                if let Some(mut pm) = Pixmap::new(32, 32) {
                    for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                        let (b, g, r, mut a) = (s[0], s[1], s[2], s[3]);
                        if !has_alpha {
                            a = if b | g | r != 0 { 255 } else { 0 };
                        }
                        // DrawIconEx output is premultiplied; clamp in case it is not.
                        d[0] = r.min(a);
                        d[1] = g.min(a);
                        d[2] = b.min(a);
                        d[3] = a;
                    }
                    result = Some(pm);
                }
                SelectObject(mem, old);
                let _ = DeleteObject(HGDIOBJ(bmp.0));
            }
        }
        let _ = DeleteDC(mem);
        let _ = DestroyIcon(hicon);
        result
    }
}

// ---------- running windows ----------

#[derive(Clone, Debug)]
pub struct RunApp {
    pub hwnd: isize,
    pub exe: String,
    pub title: String,
}

struct Enum {
    me: HWND,
    out: Vec<RunApp>,
}

fn exe_of(h: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(proc);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

unsafe extern "system" fn enum_cb(h: HWND, l: LPARAM) -> BOOL {
    let e = &mut *(l.0 as *mut Enum);
    if h == e.me || !IsWindowVisible(h).as_bool() || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
        return BOOL(1);
    }
    if GetWindowLongW(h, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as i32 != 0 {
        return BOOL(1);
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4).is_ok() && cloaked != 0 {
        return BOOL(1);
    }
    let n = GetWindowTextLengthW(h);
    if n <= 0 {
        return BOOL(1);
    }
    let mut cls = [0u16; 64];
    let cn = GetClassNameW(h, &mut cls).max(0) as usize;
    let class = String::from_utf16_lossy(&cls[..cn.min(64)]);
    if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
        return BOOL(1);
    }
    let mut r = RECT::default();
    if GetWindowRect(h, &mut r).is_ok() && (r.right - r.left < 80 || r.bottom - r.top < 40) {
        return BOOL(1);
    }
    let mut t = vec![0u16; n as usize + 1];
    let got = GetWindowTextW(h, &mut t).max(0) as usize;
    let title = String::from_utf16_lossy(&t[..got]);
    if let Some(exe) = exe_of(h) {
        if !e.out.iter().any(|a| a.exe.eq_ignore_ascii_case(&exe)) {
            e.out.push(RunApp { hwnd: h.0 as isize, exe, title });
        }
    }
    BOOL(1)
}

/// Visible top-level app windows (one per program), in z-order.
pub fn running_apps(me: HWND) -> Vec<RunApp> {
    let mut e = Enum { me, out: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut e as *mut Enum as isize));
    }
    e.out.truncate(8);
    e.out
}

pub fn activate(hwnd: isize) {
    unsafe {
        let h = HWND(hwnd as *mut c_void);
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}
