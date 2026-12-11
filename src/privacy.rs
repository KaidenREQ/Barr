//! Camera / microphone "in use" detection from Windows' privacy consent store.
//! Windows records `LastUsedTimeStart` / `LastUsedTimeStop` per app; start > stop = in use.
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

const BASE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

fn in_use(k: &RegKey) -> bool {
    let start: u64 = k.get_value("LastUsedTimeStart").unwrap_or(0);
    let stop: u64 = k.get_value("LastUsedTimeStop").unwrap_or(0);
    start > 0 && start > stop
}

/// App name (exe or package) currently using the device, if any. `kind`: "microphone" | "webcam".
pub fn active_app(kind: &str) -> Option<String> {
    let root = RegKey::predef(HKEY_CURRENT_USER).open_subkey(format!("{BASE}\\{kind}")).ok()?;
    for name in root.enum_keys().flatten() {
        let Ok(k) = root.open_subkey(&name) else { continue };
        if name == "NonPackaged" {
            for sub in k.enum_keys().flatten() {
                if let Ok(s) = k.open_subkey(&sub) {
                    if in_use(&s) {
                        // Non-packaged ids look like C:#Program Files#App#app.exe
                        let last = sub.rsplit('#').next().unwrap_or(&sub);
                        return Some(last.trim_end_matches(".exe").to_string());
                    }
                }
            }
        } else if in_use(&k) {
            return Some(island_core::toastxml::friendly_app(&name));
        }
    }
    None
}
