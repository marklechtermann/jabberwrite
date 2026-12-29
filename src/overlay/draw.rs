//! Draws the overlay in software, for every platform: a dark disc, and per
//! state a spinning red ring with a microphone, three waving dots, an amber
//! "!", a blue progress ring with a download arrow, or a spinning blue ring
//! with an hourglass. The preview text sits in a translucent box above.

use std::time::{Duration, Instant};

use parley::{FontContext, GenericFamily, Layout, LayoutContext, LineHeight, StyleProperty};
use parley::{OverflowWrap, PositionedLayoutItem};
use swash::scale::{image::Content, Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Format, Vector};
use swash::FontRef;

use super::{Command, State, BADGE, HEIGHT, INSET, WIDTH};

/// Time between two frames while the badge moves.
pub const FRAME: Duration = Duration::from_millis(16);

/// A part of the overlay in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// What the overlay shows, and its picture.
pub struct Scene {
    /// `None` while hidden.
    state: Option<State>,
    text: String,
    scale: f32,
    pixels: Vec<u8>,
    /// Origin of the animations.
    start: Instant,
    /// The font database; loaded with the first text.
    fonts: Option<Fonts>,
}

impl Scene {
    pub fn new(scale: f32) -> Scene {
        let mut scene = Scene {
            state: None,
            text: String::new(),
            scale,
            pixels: Vec::new(),
            start: Instant::now(),
            fonts: None,
        };
        scene.draw();
        scene
    }

    pub fn apply(&mut self, command: Command) {
        match command {
            Command::Show(state) => {
                self.state = Some(state);
                self.draw_badge();
            }
            Command::Preview(text) => {
                self.text = text;
                self.draw();
            }
            Command::Hide => self.state = None,
        }
    }

    pub fn visible(&self) -> bool {
        self.state.is_some()
    }

    pub fn set_scale(&mut self, scale: f32) {
        if self.scale != scale {
            self.scale = scale;
            self.draw();
        }
    }

    /// Width and height in physical pixels.
    pub fn size(&self) -> (u32, u32) {
        let px = |logical: u32| (logical as f32 * self.scale).round() as u32;
        (px(WIDTH), px(HEIGHT))
    }

    /// Premultiplied BGRA (ARGB8888 on little endian), without row padding.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Whether the badge moves, so `advance` has to be called every `FRAME`.
    pub fn animated(&self) -> bool {
        matches!(
            self.state,
            Some(State::Recording | State::Loading | State::Processing)
        )
    }

    /// Draw the next frame of the animation; only `badge` changes.
    pub fn advance(&mut self) {
        self.draw_badge();
    }

    /// Where the badge is.
    pub fn badge(&self) -> Rect {
        let (width, height) = self.size();
        let size = (BADGE as f32 * self.scale).round() as u32;
        let inset = (INSET as f32 * self.scale).round() as u32;
        Rect {
            x: (width - size) / 2,
            y: height - inset - size,
            width: size,
            height: size,
        }
    }

    fn draw(&mut self) {
        let (width, height) = self.size();
        self.pixels.clear();
        self.pixels.resize((width * height * 4) as usize, 0);
        if !self.text.is_empty() {
            self.draw_text();
        }
        self.draw_badge();
    }

    fn draw_badge(&mut self) {
        let Some(state) = self.state else { return };
        let rect = self.badge();
        let stride = self.size().0 * 4;
        let time = self.start.elapsed().as_secs_f32();
        for y in 0..rect.height {
            let start = ((rect.y + y) * stride + rect.x * 4) as usize;
            let row = &mut self.pixels[start..start + (rect.width * 4) as usize];
            for (x, out) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let p = ((x as f32 + 0.5) / self.scale, (y as f32 + 0.5) / self.scale);
                *out = to_bgra(shade(state, time, p, self.scale));
            }
        }
    }

    fn draw_text(&mut self) {
        let scale = self.scale;
        let size = self.size();
        let badge_top = self.badge().y as f32;
        let mut canvas = Canvas {
            pixels: &mut self.pixels,
            width: size.0 as i32,
            height: size.1 as i32,
        };
        let fonts = self.fonts.get_or_insert_with(Fonts::default);
        fonts.draw(&self.text, scale, badge_top, &mut canvas);
    }

    /// Row spans of the visible part, for screens without transparency.
    #[cfg(target_os = "linux")]
    pub fn opaque_spans(&self) -> Vec<Rect> {
        let width = self.size().0 as usize;
        let mut spans = Vec::new();
        for (y, row) in self.pixels.chunks_exact(width * 4).enumerate() {
            let solid = |x: usize| row[x * 4 + 3] > 127;
            let mut x = 0;
            while x < width {
                if !solid(x) {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < width && solid(x) {
                    x += 1;
                }
                spans.push(Rect {
                    x: start as u32,
                    y: y as u32,
                    width: (x - start) as u32,
                    height: 1,
                });
            }
        }
        spans
    }
}

// ---- badge -----------------------------------------------------------------
//
// All geometry is in badge pixels (56 x 56, centre 28, 28).

type P = (f32, f32);
/// Premultiplied RGBA, each channel 0..=1.
type Px = [f32; 4];

const CENTER: f32 = BADGE as f32 / 2.0;
const DISC: [f32; 3] = [24.0 / 255.0, 24.0 / 255.0, 27.0 / 255.0];
const DISC_ALPHA: f32 = 0.85;
const RED: [f32; 3] = [239.0 / 255.0, 68.0 / 255.0, 68.0 / 255.0];
const AMBER: [f32; 3] = [245.0 / 255.0, 158.0 / 255.0, 11.0 / 255.0];
const WHITE: [f32; 3] = [1.0, 1.0, 1.0];
const BLUE: [f32; 3] = [96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0];
/// Alpha of the white track behind the download progress.
const TRACK_ALPHA: f32 = 0.15;
/// Seconds per ring revolution.
const SPIN_SECS: f32 = 1.1;
/// Seconds per wave of the dots, and how much later each dot starts.
const WAVE_SECS: f32 = 1.2;
const WAVE_DELAY: f32 = 0.15;
const TAU: f32 = std::f32::consts::TAU;

fn dist(a: P, b: P) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn seg_dist(p: P, a: P, b: P) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    dist(p, (a.0 + t * dx, a.1 + t * dy))
}

/// Coverage for a signed distance in physical pixels (negative inside), one
/// pixel wide edge.
fn coverage(sd: f32) -> f32 {
    (0.5 - sd).clamp(0.0, 1.0)
}

fn over(dst: &mut Px, rgb: [f32; 3], alpha: f32) {
    let keep = 1.0 - alpha;
    for i in 0..3 {
        dst[i] = rgb[i] * alpha + dst[i] * keep;
    }
    dst[3] = alpha + dst[3] * keep;
}

fn to_bgra(px: Px) -> [u8; 4] {
    let [r, g, b, a] = px.map(|c| (c * 255.0 + 0.5) as u8);
    [b, g, r, a]
}

/// Scale of the 24 x 24 glyphs, drawn at 46 % of the badge.
const GLYPH: f32 = BADGE as f32 * 0.46 / 24.0;

/// Badge pixel `p` in glyph coordinates.
fn glyph_point(p: P) -> P {
    ((p.0 - CENTER) / GLYPH + 12.0, (p.1 - CENTER) / GLYPH + 12.0)
}

/// Signed distance of the microphone glyph, drawn with a 1.8 round stroke.
fn mic_sd(p: P) -> f32 {
    let q = glyph_point(p);
    let half_stroke = 0.9;
    let capsule = seg_dist(q, (12.0, 6.0), (12.0, 11.0)) - 3.0 - half_stroke;
    let arc = if q.1 >= 11.0 {
        (dist(q, (12.0, 11.0)) - 6.5).abs()
    } else {
        dist(q, (5.5, 11.0)).min(dist(q, (18.5, 11.0)))
    } - half_stroke;
    let stem = seg_dist(q, (12.0, 17.5), (12.0, 21.0)) - half_stroke;
    let base = seg_dist(q, (8.5, 21.0), (15.5, 21.0)) - half_stroke;
    capsule.min(arc).min(stem).min(base) * GLYPH
}

/// Signed distance of the download arrow glyph (stroke 1.8, round caps): a
/// shaft, a chevron and a base line.
fn arrow_sd(p: P) -> f32 {
    let q = glyph_point(p);
    let shaft = seg_dist(q, (12.0, 4.0), (12.0, 15.0));
    let left = seg_dist(q, (7.0, 10.0), (12.0, 15.0));
    let right = seg_dist(q, (17.0, 10.0), (12.0, 15.0));
    let base = seg_dist(q, (5.0, 20.0), (19.0, 20.0));
    (shaft.min(left).min(right).min(base) - 0.9) * GLYPH
}

/// Signed distance of the hourglass glyph (stroke 1.8, round joins): a closed
/// outline of two bars and a bow tie.
fn hourglass_sd(p: P) -> f32 {
    let q = glyph_point(p);
    let pts = [
        (7.0, 4.0),
        (17.0, 4.0),
        (12.0, 12.0),
        (17.0, 20.0),
        (7.0, 20.0),
        (12.0, 12.0),
    ];
    let d = (0..pts.len())
        .map(|i| seg_dist(q, pts[i], pts[(i + 1) % pts.len()]))
        .fold(f32::MAX, f32::min);
    (d - 0.9) * GLYPH
}

const RING_RADIUS: f32 = 25.0;
const RING_HALF_STROKE: f32 = 1.25;

/// Signed distance of the full ring (the download track).
fn track_sd(p: P) -> f32 {
    (dist(p, (CENTER, CENTER)) - RING_RADIUS).abs() - RING_HALF_STROKE
}

/// Signed distance of a ring segment with round caps, clockwise from angle
/// `start` over `span` radians (screen y points down).
fn arc_sd(p: P, start: f32, span: f32) -> f32 {
    if span <= 0.0 {
        return f32::MAX;
    }
    let (dx, dy) = (p.0 - CENTER, p.1 - CENTER);
    let rel = (dy.atan2(dx) - start).rem_euclid(TAU);
    if rel <= span || span >= TAU {
        track_sd(p)
    } else {
        let cap = |a: f32| {
            let end = (
                CENTER + RING_RADIUS * a.cos(),
                CENTER + RING_RADIUS * a.sin(),
            );
            dist(p, end)
        };
        cap(start).min(cap(start + span)) - RING_HALF_STROKE
    }
}

/// How high dot `i` is in the wave, from 0 (resting) to 1 (top).
fn wave(time: f32, i: usize) -> f32 {
    let t = ((time - i as f32 * WAVE_DELAY) / WAVE_SECS).rem_euclid(1.0);
    // Up in 30 % of the time, down in another 30 %, then rest.
    let x = (1.0 - (t / 0.3 - 1.0).abs()).max(0.0);
    x * x * (3.0 - 2.0 * x)
}

/// Colour of badge pixel `p` at `time` seconds.
fn shade(state: State, time: f32, p: P, scale: f32) -> Px {
    let mut px: Px = [0.0; 4];
    let cover = |sd: f32| coverage(sd * scale);
    // The spinning segment is 30 % of the ring.
    let ring = || arc_sd(p, (time / SPIN_SECS).fract() * TAU, 0.3 * TAU);
    let from_center = dist(p, (CENTER, CENTER));
    over(&mut px, DISC, DISC_ALPHA * cover(from_center - CENTER));
    match state {
        State::Recording => {
            over(&mut px, RED, cover(ring()));
            over(&mut px, WHITE, cover(mic_sd(p)));
        }
        State::Processing => {
            for (i, dx) in [-11.0, 0.0, 11.0].into_iter().enumerate() {
                let up = wave(time, i);
                let dot = dist(p, (CENTER + dx, CENTER - 7.0 * up)) - 3.0;
                over(&mut px, WHITE, (0.4 + 0.6 * up) * cover(dot));
            }
        }
        State::Downloading(progress) => {
            over(&mut px, WHITE, TRACK_ALPHA * cover(track_sd(p)));
            let span = progress.clamp(0.0, 1.0) * TAU;
            over(&mut px, BLUE, cover(arc_sd(p, -TAU / 4.0, span)));
            over(&mut px, WHITE, cover(arrow_sd(p)));
        }
        State::Loading => {
            over(&mut px, BLUE, cover(ring()));
            over(&mut px, WHITE, cover(hourglass_sd(p)));
        }
        State::Error => {
            let stem = seg_dist(p, (CENTER, 21.6), (CENTER, 30.4)) - 2.2;
            let dot = dist(p, (CENTER, 35.2)) - 2.4;
            over(&mut px, AMBER, cover(stem.min(dot)));
        }
    }
    px
}

// ---- preview text ------------------------------------------------------------

/// Only the end of a long text fits.
const TEXT_LINES: usize = 3;
const TEXT_SIZE: f32 = 15.0;
const TEXT_LINE_HEIGHT: f32 = 20.0;
const TEXT_PADDING: (f32, f32) = (16.0, 10.0);
/// Space between the text box and the badge.
const TEXT_GAP: f32 = 12.0;
const TEXT_RADIUS: f32 = 12.0;
const TEXT_ALPHA: f32 = 0.72;

struct Canvas<'a> {
    pixels: &'a mut [u8],
    width: i32,
    height: i32,
}

impl Canvas<'_> {
    fn blend(&mut self, x: i32, y: i32, rgb: [f32; 3], alpha: f32) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height || alpha <= 0.0 {
            return;
        }
        let i = ((y * self.width + x) * 4) as usize;
        let out = &mut self.pixels[i..i + 4];
        let [b, g, r, a] = [0, 1, 2, 3].map(|c| f32::from(out[c]) / 255.0);
        let mut px = [r, g, b, a];
        over(&mut px, rgb, alpha);
        out.copy_from_slice(&to_bgra(px));
    }
}

#[derive(Default)]
struct Fonts {
    fonts: FontContext,
    layouts: LayoutContext<()>,
    glyphs: ScaleContext,
}

impl Fonts {
    /// Draw the last lines of `text` in a translucent box above `badge_top`.
    fn draw(&mut self, text: &str, scale: f32, badge_top: f32, canvas: &mut Canvas) {
        let mut builder = self
            .layouts
            .ranged_builder(&mut self.fonts, text, scale, true);
        builder.push_default(GenericFamily::SystemUi);
        builder.push_default(StyleProperty::FontSize(TEXT_SIZE));
        builder.push_default(LineHeight::Absolute(TEXT_LINE_HEIGHT));
        builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::Anywhere));
        let mut layout: Layout<()> = builder.build(text);
        let padding = (TEXT_PADDING.0 * scale, TEXT_PADDING.1 * scale);
        layout.break_all_lines(Some(canvas.width as f32 - 2.0 * padding.0));

        let lines: Vec<_> = layout.lines().collect();
        let lines = &lines[lines.len().saturating_sub(TEXT_LINES)..];
        let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
            return;
        };
        let text_top = first.metrics().block_min_coord;
        let text_height = last.metrics().block_max_coord - text_top;
        let text_width = lines
            .iter()
            .map(|l| l.metrics().advance - l.metrics().hanging_advance)
            .fold(0.0, f32::max);

        let width = (text_width + 2.0 * padding.0).ceil();
        let height = (text_height + 2.0 * padding.1).ceil();
        let left = ((canvas.width as f32 - width) / 2.0).floor();
        let top = (badge_top - TEXT_GAP * scale - height).floor();
        draw_box((left, top), (width, height), TEXT_RADIUS * scale, canvas);

        let origin = (left + padding.0, top + padding.1 - text_top);
        for line in lines {
            for item in line.items() {
                if let PositionedLayoutItem::GlyphRun(run) = item {
                    draw_run(&mut self.glyphs, &run, origin, canvas);
                }
            }
        }
    }
}

fn draw_box((left, top): P, (width, height): P, radius: f32, canvas: &mut Canvas) {
    let half = (width / 2.0, height / 2.0);
    for y in 0..height as i32 {
        for x in 0..width as i32 {
            let q = (
                (x as f32 + 0.5 - half.0).abs() - half.0 + radius,
                (y as f32 + 0.5 - half.1).abs() - half.1 + radius,
            );
            let outside = dist((q.0.max(0.0), q.1.max(0.0)), (0.0, 0.0));
            let sd = outside + q.0.max(q.1).min(0.0) - radius;
            let alpha = TEXT_ALPHA * coverage(sd);
            canvas.blend(left as i32 + x, top as i32 + y, DISC, alpha);
        }
    }
}

fn draw_run(
    scaler: &mut ScaleContext,
    glyph_run: &parley::layout::GlyphRun<()>,
    origin: P,
    canvas: &mut Canvas,
) {
    let run = glyph_run.run();
    let font = run.font();
    let Some(font_ref) = FontRef::from_index(font.data.as_ref(), font.index as usize) else {
        return;
    };
    let mut scaler = scaler
        .builder(font_ref)
        .size(run.font_size())
        .hint(true)
        .normalized_coords(run.normalized_coords().iter().map(|c| c.to_bits()))
        .build();
    for glyph in glyph_run.positioned_glyphs() {
        let (x, y) = (origin.0 + glyph.x, origin.1 + glyph.y);
        let image = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha)
        .offset(Vector::new(x.fract(), 0.0))
        .render(&mut scaler, glyph.id as u16);
        let Some(image) = image else { continue };
        let left = x.floor() as i32 + image.placement.left;
        let top = y.round() as i32 - image.placement.top;
        let width = image.placement.width.max(1) as usize;
        match image.content {
            Content::Mask => {
                for (i, alpha) in image.data.iter().enumerate() {
                    let (dx, dy) = ((i % width) as i32, (i / width) as i32);
                    canvas.blend(left + dx, top + dy, WHITE, f32::from(*alpha) / 255.0);
                }
            }
            Content::Color => {
                for (i, rgba) in image.data.as_chunks::<4>().0.iter().enumerate() {
                    let (dx, dy) = ((i % width) as i32, (i / width) as i32);
                    let [r, g, b, a] = rgba.map(|c| f32::from(c) / 255.0);
                    canvas.blend(left + dx, top + dy, [r, g, b], a);
                }
            }
            Content::SubpixelMask => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(scale: f32, text: &str) -> Scene {
        let mut scene = Scene::new(scale);
        scene.apply(Command::Show(State::Recording));
        scene.apply(Command::Preview(text.into()));
        scene
    }

    fn alpha(scene: &Scene, x: u32, y: u32) -> u8 {
        scene.pixels()[((y * scene.size().0 + x) * 4 + 3) as usize]
    }

    #[test]
    fn badge_is_drawn_in_its_place() {
        for scale in [1.0, 1.5, 2.0] {
            let scene = scene(scale, "");
            let (width, height) = scene.size();
            assert_eq!(width, (WIDTH as f32 * scale) as u32);
            let badge = scene.badge();
            let middle = badge.y + badge.height / 2;
            assert!(alpha(&scene, width / 2, middle) > 0);
            assert_eq!(alpha(&scene, badge.x - 1, middle), 0);
            // Nothing but the badge.
            assert!((0..badge.y).all(|y| alpha(&scene, width / 2, y) == 0));
            assert!((badge.y + badge.height..height).all(|y| alpha(&scene, width / 2, y) == 0));
        }
    }

    #[test]
    fn preview_text_stays_above_the_badge() {
        let long = "Ein langer Text mit vielen Wörtern. ".repeat(40);
        for scale in [1.0, 1.75] {
            let scene = scene(scale, &long);
            let (width, _) = scene.size();
            let gap = (TEXT_GAP * scale) as u32;
            let top = scene.badge().y;
            assert!(alpha(&scene, width / 2, top - gap - 5) > 0);
            // Not cut off at the top, and a gap above the badge.
            assert!((0..width).all(|x| alpha(&scene, x, 0) == 0));
            assert!((top - gap + 1..top).all(|y| alpha(&scene, width / 2, y) == 0));
        }
    }

    #[test]
    fn preview_shows_text() {
        // Without glyphs no pixel would be brighter than the box.
        let scene = scene(1.0, "Hallo Welt");
        let text_area = (scene.badge().y * scene.size().0 * 4) as usize;
        assert!(scene.pixels()[..text_area].iter().any(|c| *c > 240));
    }

    #[test]
    fn text_box_disappears_with_the_text() {
        let mut scene = scene(1.0, "Hallo");
        scene.apply(Command::Preview(String::new()));
        let badge = scene.badge();
        assert!((0..badge.y).all(|y| alpha(&scene, WIDTH / 2, y) == 0));
    }

    #[test]
    fn dots_wave_one_after_the_other() {
        assert_eq!(wave(0.0, 0), 0.0);
        assert!((wave(0.36, 0) - 1.0).abs() < 1e-3);
        assert!((wave(0.36 + WAVE_DELAY, 1) - 1.0).abs() < 1e-3);
        assert_eq!(wave(1.0, 0), 0.0);
    }
}
