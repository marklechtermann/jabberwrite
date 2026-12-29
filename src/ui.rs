//! The user interface: tray icon, settings window and messages, made with
//! Slint (ADR 0019).
//!
//! Slint only works on the main thread. The public functions here may be
//! called from any thread; they queue their work for the event loop.

mod licenses;
mod settings;
mod shortcut;
mod wizard;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use slint::winit_030::winit::{self, event_loop::ActiveEventLoop, monitor::MonitorHandle};
use slint::{ComponentHandle, PhysicalPosition};

use crate::app::{App, Listening};
use crate::{history, update};
use settings::Settings;

/// Generated from `ui/app.slint`.
mod components {
    #![allow(clippy::all)]
    slint::include_modules!();
}

/// The width from `ui/message.slint`, the height with a short text.
const MESSAGE_SIZE: (f64, f64) = (380.0, 130.0);

thread_local! {
    static UI: RefCell<Option<Rc<Ui>>> = const { RefCell::new(None) };
}

struct Ui {
    app: Arc<App>,
    /// Absent when the desktop has no tray.
    tray: Option<components::Tray>,
    /// Created when it is first shown.
    settings: RefCell<Option<Rc<Settings>>>,
    message: RefCell<Option<components::MessageWindow>>,
}

/// Set up Slint and show the tray icon. Call on the main thread, before
/// anything else here.
pub fn start(app: &Arc<App>) -> Result<(), slint::PlatformError> {
    #[allow(unused_mut)]
    let mut backend = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into());
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        backend =
            backend.with_winit_window_attributes_hook(|window| window.with_skip_taskbar(true));
    }
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        let mut event_loop = winit::event_loop::EventLoop::with_user_event();
        // No Dock icon.
        event_loop.with_activation_policy(ActivationPolicy::Accessory);
        backend = backend.with_winit_event_loop_builder(event_loop);
    }
    backend.select()?;
    let _ = slint::set_xdg_app_id(crate::APP_ID);

    let tray = tray(app)
        .inspect_err(|e| tracing::warn!("no tray icon: {e}"))
        .ok();
    let ui = Ui {
        app: app.clone(),
        tray,
        settings: RefCell::new(None),
        message: RefCell::new(None),
    };
    UI.set(Some(Rc::new(ui)));
    status_changed(&app.status());
    Ok(())
}

fn tray(app: &Arc<App>) -> Result<components::Tray, slint::PlatformError> {
    let tray = components::Tray::new()?;
    let background = |f: fn(&Arc<App>)| {
        let app = app.clone();
        move || {
            let app = app.clone();
            std::thread::spawn(move || f(&app));
        }
    };
    tray.on_copy_last_text(background(App::copy_last_text));
    tray.on_check_for_updates(background(update::check_with_messages));
    tray.on_open_settings(show_settings);
    tray.on_quit(quit);
    tray.show()?;
    Ok(tray)
}

/// Run the event loop until `quit`.
pub fn run() -> Result<(), slint::PlatformError> {
    slint::run_event_loop_until_quit()
}

/// End the event loop. The tray icon goes first: Windows would keep showing
/// it for a process that no longer exists.
pub fn quit() {
    with_ui(|ui| {
        if let Some(tray) = &ui.tray {
            let _ = tray.hide();
        }
        let _ = slint::quit_event_loop();
    });
}

/// Run `f` on the main thread, soon.
pub fn on_main_thread(f: impl FnOnce() + Send + 'static) {
    if let Err(e) = slint::invoke_from_event_loop(f) {
        tracing::warn!("user interface not running: {e}");
    }
}

fn with_ui(f: impl FnOnce(&Rc<Ui>) + Send + 'static) {
    on_main_thread(move || {
        let ui = UI.with_borrow(|ui| ui.clone());
        if let Some(ui) = ui {
            f(&ui);
        }
    });
}

/// Run `f` if the settings window has been created.
fn with_settings(f: impl FnOnce(&Rc<Settings>) + Send + 'static) {
    with_ui(|ui| {
        let settings = ui.settings.borrow().clone();
        if let Some(settings) = settings {
            f(&settings);
        }
    });
}

/// Like `with_ui`; only the event loop knows the monitors.
fn with_event_loop(f: impl FnOnce(&Rc<Ui>, &ActiveEventLoop) + Send + 'static) {
    let result = slint::winit_030::invoke_from_active_event_loop(move |event_loop| {
        let ui = UI.with_borrow(|ui| ui.clone());
        if let Some(ui) = ui {
            f(&ui, event_loop);
        }
    });
    if let Err(e) = result {
        tracing::warn!("user interface not running: {e}");
    }
}

pub fn show_settings() {
    with_event_loop(|ui, event_loop| {
        let existing = ui.settings.borrow().clone();
        let settings = match existing {
            Some(settings) => settings,
            None => match Settings::new(&ui.app) {
                Ok(settings) => {
                    *ui.settings.borrow_mut() = Some(settings.clone());
                    settings
                }
                Err(e) => {
                    tracing::error!("settings window: {e}");
                    return;
                }
            },
        };
        settings.show(event_loop.primary_monitor());
    });
}

pub fn status_changed(status: &str) {
    let status = slint::SharedString::from(status);
    with_ui(move |ui| {
        if let Some(tray) = &ui.tray {
            tray.set_status(status.clone());
        }
        if let Some(settings) = &*ui.settings.borrow() {
            settings.set_status(status);
        }
    });
}

pub fn history_added(entry: history::Entry) {
    with_settings(move |settings| settings.add_history(&entry));
}

pub fn update_changed(status: update::Status) {
    with_settings(move |settings| settings.set_update(&status));
}

/// Progress of the wizard's running take; `level` is the RMS of the last
/// audio frame.
pub fn take_progress(state: Listening, level: f32) {
    with_settings(move |settings| settings.wizard.take_progress(state, level));
}

/// Show a notice.
pub fn notify(text: String) {
    show_message(text, "OK", "", || {});
}

/// Ask a question; `on_accept` runs on the main thread.
pub fn ask(
    text: String,
    accept: &'static str,
    dismiss: &'static str,
    on_accept: impl FnOnce() + Send + 'static,
) {
    show_message(text, accept, dismiss, on_accept);
}

fn show_message(
    text: String,
    accept: &'static str,
    dismiss: &'static str,
    on_accept: impl FnOnce() + Send + 'static,
) {
    with_event_loop(move |ui, event_loop| {
        let show = || -> Result<_, slint::PlatformError> {
            let window = components::MessageWindow::new()?;
            window.set_text(text.into());
            window.set_accept_label(accept.into());
            window.set_dismiss_label(dismiss.into());
            let on_accept = RefCell::new(Some(on_accept));
            window.on_accept(move || {
                close_message();
                if let Some(on_accept) = on_accept.take() {
                    on_accept();
                }
            });
            window.on_dismiss(close_message);
            window.window().on_close_requested(|| {
                close_message();
                slint::CloseRequestResponse::HideWindow
            });
            let monitor = event_loop.primary_monitor();
            center(window.window(), monitor.as_ref(), MESSAGE_SIZE);
            window.show()?;
            to_front(window.window());
            Ok(window)
        };
        match show() {
            // Replaces a message that is still open.
            Ok(window) => *ui.message.borrow_mut() = Some(window),
            Err(e) => tracing::error!("message window: {e}"),
        }
    });
}

fn close_message() {
    // Later: the window cannot be dropped inside its own callback.
    with_ui(|ui| {
        let window = ui.message.borrow_mut().take();
        if let Some(window) = window {
            let _ = window.hide();
        }
    });
}

/// Put a window that is not shown yet in the middle of `monitor`; `size` is in
/// logical pixels.
fn center(window: &slint::Window, monitor: Option<&MonitorHandle>, size: (f64, f64)) {
    // Wayland leaves it to the compositor.
    let Some(monitor) = monitor else { return };
    let scale = monitor.scale_factor();
    let (position, area) = (monitor.position(), monitor.size());
    let center = |start: i32, length: u32, window: f64| {
        start + (f64::from(length) - window * scale) as i32 / 2
    };
    window.set_position(PhysicalPosition::new(
        center(position.x, area.width, size.0),
        center(position.y, area.height, size.1),
    ));
}

/// Give a shown window the focus.
fn to_front(window: &slint::Window) {
    use slint::winit_030::WinitWindowAccessor;
    window.with_winit_window(|window: &winit::window::Window| {
        window.set_minimized(false);
        window.focus_window();
    });
}
