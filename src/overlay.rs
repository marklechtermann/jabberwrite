//! Small always-on-top indicator that must never take focus: a badge near the
//! lower screen edge with the text preview above it (ADR 0018, 0019).
//!
//! Not a Slint window: those cannot be translucent with the software renderer
//! on Windows and macOS, and cannot be a layer-shell surface on Wayland. The
//! picture is drawn in `draw`; a small module per platform puts it on screen.

mod draw;

#[cfg(target_os = "linux")]
mod layer;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

use std::sync::{Mutex, OnceLock};

// The overlay is larger than the badge: the space above it is for the preview
// text (ADR 0018). All sizes are logical pixels.
const WIDTH: u32 = 640;
const HEIGHT: u32 = 190;
const BADGE: u32 = 56;
/// Space between the badge and the lower edge of the overlay.
const INSET: u32 = 12;
/// Space between the badge and the lower screen edge.
const BOTTOM_MARGIN: u32 = 80;

/// What the badge shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    /// Model download; progress between 0.0 and 1.0.
    Downloading(f32),
    /// Model is being loaded.
    Loading,
    Recording,
    Processing,
    Error,
}

/// Sent to the platform module.
enum Command {
    Show(State),
    /// Show the text above the badge; empty removes it.
    Preview(String),
    Hide,
}

type Sender = Box<dyn Fn(Command) + Send + Sync>;

/// Absent when the platform cannot show an overlay.
static SENDER: OnceLock<Sender> = OnceLock::new();

struct Shown {
    /// `None` while hidden.
    state: Option<State>,
    /// Text recognized so far in the running dictation; empty without a preview.
    preview: String,
}

static SHOWN: Mutex<Shown> = Mutex::new(Shown {
    state: None,
    preview: String::new(),
});

/// Call once, after the UI is set up.
pub fn start() {
    #[cfg(target_os = "linux")]
    let sender = if crate::session::is_wayland() {
        // xdg-shell windows cannot be positioned (ADR 0008).
        layer::start()
    } else {
        x11::start()
    };
    #[cfg(target_os = "windows")]
    let sender = windows::start();
    #[cfg(target_os = "macos")]
    let sender = macos::start();
    let _ = SENDER.set(sender);
}

fn send(command: Command) {
    if let Some(sender) = SENDER.get() {
        sender(command);
    }
}

// The lock is held while sending, so commands of different threads arrive in
// the order they changed SHOWN: a late preview cannot reappear after `hide`.

/// Show the overlay in `state`.
pub fn show(state: State) {
    let mut shown = SHOWN.lock().unwrap();
    shown.state = Some(state);
    if !matches!(state, State::Recording | State::Processing) {
        set_preview(&mut shown, "");
    }
    send(Command::Show(state));
}

/// Show `text` above the badge until the overlay is hidden. Ignored while
/// the overlay does not show a dictation.
pub fn preview(text: &str) {
    let mut shown = SHOWN.lock().unwrap();
    if matches!(shown.state, Some(State::Recording | State::Processing)) {
        set_preview(&mut shown, text);
    }
}

pub fn hide() {
    let mut shown = SHOWN.lock().unwrap();
    shown.state = None;
    set_preview(&mut shown, "");
    send(Command::Hide);
}

fn set_preview(shown: &mut Shown, text: &str) {
    if shown.preview != text {
        shown.preview = text.to_string();
        send(Command::Preview(text.to_string()));
    }
}
