//! Background lyrics fetching (LRCLIB first, NetEase as fallback) with an on-disk cache.
//! One short-lived thread per song; results come back over a channel and are polled by the UI.
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use island_core::config::{config_dir, log_line};
use island_core::lyrics_parse::{self as core, Line};

pub struct Lyrics {
    tx: Sender<(String, Vec<Line>)>,
    rx: Receiver<(String, Vec<Line>)>,
    key: String,
    pub lines: Vec<Line>,
}

fn get(agent: &ureq::Agent, url: &str, netease: bool) -> Option<String> {
    let mut req = agent.get(url);
    if netease {
        req = req.set("Referer", "https://music.163.com").set("Cookie", "appver=2.0.2; os=pc");
    }
    req.call().ok()?.into_string().ok()
}

fn fetch(artist: &str, title: &str, album: &str, duration: f64, sources: &[String]) -> Option<String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(7))
        .user_agent("DynamicIsland/0.3 (Windows desktop widget)")
        .build();
    let clean = core::clean_title(title);
    for src in sources {
        match src.to_ascii_lowercase().as_str() {
            "lrclib" => {
                let url = format!(
                    "https://lrclib.net/api/get?artist_name={}&track_name={}&album_name={}&duration={}",
                    core::urlencode(artist),
                    core::urlencode(&clean),
                    core::urlencode(album),
                    duration.round() as i64
                );
                if let Some(l) = get(&agent, &url, false).and_then(|j| core::lrclib_pick(&j, duration)) {
                    return Some(l);
                }
                let url = format!("https://lrclib.net/api/search?track_name={}&artist_name={}", core::urlencode(&clean), core::urlencode(artist));
                if let Some(l) = get(&agent, &url, false).and_then(|j| core::lrclib_pick(&j, duration)) {
                    return Some(l);
                }
            }
            "netease" => {
                let q = core::urlencode(&format!("{artist} {clean}"));
                let url = format!("https://music.163.com/api/search/get?s={q}&type=1&limit=6");
                if let Some(id) = get(&agent, &url, true).and_then(|j| core::netease_pick(&j, title, duration)) {
                    let url = format!("https://music.163.com/api/song/lyric?id={id}&lv=1&kv=1&tv=-1");
                    if let Some(l) = get(&agent, &url, true).and_then(|j| core::netease_lyric(&j)) {
                        return Some(l);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// Cache hit (Some), cached "not found" (Some(empty)) or miss (None).
fn read_cache(path: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    if text.trim() == "NONE" {
        let age = std::fs::metadata(path).ok()?.modified().ok()?.elapsed().ok()?;
        return (age < Duration::from_secs(7 * 86400)).then(String::new);
    }
    Some(text)
}

impl Lyrics {
    pub fn new() -> Lyrics {
        let (tx, rx) = channel();
        Lyrics { tx, rx, key: String::new(), lines: Vec::new() }
    }

    pub fn clear(&mut self) {
        self.key.clear();
        self.lines.clear();
    }

    /// Starts loading lyrics for a song (no-op if it is already the current one).
    pub fn request(&mut self, artist: &str, title: &str, album: &str, duration: f64, sources: Vec<String>) {
        let key = core::cache_key(artist, title);
        if key == self.key {
            return;
        }
        self.key = key.clone();
        self.lines.clear();
        let (artist, title, album, tx) = (artist.to_string(), title.to_string(), album.to_string(), self.tx.clone());
        std::thread::spawn(move || {
            let dir = config_dir().join("lyrics");
            let path = dir.join(format!("{key}.lrc"));
            let text = match read_cache(&path) {
                Some(t) => t,
                None => {
                    let found = fetch(&artist, &title, &album, duration, &sources);
                    let _ = std::fs::create_dir_all(&dir);
                    if let Err(e) = std::fs::write(&path, found.as_deref().unwrap_or("NONE")) {
                        log_line(&format!("lyrics cache write failed: {e}"));
                    }
                    found.unwrap_or_default()
                }
            };
            let _ = tx.send((key, core::parse_lrc(&text)));
        });
    }

    /// Applies finished downloads. Returns true when the lyrics changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((key, lines)) = self.rx.try_recv() {
            if key == self.key {
                self.lines = lines;
                changed = true;
            }
        }
        changed
    }
}
