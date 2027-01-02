//! A floating window that never takes the keyboard.

use std::cell::Cell;
use std::ffi::{CString, c_char, c_int};
use std::rc::Rc;
use std::time::Duration;

use anyhow::Result;
use gtk::cairo::Region;
use gtk::glib::subclass::SignalId;
use gtk::glib::thread_guard::ThreadGuard;
use gtk::glib::translate::ToGlibPtr;
use gtk::glib::{self, Propagation};
use gtk::prelude::*;
use gtk::{ffi, gdk};
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::{AppHandle, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::platform::{Mouse, Place};

const CORNER_MARGIN: i32 = 12;

// The protocol of Wayland for what belongs to the desktop, such as bars. A usual window could not choose
// its place there, nor leave the keyboard to another app.
#[link(name = "gtk-layer-shell")]
unsafe extern "C" {
    fn gtk_layer_is_supported() -> c_int;
    fn gtk_layer_init_for_window(window: *mut ffi::GtkWindow);
    fn gtk_layer_set_namespace(window: *mut ffi::GtkWindow, name: *const c_char);
    fn gtk_layer_set_layer(window: *mut ffi::GtkWindow, layer: c_int);
    fn gtk_layer_set_anchor(window: *mut ffi::GtkWindow, edge: c_int, anchored: c_int);
    fn gtk_layer_set_margin(window: *mut ffi::GtkWindow, edge: c_int, margin: c_int);
    fn gtk_layer_set_keyboard_mode(window: *mut ffi::GtkWindow, mode: c_int);
}

const LAYER_OVERLAY: c_int = 3;
const RIGHT: c_int = 1;
const BOTTOM: c_int = 3;
const NO_KEYBOARD: c_int = 0;

/// Use it on the main thread.
pub struct Panel(ThreadGuard<Rc<Inner>>);

struct Inner {
    window: gtk::Window,
    /// Whether the desktop lets the panel choose its place.
    layered: bool,
    place: Place,
    /// How far the user moved it, right and down.
    moved: Cell<(f64, f64)>,
    is_wanted: Cell<bool>,
    /// Where the mouse is, if it is on the panel.
    mouse: Rc<Cell<Option<(f64, f64)>>>,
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
        let window = WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()))
            .visible(false)
            .focused(false)
            .transparent(true)
            .background_throttling(BackgroundThrottlingPolicy::Disabled)
            .build()?;
        Ok(Self(ThreadGuard::new(Inner::adopt(&window, title, place)?)))
    }

    fn inner(&self) -> &Inner {
        self.0.get_ref()
    }

    /// The desktop picks the screen that is in use each time that the panel appears.
    pub fn aim(&self) {}

    /// How wide a panel can be. The widest screen counts, because nobody knows yet which one it will be on.
    /// What is too wide for another one is cut off at both sides alike.
    pub fn room(&self) -> f64 {
        let display = self.inner().window.display();
        let screens = (0..display.n_monitors()).filter_map(|screen| display.monitor(screen));
        let widest = screens.map(|screen| screen.workarea().width()).max();
        f64::from(widest.unwrap_or(0))
    }

    /// With `clickable`, the mouse reaches the page and not the app below it.
    pub fn show(&self, width: f64, height: f64, clickable: bool) {
        let Inner { window, .. } = self.inner();
        let (width, height) = (width.ceil() as i32, height.ceil() as i32);
        window.set_size_request(width, height);
        window.resize(width, height);
        self.inner().take_clicks(clickable);
        self.inner().put();
        self.inner().is_wanted.set(true);
        window.show();
    }

    /// Follows the mouse, right and down. It stays there the next time.
    pub fn shift(&self, right: f64, down: f64) {
        self.inner().shift(right, down);
    }

    /// The mouse reaches the app below it again.
    pub fn let_clicks_through(&self) {
        self.inner().take_clicks(false);
    }

    pub fn hide(&self) {
        self.inner().is_wanted.set(false);
        self.inner().window.hide();
        self.inner().mouse.set(None);
    }

    pub fn mouse(&self) -> Mouse {
        let at = self.inner().mouse.get();
        Mouse {
            at,
            is_on_panel: at.is_some(),
        }
    }
}

impl Inner {
    /// Moves the web page of the hidden `window` into a new one, because Tauri has made that one a usual
    /// window already.
    fn adopt(old: &WebviewWindow, title: &str, place: Place) -> Result<Rc<Self>> {
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title(title);
        window.set_decorated(false);
        window.set_accept_focus(false);
        window.set_app_paintable(true);
        let screen = gtk::prelude::WidgetExt::screen(&window);
        window.set_visual(screen.and_then(|screen| screen.rgba_visual()).as_ref());
        // SAFETY: GTK runs, or there would be no window.
        let layered = unsafe { gtk_layer_is_supported() } != 0;
        let inner = Rc::new(Self {
            window,
            layered,
            place,
            moved: Cell::default(),
            is_wanted: Cell::default(),
            mouse: Rc::default(),
        });
        if layered {
            inner.layer(title)?;
            inner.follow_screens();
        } else {
            inner.window.set_keep_above(true);
            inner
                .window
                .set_type_hint(gdk::WindowTypeHint::Notification);
        }

        let page = old.default_vbox()?;
        old.gtk_window()?.remove(&page);
        inner.window.add(&page);
        page.show_all();
        let mouse = ThreadGuard::new(inner.mouse.clone());
        // It runs on this thread, which the signature does not say.
        old.with_webview(move |webview| {
            let mouse = mouse.into_inner();
            let page = webview.inner();
            page.add_events(
                gdk::EventMask::POINTER_MOTION_MASK | gdk::EventMask::LEAVE_NOTIFY_MASK,
            );
            let on_it = mouse.clone();
            page.connect_motion_notify_event(move |_, event| {
                on_it.set(Some(event.root()));
                Propagation::Proceed
            });
            page.connect_leave_notify_event(move |_, _| {
                mouse.set(None);
                Propagation::Proceed
            });
        })?;
        Ok(inner)
    }

    fn layer(&self, title: &str) -> Result<()> {
        let name = CString::new(title)?;
        let window = self.pointer();
        let edges = match self.place {
            // Without the left or the right edge, it is in the middle.
            Place::Bottom => &[BOTTOM][..],
            Place::Corner => &[BOTTOM, RIGHT][..],
        };
        // SAFETY: the window is alive and not shown yet, and the name is copied.
        unsafe {
            gtk_layer_init_for_window(window);
            gtk_layer_set_namespace(window, name.as_ptr());
            gtk_layer_set_layer(window, LAYER_OVERLAY);
            gtk_layer_set_keyboard_mode(window, NO_KEYBOARD);
            for edge in edges {
                gtk_layer_set_anchor(window, *edge, 1);
            }
        }
        Ok(())
    }

    fn follow_screens(self: &Rc<Self>) {
        let inner = self.clone();
        // The desktop closes a panel whose screen is gone. Before version 0.10, gtk-layer-shell then
        // destroys the window, unless this stops it.
        self.window.connect_delete_event(move |window, _| {
            window.hide();
            let inner = inner.clone();
            // Not at once, because there can be no other screen for a moment.
            glib::timeout_add_local_once(Duration::from_secs(1), move || {
                if inner.is_wanted.get() {
                    inner.window.show();
                }
            });
            Propagation::Stop
        });
        let inner = self.clone();
        let screens = gtk::prelude::WidgetExt::screen(&self.window);
        // Where the user moved it can be outside another screen.
        screens.inspect(|screens| {
            screens.connect_monitors_changed(move |_| {
                inner.moved.take();
                inner.put();
            });
        });
    }

    fn shift(&self, right: f64, down: f64) {
        let Some(screen) = self.screen() else {
            return;
        };
        let (width, height) = self.window.size();
        let most = |screen: i32, panel: i32| f64::from((screen - panel - CORNER_MARGIN).max(0));
        let (moved_right, moved_down) = self.moved.get();
        let margin = f64::from(CORNER_MARGIN);
        self.moved.set((
            (moved_right + right).clamp(-most(screen.width(), width), margin),
            (moved_down + down).clamp(-most(screen.height(), height), margin),
        ));
        self.put();
    }

    /// The one that the panel is on.
    fn screen(&self) -> Option<gdk::Rectangle> {
        let window = self.window.window()?;
        let screen = window.display().monitor_at_window(&window)?;
        Some(screen.geometry())
    }

    fn put(&self) {
        if !self.layered || self.place == Place::Bottom {
            return;
        }
        let (right, down) = self.moved.get();
        self.margin(RIGHT, CORNER_MARGIN - right.round() as i32);
        self.margin(BOTTOM, CORNER_MARGIN - down.round() as i32);
    }

    fn take_clicks(&self, clickable: bool) {
        let nowhere = Region::create();
        let region = (!clickable).then_some(&nowhere);
        self.window.input_shape_combine_region(region);
    }

    fn margin(&self, edge: c_int, margin: i32) {
        // SAFETY: the window is alive, and a layer.
        unsafe { gtk_layer_set_margin(self.pointer(), edge, margin) };
    }

    fn pointer(&self) -> *mut ffi::GtkWindow {
        self.window.to_glib_none().0
    }
}

/// Linux does not say whether a screen reader runs.
pub fn voice_over() -> bool {
    false
}

/// Asks a screen reader to say `text`, also while another app is in front. Call it on the main thread.
pub fn announce(text: &str) {
    const SIGNAL: &str = "announcement";
    let windows = gtk::Window::list_toplevels().into_iter();
    let Some(about) = windows.filter_map(|window| window.accessible()).next() else {
        return;
    };
    // ATK has it since 2.46.
    if SignalId::lookup(SIGNAL, about.type_()).is_some() {
        about.emit_by_name::<()>(SIGNAL, &[&glib::GString::from(text)]);
    }
}
