//! A floating window that never takes the keyboard.

use std::cell::{Cell, RefCell};

use anyhow::{Context, Result};
use dispatch2::MainThreadBound;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibilityAnnouncementKey, NSAccessibilityAnnouncementRequestedNotification,
    NSAccessibilityPostNotificationWithUserInfo, NSApplication, NSAutoresizingMaskOptions,
    NSBackingStoreType, NSColor, NSEvent, NSFloatingWindowLevel, NSPanel, NSScreen,
    NSStatusWindowLevel, NSView, NSWindowAnimationBehavior, NSWindowCollectionBehavior,
    NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSPoint, NSPointInRect, NSRect, NSSize, NSString};
use tauri::utils::config::{BackgroundThrottlingPolicy, Color};
use tauri::{AppHandle, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::platform::{Mouse, Place};

/// Between a panel in the corner and the Dock or the edges of the screen.
const CORNER_MARGIN: f64 = 12.0;
/// Of a panel in the corner.
const CORNER_RADIUS: f64 = 14.0;

/// Use it on the main thread.
pub struct Panel(MainThreadBound<Inner>);

/// macOS lets a click pass without activating the app only if the window was made as a
/// non-activating panel, which Tauri cannot do. A panel without a title bar never becomes key.
struct Inner {
    panel: Retained<NSPanel>,
    place: Place,
    /// How far the user moved it.
    moved: Cell<NSPoint>,
    /// Where the panel appears next, and stays until the next call to `aim`.
    screen: RefCell<Option<Retained<NSScreen>>>,
}

impl Panel {
    /// A hidden panel with this page, in a window with this label.
    pub fn new(
        app: &AppHandle,
        label: &str,
        page: &str,
        title: &str,
        place: Place,
    ) -> Result<Self> {
        let main = MainThreadMarker::new().context("not on the main thread")?;
        let window = WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()))
            .visible(false)
            .focused(false)
            .accept_first_mouse(true)
            .background_color(Color(0, 0, 0, 0))
            // macOS suspends a page that nobody has seen for some minutes.
            .background_throttling(BackgroundThrottlingPolicy::Disabled)
            .build()?;
        let inner = Inner::adopt(&window, title, place, main)?;
        Ok(Self(MainThreadBound::new(inner, main)))
    }

    fn inner(&self) -> &Inner {
        let main = MainThreadMarker::new().expect("a panel changes on the main thread");
        self.0.get(main)
    }

    /// Picks the screen that has the keyboard.
    pub fn aim(&self) {
        let inner = self.inner();
        inner
            .screen
            .replace(NSScreen::mainScreen(inner.panel.mtm()));
    }

    /// How wide a panel on that screen can be.
    pub fn room(&self) -> f64 {
        let screen = self.inner().screen.borrow();
        screen
            .as_ref()
            .map_or(0.0, |screen| screen.visibleFrame().size.width)
    }

    /// With `clickable`, the mouse reaches the page and not the app below it.
    pub fn show(&self, width: f64, height: f64, clickable: bool) {
        self.inner().show(width, height, clickable);
    }

    /// Follows the mouse, right and down. It stays there the next time.
    pub fn shift(&self, right: f64, down: f64) {
        self.inner().shift(right, down);
    }

    /// The mouse reaches the app below it again.
    pub fn let_clicks_through(&self) {
        self.inner().panel.setIgnoresMouseEvents(true);
    }

    pub fn hide(&self) {
        self.inner().panel.orderOut(None);
    }

    pub fn mouse(&self) -> Mouse {
        let mouse = NSEvent::mouseLocation();
        Mouse {
            at: Some((mouse.x, mouse.y)),
            is_on_panel: NSPointInRect(mouse, self.inner().panel.frame()),
        }
    }
}

impl Inner {
    /// Moves the web page of the hidden `window` into a panel.
    fn adopt(
        window: &WebviewWindow,
        title: &str,
        place: Place,
        main: MainThreadMarker,
    ) -> Result<Self> {
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(main),
            NSRect::ZERO,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setTitle(&NSString::from_str(title));
        panel.setLevel(match place {
            Place::Bottom => NSStatusWindowLevel,
            Place::Corner => NSFloatingWindowLevel,
        });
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
        match place {
            Place::Bottom => panel.setHasShadow(false),
            Place::Corner => {
                let layer = content.layer().context("the panel has no layer")?;
                layer.setCornerRadius(CORNER_RADIUS);
                layer.setMasksToBounds(true);
            }
        }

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
            place,
            moved: Cell::new(NSPoint::ZERO),
            screen: RefCell::default(),
        })
    }

    fn show(&self, width: f64, height: f64, clickable: bool) {
        let screen = self.screen.borrow();
        let Some(screen) = &*screen else { return };
        let NSRect { origin, size } = screen.visibleFrame();
        let (x, y) = match self.place {
            Place::Bottom => (origin.x + (size.width - width) / 2.0, origin.y),
            Place::Corner => (
                origin.x + size.width - width - CORNER_MARGIN,
                origin.y + CORNER_MARGIN,
            ),
        };
        let moved = self.moved.get();
        let origin = NSPoint::new((x + moved.x).round(), (y + moved.y).round());
        let frame = NSRect::new(origin, NSSize::new(width, height));
        self.panel.setIgnoresMouseEvents(!clickable);
        self.panel.setFrame_display(frame, true);
        self.panel.orderFrontRegardless();
        self.panel.invalidateShadow();
    }

    fn shift(&self, right: f64, down: f64) {
        let moved = self.moved.get();
        self.moved
            .set(NSPoint::new(moved.x + right, moved.y - down));
        let origin = self.panel.frame().origin;
        self.panel
            .setFrameOrigin(NSPoint::new(origin.x + right, origin.y - down));
    }
}

pub fn voice_over() -> bool {
    NSWorkspace::sharedWorkspace().isVoiceOverEnabled()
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
