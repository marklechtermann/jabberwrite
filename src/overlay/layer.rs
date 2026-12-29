//! Recording badge and text preview for Wayland sessions (ADR 0008, 0018).
//!
//! xdg-shell windows can neither be positioned nor kept on top, so the badge is
//! a `zwlr_layer_shell_v1` surface with a shared-memory buffer. It runs on its
//! own thread with its own Wayland connection. When the compositor has no
//! layer-shell (GNOME) there is simply no overlay.

use smithay_client_toolkit::compositor::{
    CompositorHandler, CompositorState, FrameCallbackData, Region,
};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::channel::{self, Channel};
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

const MARGIN_BOTTOM: i32 = (super::BOTTOM_MARGIN - super::INSET) as i32;
/// A surface the compositor keeps closing is given up on after this many
/// attempts without a configure in between.
const MAX_CLOSES: u8 = 3;

use super::draw::Scene;
use super::{Command, Sender, HEIGHT, WIDTH};

/// Start the layer-shell thread. Failures (no Wayland display, no layer-shell)
/// are logged from the thread and leave the overlay absent.
pub fn start() -> Sender {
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
    Box::new(move |command| {
        // The thread has already ended when the compositor offers no layer-shell.
        let _ = tx.send(command);
    })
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
    // Until the compositor tells the output's scale, see `scale_factor_changed`.
    let scene = Scene::new(1.0);
    let pool = SlotPool::new(scene.pixels().len(), &shm).map_err(|e| format!("shm pool: {e}"))?;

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
        scene,
        buffer_scale: 1,
        layer: None,
        configured: false,
        closes: 0,
        frame_pending: false,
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
    scene: Scene,
    /// Buffer pixels per surface pixel.
    buffer_scale: i32,
    layer: Option<LayerSurface>,
    /// The compositor has acknowledged the current surface.
    configured: bool,
    /// Consecutive `closed` events without a successful configure.
    closes: u8,
    /// A frame callback is outstanding on the current surface.
    frame_pending: bool,
}

impl Badge {
    fn command(&mut self, command: Command) {
        self.scene.apply(command);
        if !self.scene.visible() {
            self.configured = false;
            self.frame_pending = false;
            self.layer = None;
        } else if self.layer.is_none() {
            self.closes = 0;
            self.create_surface();
        } else if self.configured {
            self.draw();
        }
    }

    fn create_surface(&mut self) {
        let surface = self.compositor.create_surface(&self.qh);
        surface.set_buffer_scale(self.buffer_scale);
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
        let Some(layer) = &self.layer else { return };
        let (w, h) = self.scene.size();
        let (w, h) = (w as i32, h as i32);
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
        canvas.copy_from_slice(self.scene.pixels());
        let surface = layer.wl_surface();
        surface.damage_buffer(0, 0, w, h);
        // The next frame callback paces the animation.
        if self.scene.animated() && !self.frame_pending {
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
        if !self.scene.visible() {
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
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) {
        if self.layer.as_ref().map(|l| l.wl_surface()) != Some(surface) {
            return;
        }
        self.buffer_scale = factor;
        surface.set_buffer_scale(factor);
        self.scene.set_scale(factor as f32);
        if self.configured {
            self.draw();
        }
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
        self.scene.advance();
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
