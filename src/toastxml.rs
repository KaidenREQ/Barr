//! Parsing of Windows toast payloads (the XML stored in the notification database).

/// Payload bytes -> text (UTF-8 or UTF-16LE, with or without BOM).
pub fn decode_payload(b: &[u8]) -> String {
    if b.starts_with(&[0xFF, 0xFE]) {
        return utf16(&b[2..]);
    }
    if b.len() >= 4 && b[1] == 0 && b[3] == 0 {
        return utf16(b);
    }
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    String::from_utf8_lossy(b).into_owned()
}

fn utf16(b: &[u8]) -> String {
    let v: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&v)
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(semi) = tail.find(';').filter(|&p| p <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ent = &tail[1..semi];
        let ch = match ent {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// True for a toast payload (tiles and badges are ignored).
pub fn is_toast(xml: &str) -> bool {
    xml.trim_start().starts_with("<toast")
}

/// All `<text>` contents in order: title first, then body lines.
pub fn texts(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<text") {
        let after = &rest[i + 5..];
        if !matches!(after.chars().next(), Some('>' | ' ' | '\t' | '\r' | '\n' | '/')) {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find("</text>") else { break };
        let t = unescape(body[..end].trim());
        if !t.is_empty() {
            out.push(t);
        }
        rest = &body[end + 7..];
    }
    out
}

/// App user model id -> short readable name.
pub fn friendly_app(id: &str) -> String {
    let s = id.split('!').next().unwrap_or(id);
    let s = s.split_once('_').map_or(s, |(pkg, _)| pkg);
    let s = s.trim_end_matches(".exe").trim_end_matches(".EXE");
    let last = s.rsplit(['.', '\\', '/']).next().unwrap_or(s);
    let name = if last.is_empty() { id } else { last };
    let mut c = name.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => "App".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_texts() {
        let x = r#"<toast launch="a"><visual><binding template="ToastGeneric"><text>Budi &amp; Sari</text><text hint-maxLines="2">Hello &lt;3 &#x1F600;</text><text/><image src="x"/></binding></visual></toast>"#;
        assert!(is_toast(x));
        assert_eq!(texts(x), vec!["Budi & Sari".to_string(), "Hello <3 😀".to_string()]);
    }
    #[test]
    fn ignores_tiles_and_textbox() {
        assert!(!is_toast("<tile><visual/></tile>"));
        assert_eq!(texts("<toast><input id=\"q\"/><textbox>no</textbox></toast>"), Vec::<String>::new());
    }
    #[test]
    fn decodes_utf16_and_utf8() {
        let s = "<toast><text>Hai</text></toast>";
        let mut u16b = vec![0xFF, 0xFE];
        u16b.extend(s.encode_utf16().flat_map(|c| c.to_le_bytes()));
        assert_eq!(decode_payload(&u16b), s);
        let bare: Vec<u8> = s.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        assert_eq!(decode_payload(&bare), s);
        let mut u8b = vec![0xEF, 0xBB, 0xBF];
        u8b.extend(s.as_bytes());
        assert_eq!(decode_payload(&u8b), s);
    }
    #[test]
    fn app_names() {
        assert_eq!(friendly_app("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"), "WhatsAppDesktop");
        assert_eq!(friendly_app("Chrome"), "Chrome");
        assert_eq!(friendly_app("com.squirrel.slack.slack"), "Slack");
        assert_eq!(friendly_app("Microsoft.WindowsStore_8wekyb3d8bbwe!App"), "WindowsStore");
        assert_eq!(friendly_app("C:\\Apps\\Foo.exe"), "Foo");
    }
}
