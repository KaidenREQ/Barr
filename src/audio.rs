//! Windows-only helpers: Core Audio (master volume, mute, output peak meter),
//! battery status, notification sound playback and hiding the stock volume popup.
//!
//! Volume and the peak meter are *sampled* on the UI thread (a COM call takes
//! microseconds); the app raises the sampling rate only while something is
//! playing or the volume HUD is on screen.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use island_core::battery::PowerStatus;
use island_core::config::log_line;
use island_core::sound::{self, SoundSpec};
use windows::core::{Result as WinResult, PCWSTR};
use windows::Win32::Foundation::{BOOL, HMODULE, HWND, LPARAM, RECT};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator, PlaySoundW, SND_ALIAS, SND_ASYNC, SND_FILENAME, SND_MEMORY,
    SND_NODEFAULT,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowRect, IsWindowVisible, ShowWindow, SW_HIDE};

/// One reading of the default playback device.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// Master volume 0..1.
    pub volume: f32,
    pub muted: bool,
    /// Current output peak 0..1 (what the speakers are doing right now).
    pub peak: f32,
}

pub struct Audio {
    vol: Option<IAudioEndpointVolume>,
    meter: Option<IAudioMeterInformation>,
    retry_at: Instant,
    /// Bumps every time the default device is (re)acquired.
    pub generation: u32,
}

impl Audio {
    /// Initializes COM on the calling (UI) thread and opens the default output device.
    pub fn new() -> Audio {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let mut a = Audio { vol: None, meter: None, retry_at: Instant::now(), generation: 0 };
        if let Err(e) = a.acquire() {
            log_line(&format!("audio endpoint unavailable: {e}"));
            a.retry_at = Instant::now() + Duration::from_secs(2);
        }
        a
    }

    fn acquire(&mut self) -> WinResult<()> {
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dev = en.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
            let meter: IAudioMeterInformation = dev.Activate(CLSCTX_ALL, None)?;
            self.vol = Some(vol);
            self.meter = Some(meter);
            self.generation = self.generation.wrapping_add(1);
        }
        Ok(())
    }

    /// Reads volume, mute and peak. Re-opens the device after it was unplugged / switched.
    pub fn read(&mut self) -> Option<Sample> {
        if self.vol.is_none() {
            if Instant::now() < self.retry_at {
                return None;
            }
            if self.acquire().is_err() {
                self.retry_at = Instant::now() + Duration::from_secs(2);
                return None;
            }
        }
        let r = unsafe {
            let v = self.vol.as_ref()?;
            let volume = v.GetMasterVolumeLevelScalar();
            let muted = v.GetMute();
            let peak = self.meter.as_ref().map(|m| m.GetPeakValue());
            (volume, muted, peak)
        };
        match r {
            (Ok(volume), Ok(muted), peak) => Some(Sample { volume, muted: muted.as_bool(), peak: peak.and_then(|p| p.ok()).unwrap_or(0.0) }),
            _ => {
                self.vol = None;
                self.meter = None;
                self.retry_at = Instant::now() + Duration::from_millis(500);
                None
            }
        }
    }
}

/// Battery state, or `None` on a desktop PC / unknown level.
pub fn power_status() -> Option<PowerStatus> {
    unsafe {
        let mut s = SYSTEM_POWER_STATUS::default();
        GetSystemPowerStatus(&mut s).ok()?;
        if s.BatteryFlag == 128 || s.BatteryLifePercent > 100 {
            return None;
        }
        Some(PowerStatus { has_battery: true, ac: s.ACLineStatus == 1, percent: s.BatteryLifePercent })
    }
}

// ---------- sound playback ----------

fn wide_cache() -> &'static Mutex<HashMap<String, &'static [u16]>> {
    static C: OnceLock<Mutex<HashMap<String, &'static [u16]>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}
fn wav_cache() -> &'static Mutex<HashMap<String, &'static [u8]>> {
    static C: OnceLock<Mutex<HashMap<String, &'static [u8]>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// NUL-terminated UTF-16 that lives for the whole process (async playback keeps the pointer).
fn keep_wide(s: &str) -> &'static [u16] {
    let mut m = wide_cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(w) = m.get(s) {
        return w;
    }
    let v: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    let leaked: &'static [u16] = Box::leak(v.into_boxed_slice());
    m.insert(s.to_string(), leaked);
    leaked
}

/// Plays a notification sound by config name (preset, Windows alias or .wav path). Never blocks.
pub fn play_sound(name: &str, volume: f32) {
    unsafe {
        match sound::resolve(name) {
            SoundSpec::Silent => {}
            SoundSpec::Alias(a) => {
                let w = keep_wide(a);
                let _ = PlaySoundW(PCWSTR(w.as_ptr()), HMODULE::default(), SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
            }
            SoundSpec::File(p) => {
                let w = keep_wide(&p);
                if !PlaySoundW(PCWSTR(w.as_ptr()), HMODULE::default(), SND_FILENAME | SND_ASYNC | SND_NODEFAULT).as_bool() {
                    log_line(&format!("could not play sound file: {p}"));
                }
            }
            SoundSpec::Synth(n) => {
                let key = format!("{n}@{}", (volume.clamp(0.0, 1.0) * 20.0).round() as u32);
                let bytes: Option<&'static [u8]> = {
                    let mut m = wav_cache().lock().unwrap_or_else(|e| e.into_inner());
                    match m.get(&key) {
                        Some(b) => Some(*b),
                        None => sound::synth(n, volume).map(|v| {
                            let leaked: &'static [u8] = Box::leak(v.into_boxed_slice());
                            m.insert(key, leaked);
                            leaked
                        }),
                    }
                };
                if let Some(b) = bytes {
                    let _ = PlaySoundW(PCWSTR(b.as_ptr() as *const u16), HMODULE::default(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
                }
            }
        }
    }
}

// ---------- stock volume popup ----------

unsafe extern "system" fn hide_cb(h: HWND, _: LPARAM) -> BOOL {
    if IsWindowVisible(h).as_bool() {
        let mut cls = [0u16; 64];
        let n = GetClassNameW(h, &mut cls).max(0) as usize;
        let name = String::from_utf16_lossy(&cls[..n.min(64)]);
        if name == "NativeHWNDHost" || name == "XamlExplorerHostIslandWindow" {
            let mut r = RECT::default();
            if GetWindowRect(h, &mut r).is_ok() {
                let (w, hgt) = (r.right - r.left, r.bottom - r.top);
                // Only small flyout-sized windows, never full-screen shell surfaces.
                if w > 0 && hgt > 0 && w < 700 && hgt < 300 {
                    let _ = ShowWindow(h, SW_HIDE);
                }
            }
        }
    }
    BOOL(1)
}

/// Best effort: hides the Windows volume flyout if it is currently on screen.
/// Called repeatedly for ~1.5 s after each volume change.
pub fn hide_system_volume_osd() {
    unsafe {
        let _ = EnumWindows(Some(hide_cb), LPARAM(0));
    }
}
