//! Puts the overlay on screen on macOS: a panel that takes neither focus nor
//! clicks. AppKit only works on the main thread, so everything runs there.

use std::cell::RefCell;
use std::ptr::null;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSPanel, NSScreen, NSStatusWindowLevel,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CFData, CFRetained};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::draw::{Scene, FRAME};
use super::{Command, Sender, BOTTOM_MARGIN, HEIGHT, INSET, WIDTH};

thread_local! {
    static OVERLAY: RefCell<Option<Overlay>> = const { RefCell::new(None) };
}

pub fn start() -> Sender {
    Box::new(|command| {
        crate::ui::on_main_thread(move || {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            OVERLAY.with_borrow_mut(|overlay| {
                overlay
                    .get_or_insert_with(|| Overlay::new(mtm))
                    .command(command, mtm);
            });
        });
    })
}

struct Overlay {
    panel: Retained<NSPanel>,
    scene: Scene,
    shown: bool,
    animation: slint::Timer,
}

impl Overlay {
    fn new(mtm: MainThreadMarker) -> Overlay {
        let size = NSSize::new(WIDTH.into(), HEIGHT.into());
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), size),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        panel.setTitle(&NSString::from_str("Jabberwrite"));
        panel.setLevel(NSStatusWindowLevel);
        // On every desktop, and above apps in full screen.
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        panel.setIgnoresMouseEvents(true);
        // Panels otherwise disappear while the app is not active, which it
        // never is during a dictation.
        panel.setHidesOnDeactivate(false);
        if let Some(view) = panel.contentView() {
            view.setWantsLayer(true);
        }
        Overlay {
            panel,
            scene: Scene::new(1.0),
            shown: false,
            animation: slint::Timer::default(),
        }
    }

    fn command(&mut self, command: Command, mtm: MainThreadMarker) {
        self.scene.apply(command);
        if !self.scene.visible() {
            self.animation.stop();
            self.panel.orderOut(None);
            self.shown = false;
            return;
        }
        if !self.shown {
            self.place(mtm);
        }
        self.draw();
        if !self.shown {
            self.panel.orderFrontRegardless();
            self.shown = true;
        }
        if !self.scene.animated() {
            self.animation.stop();
        } else if !self.animation.running() {
            self.animation.start(slint::TimerMode::Repeated, FRAME, || {
                OVERLAY.with_borrow_mut(|overlay| {
                    if let Some(overlay) = overlay {
                        overlay.scene.advance();
                        overlay.draw();
                    }
                });
            });
        }
    }

    /// Bottom centre of the primary screen, the one with the menu bar.
    fn place(&mut self, mtm: MainThreadMarker) {
        let Some(screen) = NSScreen::screens(mtm).firstObject() else {
            return;
        };
        self.scene.set_scale(screen.backingScaleFactor() as f32);
        let area = screen.frame();
        // The origin is at the bottom left.
        self.panel.setFrameOrigin(NSPoint::new(
            area.origin.x + (area.size.width - f64::from(WIDTH)) / 2.0,
            area.origin.y + f64::from(BOTTOM_MARGIN - INSET),
        ));
    }

    fn draw(&self) {
        let layer = self.panel.contentView().and_then(|view| view.layer());
        if let (Some(layer), Some(image)) = (layer, image(&self.scene)) {
            let image: &AnyObject = image.as_ref();
            unsafe { layer.setContents(Some(image)) };
        }
    }
}

fn image(scene: &Scene) -> Option<CFRetained<CGImage>> {
    let (width, height) = scene.size();
    let (width, height) = (width as usize, height as usize);
    let pixels = CFData::from_bytes(scene.pixels());
    let provider = CGDataProvider::with_cf_data(Some(&pixels))?;
    let colors = CGColorSpace::new_device_rgb()?;
    let format = CGBitmapInfo(
        CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0,
    );
    unsafe {
        CGImage::new(
            width,
            height,
            8,
            32,
            width * 4,
            Some(&colors),
            format,
            Some(&provider),
            null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
}
