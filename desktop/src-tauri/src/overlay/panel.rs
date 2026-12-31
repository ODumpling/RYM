//! A floating window that never takes the keyboard.

use std::cell::RefCell;

use anyhow::{Context, Result};
use dispatch2::MainThreadBound;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibilityAnnouncementKey, NSAccessibilityAnnouncementRequestedNotification,
    NSAccessibilityPostNotificationWithUserInfo, NSApplication, NSAutoresizingMaskOptions,
    NSBackingStoreType, NSColor, NSEvent, NSPanel, NSScreen, NSStatusWindowLevel, NSView,
    NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSDictionary, NSPoint, NSPointInRect, NSRect, NSSize, NSString};
use tauri::WebviewWindow;

/// Between the panel and the Dock or the edge of the screen.
const MARGIN: f64 = 24.0;
const CORNER_RADIUS: f64 = 14.0;

/// macOS lets a click pass without activating the app only if the window was made as a
/// non-activating panel, which Tauri cannot do. A panel without a title bar never becomes key.
pub struct Panel {
    panel: Retained<NSPanel>,
    /// Where the panel appears next, and stays until the next call to `aim`.
    screen: RefCell<Option<Retained<NSScreen>>>,
}

impl Panel {
    /// Moves the web page of the hidden `window` into a panel.
    pub fn adopt(window: &WebviewWindow, main: MainThreadMarker) -> Result<Self> {
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(main),
            NSRect::ZERO,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setTitle(&NSString::from_str("RYM"));
        panel.setLevel(NSStatusWindowLevel);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        panel.setHidesOnDeactivate(false);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));

        let content = panel.contentView().context("the panel has no content")?;
        content.setWantsLayer(true);
        let layer = content.layer().context("the panel has no layer")?;
        layer.setCornerRadius(CORNER_RADIUS);
        layer.setMasksToBounds(true);

        let content = MainThreadBound::new(content, main);
        window.with_webview(move |webview| {
            let main = MainThreadMarker::new().expect("Tauri runs this on the main thread");
            let content = content.get(main);
            let page: &NSView = unsafe { &*webview.inner().cast() };
            page.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            page.setFrame(content.bounds());
            content.addSubview(page);
        })?;
        Ok(Self {
            panel,
            screen: RefCell::default(),
        })
    }

    /// Picks the screen that has the keyboard.
    pub fn aim(&self) {
        self.screen.replace(NSScreen::mainScreen(self.panel.mtm()));
    }

    /// With `clickable`, the mouse reaches the page and not the app below it.
    pub fn show(&self, width: f64, height: f64, clickable: bool) {
        let screen = self.screen.borrow();
        let Some(screen) = &*screen else { return };
        let area = screen.visibleFrame();
        let x = area.origin.x + (area.size.width - width) / 2.0;
        let origin = NSPoint::new(x.round(), area.origin.y + MARGIN);
        let frame = NSRect::new(origin, NSSize::new(width, height));
        self.panel.setIgnoresMouseEvents(!clickable);
        self.panel.setFrame_display(frame, true);
        self.panel.orderFrontRegardless();
        self.panel.invalidateShadow();
    }

    pub fn hide(&self) {
        self.panel.orderOut(None);
    }

    pub fn has_mouse(&self) -> bool {
        NSPointInRect(mouse(), self.panel.frame())
    }
}

pub fn mouse() -> NSPoint {
    NSEvent::mouseLocation()
}

/// Asks VoiceOver to say `text`, also while another app is in front.
pub fn announce(text: &str) {
    let text = NSString::from_str(text);
    let details = NSDictionary::from_slices(
        &[unsafe { NSAccessibilityAnnouncementKey }],
        &[&*text as &AnyObject],
    );
    let main = MainThreadMarker::new().expect("AppKit needs the main thread");
    unsafe {
        NSAccessibilityPostNotificationWithUserInfo(
            &NSApplication::sharedApplication(main),
            NSAccessibilityAnnouncementRequestedNotification,
            Some(&details),
        );
    }
}
