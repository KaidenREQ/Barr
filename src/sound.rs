//! Notification sounds: built-in synthesized tones (no files needed), Windows
//! system sounds, or any .wav path. Pure logic here; playback is in `audio.rs`.

/// (config name, menu label)
pub const PRESETS: [(&str, &str); 9] = [
    ("chime", "Chime"),
    ("bell", "Bell"),
    ("ding", "Ding"),
    ("soft", "Soft"),
    ("pulse", "Pulse"),
    ("windows-default", "Windows notification"),
    ("windows-reminder", "Windows reminder"),
    ("windows-alert", "Windows alert"),
    ("none", "Silent"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundSpec {
    Silent,
    Synth(&'static str),
    /// Windows system sound alias (registry event name).
    Alias(&'static str),
    /// A .wav file path.
    File(String),
}

pub fn resolve(name: &str) -> SoundSpec {
    let n = name.trim();
    match n.to_ascii_lowercase().as_str() {
        "" | "none" | "off" | "silent" => SoundSpec::Silent,
        "chime" => SoundSpec::Synth("chime"),
        "bell" => SoundSpec::Synth("bell"),
        "ding" => SoundSpec::Synth("ding"),
        "soft" => SoundSpec::Synth("soft"),
        "pulse" => SoundSpec::Synth("pulse"),
        "windows-default" => SoundSpec::Alias("Notification.Default"),
        "windows-reminder" => SoundSpec::Alias("Notification.Reminder"),
        "windows-alert" => SoundSpec::Alias("SystemExclamation"),
        _ => SoundSpec::File(n.to_string()),
    }
}

const SR: u32 = 22_050;

/// (frequency Hz, start s, length s)
type Note = (f32, f32, f32);

fn recipe(name: &str) -> Option<(&'static [Note], &'static [(f32, f32)], f32)> {
    // (notes, partials as (freq multiple, amplitude), decay per second)
    const SINE: &[(f32, f32)] = &[(1.0, 1.0)];
    const BELL: &[(f32, f32)] = &[(1.0, 1.0), (2.76, 0.45), (5.4, 0.2)];
    const SOFT: &[(f32, f32)] = &[(1.0, 1.0), (2.0, 0.15)];
    match name {
        "chime" => Some((&[(1046.5, 0.0, 0.9), (1318.5, 0.13, 0.9), (1568.0, 0.26, 1.1)], SOFT, 3.6)),
        "bell" => Some((&[(740.0, 0.0, 1.5)], BELL, 2.6)),
        "ding" => Some((&[(1760.0, 0.0, 0.6)], SINE, 7.0)),
        "soft" => Some((&[(523.25, 0.0, 0.9), (659.25, 0.2, 1.0)], SOFT, 3.0)),
        "pulse" => Some((&[(880.0, 0.0, 0.18), (880.0, 0.22, 0.18), (880.0, 0.44, 0.18)], SINE, 12.0)),
        _ => None,
    }
}

/// Renders a preset to a mono 16-bit WAV (RIFF bytes). `volume` 0..1.
pub fn synth(name: &str, volume: f32) -> Option<Vec<u8>> {
    let (notes, partials, decay) = recipe(name)?;
    let end = notes.iter().map(|n| n.1 + n.2).fold(0.0f32, f32::max) + 0.05;
    let n = (end * SR as f32) as usize;
    let mut buf = vec![0.0f32; n];
    for &(freq, start, len) in notes {
        let i0 = (start * SR as f32) as usize;
        let cnt = (len * SR as f32) as usize;
        for k in 0..cnt {
            if i0 + k >= n {
                break;
            }
            let t = k as f32 / SR as f32;
            let env = (1.0 - (-t * 400.0).exp()) * (-t * decay).exp();
            let mut s = 0.0;
            for &(m, a) in partials {
                s += a * (2.0 * std::f32::consts::PI * freq * m * t).sin();
            }
            buf[i0 + k] += s * env;
        }
    }
    let peak = buf.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    let gain = 0.85 * volume.clamp(0.0, 1.0) / peak;
    let data: Vec<u8> = buf.iter().flat_map(|v| ((v * gain * 32767.0) as i16).to_le_bytes()).collect();
    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SR.to_le_bytes());
    wav.extend_from_slice(&(SR * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    Some(wav)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves() {
        assert_eq!(resolve("NONE"), SoundSpec::Silent);
        assert_eq!(resolve("Chime"), SoundSpec::Synth("chime"));
        assert_eq!(resolve("windows-reminder"), SoundSpec::Alias("Notification.Reminder"));
        assert_eq!(resolve("C:\\a\\b.wav"), SoundSpec::File("C:\\a\\b.wav".into()));
    }
    #[test]
    fn every_preset_is_playable() {
        for (name, _) in PRESETS {
            match resolve(name) {
                SoundSpec::Synth(n) => {
                    let w = synth(n, 0.7).unwrap();
                    assert_eq!(&w[0..4], b"RIFF");
                    assert_eq!(&w[8..12], b"WAVE");
                    let data_len = u32::from_le_bytes([w[40], w[41], w[42], w[43]]) as usize;
                    assert_eq!(w.len(), 44 + data_len);
                    assert!(data_len > 2000);
                }
                _ => assert!(synth(name, 0.7).is_none()),
            }
        }
    }
    #[test]
    fn volume_scales() {
        let peak = |v: f32| {
            let w = synth("ding", v).unwrap();
            w[44..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs()).max().unwrap()
        };
        assert!(peak(1.0) > peak(0.3) * 2);
        assert_eq!(peak(0.0), 0);
    }
}
