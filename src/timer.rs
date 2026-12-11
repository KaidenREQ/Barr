//! Pomodoro / countdown timer. Time is passed in (seconds, monotonic) so it is testable.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Focus,
    ShortBreak,
    LongBreak,
    /// Plain countdown (5 min, 10 min, ...).
    Countdown,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Focus => "FOCUS",
            Phase::ShortBreak => "BREAK",
            Phase::LongBreak => "LONG BREAK",
            Phase::Countdown => "TIMER",
        }
    }
}

/// Pomodoro lengths, in seconds.
#[derive(Clone, Copy, Debug)]
pub struct TimerCfg {
    pub focus: f64,
    pub short: f64,
    pub long: f64,
    /// Every Nth focus session is followed by a long break.
    pub long_every: u32,
    /// Start the next phase automatically.
    pub auto_next: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerEvent {
    /// `phase` ended; `next` is what runs now (auto) or what is suggested (manual).
    Finished { phase: Phase, next: Option<Phase>, auto_started: bool },
}

#[derive(Default)]
pub struct Timer {
    phase: Option<Phase>,
    total: f64,
    remaining: f64,
    end_at: f64,
    running: bool,
    cycles: u32,
}

impl Timer {
    pub fn new() -> Self {
        Self::default()
    }

    fn begin(&mut self, phase: Phase, secs: f64, now: f64) {
        self.phase = Some(phase);
        self.total = secs.max(1.0);
        self.remaining = self.total;
        self.end_at = now + self.total;
        self.running = true;
    }

    pub fn start_pomodoro(&mut self, now: f64, cfg: &TimerCfg) {
        self.cycles = 0;
        self.begin(Phase::Focus, cfg.focus, now);
    }

    pub fn start_countdown(&mut self, secs: f64, now: f64) {
        self.begin(Phase::Countdown, secs, now);
    }

    pub fn pause(&mut self, now: f64) {
        if self.running {
            self.remaining = (self.end_at - now).max(0.0);
            self.running = false;
        }
    }

    pub fn resume(&mut self, now: f64) {
        if self.phase.is_some() && !self.running {
            self.end_at = now + self.remaining;
            self.running = true;
        }
    }

    pub fn toggle(&mut self, now: f64) {
        if self.running {
            self.pause(now)
        } else {
            self.resume(now)
        }
    }

    pub fn stop(&mut self) {
        self.phase = None;
        self.running = false;
    }

    /// A timer exists (running or paused).
    pub fn active(&self) -> bool {
        self.phase.is_some()
    }
    pub fn running(&self) -> bool {
        self.running
    }
    pub fn phase(&self) -> Option<Phase> {
        self.phase
    }

    pub fn remaining(&self, now: f64) -> f64 {
        if self.running {
            (self.end_at - now).max(0.0)
        } else {
            self.remaining
        }
    }

    /// Elapsed fraction 0..1 of the current phase.
    pub fn frac(&self, now: f64) -> f32 {
        if self.phase.is_none() || self.total <= 0.0 {
            return 0.0;
        }
        (1.0 - self.remaining(now) / self.total).clamp(0.0, 1.0) as f32
    }

    /// Call regularly. Returns an event when a phase ends.
    pub fn tick(&mut self, now: f64, cfg: &TimerCfg) -> Option<TimerEvent> {
        if !self.running || now < self.end_at {
            return None;
        }
        let phase = self.phase?;
        let next = match phase {
            Phase::Focus => {
                self.cycles += 1;
                if cfg.long_every > 0 && self.cycles % cfg.long_every == 0 {
                    Some(Phase::LongBreak)
                } else {
                    Some(Phase::ShortBreak)
                }
            }
            Phase::ShortBreak | Phase::LongBreak => Some(Phase::Focus),
            Phase::Countdown => None,
        };
        let auto = cfg.auto_next && next.is_some();
        if let (true, Some(n)) = (auto, next) {
            let secs = match n {
                Phase::Focus => cfg.focus,
                Phase::ShortBreak => cfg.short,
                _ => cfg.long,
            };
            // Continue from the planned end so phases don't drift.
            let start = self.end_at.max(now - 1.0);
            self.begin(n, secs, start);
        } else {
            self.stop();
        }
        Some(TimerEvent::Finished { phase, next, auto_started: auto })
    }
}

/// `24:59`, `1:05:00`. Rounds up so the display never shows 00:00 before the end.
pub fn format_clock(secs: f64) -> String {
    let s = secs.max(0.0).ceil() as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cfg(auto: bool) -> TimerCfg {
        TimerCfg { focus: 100.0, short: 20.0, long: 60.0, long_every: 2, auto_next: auto }
    }
    #[test]
    fn countdown_finishes_once() {
        let mut t = Timer::new();
        t.start_countdown(10.0, 0.0);
        assert_eq!(t.tick(5.0, &cfg(true)), None);
        assert_eq!(t.remaining(4.0), 6.0);
        let ev = t.tick(10.0, &cfg(true));
        assert_eq!(ev, Some(TimerEvent::Finished { phase: Phase::Countdown, next: None, auto_started: false }));
        assert!(!t.active());
        assert_eq!(t.tick(11.0, &cfg(true)), None);
    }
    #[test]
    fn pause_resume_keeps_remaining() {
        let mut t = Timer::new();
        t.start_countdown(60.0, 0.0);
        t.pause(20.0);
        assert_eq!(t.remaining(500.0), 40.0);
        assert_eq!(t.tick(500.0, &cfg(true)), None);
        t.resume(500.0);
        assert_eq!(t.remaining(510.0), 30.0);
        assert!((t.frac(510.0) - 0.5).abs() < 1e-6);
    }
    #[test]
    fn pomodoro_cycle_auto() {
        let mut t = Timer::new();
        let c = cfg(true);
        t.start_pomodoro(0.0, &c);
        let e = t.tick(100.0, &c).unwrap();
        assert_eq!(e, TimerEvent::Finished { phase: Phase::Focus, next: Some(Phase::ShortBreak), auto_started: true });
        assert_eq!(t.phase(), Some(Phase::ShortBreak));
        let e = t.tick(120.0, &c).unwrap();
        assert_eq!(e, TimerEvent::Finished { phase: Phase::ShortBreak, next: Some(Phase::Focus), auto_started: true });
        // second focus -> long break (long_every = 2)
        let e = t.tick(220.0, &c).unwrap();
        assert_eq!(e, TimerEvent::Finished { phase: Phase::Focus, next: Some(Phase::LongBreak), auto_started: true });
    }
    #[test]
    fn manual_next_stops() {
        let mut t = Timer::new();
        let c = cfg(false);
        t.start_pomodoro(0.0, &c);
        let e = t.tick(100.0, &c).unwrap();
        assert_eq!(e, TimerEvent::Finished { phase: Phase::Focus, next: Some(Phase::ShortBreak), auto_started: false });
        assert!(!t.active());
    }
    #[test]
    fn clock_format() {
        assert_eq!(format_clock(1499.2), "25:00");
        assert_eq!(format_clock(59.0), "00:59");
        assert_eq!(format_clock(3725.0), "1:02:05");
        assert_eq!(format_clock(-3.0), "00:00");
    }
}
