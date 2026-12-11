//! Health reminders: stand up every N minutes, and nag about sleep late at night.
//! Text is picked at random (never the same line twice in a row).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReminderKind {
    Stand,
    Sleep,
    Water,
}

#[derive(Clone, Copy, Debug)]
pub struct Reminder {
    pub kind: ReminderKind,
    pub title: &'static str,
    pub body: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct ReminderCfg {
    pub stand: bool,
    pub stand_every_secs: f64,
    pub sleep: bool,
    pub sleep_every_secs: f64,
    /// Late window, local hours. `from > until` wraps midnight (23 -> 5).
    pub late_from: u8,
    pub late_until: u8,
    pub water: bool,
    pub water_every_secs: f64,
}

pub fn is_late(hour: u8, from: u8, until: u8) -> bool {
    if from == until {
        false
    } else if from > until {
        hour >= from || hour < until
    } else {
        hour >= from && hour < until
    }
}

const STAND_TITLES: [&str; 8] = [
    "Stand up!", "Time to move", "Stretch break", "Get off the chair", "Move a little", "Body check", "Leg day (lite)", "Quick walk?",
];
const STAND_BODIES: [&str; 26] = [
    "You've been sitting for a while. Stand up and stretch your legs.",
    "Roll your shoulders, shake out your wrists, and walk around for a minute.",
    "Your chair is not a life partner. Stand up!",
    "Two hours at the desk. Take a short walk and refill your water.",
    "Look at something far away for 20 seconds, then stand and stretch.",
    "Hydration check: grab a glass of water while you're up.",
    "Stand, stretch your back, and breathe deeply three times.",
    "Your spine called. It wants a break.",
    "Quick walk to the window? Fresh air counts.",
    "Do 10 calf raises and 10 shoulder rolls, then back to work.",
    "The code will still be here in 5 minutes. Go move.",
    "Neck stretch time: tilt left, tilt right, slowly.",
    "Stand up, reach for your toes, sit back down a new person.",
    "Even your pet wants you to get up. Your turn!",
    "Unclench your jaw, drop your shoulders, and stand up.",
    "A few minutes of walking now saves your back later.",
    "Blink slowly ten times, then stretch your arms overhead.",
    "Go stretch your legs, grab a snack, or just pace around.",
    "Sitting too long is sneaky. Stand for a bit.",
    "Walk to another room and back. Tiny trip, big difference.",
    "Wrist circles, finger stretches, then a short stroll.",
    "Your eyes and your back both need a break. Stand and look far away.",
    "Take a breather: stand, stretch, sip some water.",
    "Time to reset your posture, starting with standing up.",
    "Stand up and do a lap around the room. Go on.",
    "Hips, knees, ankles: wake them all up for a minute.",
];

const SLEEP_TITLES: [&str; 8] = [
    "It's late", "Time to sleep", "Go to bed", "Bedtime", "Sleepy time", "Lights out?", "Still awake?", "Night night",
];
const SLEEP_BODIES: [&str; 28] = [
    "It's getting really late. Save your work and go to sleep.",
    "Sleep is the best productivity hack. Close the laptop.",
    "Tomorrow-you is begging you to go to bed.",
    "The bugs will still be there in the morning. Sleep!",
    "Your brain files everything away while you sleep. Let it.",
    "Past bedtime. Wind down and rest your eyes.",
    "Screens off, lights low. Time to sleep.",
    "Every extra hour now is borrowed from tomorrow.",
    "Be kind to yourself tonight. Go to bed.",
    "Even the pet is yawning. Shut down for the night?",
    "Late-night ideas keep fine in a notebook. Write it down and sleep.",
    "Dim the lights, stretch a little, and call it a night.",
    "You've done enough today. Rest.",
    "Sleep now, shine tomorrow.",
    "Your body wants to recharge. Plug it into a bed.",
    "A tired mind makes tired mistakes. Go sleep.",
    "Close the tabs. Close the laptop. Close your eyes.",
    "Screen glow won't help you rest. Sleep will.",
    "Drink some water, brush your teeth, and head to bed.",
    "Another hour won't finish it, but sleep will help you finish it tomorrow.",
    "The night is for resting. Switch off and recharge.",
    "One more episode? No. Bed.",
    "Aim for 7-8 hours. The clock is ticking.",
    "Good night! Save your work and rest well.",
    "Your future self will thank you for sleeping now.",
    "Blue light is keeping you up. Let it go and get some rest.",
    "Nothing good happens after this hour. Go to sleep.",
    "Wrap it up. The island says: sleep.",
];

const WATER_TITLES: [&str; 6] = ["Drink water", "Hydrate!", "Water break", "Sip sip", "Glass time", "Stay hydrated"];
const WATER_BODIES: [&str; 16] = [
    "Grab a glass of water. Your brain is mostly water.",
    "Time for a few sips. Your future self says thanks.",
    "Dehydration makes you tired. Drink a glass now.",
    "Fill your bottle and take a few gulps.",
    "A glass of water now beats a headache later.",
    "Quick break: drink some water and look away from the screen.",
    "Water first, coffee second.",
    "Have you had water in the last hour? Fix that.",
    "Your focus runs better on water.",
    "Take a drink, then keep going.",
    "Hydration check, one glass please.",
    "Small sips add up. Drink up.",
    "Top up your glass and stretch while you're at it.",
    "Your body is asking for water. Listen to it.",
    "Refill, sip, repeat.",
    "A glass of water is the cheapest productivity boost.",
];

pub struct Reminders {
    last_stand: f64,
    last_water: f64,
    prev_water: bool,
    last_sleep: f64,
    prev_stand: bool,
    prev_sleep: bool,
    was_late: bool,
    rng: u64,
    last_title: [usize; 3],
    last_body: [usize; 3],
}

impl Reminders {
    pub fn new(now: f64, seed: u64) -> Self {
        Self {
            last_stand: now,
            last_water: now,
            prev_water: false,
            last_sleep: now,
            prev_stand: false,
            prev_sleep: false,
            was_late: false,
            rng: seed | 1,
            last_title: [usize::MAX; 3],
            last_body: [usize::MAX; 3],
        }
    }

    fn rand(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }

    fn pick(&mut self, slot: usize, len: usize, body: bool) -> usize {
        let mut i = (self.rand() % len as u64) as usize;
        let last = if body { self.last_body[slot] } else { self.last_title[slot] };
        if i == last {
            i = (i + 1) % len;
        }
        if body {
            self.last_body[slot] = i;
        } else {
            self.last_title[slot] = i;
        }
        i
    }

    fn make(&mut self, kind: ReminderKind) -> Reminder {
        match kind {
            ReminderKind::Stand => {
                let (t, b) = (self.pick(0, STAND_TITLES.len(), false), self.pick(0, STAND_BODIES.len(), true));
                Reminder { kind, title: STAND_TITLES[t], body: STAND_BODIES[b] }
            }
            ReminderKind::Sleep => {
                let (t, b) = (self.pick(1, SLEEP_TITLES.len(), false), self.pick(1, SLEEP_BODIES.len(), true));
                Reminder { kind, title: SLEEP_TITLES[t], body: SLEEP_BODIES[b] }
            }
            ReminderKind::Water => {
                let (t, b) = (self.pick(2, WATER_TITLES.len(), false), self.pick(2, WATER_BODIES.len(), true));
                Reminder { kind, title: WATER_TITLES[t], body: WATER_BODIES[b] }
            }
        }
    }

    /// Call about once a second. `hour` is the local hour in the chosen timezone.
    pub fn tick(&mut self, now: f64, hour: u8, cfg: &ReminderCfg) -> Option<Reminder> {
        // Turning a reminder on starts its countdown from now.
        if cfg.stand && !self.prev_stand {
            self.last_stand = now;
        }
        if cfg.sleep && !self.prev_sleep {
            self.last_sleep = now;
        }
        if cfg.water && !self.prev_water {
            self.last_water = now;
        }
        self.prev_water = cfg.water;
        self.prev_stand = cfg.stand;
        self.prev_sleep = cfg.sleep;

        let late = is_late(hour, cfg.late_from, cfg.late_until);
        let entered_late = late && !self.was_late;
        self.was_late = late;

        if late && cfg.sleep {
            // At night the sleep nag replaces stand-up reminders.
            if now - self.last_stand >= cfg.stand_every_secs {
                self.last_stand = now;
            }
            if entered_late || now - self.last_sleep >= cfg.sleep_every_secs {
                self.last_sleep = now;
                return Some(self.make(ReminderKind::Sleep));
            }
            return None;
        }
        if cfg.stand && now - self.last_stand >= cfg.stand_every_secs {
            self.last_stand = now;
            return Some(self.make(ReminderKind::Stand));
        }
        if cfg.water && now - self.last_water >= cfg.water_every_secs {
            self.last_water = now;
            return Some(self.make(ReminderKind::Water));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cfg() -> ReminderCfg {
        ReminderCfg { stand: true, stand_every_secs: 7200.0, sleep: true, sleep_every_secs: 1800.0, late_from: 23, late_until: 5, water: false, water_every_secs: 5400.0 }
    }
    #[test]
    fn late_window() {
        assert!(is_late(23, 23, 5));
        assert!(is_late(0, 23, 5));
        assert!(is_late(4, 23, 5));
        assert!(!is_late(5, 23, 5));
        assert!(!is_late(14, 23, 5));
        assert!(is_late(1, 0, 6));
        assert!(!is_late(7, 0, 6));
        assert!(!is_late(3, 3, 3));
    }
    #[test]
    fn stand_every_two_hours() {
        let mut r = Reminders::new(0.0, 42);
        assert!(r.tick(1.0, 10, &cfg()).is_none());
        assert!(r.tick(7199.0, 12, &cfg()).is_none());
        let x = r.tick(7201.0, 12, &cfg()).unwrap();
        assert_eq!(x.kind, ReminderKind::Stand);
        assert!(r.tick(7300.0, 12, &cfg()).is_none());
        assert!(r.tick(14_500.0, 14, &cfg()).is_some());
    }
    #[test]
    fn night_sleep_replaces_stand() {
        let mut r = Reminders::new(0.0, 7);
        assert!(r.tick(10.0, 22, &cfg()).is_none());
        // Entering the late window nags right away.
        let x = r.tick(20.0, 23, &cfg()).unwrap();
        assert_eq!(x.kind, ReminderKind::Sleep);
        assert!(r.tick(100.0, 23, &cfg()).is_none());
        assert_eq!(r.tick(20.0 + 1801.0, 23, &cfg()).unwrap().kind, ReminderKind::Sleep);
        // No stand reminder at night even after 2 h.
        let mut kinds = Vec::new();
        let mut t = 2000.0;
        while t < 20_000.0 {
            if let Some(x) = r.tick(t, 1, &cfg()) {
                kinds.push(x.kind);
            }
            t += 60.0;
        }
        assert!(!kinds.is_empty() && kinds.iter().all(|k| *k == ReminderKind::Sleep));
    }
    #[test]
    fn toggles_off_and_on() {
        let mut r = Reminders::new(0.0, 1);
        let mut c = cfg();
        c.stand = false;
        assert!(r.tick(9000.0, 12, &c).is_none());
        c.stand = true;
        assert!(r.tick(9001.0, 12, &c).is_none(), "countdown restarts when enabled");
        assert!(r.tick(9001.0 + 7200.0, 12, &c).is_some());
    }
    #[test]
    fn water_reminder() {
        let mut r = Reminders::new(0.0, 5);
        let mut c = cfg();
        c.stand = false;
        c.water = true;
        assert!(r.tick(10.0, 12, &c).is_none());
        let x = r.tick(10.0 + 5400.0, 12, &c).unwrap();
        assert_eq!(x.kind, ReminderKind::Water);
        assert!(r.tick(10.0 + 5401.0, 12, &c).is_none());
    }
    #[test]
    fn text_varies() {
        let mut r = Reminders::new(0.0, 99);
        let mut seen = std::collections::HashSet::new();
        let mut prev = "";
        for _ in 0..40 {
            let m = r.make(ReminderKind::Stand);
            assert_ne!(m.body, prev);
            prev = m.body;
            seen.insert(m.body);
        }
        assert!(seen.len() > 10);
    }
}
