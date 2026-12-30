//! Puts the overlay on screen in X11 sessions: an override-redirect window,
//! which window managers neither decorate, move nor focus.

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    AtomEnum, ClipOrdering, ColormapAlloc, ConfigureWindowAux, ConnectionExt as _, CreateGCAux,
    CreateWindowAux, EventMask, Gcontext, ImageFormat, PropMode, Rectangle, StackMode, VisualClass,
    Visualid, Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::draw::{Rect, Scene, FRAME};
use super::{Command, Sender, BOTTOM_MARGIN, INSET};

/// How often a still overlay looks for events of the X server.
const IDLE: Duration = Duration::from_millis(100);
/// How often the window is raised again. Window managers may put a window that
/// is activated above it, and nothing tells us.
const RAISE: Duration = Duration::from_millis(500);
const DEPTH: u8 = 32;

type Error = Box<dyn std::error::Error>;

/// Start the overlay thread. Failures are logged and leave the overlay absent.
pub fn start() -> Sender {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        if let Err(e) = run(rx) {
            tracing::warn!("X11 overlay disabled: {e}");
        }
    });
    Box::new(move |command| {
        let _ = tx.send(command);
    })
}

fn run(rx: Receiver<Command>) -> Result<(), Error> {
    let mut overlay = Overlay::new()?;
    tracing::info!("X11 overlay ready");
    loop {
        let command = if !overlay.mapped {
            match rx.recv() {
                Ok(command) => Some(command),
                Err(_) => return Ok(()),
            }
        } else {
            let timeout = if overlay.scene.animated() {
                FRAME
            } else {
                IDLE
            };
            match rx.recv_timeout(timeout) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        };
        match command {
            Some(command) => overlay.command(command)?,
            None => overlay.tick()?,
        }
    }
}

struct Overlay {
    conn: RustConnection,
    screen: usize,
    root: Window,
    window: Window,
    gc: Gcontext,
    scene: Scene,
    mapped: bool,
    raised: Instant,
    /// Without a compositing manager there is no transparency; the window is
    /// then cut to the shape of its visible part.
    composited: bool,
}

impl Overlay {
    fn new() -> Result<Overlay, Error> {
        let (conn, screen) = x11rb::connect(None)?;
        let (root, visual) = {
            let screen = &conn.setup().roots[screen];
            (
                screen.root,
                argb_visual(screen).ok_or("no visual with transparency")?,
            )
        };
        let colormap = conn.generate_id()?;
        conn.create_colormap(ColormapAlloc::NONE, colormap, root, visual)?;
        let window = conn.generate_id()?;
        conn.create_window(
            DEPTH,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &CreateWindowAux::new()
                .override_redirect(1)
                .event_mask(EventMask::EXPOSURE)
                .colormap(colormap)
                // Both default to the parent's, which has another depth.
                .background_pixel(0)
                .border_pixel(0),
        )?
        .check()?;
        conn.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            b"Jabberwrite",
        )?;
        conn.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"jabberwrite\0Jabberwrite\0",
        )?;
        // Keeps compositors from drawing a shadow around the whole window.
        let window_type = conn.intern_atom(false, b"_NET_WM_WINDOW_TYPE")?.reply()?;
        let notification = conn
            .intern_atom(false, b"_NET_WM_WINDOW_TYPE_NOTIFICATION")?
            .reply()?;
        conn.change_property32(
            PropMode::REPLACE,
            window,
            window_type.atom,
            AtomEnum::ATOM,
            &[notification.atom],
        )?;
        // No input region: clicks pass through.
        conn.shape_rectangles(
            shape::SO::SET,
            shape::SK::INPUT,
            ClipOrdering::UNSORTED,
            window,
            0,
            0,
            &[],
        )?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, window, &CreateGCAux::new())?.check()?;
        Ok(Overlay {
            conn,
            screen,
            root,
            window,
            gc,
            scene: Scene::new(1.0),
            mapped: false,
            raised: Instant::now(),
            composited: true,
        })
    }

    fn command(&mut self, command: Command) -> Result<(), Error> {
        self.scene.apply(command);
        if !self.scene.visible() {
            if self.mapped {
                self.conn.unmap_window(self.window)?;
                self.mapped = false;
            }
        } else {
            if !self.mapped {
                self.place()?;
                self.conn.map_window(self.window)?;
                self.mapped = true;
            }
            self.cut()?;
            self.put_all()?;
        }
        self.conn.flush()?;
        Ok(())
    }

    /// The time is up for the next frame, or to look for events.
    fn tick(&mut self) -> Result<(), Error> {
        let mut exposed = false;
        while let Some(event) = self.conn.poll_for_event()? {
            exposed |= matches!(event, Event::Expose(_));
        }
        if self.scene.animated() {
            self.scene.advance();
        }
        if exposed {
            self.put_all()?;
        } else if self.scene.animated() {
            self.put(self.scene.badge())?;
        }
        if self.raised.elapsed() >= RAISE {
            let above = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
            self.conn.configure_window(self.window, &above)?;
            self.raised = Instant::now();
        }
        self.conn.flush()?;
        Ok(())
    }

    /// Move the window to the bottom centre of the primary monitor, on top.
    fn place(&mut self) -> Result<(), Error> {
        // Read anew each time: both can change while we run.
        let scale = self.scale();
        self.scene.set_scale(scale);
        let manager = format!("_NET_WM_CM_S{}", self.screen);
        let manager = self.conn.intern_atom(false, manager.as_bytes())?.reply()?;
        let owner = self.conn.get_selection_owner(manager.atom)?.reply()?.owner;
        self.composited = owner != x11rb::NONE;

        let (x, y, width, height) = self.monitor()?;
        let (w, h) = self.scene.size();
        let below = ((BOTTOM_MARGIN - INSET) as f32 * scale).round() as i32;
        self.conn.configure_window(
            self.window,
            &ConfigureWindowAux::new()
                .x(x + (width - w as i32) / 2)
                .y(y + height - h as i32 - below)
                .width(w)
                .height(h)
                .stack_mode(StackMode::ABOVE),
        )?;
        self.raised = Instant::now();
        Ok(())
    }

    fn scale(&self) -> f32 {
        x11rb::resource_manager::new_from_default(&self.conn)
            .ok()
            .and_then(|db| db.get_value::<f32>("Xft.dpi", "").ok().flatten())
            .map_or(1.0, |dpi| (dpi / 96.0).clamp(1.0, 4.0))
    }

    /// Position and size of the primary monitor.
    fn monitor(&self) -> Result<(i32, i32, i32, i32), Error> {
        let monitors = self
            .conn
            .randr_get_monitors(self.root, true)
            .map_err(Error::from)
            .and_then(|cookie| cookie.reply().map_err(Error::from))
            .map(|reply| reply.monitors)
            .unwrap_or_default();
        let monitor = monitors.iter().find(|m| m.primary).or(monitors.first());
        if let Some(m) = monitor {
            return Ok((m.x.into(), m.y.into(), m.width.into(), m.height.into()));
        }
        let root = self.conn.get_geometry(self.root)?.reply()?;
        Ok((0, 0, root.width.into(), root.height.into()))
    }

    fn cut(&self) -> Result<(), Error> {
        if self.composited {
            self.conn.shape_mask(
                shape::SO::SET,
                shape::SK::BOUNDING,
                self.window,
                0,
                0,
                x11rb::NONE,
            )?;
            return Ok(());
        }
        let spans: Vec<_> = self
            .scene
            .opaque_spans()
            .into_iter()
            .map(rectangle)
            .collect();
        self.conn.shape_rectangles(
            shape::SO::SET,
            shape::SK::BOUNDING,
            ClipOrdering::YX_BANDED,
            self.window,
            0,
            0,
            &spans,
        )?;
        Ok(())
    }

    fn put_all(&self) -> Result<(), Error> {
        let (width, height) = self.scene.size();
        self.put(Rect {
            x: 0,
            y: 0,
            width,
            height,
        })
    }

    fn put(&self, rect: Rect) -> Result<(), Error> {
        let stride = (self.scene.size().0 * 4) as usize;
        let row_bytes = (rect.width * 4) as usize;
        // Split into requests the server accepts; the header takes 24 bytes.
        let rows = ((self.conn.maximum_request_bytes() - 32) / row_bytes).max(1) as u32;
        let mut y = 0;
        while y < rect.height {
            let count = rows.min(rect.height - y);
            let data: Vec<u8> = (rect.y + y..rect.y + y + count)
                .flat_map(|row| {
                    let start = row as usize * stride + (rect.x * 4) as usize;
                    &self.scene.pixels()[start..start + row_bytes]
                })
                .copied()
                .collect();
            self.conn.put_image(
                ImageFormat::Z_PIXMAP,
                self.window,
                self.gc,
                rect.width as u16,
                count as u16,
                rect.x as i16,
                (rect.y + y) as i16,
                0,
                DEPTH,
                &data,
            )?;
            y += count;
        }
        Ok(())
    }
}

fn rectangle(rect: Rect) -> Rectangle {
    Rectangle {
        x: rect.x as i16,
        y: rect.y as i16,
        width: rect.width as u16,
        height: rect.height as u16,
    }
}

/// A visual with 8 bits each for alpha, red, green and blue.
fn argb_visual(screen: &x11rb::protocol::xproto::Screen) -> Option<Visualid> {
    screen
        .allowed_depths
        .iter()
        .filter(|d| d.depth == DEPTH)
        .flat_map(|d| &d.visuals)
        .find(|v| v.class == VisualClass::TRUE_COLOR && v.red_mask == 0xff_0000)
        .map(|v| v.visual_id)
}
