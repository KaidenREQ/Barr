//! Small persistent state kept next to config.json (`state.json`):
//! Pomodoro statistics, quick notes and the file shelf.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct Stats {
    /// day number (days since 1970-01-01) -> (focus sessions, focus minutes)
    pub days: BTreeMap<i64, (u32, u32)>,
}

impl Stats {
    pub fn add_focus(&mut self, day: i64, mins: u32) {
        let e = self.days.entry(day).or_insert((0, 0));
        e.0 += 1;
        e.1 += mins;
        // Keep ~90 days.
        let cutoff = day - 90;
        self.days.retain(|d, _| *d >= cutoff);
    }
    pub fn today(&self, day: i64) -> (u32, u32) {
        self.days.get(&day).copied().unwrap_or((0, 0))
    }
    /// Consecutive days with at least one session, ending today (or yesterday if none yet today).
    pub fn streak(&self, day: i64) -> u32 {
        let mut d = if self.days.contains_key(&day) { day } else { day - 1 };
        let mut n = 0;
        while self.days.contains_key(&d) {
            n += 1;
            d -= 1;
        }
        n
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct State {
    pub stats: Stats,
    /// Newest first.
    pub notes: Vec<String>,
    /// Files / folders parked on the shelf, newest first.
    pub shelf: Vec<String>,
}

pub const MAX_NOTES: usize = 20;
pub const MAX_SHELF: usize = 8;

impl State {
    pub fn path() -> std::path::PathBuf {
        crate::config::config_dir().join("state.json")
    }
    pub fn load() -> State {
        std::fs::read_to_string(Self::path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        let _ = std::fs::create_dir_all(crate::config::config_dir());
        if let Ok(t) = serde_json::to_string_pretty(self) {
            if let Err(e) = std::fs::write(Self::path(), t) {
                crate::config::log_line(&format!("state save failed: {e}"));
            }
        }
    }
    pub fn add_note(&mut self, text: &str) -> bool {
        let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if t.is_empty() {
            return false;
        }
        let t: String = t.chars().take(160).collect();
        self.notes.retain(|n| *n != t);
        self.notes.insert(0, t);
        self.notes.truncate(MAX_NOTES);
        true
    }
    /// Adds to the shelf; returns false if already there.
    pub fn add_shelf(&mut self, path: &str) -> bool {
        if self.shelf.iter().any(|p| p.eq_ignore_ascii_case(path)) {
            return false;
        }
        self.shelf.insert(0, path.to_string());
        self.shelf.truncate(MAX_SHELF);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stats_and_streak() {
        let mut s = Stats::default();
        s.add_focus(100, 25);
        s.add_focus(100, 25);
        s.add_focus(99, 25);
        s.add_focus(98, 25);
        s.add_focus(95, 25);
        assert_eq!(s.today(100), (2, 50));
        assert_eq!(s.streak(100), 3);
        assert_eq!(s.streak(101), 3, "yesterday counts until today ends");
        assert_eq!(s.streak(103), 0);
        s.add_focus(300, 25);
        assert!(!s.days.contains_key(&95), "old days are pruned");
    }
    #[test]
    fn notes_and_shelf() {
        let mut st = State::default();
        assert!(!st.add_note("   "));
        assert!(st.add_note("  hello \n world "));
        assert_eq!(st.notes[0], "hello world");
        st.add_note("two");
        st.add_note("hello world");
        assert_eq!(st.notes, vec!["hello world".to_string(), "two".to_string()]);
        assert!(st.add_shelf("C:\\a.txt"));
        assert!(!st.add_shelf("c:\\A.TXT"));
        for i in 0..20 {
            st.add_shelf(&format!("C:\\f{i}"));
        }
        assert_eq!(st.shelf.len(), MAX_SHELF);
        assert_eq!(st.shelf[0], "C:\\f19");
    }
    #[test]
    fn json_roundtrip() {
        let mut st = State::default();
        st.stats.add_focus(20_000, 25);
        st.add_note("x");
        let t = serde_json::to_string(&st).unwrap();
        let back: State = serde_json::from_str(&t).unwrap();
        assert_eq!(back.stats.today(20_000), (1, 25));
        assert_eq!(back.notes, vec!["x".to_string()]);
    }
}
