//! Software renderer: tiny-skia vectors + ab_glyph text → premultiplied RGBA pixmap.
//!
//! All coordinates in this file are LOGICAL pixels; `Scene::scale` (DPI) is applied
//! through a transform. Edit the layout constants in `collapsed()` / `expanded()`
//! to change the look.
use ab_glyph::{point, Font, FontVec, PxScale, ScaleFont};
use island_core::config::Config;
use island_core::notice::{Notice, NoticeKind};
use std::cell::Cell;
use std::collections::HashMap;
use island_core::pet::{Pet, PetKind, PetState, HAPPY_SECS};
use island_core::track::TrackInfo;
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineCap, LinearGradient, Mask, Paint, Path,
    PathBuilder, Pattern, Pixmap, PixmapPaint, Point, Rect, Shader, SpreadMode, Stroke, Transform,
};

/// Transparent margin around the pill (room for the drop shadow and spring overshoot).
pub const PAD: f32 = 28.0;
const K: f32 = 0.5523;

/// Loaded UI fonts (Segoe UI from the Windows fonts folder).
pub struct Fonts {
    pub regular: Option<FontVec>,
    pub bold: Option<FontVec>,
}

impl Fonts {
    /// Loads fonts; missing fonts simply mean no text (never a panic).
    pub fn load() -> Fonts {
        let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let try_load = |names: &[&str]| -> Option<FontVec> {
            for n in names {
                if let Ok(bytes) = std::fs::read(format!("{dir}\\Fonts\\{n}")) {
                    if let Ok(f) = FontVec::try_from_vec(bytes) {
                        return Some(f);
                    }
                }
            }
            None
        };
        Fonts {
            regular: try_load(&["segoeui.ttf", "arial.ttf"]),
            bold: try_load(&["segoeuib.ttf", "arialbd.ttf"]),
        }
    }
}

/// A quick peek shown in the slightly enlarged pill (or as an overlay while expanded).
#[derive(Clone, Debug)]
pub enum Hud {
    Volume { level: f32, muted: bool },
    Battery { percent: u8, charging: bool, low: bool },
    Notice { kind: NoticeKind, title: String },
    Clip { text: String },
    Key { label: &'static str, on: bool },
    Privacy { label: String, camera: bool },
    Net { online: bool },
}

/// Active timer as shown on screen.
pub struct TimerView {
    pub label: &'static str,
    pub text: String,
    /// Elapsed fraction 0..1.
    pub frac: f32,
    pub running: bool,
    /// Break phase (tinted green instead of the accent).
    pub brk: bool,
}

/// Next prayer, preformatted by the app.
pub struct PrayerView {
    /// `Dzuhur 11:52`
    pub short: String,
    /// `Next: Dzuhur 11:52 · in 42 min`
    pub full: String,
    /// Within the next hour: promoted to the bottom row while music is shown.
    pub soon: bool,
    /// `Ashar 12m`, shown in the collapsed pill when close.
    pub pill: String,
    pub mins: f32,
}

/// One icon cell on the Dock / Shelf pages.
pub struct DockCell {
    pub label: String,
    /// Key into `PageData::icons` (the file / exe path).
    pub icon: Option<String>,
    /// Pinned app that is currently running.
    pub active: bool,
}

/// Everything the swipeable pages need.
pub struct PageData<'a> {
    pub icons: &'a HashMap<String, Pixmap>,
    pub pinned: Vec<DockCell>,
    pub running: Vec<DockCell>,
    pub shelf: Vec<DockCell>,
    /// `Today 3 sessions · 75 min · streak 4`
    pub stats: String,
    pub note: Option<String>,
}

/// Swipeable pages: 0 Music, 1 Tools, 2 Dock, 3 Shelf.
pub const PAGES: usize = 4;

/// Font size of the lyric line in the collapsed pill.
pub fn lyric_pill_size(cfg: &Config) -> f32 {
    if cfg.lyrics_grow {
        cfg.lyrics_font_size
    } else {
        12.5
    }
}

/// Width of a line of text in logical px (used to size the pill to the lyric).
pub fn measure_text(fonts: &Fonts, bold: bool, s: &str, size: f32, scale: f32) -> f32 {
    let font = if bold { &fonts.bold } else { &fonts.regular };
    font.as_ref().map_or(0.0, |f| measure(f, s, size * scale) / scale)
}

/// Everything needed to draw one frame.
pub struct Scene<'a> {
    pub cfg: &'a Config,
    /// Expansion 0..1 (can overshoot).
    pub p: f32,
    /// Peek / notification bump 0..1 (0.3 = "something is waiting", 1 = full peek).
    pub b: f32,
    /// Seconds since start (animation clock).
    pub t: f32,
    pub time: &'a str,
    pub date: &'a str,
    pub track: Option<&'a TrackInfo>,
    pub progress: f32,
    pub art: Option<&'a Pixmap>,
    pub pet: &'a Pet,
    pub scale: f32,
    pub fonts: &'a Fonts,
    pub accent: [u8; 3],
    pub pet_color: [u8; 3],
    pub hud: Option<Hud>,
    /// Notice to show on the expanded page.
    pub notice: Option<&'a Notice>,
    /// Number of unread notices.
    pub pending: usize,
    pub timer: Option<TimerView>,
    pub prayer: Option<&'a PrayerView>,
    /// Music rhythm: smoothed loudness and beat pulse (0..1).
    pub level: f32,
    pub beat: f32,
    /// Real audio is playing (drives the equalizer and the dance).
    pub live: bool,
    /// Horizontal page position (0.0 = Music ... 3.0 = Shelf), animated.
    pub page_pos: f32,
    pub pages: &'a PageData<'a>,
    /// A file is being dragged over the island.
    pub dragging: bool,
    pub mic: bool,
    pub cam: bool,
    /// Current synced lyric line (None = no lyrics / instrumental gap).
    pub lyric: Option<&'a str>,
    /// 0..1 fade-in of the current lyric line.
    pub lyric_fade: f32,
    /// Extra collapsed width / height (px) so the pill fits the lyric line.
    pub lyric_w: f32,
    pub lyric_h: f32,
    /// Horizontal offset applied to text while a page slides (set by `expanded`).
    pub xoff: Cell<f32>,
}

// ---------- layout shared with hit-testing (logical canvas coords) ----------

/// Current pill size: collapsed -> peek (by `b`) -> expanded (by `p`).
/// `xw` / `xh` = extra collapsed width / height (px) while a lyric line is shown; they fade out during a peek.
pub fn pill_size(cfg: &Config, b: f32, p: f32, xw: f32, xh: f32) -> (f32, f32) {
    let g = (1.0 - b).clamp(0.0, 1.0);
    let bw = cfg.width_collapsed + xw * g + (cfg.width_peek - cfg.width_collapsed) * b;
    let bh = cfg.height_collapsed + xh * g + (cfg.height_peek - cfg.height_collapsed) * b;
    (bw + (cfg.width_expanded - bw) * p, bh + (cfg.height_expanded - bh) * p)
}
/// Pet position (cx, cy, radius) when expanded.
pub fn pet_spot_expanded(cfg: &Config) -> (f32, f32, f32) {
    (PAD + cfg.width_expanded - 38.0, 42.0, 15.0)
}
/// Pet position when collapsed or peeking.
pub fn pet_spot_collapsed(cfg: &Config, b: f32, p: f32, xw: f32, xh: f32) -> (f32, f32, f32) {
    let cw = cfg.width_expanded + 2.0 * PAD;
    let (w, h) = pill_size(cfg, b, p, xw, xh);
    (cw / 2.0 - w / 2.0 + 20.0, h / 2.0, 9.0)
}
/// Centers of the prev / play / next buttons.
pub fn control_centers(cfg: &Config) -> ((f32, f32), (f32, f32), (f32, f32)) {
    let cx = PAD + cfg.width_expanded / 2.0;
    ((cx - 54.0, 124.0), (cx, 124.0), (cx + 54.0, 124.0))
}
/// Icon cell on the Dock page: row 0 = pinned, row 1 = running.
pub fn dock_cell_rect(row: usize, i: usize) -> (f32, f32, f32, f32) {
    (PAD + 18.0 + i as f32 * 46.0, if row == 0 { 30.0 } else { 94.0 }, 44.0, 44.0)
}
pub fn dock_hit(lx: f32, ly: f32) -> Option<(usize, usize)> {
    for row in 0..2 {
        for i in 0..8 {
            let (x, y, w, h) = dock_cell_rect(row, i);
            if lx >= x && lx <= x + w && ly >= y && ly <= y + h {
                return Some((row, i));
            }
        }
    }
    None
}
/// Cell on the Shelf page (4 columns x 2 rows).
pub fn shelf_cell_rect(i: usize) -> (f32, f32, f32, f32) {
    (PAD + 18.0 + (i % 4) as f32 * 94.0, 26.0 + (i / 4) as f32 * 58.0, 90.0, 54.0)
}
pub fn shelf_hit(lx: f32, ly: f32) -> Option<usize> {
    (0..8).find(|&i| {
        let (x, y, w, h) = shelf_cell_rect(i);
        lx >= x && lx <= x + w && ly >= y && ly <= y + h
    })
}
/// Buttons on the Tools page: Pomodoro, Pause/Resume, Stop.
pub fn tools_button_rect(i: usize) -> (f32, f32, f32, f32) {
    (PAD + 18.0 + i as f32 * 128.0, 24.0, 118.0, 26.0)
}
pub fn tools_hit(lx: f32, ly: f32) -> Option<usize> {
    (0..3).find(|&i| {
        let (x, y, w, h) = tools_button_rect(i);
        lx >= x && lx <= x + w && ly >= y && ly <= y + h
    })
}
/// Page dots along the bottom edge.
pub fn dots_hit(cfg: &Config, lx: f32, ly: f32) -> Option<usize> {
    if ly < 143.0 {
        return None;
    }
    let cx = PAD + cfg.width_expanded / 2.0;
    (0..PAGES).find(|&i| (lx - (cx + (i as f32 - (PAGES - 1) as f32 / 2.0) * 12.0)).abs() <= 7.0)
}

/// Clickable timer chip (bottom-left of the expanded view): x0, y0, x1, y1.
pub fn timer_chip_rect(_cfg: &Config) -> (f32, f32, f32, f32) {
    (PAD + 6.0, 110.0, PAD + 132.0, 144.0)
}

// ---------- helpers ----------

fn paint(c: [u8; 3], a: f32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], (a.clamp(0.0, 1.0) * 255.0) as u8);
    p.anti_alias = true;
    p
}

fn grad(x0: f32, y0: f32, x1: f32, y1: f32, stops: &[(f32, [u8; 3], f32)]) -> Option<Paint<'static>> {
    let st: Vec<GradientStop> = stops
        .iter()
        .map(|(o, c, a)| GradientStop::new(*o, Color::from_rgba8(c[0], c[1], c[2], (a.clamp(0.0, 1.0) * 255.0) as u8)))
        .collect();
    let shader: Shader<'static> =
        LinearGradient::new(Point::from_xy(x0, y0), Point::from_xy(x1, y1), st, SpreadMode::Pad, Transform::identity())?;
    let mut p = Paint::default();
    p.shader = shader;
    p.anti_alias = true;
    Some(p)
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Rounded rect with separate top / bottom corner radii.
fn rrect(x: f32, y: f32, w: f32, h: f32, rt: f32, rb: f32) -> Option<Path> {
    let lim = (w / 2.0).min(h / 2.0).max(0.0);
    let (rt, rb) = (rt.clamp(0.0, lim), rb.clamp(0.0, lim));
    let k = 1.0 - K;
    let mut pb = PathBuilder::new();
    pb.move_to(x + rt, y);
    pb.line_to(x + w - rt, y);
    pb.cubic_to(x + w - rt * k, y, x + w, y + rt * k, x + w, y + rt);
    pb.line_to(x + w, y + h - rb);
    pb.cubic_to(x + w, y + h - rb * k, x + w - rb * k, y + h, x + w - rb, y + h);
    pb.line_to(x + rb, y + h);
    pb.cubic_to(x + rb * k, y + h, x, y + h - rb * k, x, y + h - rb);
    pb.line_to(x, y + rt);
    pb.cubic_to(x, y + rt * k, x + rt * k, y, x + rt, y);
    pb.close();
    pb.finish()
}

fn poly(pts: &[(f32, f32)]) -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    for p in &pts[1..] {
        pb.line_to(p.0, p.1);
    }
    pb.close();
    pb.finish()
}

fn oval(x: f32, y: f32, w: f32, h: f32) -> Option<Path> {
    Rect::from_xywh(x, y, w, h).and_then(PathBuilder::from_oval)
}

fn fillp(pm: &mut Pixmap, path: Option<Path>, c: [u8; 3], a: f32, tr: Transform) {
    if let Some(p) = path {
        pm.fill_path(&p, &paint(c, a), FillRule::Winding, tr, None);
    }
}

fn strokep(pm: &mut Pixmap, path: Option<Path>, c: [u8; 3], a: f32, width: f32, tr: Transform) {
    if let Some(p) = path {
        let st = Stroke { width, line_cap: LineCap::Round, ..Default::default() };
        pm.stroke_path(&p, &paint(c, a), &st, tr, None);
    }
}

fn line(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    pb.finish()
}

// ---------- text ----------

#[derive(Clone, Copy)]
enum Align {
    Left,
    Center,
    Right,
}

fn measure(font: &FontVec, s: &str, px: f32) -> f32 {
    let sc = font.as_scaled(PxScale::from(px));
    let mut w = 0.0;
    let mut prev = None;
    for ch in s.chars() {
        let id = sc.glyph_id(ch);
        if let Some(p) = prev {
            w += sc.kern(p, id);
        }
        w += sc.h_advance(id);
        prev = Some(id);
    }
    w
}

fn draw_glyphs(font: &FontVec, pm: &mut Pixmap, s: &str, x: f32, baseline: f32, px: f32, col: [u8; 3], alpha: f32) {
    let scale = PxScale::from(px);
    let sc = font.as_scaled(scale);
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let data = pm.data_mut();
    let mut caret = x;
    let mut prev = None;
    for ch in s.chars() {
        let id = sc.glyph_id(ch);
        if let Some(p) = prev {
            caret += sc.kern(p, id);
        }
        let g = id.with_scale_and_position(scale, point(caret, baseline));
        caret += sc.h_advance(id);
        prev = Some(id);
        if let Some(og) = font.outline_glyph(g) {
            let b = og.px_bounds();
            let (bx, by) = (b.min.x as i32, b.min.y as i32);
            og.draw(|gx, gy, cov| {
                let (xx, yy) = (bx + gx as i32, by + gy as i32);
                if xx < 0 || yy < 0 || xx >= pw || yy >= ph {
                    return;
                }
                let a = (cov * alpha).clamp(0.0, 1.0);
                if a <= 0.003 {
                    return;
                }
                let i = ((yy * pw + xx) * 4) as usize;
                let inv = 1.0 - a;
                for c in 0..3 {
                    data[i + c] = (col[c] as f32 * a + data[i + c] as f32 * inv) as u8;
                }
                data[i + 3] = (255.0 * a + data[i + 3] as f32 * inv) as u8;
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn text(sc: &Scene, pm: &mut Pixmap, bold: bool, s: &str, x: f32, y: f32, size: f32, col: [u8; 3], a: f32, al: Align, max_w: Option<f32>) {
    let font = match if bold { &sc.fonts.bold } else { &sc.fonts.regular } {
        Some(f) => f,
        None => return,
    };
    let px = size * sc.scale;
    let owned: String;
    let mut txt = s;
    if let Some(mw) = max_w {
        if measure(font, txt, px) > mw * sc.scale {
            let mut t = s.to_string();
            while !t.is_empty() && measure(font, &format!("{t}…"), px) > mw * sc.scale {
                t.pop();
            }
            owned = format!("{t}…");
            txt = &owned;
        }
    }
    let wpx = measure(font, txt, px);
    let x0 = match al {
        Align::Left => (x + sc.xoff.get()) * sc.scale,
        Align::Center => (x + sc.xoff.get()) * sc.scale - wpx / 2.0,
        Align::Right => (x + sc.xoff.get()) * sc.scale - wpx,
    };
    draw_glyphs(font, pm, txt, x0, y * sc.scale, px, col, a);
}

// ---------- scene-aware text helpers ----------

fn text_width(sc: &Scene, bold: bool, s: &str, size: f32) -> f32 {
    let font = if bold { &sc.fonts.bold } else { &sc.fonts.regular };
    match font {
        Some(f) => measure(f, s, size * sc.scale) / sc.scale,
        None => 0.0,
    }
}

/// Greedy word wrap into at most `max_lines` lines (extra words are dropped).
fn wrap(sc: &Scene, s: &str, size: f32, max_w: f32, max_lines: usize) -> Vec<String> {
    let Some(font) = &sc.fonts.regular else { return Vec::new() };
    let px = size * sc.scale;
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if cur.is_empty() || measure(font, &cand, px) <= max_w * sc.scale {
            cur = cand;
        } else {
            lines.push(std::mem::take(&mut cur));
            if lines.len() >= max_lines {
                return lines;
            }
            cur = word.to_string();
        }
    }
    if !cur.is_empty() && lines.len() < max_lines {
        lines.push(cur);
    }
    lines
}

// ---------- frame ----------

/// Draws one full frame into `main` (canvas-sized). `content` is scratch space of the same size.
pub fn draw(sc: &Scene, main: &mut Pixmap, content: &mut Pixmap) {
    let cfg = sc.cfg;
    let ts = Transform::from_scale(sc.scale, sc.scale);
    let p = sc.p;
    let b = sc.b.clamp(-0.2, 1.4);
    let (w, h) = pill_size(cfg, b, p, sc.lyric_w, sc.lyric_h);
    let hb = cfg.height_collapsed + sc.lyric_h * (1.0 - b).clamp(0.0, 1.0) + (cfg.height_peek - cfg.height_collapsed) * b;
    let cw = cfg.width_expanded + 2.0 * PAD;
    let (px, py) = ((cw - w) / 2.0, 0.0);
    let rb = ((hb / 2.0).min(cfg.corner_radius) * (1.0 - p) + cfg.corner_radius * p).min(h / 2.0).min(w / 2.0);
    // Flush with the screen top → square top corners (reads as part of the display notch).
    let rt = if cfg.top_offset > 0.5 { rb } else { 0.0 };
    let acc = sc.accent;
    let black = cfg.style.eq_ignore_ascii_case("black");

    main.fill(Color::TRANSPARENT);

    // Soft drop shadow: stacked translucent rects.
    for i in 1..=10 {
        let g = i as f32 * 2.6;
        let a = cfg.shadow * if black { 0.03 } else { 0.045 } * (1.0 - i as f32 / 11.0);
        fillp(main, rrect(px - g, py, w + 2.0 * g, h + g * 1.5, rt, rb + g), [0, 0, 0], a, ts);
    }

    let Some(pill) = rrect(px, py, w, h, rt, rb) else { return };

    if black {
        // Pure black, like the iPhone's Dynamic Island: no gloss, no glow.
        fillp(main, Some(pill.clone()), [0, 0, 0], 1.0, ts);
    }
    // Glass body: near-black gradient, more translucent with higher `glass`.
    let a = 1.0 - 0.28 * cfg.glass;
    if !black {
    if let Some(pt) = grad(0.0, py, 0.0, py + h, &[(0.0, [20, 20, 24], a), (1.0, [0, 0, 0], a)]) {
        main.fill_path(&pill, &pt, FillRule::Winding, ts, None);
    }
    // Neon bloom pooling at the bottom edge.
    if let Some(pt) = grad(0.0, py, 0.0, py + h, &[(0.0, acc, 0.0), (0.55, acc, 0.0), (1.0, acc, 0.10 + 0.12 * cfg.glass)]) {
        main.fill_path(&pill, &pt, FillRule::Winding, ts, None);
    }
    // Top gloss.
    if let Some(gl) = rrect(px + 1.0, py + 1.0, w - 2.0, h * 0.5, rt, rb * 0.8) {
        if let Some(pt) = grad(0.0, py, 0.0, py + h * 0.5, &[(0.0, [255, 255, 255], 0.05 + 0.12 * cfg.glass), (1.0, [255, 255, 255], 0.0)]) {
            main.fill_path(&gl, &pt, FillRule::Winding, ts, None);
        }
    }
    }

    // Clip mask = the pill.
    let mut mask = Mask::new(main.width(), main.height());
    if let Some(m) = mask.as_mut() {
        m.fill_path(&pill, FillRule::Winding, true, ts);
    }

    // Content layers cross-fade with expansion; the peek layer fades in with the bump.
    content.fill(Color::TRANSPARENT);
    let ac = 1.0 - smooth(p / 0.35);
    let ae = smooth((p - 0.5) / 0.4);
    let ap = smooth((b - 0.45) / 0.4);
    if ac > 0.01 {
        collapsed(sc, content, ts, cw, w, h, ac, ap);
    }
    if ae > 0.01 {
        expanded(sc, content, ts, ae);
    }
    main.draw_pixmap(0, 0, content.as_ref(), &PixmapPaint::default(), Transform::identity(), mask.as_ref());

    // Specular sweep while expanding / collapsing.
    if !black && p > 0.03 && p < 0.97 {
        let cx = px + w * (-0.2 + 1.4 * p);
        if let Some(band) = poly(&[(cx, py), (cx + 22.0, py), (cx + 22.0 - h * 0.35, py + h), (cx - h * 0.35, py + h)]) {
            if let Some(pt) = grad(cx, 0.0, cx + 22.0, 0.0, &[(0.0, [255, 255, 255], 0.0), (0.5, [255, 255, 255], 0.14), (1.0, [255, 255, 255], 0.0)]) {
                main.fill_path(&band, &pt, FillRule::Winding, ts, mask.as_ref());
            }
        }
    }

    // Rim light: white on top, accent on the bottom (a barely-there hairline in black style).
    let st = Stroke { width: 1.0, ..Default::default() };
    if black {
        fillp(main, None, [0, 0, 0], 0.0, ts);
        if let Some(pt) = grad(0.0, py, 0.0, py + h, &[(0.0, [255, 255, 255], 0.10), (1.0, [255, 255, 255], 0.04)]) {
            main.stroke_path(&pill, &pt, &st, ts, None);
        }
        return;
    }
    if let Some(pt) = grad(0.0, py, 0.0, py + h, &[(0.0, [255, 255, 255], 0.30), (0.5, [255, 255, 255], 0.06), (1.0, acc, 0.45)]) {
        main.stroke_path(&pill, &pt, &st, ts, None);
    }
}

const MINT: [u8; 3] = [90, 230, 140];
const ALERT_RED: [u8; 3] = [255, 69, 58];

#[allow(clippy::too_many_arguments)]
fn collapsed(sc: &Scene, pm: &mut Pixmap, ts: Transform, cw: f32, w: f32, h: f32, a: f32, ap: f32) {
    let (cx, cy) = (cw / 2.0, h / 2.0);
    let (left, right) = (cx - w / 2.0, cx + w / 2.0);
    let base = a * (1.0 - ap);
    if sc.cfg.show_pet {
        draw_pet(sc, pm, ts, left + 20.0, cy, 9.0, a);
    }
    if base > 0.01 {
        let soon = sc.prayer.filter(|p| sc.cfg.prayer_countdown_mins > 0 && p.mins <= sc.cfg.prayer_countdown_mins as f32);
        let pill_lyric = if sc.cfg.lyrics_in_pill && sc.track.map_or(false, |t| t.playing) { sc.lyric } else { None };
        match (&sc.timer, soon, pill_lyric) {
            (Some(tv), _, _) => timer_collapsed(sc, pm, ts, cx, cy, left, right, h, tv, base),
            (None, Some(p), _) => text(sc, pm, true, &p.pill, cx, cy + 5.0, 13.0, sc.accent, base, Align::Center, Some(w - 100.0)),
            (None, None, Some(l)) => {
                let size = lyric_pill_size(sc.cfg);
                text(sc, pm, false, l, cx, cy + size * 0.36, size, [245, 245, 248], base * (0.35 + 0.65 * sc.lyric_fade), Align::Center, Some(w - 100.0))
            }
            (None, None, None) => text(sc, pm, true, sc.time, cx, cy + 5.0, 14.0, [255, 255, 255], base, Align::Center, None),
        }
        // Status dots on the right: notification (red), camera (green), microphone (orange).
        let mut dots: Vec<([u8; 3], bool)> = Vec::new();
        if sc.pending > 0 {
            dots.push((ALERT_RED, true));
        }
        if sc.cam {
            dots.push((MINT, false));
        }
        if sc.mic {
            dots.push(([255, 159, 10], false));
        }
        for (i, (col, pulse)) in dots.iter().enumerate() {
            let k = if *pulse { 0.75 + 0.25 * (sc.t * 5.0).sin() } else { 1.0 };
            fillp(pm, PathBuilder::from_circle(right - 13.0 - 11.0 * i as f32, cy, 4.0), *col, base * k, ts);
        }
        if sc.cfg.show_equalizer {
            if let Some(t) = sc.track {
                equalizer(sc, pm, ts, right - 32.0 - 11.0 * dots.len() as f32, cy, t.playing, base);
            }
        }
    }
    if ap > 0.01 {
        if let Some(hud) = &sc.hud {
            let x0 = left + if sc.cfg.show_pet { 44.0 } else { 18.0 };
            hud_row(sc, pm, ts, x0, right - 16.0, cy, hud, a * ap);
        }
    }
}

/// Countdown in the middle of the collapsed pill, with a progress line along the bottom.
#[allow(clippy::too_many_arguments)]
fn timer_collapsed(sc: &Scene, pm: &mut Pixmap, ts: Transform, cx: f32, cy: f32, left: f32, right: f32, h: f32, tv: &TimerView, a: f32) {
    let col = if tv.brk { MINT } else { sc.accent };
    let ta = if tv.running { a } else { a * 0.6 };
    let tx = cx + 8.0;
    let tw = text_width(sc, true, &tv.text, 14.0);
    text(sc, pm, true, &tv.text, tx, cy + 5.0, 14.0, col, ta, Align::Center, None);
    let ix = tx - tw / 2.0 - 9.0;
    if tv.running {
        let pulse = 0.65 + 0.35 * (sc.t * 3.0).sin();
        fillp(pm, PathBuilder::from_circle(ix, cy, 3.0), col, ta * pulse, ts);
    } else {
        fillp(pm, rrect(ix - 3.0, cy - 4.0, 2.4, 8.0, 1.0, 1.0), col, ta, ts);
        fillp(pm, rrect(ix + 1.0, cy - 4.0, 2.4, 8.0, 1.0, 1.0), col, ta, ts);
    }
    let (x0, x1, y) = (left + h / 2.0, right - h / 2.0, h - 3.5);
    if x1 > x0 + 8.0 {
        fillp(pm, rrect(x0, y, x1 - x0, 2.0, 1.0, 1.0), [255, 255, 255], 0.12 * a, ts);
        fillp(pm, rrect(x0, y, ((x1 - x0) * tv.frac).max(2.0), 2.0, 1.0, 1.0), col, 0.9 * ta, ts);
    }
}

/// The row drawn inside the peek pill and inside the expanded overlay.
#[allow(clippy::too_many_arguments)]
fn hud_row(sc: &Scene, pm: &mut Pixmap, ts: Transform, x0: f32, x1: f32, cy: f32, hud: &Hud, a: f32) {
    let white = [255, 255, 255];
    match hud {
        Hud::Volume { level, muted } => {
            speaker_icon(pm, ts.pre_translate(x0 + 9.0, cy), *level, *muted, white, a);
            let (bx, bw) = (x0 + 30.0, (x1 - x0 - 30.0 - 44.0).max(0.0));
            fillp(pm, rrect(bx, cy - 2.5, bw, 5.0, 2.5, 2.5), white, 0.18 * a, ts);
            let fw = bw * (*level).clamp(0.0, 1.0);
            if !*muted && fw > 0.5 {
                fillp(pm, rrect(bx, cy - 2.5, fw.max(5.0).min(bw.max(5.0)), 5.0, 2.5, 2.5), sc.accent, a, ts);
            }
            let (label, col) = if *muted { ("Muted".to_string(), [255, 120, 110]) } else { (format!("{}%", (*level * 100.0).round() as i32), white) };
            text(sc, pm, true, &label, x1, cy + 4.5, 13.0, col, a, Align::Right, None);
        }
        Hud::Battery { percent, charging, low } => {
            let col = if *low { ALERT_RED } else if *charging { MINT } else { white };
            battery_icon(pm, ts.pre_translate(x0 + 11.0, cy), *percent as f32 / 100.0, *charging, col, a);
            let label = if *low { "Battery low" } else if *charging { "Charging" } else { "On battery" };
            text(sc, pm, true, label, x0 + 32.0, cy + 4.5, 13.0, white, a, Align::Left, Some((x1 - x0 - 32.0 - 44.0).max(0.0)));
            text(sc, pm, true, &format!("{percent}%"), x1, cy + 4.5, 13.0, col, a, Align::Right, None);
        }
        Hud::Notice { kind, title } => {
            notice_icon(pm, ts.pre_translate(x0 + 9.0, cy).pre_scale(0.95, 0.95), *kind, sc.accent, a);
            text(sc, pm, true, title, x0 + 30.0, cy + 4.5, 13.0, white, a, Align::Left, Some((x1 - x0 - 30.0).max(0.0)));
        }
        Hud::Clip { text: t } => {
            clip_icon(pm, ts.pre_translate(x0 + 9.0, cy), sc.accent, a);
            text(sc, pm, false, "Copied", x0 + 30.0, cy + 4.5, 12.0, [150, 150, 156], a, Align::Left, None);
            text(sc, pm, true, t, x0 + 80.0, cy + 4.5, 13.0, white, a, Align::Left, Some((x1 - x0 - 80.0).max(0.0)));
        }
        Hud::Key { label, on } => {
            lock_icon(pm, ts.pre_translate(x0 + 9.0, cy), if *on { sc.accent } else { white }, a);
            text(sc, pm, true, label, x0 + 30.0, cy + 4.5, 13.0, white, a, Align::Left, None);
            text(sc, pm, true, if *on { "ON" } else { "OFF" }, x1, cy + 4.5, 13.0, if *on { sc.accent } else { [150, 150, 156] }, a, Align::Right, None);
        }
        Hud::Privacy { label, camera } => {
            let col = if *camera { MINT } else { [255, 159, 10] };
            fillp(pm, PathBuilder::from_circle(x0 + 9.0, cy, 5.0), col, a, ts);
            let what = if *camera { "Camera" } else { "Microphone" };
            text(sc, pm, true, what, x0 + 26.0, cy + 4.5, 13.0, white, a, Align::Left, None);
            text(sc, pm, false, label, x1, cy + 4.5, 12.0, [150, 150, 156], a, Align::Right, Some((x1 - x0 - 120.0).max(0.0)));
        }
        Hud::Net { online } => {
            wifi_icon(pm, ts.pre_translate(x0 + 9.0, cy), if *online { white } else { ALERT_RED }, *online, a);
            text(sc, pm, true, if *online { "Back online" } else { "No internet" }, x0 + 30.0, cy + 4.5, 13.0, if *online { white } else { ALERT_RED }, a, Align::Left, None);
        }
    }
}

fn equalizer(sc: &Scene, pm: &mut Pixmap, ts: Transform, x: f32, cy: f32, playing: bool, a: f32) {
    const PH: [f32; 4] = [0.0, 1.3, 2.6, 0.7];
    const SP: [f32; 4] = [7.0, 9.0, 6.0, 8.0];
    for i in 0..4 {
        let wob = (sc.t * SP[i] + PH[i]).sin().abs();
        let k = if sc.live {
            // Real audio: bars follow the loudness and kick on the beat.
            (sc.level * 1.1 * (0.55 + 0.45 * wob) + sc.beat * 0.25).min(1.0)
        } else {
            wob
        };
        let hgt = if playing { 3.0 + 11.0 * k } else { 3.0 };
        let alpha = if playing { a } else { a * 0.4 };
        fillp(pm, rrect(x + i as f32 * 5.5, cy - hgt / 2.0, 3.0, hgt, 1.5, 1.5), sc.accent, alpha, ts);
    }
}

fn expanded(sc: &Scene, pm: &mut Pixmap, ts: Transform, a: f32) {
    let cfg = sc.cfg;
    let (ex, we) = (PAD, cfg.width_expanded);
    let white = [255, 255, 255];

    if let Some(n) = sc.notice {
        notice_page(sc, pm, ts, n, a);
    } else {
        // Pages slide horizontally with the swipe.
        for idx in 0..PAGES {
            let off = idx as f32 - sc.page_pos;
            if off.abs() >= 1.0 {
                continue;
            }
            let dx = off * we;
            let pa = a * (1.0 - off.abs());
            sc.xoff.set(dx);
            let tsx = ts.pre_translate(dx, 0.0);
            match idx {
                0 => page_music(sc, pm, tsx, pa),
                1 => page_tools(sc, pm, tsx, pa),
                2 => page_dock(sc, pm, tsx, pa),
                _ => page_shelf(sc, pm, tsx, pa),
            }
        }
        sc.xoff.set(0.0);
        // Page dots.
        let cxd = ex + we / 2.0;
        for i in 0..PAGES {
            let x = cxd + (i as f32 - (PAGES - 1) as f32 / 2.0) * 12.0;
            let near = 1.0 - (i as f32 - sc.page_pos).abs().min(1.0);
            fillp(pm, PathBuilder::from_circle(x, 151.5, 2.0 + 0.8 * near), white, a * (0.22 + 0.65 * near), ts);
        }
    }

    // Volume / battery / etc. overlay on top of whatever page is showing.
    if let Some(h) = &sc.hud {
        if !matches!(h, Hud::Notice { .. }) {
            let (ox, oy, ow, oh) = (ex + 16.0, 58.0, we - 32.0, 42.0);
            fillp(pm, rrect(ox, oy, ow, oh, 14.0, 14.0), [10, 10, 12], 0.95 * a, ts);
            strokep(pm, rrect(ox, oy, ow, oh, 14.0, 14.0), [255, 255, 255], 0.14 * a, 1.0, ts);
            hud_row(sc, pm, ts, ox + 14.0, ox + ow - 16.0, oy + oh / 2.0, h, a);
        }
    }

    // Drop zone while a file is dragged over the island.
    if sc.dragging {
        fillp(pm, rrect(ex + 10.0, 10.0, we - 20.0, 136.0, 22.0, 22.0), [0, 0, 0], 0.93 * a, ts);
        strokep(pm, rrect(ex + 14.0, 14.0, we - 28.0, 128.0, 18.0, 18.0), sc.accent, 0.9 * a, 1.6, ts);
        text(sc, pm, true, "Drop here", ex + we / 2.0, 70.0, 18.0, white, a, Align::Center, None);
        text(sc, pm, false, "Apps are pinned to the Dock, files go on the Shelf", ex + we / 2.0, 94.0, 12.0, [150, 150, 156], a, Align::Center, Some(we - 50.0));
    }

    if cfg.show_pet {
        let (px, py, r) = pet_spot_expanded(cfg);
        draw_pet(sc, pm, ts, px, py, r, a);
    }
}

fn page_music(sc: &Scene, pm: &mut Pixmap, ts: Transform, a: f32) {
    let cfg = sc.cfg;
    let (ex, we) = (PAD, cfg.width_expanded);
    let cx = ex + we / 2.0;
    let white = [255, 255, 255];
    if let Some(t) = sc.track {
        let mut tx = ex + 22.0;
        if cfg.show_art {
            tx = ex + 92.0;
            album_art(sc, pm, ts, ex + 18.0, 18.0, 62.0, a);
        }
        let maxw = ex + we - tx - if cfg.show_pet { 62.0 } else { 22.0 };
        text(sc, pm, true, &t.title, tx, 38.0, 17.0, white, a, Align::Left, Some(maxw));
        text(sc, pm, false, &t.artist, tx, 58.0, 13.0, [185, 185, 190], a, Align::Left, Some(maxw));
        match sc.lyric.filter(|_| cfg.lyrics) {
            Some(l) => text(sc, pm, false, l, tx, 77.0, 14.0, sc.accent, a * (0.3 + 0.7 * sc.lyric_fade), Align::Left, Some(maxw)),
            None => text(sc, pm, false, &t.album, tx, 76.0, 11.5, [115, 115, 122], a, Align::Left, Some(maxw)),
        }

        // Progress bar.
        let (bx, bw, by) = (ex + 18.0, we - 36.0, 94.0);
        fillp(pm, rrect(bx, by, bw, 4.0, 2.0, 2.0), white, 0.16 * a, ts);
        if sc.progress > 0.0 {
            fillp(pm, rrect(bx, by, (bw * sc.progress).max(4.0), 4.0, 2.0, 2.0), sc.accent, a, ts);
        }

        // Transport controls.
        let (pv, pl, nx) = control_centers(cfg);
        skip_icon(pm, ts, pv.0, pv.1, true, white, a);
        skip_icon(pm, ts, nx.0, nx.1, false, white, a);
        fillp(pm, PathBuilder::from_circle(pl.0, pl.1, 15.0), sc.accent, a, ts);
        if t.playing {
            fillp(pm, rrect(pl.0 - 5.5, pl.1 - 6.0, 4.0, 12.0, 1.2, 1.2), [8, 8, 8], a, ts);
            fillp(pm, rrect(pl.0 + 1.5, pl.1 - 6.0, 4.0, 12.0, 1.2, 1.2), [8, 8, 8], a, ts);
        } else {
            fillp(pm, poly(&[(pl.0 - 4.0, pl.1 - 7.0), (pl.0 - 4.0, pl.1 + 7.0), (pl.0 + 7.0, pl.1)]), [8, 8, 8], a, ts);
        }

        bottom_left(sc, pm, ts, a, true);
        text(sc, pm, false, sc.time, ex + we - 18.0, 129.0, 12.0, [190, 190, 196], a, Align::Right, None);
    } else {
        text(sc, pm, true, sc.time, cx, 78.0, 40.0, white, a, Align::Center, None);
        if cfg.show_date {
            text(sc, pm, false, sc.date, cx, 100.0, 14.0, [150, 150, 156], a, Align::Center, None);
        }
        if let Some(pv) = sc.prayer {
            text(sc, pm, false, &pv.full, cx, 121.0, 12.0, sc.accent, 0.9 * a, Align::Center, Some(we - 150.0));
        }
        text(sc, pm, false, "Nothing playing", cx, 142.0, 11.5, [100, 100, 108], a, Align::Center, None);
        bottom_left(sc, pm, ts, a, false);
    }
}

fn button(sc: &Scene, pm: &mut Pixmap, ts: Transform, i: usize, label: &str, enabled: bool, a: f32) {
    let (x, y, w, h) = tools_button_rect(i);
    let k = if enabled { a } else { a * 0.4 };
    fillp(pm, rrect(x, y, w, h, 13.0, 13.0), sc.accent, 0.18 * k, ts);
    text(sc, pm, true, label, x + w / 2.0, y + 17.5, 12.0, [255, 255, 255], k, Align::Center, Some(w - 12.0));
}

fn page_tools(sc: &Scene, pm: &mut Pixmap, ts: Transform, a: f32) {
    let (ex, we) = (PAD, sc.cfg.width_expanded);
    let tv = sc.timer.as_ref();
    button(sc, pm, ts, 0, "Pomodoro", true, a);
    button(sc, pm, ts, 1, if tv.map_or(false, |t| t.running) { "Pause" } else { "Resume" }, tv.is_some(), a);
    button(sc, pm, ts, 2, "Stop", tv.is_some(), a);
    match tv {
        Some(t) => {
            let col = if t.brk { MINT } else { sc.accent };
            text(sc, pm, true, &format!("{}  {}", t.label, t.text), ex + 18.0, 72.0, 14.0, col, a, Align::Left, Some(we - 100.0));
            let (bx, bw) = (ex + 18.0, we - 36.0);
            fillp(pm, rrect(bx, 78.0, bw, 3.0, 1.5, 1.5), [255, 255, 255], 0.14 * a, ts);
            fillp(pm, rrect(bx, 78.0, (bw * t.frac).max(3.0), 3.0, 1.5, 1.5), col, a, ts);
        }
        None => text(sc, pm, false, "No timer running", ex + 18.0, 72.0, 13.0, [120, 120, 126], a, Align::Left, None),
    }
    text(sc, pm, false, &sc.pages.stats, ex + 18.0, 98.0, 12.0, [185, 185, 190], a, Align::Left, Some(we - 100.0));
    if let Some(p) = sc.prayer {
        text(sc, pm, false, &p.full, ex + 18.0, 116.0, 12.0, sc.accent, 0.9 * a, Align::Left, Some(we - 100.0));
    }
    if let Some(n) = &sc.pages.note {
        text(sc, pm, false, &format!("Note: {n}"), ex + 18.0, 134.0, 12.0, [140, 140, 146], a, Align::Left, Some(we - 100.0));
    }
}

fn icon_or_letter(sc: &Scene, pm: &mut Pixmap, ts: Transform, c: &DockCell, x: f32, y: f32, size: f32, a: f32) {
    if let Some(img) = c.icon.as_ref().and_then(|k| sc.pages.icons.get(k)) {
        let tr = ts.pre_translate(x, y).pre_scale(size / img.width() as f32, size / img.height() as f32);
        let paint = PixmapPaint { opacity: a, quality: FilterQuality::Bilinear, ..Default::default() };
        pm.draw_pixmap(0, 0, img.as_ref(), &paint, tr, None);
    } else {
        fillp(pm, rrect(x, y, size, size, size * 0.25, size * 0.25), sc.accent, 0.2 * a, ts);
        let letter: String = c.label.chars().next().map(|ch| ch.to_uppercase().collect()).unwrap_or_default();
        text(sc, pm, true, &letter, x + size / 2.0, y + size * 0.68, size * 0.5, sc.accent, a, Align::Center, None);
    }
}

fn page_dock(sc: &Scene, pm: &mut Pixmap, ts: Transform, a: f32) {
    let (ex, we) = (PAD, sc.cfg.width_expanded);
    let gray = [110, 110, 118];
    text(sc, pm, true, "PINNED", ex + 18.0, 24.0, 9.5, gray, a, Align::Left, None);
    text(sc, pm, true, "OPEN", ex + 18.0, 88.0, 9.5, gray, a, Align::Left, None);
    for (row, cells) in [(0usize, &sc.pages.pinned), (1usize, &sc.pages.running)] {
        for (i, c) in cells.iter().take(8).enumerate() {
            let (x, y, w, h) = dock_cell_rect(row, i);
            fillp(pm, rrect(x, y, w, h, 12.0, 12.0), [255, 255, 255], 0.07 * a, ts);
            icon_or_letter(sc, pm, ts, c, x + 8.0, y + 8.0, 28.0, a);
            if c.active {
                fillp(pm, PathBuilder::from_circle(x + w / 2.0, y + h - 3.5, 1.8), sc.accent, a, ts);
            }
        }
    }
    if sc.pages.pinned.is_empty() {
        text(sc, pm, false, "Drag an app here to pin it", ex + we / 2.0, 58.0, 12.0, [100, 100, 108], a, Align::Center, None);
    }
    if sc.pages.running.is_empty() {
        text(sc, pm, false, "No open windows", ex + we / 2.0, 122.0, 12.0, [100, 100, 108], a, Align::Center, None);
    }
}

fn page_shelf(sc: &Scene, pm: &mut Pixmap, ts: Transform, a: f32) {
    let (ex, we) = (PAD, sc.cfg.width_expanded);
    for (i, c) in sc.pages.shelf.iter().take(8).enumerate() {
        let (x, y, w, h) = shelf_cell_rect(i);
        fillp(pm, rrect(x, y, w, h, 12.0, 12.0), [255, 255, 255], 0.07 * a, ts);
        icon_or_letter(sc, pm, ts, c, x + w / 2.0 - 13.0, y + 5.0, 26.0, a);
        text(sc, pm, false, &c.label, x + w / 2.0, y + 46.0, 10.5, [190, 190, 196], a, Align::Center, Some(w - 8.0));
    }
    if sc.pages.shelf.is_empty() {
        text(sc, pm, true, "Shelf", ex + we / 2.0, 62.0, 15.0, [200, 200, 206], a, Align::Center, None);
        text(sc, pm, false, "Drop files here to keep them close", ex + we / 2.0, 84.0, 12.0, [110, 110, 118], a, Align::Center, None);
        text(sc, pm, false, "Click to open, right-click to remove", ex + we / 2.0, 102.0, 11.0, [85, 85, 92], a, Align::Center, None);
    }
}

/// Bottom-left slot of the expanded view: timer chip > next prayer (when soon) > date.
fn bottom_left(sc: &Scene, pm: &mut Pixmap, ts: Transform, a: f32, with_date: bool) {
    let x = PAD + 18.0;
    if let Some(t) = &sc.timer {
        let col = if t.brk { MINT } else { sc.accent };
        let ta = if t.running { a } else { a * 0.7 };
        if t.running {
            let pulse = 0.65 + 0.35 * (sc.t * 3.0).sin();
            fillp(pm, PathBuilder::from_circle(x + 3.0, 125.0, 3.0), col, ta * pulse, ts);
        } else {
            fillp(pm, rrect(x, 121.5, 2.4, 7.0, 1.0, 1.0), col, ta, ts);
            fillp(pm, rrect(x + 4.0, 121.5, 2.4, 7.0, 1.0, 1.0), col, ta, ts);
        }
        text(sc, pm, true, &format!("{} {}", t.label, t.text), x + 13.0, 129.0, 12.0, col, ta, Align::Left, Some(108.0));
        return;
    }
    if !with_date {
        return;
    }
    if let Some(p) = sc.prayer {
        if p.soon {
            text(sc, pm, false, &p.short, x, 129.0, 12.0, sc.accent, 0.9 * a, Align::Left, Some(112.0));
            return;
        }
    }
    if sc.cfg.show_date {
        text(sc, pm, false, sc.date, x, 129.0, 12.0, [120, 120, 126], a, Align::Left, None);
    }
}

fn notice_page(sc: &Scene, pm: &mut Pixmap, ts: Transform, n: &Notice, a: f32) {
    let cfg = sc.cfg;
    let (ex, we) = (PAD, cfg.width_expanded);
    let cx = ex + we / 2.0;
    fillp(pm, PathBuilder::from_circle(ex + 44.0, 68.0, 27.0), sc.accent, 0.14 * a, ts);
    notice_icon(pm, ts.pre_translate(ex + 44.0, 68.0).pre_scale(1.7, 1.7), n.kind, sc.accent, a);
    let tx = ex + 86.0;
    let title_w = we - 86.0 - if cfg.show_pet { 62.0 } else { 22.0 };
    text(sc, pm, true, &n.title, tx, 52.0, 17.0, [255, 255, 255], a, Align::Left, Some(title_w));
    for (i, l) in wrap(sc, &n.body, 13.0, we - 86.0 - 22.0, 3).iter().enumerate() {
        text(sc, pm, false, l, tx, 74.0 + i as f32 * 17.0, 13.0, [185, 185, 190], a, Align::Left, Some(we - 86.0 - 22.0));
    }
    let foot = if sc.pending > 1 { format!("Click to dismiss · {} more", sc.pending - 1) } else { "Click to dismiss".to_string() };
    text(sc, pm, false, &foot, cx, 146.0, 11.0, [105, 105, 113], a, Align::Center, None);
}

// ---------- icons (unit space around 0,0, about ±9) ----------

fn speaker_icon(pm: &mut Pixmap, tr: Transform, level: f32, muted: bool, c: [u8; 3], a: f32) {
    fillp(pm, poly(&[(-8.0, -3.0), (-4.0, -3.0), (1.0, -7.5), (1.0, 7.5), (-4.0, 3.0), (-8.0, 3.0)]), c, a, tr);
    if muted {
        let r = [255, 120, 110];
        strokep(pm, line(4.0, -4.0, 10.0, 4.0), r, a, 1.6, tr);
        strokep(pm, line(10.0, -4.0, 4.0, 4.0), r, a, 1.6, tr);
        return;
    }
    let waves = if level < 0.02 { 0 } else if level < 0.4 { 1 } else if level < 0.75 { 2 } else { 3 };
    for i in 0..waves {
        let r = 3.5 + 3.0 * i as f32;
        let mut pb = PathBuilder::new();
        pb.move_to(4.0, -r * 0.8);
        pb.quad_to(4.0 + r * 0.9, 0.0, 4.0, r * 0.8);
        strokep(pm, pb.finish(), c, a * 0.9, 1.5, tr);
    }
}

fn battery_icon(pm: &mut Pixmap, tr: Transform, frac: f32, charging: bool, c: [u8; 3], a: f32) {
    strokep(pm, rrect(-9.0, -5.0, 17.0, 10.0, 2.5, 2.5), c, a, 1.4, tr);
    fillp(pm, rrect(8.6, -2.0, 2.2, 4.0, 1.0, 1.0), c, a, tr);
    let fw = (14.0 * frac.clamp(0.0, 1.0)).max(1.5);
    fillp(pm, rrect(-7.5, -3.5, fw, 7.0, 1.2, 1.2), c, 0.9 * a, tr);
    if charging {
        fillp(pm, poly(&[(1.5, -4.5), (-3.5, 1.0), (-0.3, 1.0), (-1.8, 4.8), (3.5, -1.2), (0.3, -1.2)]), [255, 255, 255], 0.95 * a, tr);
    }
}

fn notice_icon(pm: &mut Pixmap, tr: Transform, kind: NoticeKind, c: [u8; 3], a: f32) {
    match kind {
        NoticeKind::Timer => {
            strokep(pm, PathBuilder::from_circle(0.0, 0.8, 6.0), c, a, 1.7, tr);
            strokep(pm, line(0.0, 0.8, 0.0, -2.8), c, a, 1.5, tr);
            strokep(pm, line(0.0, 0.8, 2.6, 2.2), c, a, 1.5, tr);
            fillp(pm, rrect(-1.6, -8.8, 3.2, 2.0, 0.8, 0.8), c, a, tr);
        }
        NoticeKind::Stand => {
            fillp(pm, PathBuilder::from_circle(0.0, -6.2, 1.9), c, a, tr);
            strokep(pm, line(0.0, -3.8, 0.0, 2.8), c, a, 2.0, tr);
            strokep(pm, line(0.0, -2.6, -4.2, -6.0), c, a, 1.7, tr);
            strokep(pm, line(0.0, -2.6, 4.2, -6.0), c, a, 1.7, tr);
            strokep(pm, line(0.0, 2.8, -3.0, 8.0), c, a, 1.7, tr);
            strokep(pm, line(0.0, 2.8, 3.0, 8.0), c, a, 1.7, tr);
        }
        NoticeKind::Sleep => {
            let mut big = PathBuilder::new();
            big.move_to(-6.0, -6.0);
            big.line_to(1.0, -6.0);
            big.line_to(-6.0, 1.0);
            big.line_to(1.0, 1.0);
            strokep(pm, big.finish(), c, a, 1.8, tr);
            let mut small = PathBuilder::new();
            small.move_to(3.0, 2.5);
            small.line_to(6.5, 2.5);
            small.line_to(3.0, 6.5);
            small.line_to(6.5, 6.5);
            strokep(pm, small.finish(), c, a, 1.4, tr);
        }
        NoticeKind::Prayer => {
            let mut dome = PathBuilder::new();
            dome.move_to(-6.0, 2.0);
            dome.cubic_to(-6.0, -7.0, 6.0, -7.0, 6.0, 2.0);
            dome.close();
            fillp(pm, dome.finish(), c, a, tr);
            fillp(pm, rrect(-7.5, 2.0, 15.0, 3.2, 1.0, 1.0), c, a, tr);
            strokep(pm, line(0.0, -5.5, 0.0, -9.0), c, a, 1.2, tr);
        }
        NoticeKind::Water => {
            let mut drop = PathBuilder::new();
            drop.move_to(0.0, -8.0);
            drop.cubic_to(1.5, -4.5, 6.0, -1.0, 6.0, 3.0);
            drop.cubic_to(6.0, 6.5, 3.2, 8.5, 0.0, 8.5);
            drop.cubic_to(-3.2, 8.5, -6.0, 6.5, -6.0, 3.0);
            drop.cubic_to(-6.0, -1.0, -1.5, -4.5, 0.0, -8.0);
            drop.close();
            fillp(pm, drop.finish(), c, a, tr);
        }
        NoticeKind::Info => {
            let mut bell = PathBuilder::new();
            bell.move_to(-6.0, 4.0);
            bell.cubic_to(-4.0, 2.0, -4.0, -1.0, -4.0, -2.0);
            bell.cubic_to(-4.0, -6.5, 4.0, -6.5, 4.0, -2.0);
            bell.cubic_to(4.0, -1.0, 4.0, 2.0, 6.0, 4.0);
            bell.close();
            fillp(pm, bell.finish(), c, a, tr);
            fillp(pm, PathBuilder::from_circle(0.0, 6.4, 1.5), c, a, tr);
        }
    }
}

fn album_art(sc: &Scene, pm: &mut Pixmap, ts: Transform, x: f32, y: f32, sz: f32, a: f32) {
    let Some(path) = rrect(x, y, sz, sz, 12.0, 12.0) else { return };
    if let Some(img) = sc.art {
        let tr = Transform::from_translate(x, y).pre_scale(sz / img.width() as f32, sz / img.height() as f32);
        let mut p = Paint::default();
        p.shader = Pattern::new(img.as_ref(), SpreadMode::Pad, FilterQuality::Bilinear, a, tr);
        p.anti_alias = true;
        pm.fill_path(&path, &p, FillRule::Winding, ts, None);
    } else {
        // No art: dark tile with an accent music note.
        fillp(pm, Some(path), sc.accent, 0.12 * a, ts);
        fillp(pm, PathBuilder::from_circle(x + 24.0, y + 42.0, 6.0), sc.accent, a, ts);
        fillp(pm, rrect(x + 28.5, y + 16.0, 3.0, 26.0, 1.0, 1.0), sc.accent, a, ts);
        fillp(pm, poly(&[(x + 31.5, y + 16.0), (x + 44.0, y + 22.0), (x + 31.5, y + 28.0)]), sc.accent, a, ts);
    }
}

fn skip_icon(pm: &mut Pixmap, ts: Transform, x: f32, y: f32, prev: bool, c: [u8; 3], a: f32) {
    if prev {
        fillp(pm, poly(&[(x + 7.0, y - 7.0), (x + 7.0, y + 7.0), (x - 4.0, y)]), c, a, ts);
        fillp(pm, rrect(x - 8.0, y - 7.0, 2.6, 14.0, 1.0, 1.0), c, a, ts);
    } else {
        fillp(pm, poly(&[(x - 7.0, y - 7.0), (x - 7.0, y + 7.0), (x + 4.0, y)]), c, a, ts);
        fillp(pm, rrect(x + 5.4, y - 7.0, 2.6, 14.0, 1.0, 1.0), c, a, ts);
    }
}

fn clip_icon(pm: &mut Pixmap, tr: Transform, c: [u8; 3], a: f32) {
    strokep(pm, rrect(-6.0, -6.5, 12.0, 14.0, 2.0, 2.0), c, a, 1.5, tr);
    fillp(pm, rrect(-3.0, -9.0, 6.0, 4.0, 1.2, 1.2), c, a, tr);
    strokep(pm, line(-3.0, 0.0, 3.0, 0.0), c, a * 0.8, 1.2, tr);
    strokep(pm, line(-3.0, 3.5, 3.0, 3.5), c, a * 0.8, 1.2, tr);
}

fn lock_icon(pm: &mut Pixmap, tr: Transform, c: [u8; 3], a: f32) {
    fillp(pm, rrect(-6.0, -1.0, 12.0, 9.0, 2.0, 2.0), c, a, tr);
    let mut pb = PathBuilder::new();
    pb.move_to(-3.5, -1.0);
    pb.cubic_to(-3.5, -8.5, 3.5, -8.5, 3.5, -1.0);
    strokep(pm, pb.finish(), c, a, 1.6, tr);
}

fn wifi_icon(pm: &mut Pixmap, tr: Transform, c: [u8; 3], online: bool, a: f32) {
    for (i, r) in [4.0f32, 7.5, 11.0].iter().enumerate() {
        let mut pb = PathBuilder::new();
        pb.move_to(-r * 0.75, 3.0 - r * 0.62);
        pb.quad_to(0.0, 3.0 - r * 1.45, r * 0.75, 3.0 - r * 0.62);
        strokep(pm, pb.finish(), c, a * (1.0 - 0.15 * i as f32), 1.5, tr);
    }
    fillp(pm, PathBuilder::from_circle(0.0, 5.0, 1.5), c, a, tr);
    if !online {
        strokep(pm, line(-9.0, 7.0, 9.0, -8.0), c, a, 1.6, tr);
    }
}

// ---------- pets (unit-space vector art; r = 1) ----------

fn heart() -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(0.0, 0.9);
    pb.cubic_to(-1.4, -0.1, -0.5, -1.0, 0.0, -0.3);
    pb.cubic_to(0.5, -1.0, 1.4, -0.1, 0.0, 0.9);
    pb.close();
    pb.finish()
}

fn eyes(pm: &mut Pixmap, tr: Transform, xs: &[f32], y: f32, closed: bool, dark: [u8; 3], a: f32) {
    for &x in xs {
        if closed {
            let mut pb = PathBuilder::new();
            pb.move_to(x - 0.15, y);
            pb.quad_to(x, y + 0.18, x + 0.15, y);
            strokep(pm, pb.finish(), dark, a, 0.09, tr);
        } else {
            fillp(pm, oval(x - 0.11, y - 0.17, 0.22, 0.34), dark, a, tr);
        }
    }
}

fn draw_pet(sc: &Scene, pm: &mut Pixmap, ts: Transform, cx: f32, cy: f32, r: f32, a: f32) {
    let pet = sc.pet;
    let t = sc.t;
    let age = (t - pet.since).max(0.0);
    let (body, acc, dark) = (sc.pet_color, sc.accent, [14, 14, 16]);
    let (mut dx, mut dy, mut sx, mut sy, mut tilt) = (0.0f32, 0.0f32, 1.0f32, 1.0f32, 0.0f32);
    match pet.state {
        PetState::Idle => sy = 1.0 + 0.03 * (t * 2.2).sin(),
        PetState::Hover => dy = -(t * 9.0).sin().abs() * r * 0.28,
        PetState::Happy => {
            let k = (1.0 - age / HAPPY_SECS).max(0.0);
            dy = -(age * 11.0).sin().abs() * r * 0.6 * k;
        }
        PetState::Sleep => {
            sy = 1.0 + 0.05 * (t * 1.2).sin();
            dy = r * 0.08;
        }
    }
    if pet.kind == PetKind::Ghost {
        dy += (t * 2.0).sin() * r * 0.12;
    }
    let happy = pet.state == PetState::Happy;
    let dancing = pet.music && !pet.alert && !happy && pet.state != PetState::Hover;
    if !happy && pet.state != PetState::Hover {
        if pet.alert {
            // Notification waiting: a quick shake and hop every couple of seconds.
            let cyc = t % 2.2;
            if cyc < 0.8 {
                let wob = (t * 30.0).sin();
                dx = wob * r * 0.10;
                tilt = wob * 7.0;
                dy -= (cyc / 0.8 * std::f32::consts::PI).sin() * r * 0.22;
            }
        } else if dancing {
            // Music: hop on every beat, squash on landing, sway with the loudness.
            dy -= sc.beat * r * 0.5 + sc.level * r * 0.12;
            sy = 1.0 - 0.10 * sc.beat + 0.03 * sc.level;
            sx = 1.0 + 0.07 * sc.beat;
            tilt = (t * 5.0).sin() * (6.0 + 8.0 * sc.level);
        }
    }
    let (rs, rc) = tilt.to_radians().sin_cos();
    let rot = Transform::from_row(rc, rs, -rs, rc, 0.0, 0.0);
    let tr = ts.pre_translate(cx + dx, cy + dy).pre_concat(rot).pre_scale(r * sx, r * sy);
    let closed = pet.state == PetState::Sleep || (t % 4.2) > 4.08;

    match pet.kind {
        PetKind::Cat => {
            fillp(pm, poly(&[(-0.95, -0.1), (-0.88, -1.1), (-0.15, -0.72)]), body, a, tr);
            fillp(pm, poly(&[(0.95, -0.1), (0.88, -1.1), (0.15, -0.72)]), body, a, tr);
            fillp(pm, oval(-1.0, -0.85, 2.0, 1.75), body, a, tr);
            fillp(pm, poly(&[(-0.78, -0.35), (-0.74, -0.86), (-0.36, -0.65)]), acc, 0.8 * a, tr);
            fillp(pm, poly(&[(0.78, -0.35), (0.74, -0.86), (0.36, -0.65)]), acc, 0.8 * a, tr);
            eyes(pm, tr, &[-0.38, 0.38], -0.05, closed, dark, a);
            fillp(pm, poly(&[(-0.09, 0.2), (0.09, 0.2), (0.0, 0.31)]), acc, a, tr);
            for s in [-1.0f32, 1.0] {
                strokep(pm, line(s * 0.75, 0.25, s * 1.35, 0.15), [255, 255, 255], 0.5 * a, 0.06, tr);
                strokep(pm, line(s * 0.75, 0.38, s * 1.35, 0.45), [255, 255, 255], 0.5 * a, 0.06, tr);
            }
        }
        PetKind::Blob => {
            let wob = (t * 3.0).sin() * 0.05;
            let (rx, ry) = (1.05 + wob, 0.85 - wob);
            fillp(pm, oval(-rx, -ry + 0.1, 2.0 * rx, 2.0 * ry), body, a, tr);
            eyes(pm, tr, &[-0.35, 0.35], 0.0, closed, dark, a);
            fillp(pm, PathBuilder::from_circle(-0.62, 0.28, 0.14), acc, 0.55 * a, tr);
            fillp(pm, PathBuilder::from_circle(0.62, 0.28, 0.14), acc, 0.55 * a, tr);
            if happy || dancing {
                let mut pb = PathBuilder::new();
                pb.move_to(-0.2, 0.3);
                pb.quad_to(0.0, 0.55, 0.2, 0.3);
                strokep(pm, pb.finish(), dark, a, 0.08, tr);
            }
        }
        PetKind::Ghost => {
            let mut pb = PathBuilder::new();
            pb.move_to(-0.9, 0.9);
            pb.line_to(-0.9, -0.1);
            pb.cubic_to(-0.9, -1.0, 0.9, -1.0, 0.9, -0.1);
            pb.line_to(0.9, 0.9);
            pb.quad_to(0.6, 0.6, 0.3, 0.9);
            pb.quad_to(0.0, 0.6, -0.3, 0.9);
            pb.quad_to(-0.6, 0.6, -0.9, 0.9);
            pb.close();
            fillp(pm, pb.finish(), body, a, tr);
            eyes(pm, tr, &[-0.33, 0.33], -0.15, closed, dark, a);
            if happy || dancing {
                fillp(pm, PathBuilder::from_circle(0.0, 0.25, 0.1), dark, a, tr);
            }
            fillp(pm, PathBuilder::from_circle(-0.6, 0.12, 0.13), acc, 0.5 * a, tr);
            fillp(pm, PathBuilder::from_circle(0.6, 0.12, 0.13), acc, 0.5 * a, tr);
        }
    }

    if happy {
        for i in 0..3 {
            let ph = age - i as f32 * 0.18;
            if ph > 0.0 && ph < 1.2 {
                let ha = (1.0 - ph / 1.2) * a;
                let hx = cx + (i as f32 - 1.0) * r * 0.7 + (ph * 6.0).sin() * 2.0;
                let hy = cy - r - ph * r * 1.6;
                let size = r * 0.28;
                fillp(pm, heart(), acc, ha, ts.pre_translate(hx, hy).pre_scale(size, size));
            }
        }
    }
    if pet.state == PetState::Sleep {
        let f = (t * 0.6).fract();
        text(sc, pm, true, "z", cx + r * 0.7 + f * r * 0.5, cy - r * 0.4 - f * r * 0.9, r * 0.9, acc, a * (1.0 - f), Align::Left, None);
    }
    // Floating music note while the beat is on.
    if dancing && sc.live && sc.level > 0.12 {
        let ph = (t * 0.9).fract();
        let na = (1.0 - ph) * a * 0.9;
        let nx = cx + r * 1.15 + (ph * 5.0).sin() * 2.0;
        let ny = cy - r * 0.2 - ph * r * 1.7;
        fillp(pm, PathBuilder::from_circle(nx, ny, r * 0.2), acc, na, ts);
        strokep(pm, line(nx + r * 0.17, ny, nx + r * 0.17, ny - r * 0.75), acc, na, r * 0.09, ts);
    }
    // Notification hint: red badge with a "!" on the pet's shoulder.
    if pet.alert && !happy {
        let pulse = 1.0 + 0.15 * (t * 6.0).sin();
        let br = (r * 0.5).max(4.2) * pulse;
        let (bx, by) = (cx + r * 0.95, cy - r * 0.95);
        fillp(pm, PathBuilder::from_circle(bx, by, br), ALERT_RED, a, ts);
        strokep(pm, line(bx, by - br * 0.55, bx, by + br * 0.1), [255, 255, 255], a, br * 0.34, ts);
        fillp(pm, PathBuilder::from_circle(bx, by + br * 0.5, br * 0.17), [255, 255, 255], a, ts);
    }
}
