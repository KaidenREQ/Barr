//! Synced lyrics: LRC parsing, current-line lookup, and parsing of the LRCLIB / NetEase
//! responses. Pure logic; the HTTP fetching lives in the binary (`lyrics.rs` there).
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Start time in seconds.
    pub t: f32,
    pub text: String,
}

fn parse_stamp(tag: &str) -> Option<f32> {
    let (m, s) = tag.split_once(':')?;
    let m: u32 = m.trim().parse().ok()?;
    let s = s.trim().replace([',', ':'], ".");
    let s: f32 = s.parse().ok()?;
    (s < 100.0).then_some(m as f32 * 60.0 + s)
}

/// Removes word-level `<00:12.30>` tags of "enhanced" LRC.
fn strip_word_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parses LRC text (`[mm:ss.xx] words`, several stamps per line, `[offset:ms]`) into sorted lines.
pub fn parse_lrc(s: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut offset = 0.0f32;
    for raw in s.lines() {
        let mut rest = raw.trim();
        let mut stamps = Vec::new();
        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else { break };
            let tag = &rest[1..end];
            if let Some(t) = parse_stamp(tag) {
                stamps.push(t);
            } else if let Some(v) = tag.strip_prefix("offset:") {
                offset = v.trim().parse::<f32>().unwrap_or(0.0) / 1000.0;
            }
            rest = &rest[end + 1..];
        }
        if stamps.is_empty() {
            continue;
        }
        let text = strip_word_tags(rest);
        for t in stamps {
            out.push(Line { t, text: text.clone() });
        }
    }
    for l in &mut out {
        l.t = (l.t - offset).max(0.0);
    }
    out.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// Index of the line being sung at `pos` seconds (None before the first line).
pub fn current(lines: &[Line], pos: f32) -> Option<usize> {
    lines.partition_point(|l| l.t <= pos).checked_sub(1)
}

/// Stable cache file name for a song.
pub fn cache_key(artist: &str, title: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in format!("{}\u{1}{}", artist.to_lowercase(), title.to_lowercase()).bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Search-friendly title: drops `(feat. X)`, `[Remastered]` and ` - Live` style suffixes.
pub fn clean_title(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in title.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let cut = out.split(" - ").next().unwrap_or(&out);
    let t = cut.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        title.trim().to_string()
    } else {
        t
    }
}

pub fn urlencode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// LRCLIB `/api/get` (object) or `/api/search` (array): best synced lyrics by duration.
pub fn lrclib_pick(json: &str, duration: f64) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let items: Vec<&Value> = match &v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(_) => vec![&v],
        _ => return None,
    };
    let mut best: Option<(f64, String)> = None;
    for it in items {
        let Some(lrc) = it.get("syncedLyrics").and_then(|x| x.as_str()).filter(|s| s.contains('[')) else { continue };
        let diff = match (it.get("duration").and_then(|d| d.as_f64()), duration > 0.0) {
            (Some(d), true) => (d - duration).abs(),
            _ => 0.0,
        };
        if diff > 6.0 {
            continue;
        }
        if best.as_ref().map_or(true, |b| diff < b.0) {
            best = Some((diff, lrc.to_string()));
        }
    }
    best.map(|b| b.1)
}

/// NetEase search result -> song id whose title and duration match.
pub fn netease_pick(json: &str, title: &str, duration: f64) -> Option<u64> {
    let v: Value = serde_json::from_str(json).ok()?;
    let want = clean_title(title).to_lowercase();
    for s in v.get("result")?.get("songs")?.as_array()? {
        let name = s.get("name").and_then(|n| n.as_str()).unwrap_or("").to_lowercase();
        let ok_title = !want.is_empty() && (name.contains(&want) || want.contains(&name));
        let dur_ms = s.get("duration").or_else(|| s.get("dt")).and_then(|d| d.as_f64());
        let ok_dur = match (dur_ms, duration > 0.0) {
            (Some(d), true) => (d / 1000.0 - duration).abs() <= 6.0,
            _ => true,
        };
        if ok_title && ok_dur {
            return s.get("id").and_then(|i| i.as_u64());
        }
    }
    None
}

pub fn netease_lyric(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let l = v.get("lrc")?.get("lyric")?.as_str()?;
    l.contains('[').then(|| l.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc() {
        let l = parse_lrc("[ti:Song]\n[ar:Me]\n[00:12.50] Hello <00:12.80>world\n[00:05.00][01:00.25]Chorus\n[00:20]\nnoise\n");
        assert_eq!(l.len(), 4);
        assert_eq!(l[0], Line { t: 5.0, text: "Chorus".into() });
        assert_eq!(l[1], Line { t: 12.5, text: "Hello world".into() });
        assert_eq!(l[2].text, "");
        assert!((l[3].t - 60.25).abs() < 1e-3);
    }
    #[test]
    fn lrc_offset() {
        let l = parse_lrc("[offset:+500]\n[00:10.00]a");
        assert!((l[0].t - 9.5).abs() < 1e-3);
    }
    #[test]
    fn finds_current_line() {
        let l = parse_lrc("[00:05.00]a\n[00:10.00]b\n[00:20.00]c");
        assert_eq!(current(&l, 1.0), None);
        assert_eq!(current(&l, 5.0), Some(0));
        assert_eq!(current(&l, 15.0), Some(1));
        assert_eq!(current(&l, 999.0), Some(2));
        assert_eq!(current(&[], 3.0), None);
    }
    #[test]
    fn titles_and_urls() {
        assert_eq!(clean_title("Shape of You (feat. X) [Remastered] - Live"), "Shape of You");
        assert_eq!(clean_title("(Intro)"), "(Intro)");
        assert_eq!(urlencode("a b&c/é"), "a%20b%26c%2F%C3%A9");
        assert_eq!(cache_key("A", "B"), cache_key("a", "b"));
        assert_ne!(cache_key("a", "b"), cache_key("a", "c"));
    }
    #[test]
    fn picks_lrclib() {
        let obj = r#"{"duration":200.4,"syncedLyrics":"[00:01.00]hi","plainLyrics":"hi"}"#;
        assert_eq!(lrclib_pick(obj, 200.0).as_deref(), Some("[00:01.00]hi"));
        assert_eq!(lrclib_pick(obj, 300.0), None, "wrong version of the song");
        let arr = r#"[{"duration":100,"syncedLyrics":null},{"duration":209,"syncedLyrics":"[00:02.00]far"},{"duration":201,"syncedLyrics":"[00:03.00]near"}]"#;
        assert_eq!(lrclib_pick(arr, 200.0).as_deref(), Some("[00:03.00]near"));
        assert_eq!(lrclib_pick("not json", 1.0), None);
    }
    #[test]
    fn picks_netease() {
        let j = r#"{"result":{"songs":[{"id":1,"name":"Other","duration":200000},{"id":2,"name":"Shape of You","duration":233000}]}}"#;
        assert_eq!(netease_pick(j, "Shape of You (Remix)", 233.0), Some(2));
        assert_eq!(netease_pick(j, "Shape of You", 100.0), None);
        assert_eq!(netease_lyric(r#"{"lrc":{"lyric":"[00:01.00]x"}}"#).as_deref(), Some("[00:01.00]x"));
        assert_eq!(netease_lyric(r#"{"lrc":{"lyric":"no timing"}}"#), None);
    }
}
