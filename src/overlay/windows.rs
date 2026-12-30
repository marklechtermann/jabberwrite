//! Puts the overlay on screen on Windows: a layered window that takes neither
//! focus nor clicks.

use std::ptr::{null, null_mut};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::Duration;

use windows_sys::core::w;
use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW,
    MonitorFromPoint, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW,
    ShowWindow, TranslateMessage, UpdateLayeredWindow, MSG, PM_REMOVE, SW_SHOWNOACTIVATE,
    ULW_ALPHA, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use super::draw::{Scene, FRAME};
use super::{Command, Sender, BOTTOM_MARGIN, INSET};

/// How often a still overlay looks for window messages.
const IDLE: Duration = Duration::from_millis(100);
const CLASS: windows_sys::core::PCWSTR = w!("JabberwriteOverlay");

/// Start the overlay thread. Failures are logged and leave the overlay absent.
pub fn start() -> Sender {
    let (tx, rx) = channel();
    std::thread::spawn(move || run(rx));
    Box::new(move |command| {
        let _ = tx.send(command);
    })
}

fn run(rx: Receiver<Command>) {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: CLASS,
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
    }
    let mut scene = Scene::new(1.0);
    // The window only exists while it is shown: a thread that owns a window
    // has to answer messages, and this one otherwise sleeps.
    let mut window: Option<Overlay> = None;
    loop {
        let command = if window.is_none() {
            match rx.recv() {
                Ok(command) => Some(command),
                Err(_) => return,
            }
        } else {
            let timeout = if scene.animated() { FRAME } else { IDLE };
            match rx.recv_timeout(timeout) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        let changed = match command {
            Some(command) => {
                scene.apply(command);
                true
            }
            None if scene.animated() => {
                scene.advance();
                true
            }
            None => false,
        };
        pump();
        if !scene.visible() {
            window = None;
        } else if changed {
            if window.is_none() {
                window = Overlay::new(&mut scene)
                    .inspect_err(|e| tracing::warn!("overlay: {e}"))
                    .ok();
            }
            if let Some(window) = &mut window {
                window.draw(&scene);
            }
        }
    }
}

fn pump() {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

struct Overlay {
    window: HWND,
    position: POINT,
    size: SIZE,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u8,
}

impl Overlay {
    /// At the bottom centre of the primary monitor.
    fn new(scene: &mut Scene) -> Result<Overlay, String> {
        let error = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return Err(error("GetMonitorInfo"));
            }
            let (mut dpi, mut dpi_y) = (96, 96);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
            let scale = dpi as f32 / 96.0;
            scene.set_scale(scale);
            let (width, height) = scene.size();
            let (width, height) = (width as i32, height as i32);
            let area = info.rcMonitor;
            let below = ((BOTTOM_MARGIN - INSET) as f32 * scale).round() as i32;
            let position = POINT {
                x: area.left + (area.right - area.left - width) / 2,
                y: area.bottom - height - below,
            };

            let window = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST,
                CLASS,
                w!("Jabberwrite"),
                WS_POPUP,
                position.x,
                position.y,
                width,
                height,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            if window.is_null() {
                return Err(error("CreateWindowEx"));
            }
            let dc = CreateCompatibleDC(null_mut());
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: the first row is the top one.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if bitmap.is_null() || pixels.is_null() {
                let error = error("CreateDIBSection");
                DeleteDC(dc);
                DestroyWindow(window);
                return Err(error);
            }
            let previous = SelectObject(dc, bitmap);
            Ok(Overlay {
                window,
                position,
                size: SIZE {
                    cx: width,
                    cy: height,
                },
                dc,
                bitmap,
                previous,
                pixels: pixels.cast(),
            })
        }
    }

    fn draw(&mut self, scene: &Scene) {
        let pixels = scene.pixels();
        debug_assert_eq!(pixels.len(), (self.size.cx * self.size.cy * 4) as usize);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            // The section has the size of the scene, whose scale only changes
            // in `new`.
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), self.pixels, pixels.len());
            UpdateLayeredWindow(
                self.window,
                null_mut(),
                &self.position,
                &self.size,
                self.dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            );
            // After the first picture, so nothing else is ever visible.
            ShowWindow(self.window, SW_SHOWNOACTIVATE);
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.window);
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
