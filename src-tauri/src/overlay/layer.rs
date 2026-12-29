//! Recording badge and text preview for Wayland sessions (ADR 0008, 0018).
//!
//! xdg-shell windows can neither be positioned nor kept on top, so the badge is
//! a `zwlr_layer_shell_v1` surface drawn in software into a shared-memory
//! buffer. It runs on its own thread with its own Wayland connection. When the
//! compositor has no layer-shell (GNOME) there is simply no overlay.

use std::time::Instant;

use smithay_client_toolkit::compositor::{
    CompositorHandler, CompositorState, FrameCallbackData, Region,
};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::channel::{self, Channel, Sender};
use smithay_client_toolkit::reexports::calloop::{EventLoop, LoopSignal};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{wl_output, wl_shm, wl_surface};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};

/// Badge edge length in pixels (surface and buffer; buffer scale is 1).
const PX: u32 = super::BADGE as u32;
/// Surface size; transparent except for the badge and the preview text.
const WIDTH: u32 = super::WIDTH as u32;
const HEIGHT: u32 = super::HEIGHT as u32;
const INSET: u32 = super::INSET as u32;
const MARGIN_BOTTOM: i32 = (super::BOTTOM_MARGIN - super::INSET) as i32;
/// Bytes of one surface-sized ARGB8888 buffer.
const BUFFER: usize = (WIDTH * HEIGHT * 4) as usize;
/// Seconds per ring revolution (CSS `.ring`: 1.1s linear).
const SPIN_SECS: f32 = 1.1;
/// A surface the compositor keeps closing is given up on after this many
/// attempts without a configure in between.
const MAX_CLOSES: u8 = 3;

use super::State as Kind;

enum Command {
    Show(Kind),
    Preview(String),
    Hide,
}

/// Sender side of the layer-shell thread; stored as Tauri managed state.
pub struct Handle(Sender<Command>);

impl Handle {
    pub fn show(&self, kind: Kind) {
        // The thread has already ended when the compositor offers no layer-shell.
        let _ = self.0.send(Command::Show(kind));
    }

    /// Show `text` above the badge; empty removes it.
    pub fn preview(&self, text: &str) {
        let _ = self.0.send(Command::Preview(text.to_string()));
    }

    /// Remove the badge surface.
    pub fn hide(&self) {
        let _ = self.0.send(Command::Hide);
    }
}

/// Start the layer-shell thread. Failures (no Wayland display, no layer-shell)
/// are logged from the thread and leave the overlay absent.
pub fn start() -> Handle {
    let (tx, rx) = channel::channel();
    let spawned = std::thread::Builder::new()
        .name("overlay-layer".into())
        .spawn(move || {
            if let Err(e) = run(rx) {
                tracing::warn!("Wayland overlay disabled: {e}");
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("Wayland overlay disabled: cannot start thread: {e}");
    }
    Handle(tx)
}

fn run(rx: Channel<Command>) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("cannot connect: {e}"))?;
    let (globals, queue) =
        registry_queue_init::<Badge>(&conn).map_err(|e| format!("registry: {e}"))?;
    let qh = queue.handle();

    let compositor =
        CompositorState::bind(&globals, &qh).map_err(|e| format!("wl_compositor: {e}"))?;
    let layer_shell = LayerShell::bind(&globals, &qh)
        .map_err(|e| format!("compositor has no zwlr_layer_shell_v1: {e}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("wl_shm: {e}"))?;
    let pool = SlotPool::new(BUFFER, &shm).map_err(|e| format!("shm pool: {e}"))?;

    let mut event_loop: EventLoop<Badge> =
        EventLoop::try_new().map_err(|e| format!("event loop: {e}"))?;
    let handle = event_loop.handle();
    let mut badge = Badge {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        layer_shell,
        shm,
        pool,
        qh,
        signal: event_loop.get_signal(),
        kind: None,
        background: vec![0; BUFFER],
        layer: None,
        configured: false,
        closes: 0,
        frame_pending: false,
        start: Instant::now(),
    };

    WaylandSource::new(conn, queue)
        .insert(handle.clone())
        .map_err(|e| e.to_string())?;
    handle
        .insert_source(rx, |event, _, badge| match event {
            channel::Event::Msg(cmd) => badge.command(cmd),
            channel::Event::Closed => badge.signal.stop(),
        })
        .map_err(|e| e.to_string())?;

    tracing::info!("Wayland overlay ready");
    event_loop
        .run(None, &mut badge, |_| {})
        .map_err(|e| format!("event loop: {e}"))
}

struct Badge {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    pool: SlotPool,
    qh: QueueHandle<Badge>,
    signal: LoopSignal,
    /// What should be on screen; `None` while hidden.
    kind: Option<Kind>,
    /// The surface without the badge: transparent, or the preview text.
    background: Vec<u8>,
    layer: Option<LayerSurface>,
    /// The compositor has acknowledged the current surface.
    configured: bool,
    /// Consecutive `closed` events without a successful configure.
    closes: u8,
    /// A frame callback is outstanding on the current surface.
    frame_pending: bool,
    /// Origin of the ring rotation.
    start: Instant,
}

impl Badge {
    fn command(&mut self, cmd: Command) {
        match cmd {
            Command::Show(kind) => {
                self.kind = Some(kind);
                if self.layer.is_none() {
                    self.closes = 0;
                    self.create_surface();
                } else if self.configured {
                    self.draw();
                }
            }
            Command::Preview(text) => {
                self.background = render_text(&text).unwrap_or_else(|e| {
                    tracing::warn!("Overlay text: {e}");
                    vec![0; BUFFER]
                });
                if self.configured {
                    self.draw();
                }
            }
            Command::Hide => {
                self.kind = None;
                self.configured = false;
                self.frame_pending = false;
                self.layer = None;
            }
        }
    }

    fn create_surface(&mut self) {
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            surface,
            Layer::Overlay,
            Some("jabberwrite"),
            None,
        );
        layer.set_anchor(Anchor::BOTTOM);
        layer.set_size(WIDTH, HEIGHT);
        layer.set_margin(0, 0, MARGIN_BOTTOM, 0);
        // Ignore other surfaces' exclusive zones (panels) when placing the badge.
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        // A fresh region is empty: clicks pass through the badge.
        match Region::new(&self.compositor) {
            Ok(region) => layer.set_input_region(Some(region.wl_region())),
            Err(e) => tracing::warn!("Overlay input region: {e}"),
        }
        // Initial commit without a buffer; the compositor answers with configure.
        layer.commit();
        self.layer = Some(layer);
        self.configured = false;
        self.frame_pending = false;
    }

    fn draw(&mut self) {
        let (Some(layer), Some(kind)) = (&self.layer, self.kind) else {
            return;
        };
        let (w, h) = (WIDTH as i32, HEIGHT as i32);
        let (buffer, canvas) = match self
            .pool
            .create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)
        {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!("Overlay buffer: {e}");
                return;
            }
        };
        let turns = (self.start.elapsed().as_secs_f32() / SPIN_SECS).fract();
        canvas.copy_from_slice(&self.background);
        render(kind, turns * TAU, canvas);
        let surface = layer.wl_surface();
        surface.damage_buffer(0, 0, w, h);
        // Only the spinning rings move; the next frame callback paces the redraw.
        if matches!(kind, Kind::Recording | Kind::Loading) && !self.frame_pending {
            surface.frame(&self.qh, FrameCallbackData(surface.clone()));
            self.frame_pending = true;
        }
        if let Err(e) = buffer.attach_to(surface) {
            tracing::warn!("Overlay attach: {e}");
            return;
        }
        layer.commit();
    }
}

impl LayerShellHandler for Badge {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.layer.as_ref() != Some(layer) {
            return;
        }
        self.layer = None;
        self.configured = false;
        if self.kind.is_none() {
            return;
        }
        self.closes += 1;
        if self.closes <= MAX_CLOSES {
            self.create_surface();
        } else {
            tracing::warn!(
                "Compositor keeps closing the overlay surface; giving up until next show"
            );
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        _: LayerSurfaceConfigure,
        _: u32,
    ) {
        // The size is fixed; the compositor's suggestion is irrelevant.
        if self.layer.as_ref() != Some(layer) {
            return;
        }
        self.configured = true;
        self.closes = 0;
        self.draw();
    }
}

impl CompositorHandler for Badge {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        // Callbacks of an already replaced surface must not stop the loop.
        if self.layer.as_ref().map(|l| l.wl_surface()) != Some(surface) {
            return;
        }
        self.frame_pending = false;
        self.draw();
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Badge {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ShmHandler for Badge {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Badge {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

delegate_registry!(Badge);
delegate_dispatch2!(Badge);

// ---- software rendering ----------------------------------------------------
//
// Mirrors src/overlay/overlay.css and main.tsx: a dark disc, and per state a
// spinning red ring + white microphone, three white dots (the CSS wave is not
// mirrored), an amber "!", a blue progress ring + white download arrow, or a
// spinning blue ring. All geometry is in badge pixels (56 x 56, centre 28, 28).

type P = (f32, f32);
/// Premultiplied RGBA, each channel 0..=1.
type Px = [f32; 4];

const CENTER: f32 = PX as f32 / 2.0;
const DISC: [f32; 3] = [24.0 / 255.0, 24.0 / 255.0, 27.0 / 255.0];
const DISC_ALPHA: f32 = 0.85;
const RED: [f32; 3] = [239.0 / 255.0, 68.0 / 255.0, 68.0 / 255.0];
const AMBER: [f32; 3] = [245.0 / 255.0, 158.0 / 255.0, 11.0 / 255.0];
const WHITE: [f32; 3] = [1.0, 1.0, 1.0];
const BLUE: [f32; 3] = [96.0 / 255.0, 165.0 / 255.0, 250.0 / 255.0];
/// Alpha of the white track behind the download progress (CSS `.track`).
const TRACK_ALPHA: f32 = 0.15;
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

/// Pixel coverage for a signed distance (negative inside), one pixel wide edge.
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

/// Scale of the 24 x 24 glyph viewBox, which the CSS draws at 46 % of the badge.
const GLYPH: f32 = PX as f32 * 0.46 / 24.0;

/// Badge pixel `p` in glyph viewBox coordinates.
fn glyph_point(p: P) -> P {
    ((p.0 - CENTER) / GLYPH + 12.0, (p.1 - CENTER) / GLYPH + 12.0)
}

/// Signed distance (badge pixels) of the white microphone glyph, drawn with a
/// 1.8 round stroke.
fn mic_sd(p: P) -> f32 {
    let s = GLYPH;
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
    capsule.min(arc).min(stem).min(base) * s
}

/// Signed distance of the white download arrow glyph (stroke 1.8, round caps):
/// a shaft, a chevron and a base line, as `.arrow` in main.tsx.
fn arrow_sd(p: P) -> f32 {
    let q = glyph_point(p);
    let shaft = seg_dist(q, (12.0, 4.0), (12.0, 15.0));
    let left = seg_dist(q, (7.0, 10.0), (12.0, 15.0));
    let right = seg_dist(q, (17.0, 10.0), (12.0, 15.0));
    let base = seg_dist(q, (5.0, 20.0), (19.0, 20.0));
    (shaft.min(left).min(right).min(base) - 0.9) * GLYPH
}

/// Signed distance of the white hourglass glyph (stroke 1.8, round joins): a
/// closed outline of two bars and a bow tie, as `.hourglass` in main.tsx.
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

/// Ring of radius 25 and stroke 2.5, as the CSS `.ring` draws it.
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
            dist(
                p,
                (
                    CENTER + RING_RADIUS * a.cos(),
                    CENTER + RING_RADIUS * a.sin(),
                ),
            )
        };
        cap(start).min(cap(start + span)) - RING_HALF_STROKE
    }
}

/// Signed distance of the spinning segment: 30 % of the ring starting at `spin`.
fn ring_sd(p: P, spin: f32) -> f32 {
    arc_sd(p, spin, 0.3 * TAU)
}

fn shade(kind: Kind, spin: f32, p: P) -> Px {
    let mut px: Px = [0.0; 4];
    let from_center = dist(p, (CENTER, CENTER));
    over(&mut px, DISC, DISC_ALPHA * coverage(from_center - CENTER));
    match kind {
        Kind::Recording => {
            over(&mut px, RED, coverage(ring_sd(p, spin)));
            over(&mut px, WHITE, coverage(mic_sd(p)));
        }
        Kind::Processing => {
            let d = [-11.0, 0.0, 11.0]
                .iter()
                .map(|dx| dist(p, (CENTER + dx, CENTER)) - 3.0)
                .fold(f32::MAX, f32::min);
            over(&mut px, WHITE, coverage(d));
        }
        Kind::Downloading(progress) => {
            over(&mut px, WHITE, TRACK_ALPHA * coverage(track_sd(p)));
            let span = progress.clamp(0.0, 1.0) * TAU;
            over(&mut px, BLUE, coverage(arc_sd(p, -TAU / 4.0, span)));
            over(&mut px, WHITE, coverage(arrow_sd(p)));
        }
        Kind::Loading => {
            over(&mut px, BLUE, coverage(ring_sd(p, spin)));
            over(&mut px, WHITE, coverage(hourglass_sd(p)));
        }
        Kind::Error => {
            let stem = seg_dist(p, (CENTER, 21.6), (CENTER, 30.4)) - 2.2;
            let dot = dist(p, (CENTER, 35.2)) - 2.4;
            over(&mut px, AMBER, coverage(stem.min(dot)));
        }
    }
    px
}

/// Render the badge as ARGB8888 (little endian, premultiplied) into its place
/// in `canvas`. `spin` is the ring rotation in radians, clockwise.
fn render(kind: Kind, spin: f32, canvas: &mut [u8]) {
    let (left, top) = ((WIDTH - PX) / 2, HEIGHT - INSET - PX);
    for y in 0..PX {
        let start = (((top + y) * WIDTH + left) * 4) as usize;
        let row = &mut canvas[start..start + (PX * 4) as usize];
        for (x, out) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let [r, g, b, a] = shade(kind, spin, (x as f32 + 0.5, y as f32 + 0.5))
                .map(|c| (c * 255.0 + 0.5) as u32);
            out.copy_from_slice(&((a << 24) | (r << 16) | (g << 8) | b).to_le_bytes());
        }
    }
}

// Preview text; mirrors `.preview` in overlay.css.
const TEXT_LINES: i32 = 3;
const TEXT_PADDING: (f64, f64) = (16.0, 10.0);
const TEXT_GAP: f64 = 12.0;
const TEXT_RADIUS: f64 = 12.0;
const TEXT_ALPHA: f64 = 0.72;

/// A surface-sized buffer with the last lines of `text` in a translucent box
/// where the badge leaves room; transparent if `text` is empty.
fn render_text(text: &str) -> Result<Vec<u8>, String> {
    use gtk::cairo::{Context, Format, ImageSurface};
    use gtk::pango;

    if text.is_empty() {
        return Ok(vec![0; BUFFER]);
    }
    let err = |e: gtk::cairo::Error| e.to_string();
    let mut surface =
        ImageSurface::create(Format::ARgb32, WIDTH as i32, HEIGHT as i32).map_err(err)?;
    {
        let cr = Context::new(&surface).map_err(err)?;
        let layout = pangocairo::functions::create_layout(&cr);
        let mut font = pango::FontDescription::from_string("Sans");
        font.set_absolute_size(15.0 * f64::from(pango::SCALE));
        layout.set_font_description(Some(&font));
        layout.set_wrap(pango::WrapMode::WordChar);
        layout.set_width(((f64::from(WIDTH) - 2.0 * TEXT_PADDING.0) as i32) * pango::SCALE);
        layout.set_text(text);
        // Only the end of a long text fits.
        let hidden = layout.line_count() - TEXT_LINES;
        if hidden > 0 {
            if let Some(line) = layout.line_readonly(hidden) {
                let start = line.start_index() as usize;
                layout.set_text(text.get(start..).unwrap_or(text));
            }
        }
        let (w, h) = layout.pixel_size();
        let (w, h) = (
            f64::from(w) + 2.0 * TEXT_PADDING.0,
            f64::from(h) + 2.0 * TEXT_PADDING.1,
        );
        let x = ((f64::from(WIDTH) - w) / 2.0).floor();
        let y = f64::from(HEIGHT - INSET - PX) - TEXT_GAP - h;

        let [r, g, b] = DISC.map(f64::from);
        cr.set_source_rgba(r, g, b, TEXT_ALPHA);
        let quarter = std::f64::consts::FRAC_PI_2;
        let (left, right) = (x + TEXT_RADIUS, x + w - TEXT_RADIUS);
        let (top, bottom) = (y + TEXT_RADIUS, y + h - TEXT_RADIUS);
        cr.arc(right, top, TEXT_RADIUS, -quarter, 0.0);
        cr.arc(right, bottom, TEXT_RADIUS, 0.0, quarter);
        cr.arc(left, bottom, TEXT_RADIUS, quarter, 2.0 * quarter);
        cr.arc(left, top, TEXT_RADIUS, 2.0 * quarter, 3.0 * quarter);
        cr.close_path();
        cr.fill().map_err(err)?;

        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.move_to(x + TEXT_PADDING.0, y + TEXT_PADDING.1);
        pangocairo::functions::show_layout(&cr, &layout);
    }
    // cairo's ARGB32 is what Wayland's Argb8888 expects, without row padding.
    let data = surface.data().map_err(|e| e.to_string())?;
    Ok(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(buffer: &[u8], x: u32, y: u32) -> u8 {
        buffer[((y * WIDTH + x) * 4 + 3) as usize]
    }

    #[test]
    fn preview_text_stays_above_the_badge() {
        assert!(render_text("").unwrap().iter().all(|b| *b == 0));

        let long = "Ein langer Text mit vielen Wörtern. ".repeat(40);
        let buffer = render_text(&long).unwrap();
        assert_eq!(buffer.len(), BUFFER);
        let badge_top = HEIGHT - INSET - PX;
        let middle = WIDTH / 2;
        assert!(alpha(&buffer, middle, badge_top - TEXT_GAP as u32 - 5) > 0);
        // Not cut off at the top, and nothing where the badge goes.
        assert!((0..WIDTH).all(|x| alpha(&buffer, x, 0) == 0));
        assert!((badge_top..HEIGHT).all(|y| alpha(&buffer, middle, y) == 0));
    }

    #[test]
    fn badge_is_drawn_in_its_place() {
        let mut canvas = vec![0; BUFFER];
        render(Kind::Recording, 0.0, &mut canvas);
        assert!(alpha(&canvas, WIDTH / 2, HEIGHT - INSET - PX / 2) > 0);
        assert_eq!(alpha(&canvas, WIDTH / 2, HEIGHT - INSET - PX - 1), 0);
        assert_eq!(alpha(&canvas, 5, HEIGHT - INSET - PX / 2), 0);
    }
}
