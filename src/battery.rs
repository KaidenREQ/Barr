//! Battery watcher: decides when the island should peek (plug-in, unplug, low).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerStatus {
    pub has_battery: bool,
    /// On AC power.
    pub ac: bool,
    /// 0..=100.
    pub percent: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryEvent {
    PluggedIn,
    Unplugged,
    /// Dropped to the threshold while on battery.
    Low(u8),
}

#[derive(Default)]
pub struct BatteryWatch {
    prev: Option<PowerStatus>,
    low_fired: bool,
}

impl BatteryWatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed the latest reading. The first reading never fires.
    pub fn update(&mut self, s: PowerStatus, threshold: u8) -> Option<BatteryEvent> {
        if !s.has_battery {
            self.prev = None;
            return None;
        }
        let Some(prev) = self.prev else {
            self.low_fired = !s.ac && s.percent <= threshold;
            self.prev = Some(s);
            return None;
        };
        self.prev = Some(s);
        if s.ac || s.percent > threshold.saturating_add(2) {
            self.low_fired = false;
        }
        if s.ac && !prev.ac {
            return Some(BatteryEvent::PluggedIn);
        }
        if !s.ac && prev.ac {
            if s.percent <= threshold {
                self.low_fired = true;
            }
            return Some(BatteryEvent::Unplugged);
        }
        if !s.ac && s.percent <= threshold && !self.low_fired {
            self.low_fired = true;
            return Some(BatteryEvent::Low(s.percent));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn st(ac: bool, p: u8) -> PowerStatus {
        PowerStatus { has_battery: true, ac, percent: p }
    }
    #[test]
    fn plug_and_unplug() {
        let mut w = BatteryWatch::new();
        assert_eq!(w.update(st(false, 80), 20), None);
        assert_eq!(w.update(st(true, 80), 20), Some(BatteryEvent::PluggedIn));
        assert_eq!(w.update(st(true, 81), 20), None);
        assert_eq!(w.update(st(false, 81), 20), Some(BatteryEvent::Unplugged));
    }
    #[test]
    fn low_fires_once_and_rearms() {
        let mut w = BatteryWatch::new();
        w.update(st(false, 25), 20);
        assert_eq!(w.update(st(false, 21), 20), None);
        assert_eq!(w.update(st(false, 20), 20), Some(BatteryEvent::Low(20)));
        assert_eq!(w.update(st(false, 19), 20), None);
        w.update(st(true, 19), 20);
        w.update(st(true, 60), 20);
        w.update(st(false, 60), 20);
        assert_eq!(w.update(st(false, 20), 20), Some(BatteryEvent::Low(20)));
    }
    #[test]
    fn no_battery_never_fires() {
        let mut w = BatteryWatch::new();
        let s = PowerStatus { has_battery: false, ac: true, percent: 0 };
        assert_eq!(w.update(s, 20), None);
        assert_eq!(w.update(s, 20), None);
    }
    #[test]
    fn launching_already_low_stays_quiet() {
        let mut w = BatteryWatch::new();
        assert_eq!(w.update(st(false, 15), 20), None);
        assert_eq!(w.update(st(false, 14), 20), None);
    }
}
