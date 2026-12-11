//! Audio-reactive rhythm: turns the output peak meter into a smooth `level`
//! and a decaying `beat` pulse so the pet can dance in time.

#[derive(Clone, Debug)]
pub struct Rhythm {
    /// Smoothed loudness 0..1 (auto-gained, so quiet system volume still moves).
    pub level: f32,
    /// 1.0 on a detected beat, decays quickly.
    pub beat: f32,
    avg: f32,
    peak_ref: f32,
    since_beat: f32,
    active_for: f32,
    quiet_for: f32,
    active: bool,
}

impl Default for Rhythm {
    fn default() -> Self {
        Self::new()
    }
}

impl Rhythm {
    pub fn new() -> Self {
        Self { level: 0.0, beat: 0.0, avg: 0.0, peak_ref: 0.08, since_beat: 1.0, active_for: 0.0, quiet_for: 0.0, active: false }
    }

    /// Feed the current output peak (0..1) and the seconds since the last call.
    pub fn update(&mut self, peak: f32, dt: f32) {
        let peak = peak.clamp(0.0, 1.0);
        let dt = dt.clamp(0.0, 0.25);
        // Auto gain: slowly forgets the loudest recent peak.
        self.peak_ref = (self.peak_ref * (-dt * 0.05).exp()).max(peak).max(0.05);
        let n = (peak / self.peak_ref).clamp(0.0, 1.0);
        // Fast attack, slower release.
        let k = if n > self.level { 1.0 - (-dt * 40.0).exp() } else { 1.0 - (-dt * 7.0).exp() };
        self.level += (n - self.level) * k;
        // Beat = onset well above the recent average.
        self.since_beat += dt;
        self.beat *= (-dt * 8.0).exp();
        if n > self.avg * 1.3 + 0.08 && self.since_beat > 0.16 && peak > 0.01 {
            self.beat = 1.0;
            self.since_beat = 0.0;
        }
        self.avg += (n - self.avg) * (1.0 - (-dt * 2.0).exp());
        // Activity with hysteresis: on after 0.15 s of sound, off after 1.2 s of silence.
        if peak > 0.008 {
            self.active_for += dt;
            self.quiet_for = 0.0;
        } else {
            self.quiet_for += dt;
            self.active_for = 0.0;
        }
        if !self.active && self.active_for > 0.15 {
            self.active = true;
        } else if self.active && self.quiet_for > 1.2 {
            self.active = false;
        }
    }

    /// True while audio is playing through the default output.
    pub fn active(&self) -> bool {
        self.active
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn silence_is_inactive() {
        let mut r = Rhythm::new();
        for _ in 0..100 {
            r.update(0.0, 0.02);
        }
        assert!(!r.active());
        assert!(r.level < 0.01 && r.beat < 0.01);
    }
    #[test]
    fn pulses_make_beats() {
        let mut r = Rhythm::new();
        let (mut beats, mut t) = (0, 0.0f32);
        for _ in 0..150 {
            let phase = t % 0.25;
            let peak = if phase < 0.06 { 0.6 } else { 0.05 };
            r.update(peak, 0.02);
            if r.beat > 0.99 {
                beats += 1;
            }
            t += 0.02;
        }
        assert!(r.active());
        assert!(beats >= 8, "beats = {beats}");
    }
    #[test]
    fn steady_tone_stops_beating() {
        let mut r = Rhythm::new();
        for _ in 0..150 {
            r.update(0.4, 0.02);
        }
        let mut beats = 0;
        for _ in 0..100 {
            r.update(0.4, 0.02);
            if r.beat > 0.99 {
                beats += 1;
            }
        }
        assert_eq!(beats, 0);
        assert!(r.active());
    }
    #[test]
    fn goes_inactive_after_silence() {
        let mut r = Rhythm::new();
        for _ in 0..50 {
            r.update(0.5, 0.02);
        }
        assert!(r.active());
        for _ in 0..100 {
            r.update(0.0, 0.02);
        }
        assert!(!r.active());
    }
}
