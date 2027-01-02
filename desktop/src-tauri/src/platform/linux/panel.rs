//! A floating window that never takes the keyboard.

use std::cell::Cell;
use std::ffi::{CString, c_char, c_int};
use std::rc::Rc;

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

use crate::platform::Place;

/// Between a panel at the bottom and the edge of the screen, or a bar there.
const MARGIN: i32 = 24;
/// The same for a panel in the corner.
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

const LAYER_TOP: c_int = 2;
const LAYER_OVERLAY: c_int = 3;
const RIGHT: c_int = 1;
const BOTTOM: c_int = 3;
const NO_KEYBOARD: c_int = 0;

/// Use it on the main thread.
pub struct Panel(ThreadGuard<Inner>);

struct Inner {
    window: gtk::Window,
    /// Whether the desktop lets the panel choose its place.
    layered: bool,
    place: Place,
    /// How far the user moved it, right and down.
    moved: Cell<(f64, f64)>,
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

    /// With `clickable`, the mouse reaches the page and not the app below it.
    pub fn show(&self, width: f64, height: f64, clickable: bool) {
        let Inner { window, .. } = self.inner();
        let (width, height) = (width.ceil() as i32, height.ceil() as i32);
        window.set_size_request(width, height);
        window.resize(width, height);
        let nowhere = Region::create();
        window.input_shape_combine_region((!clickable).then_some(&nowhere));
        self.put();
        window.show();
    }

    /// Follows the mouse, right and down. It stays there the next time.
    pub fn shift(&self, right: f64, down: f64) {
        let moved = &self.inner().moved;
        moved.set((moved.get().0 + right, moved.get().1 + down));
        self.put();
    }

    fn put(&self) {
        let inner = self.inner();
        if !inner.layered || inner.place == Place::Bottom {
            return;
        }
        let (right, down) = inner.moved.get();
        inner.margin(RIGHT, CORNER_MARGIN - right.round() as i32);
        inner.margin(BOTTOM, CORNER_MARGIN - down.round() as i32);
    }

    pub fn hide(&self) {
        self.inner().window.hide();
        self.inner().mouse.set(None);
    }

    /// Where the mouse is, if it is on the panel.
    pub fn mouse(&self) -> Option<(f64, f64)> {
        self.inner().mouse.get()
    }
}

impl Inner {
    /// Moves the web page of the hidden `window` into a new one, because Tauri has made that one a usual
    /// window already.
    fn adopt(old: &WebviewWindow, title: &str, place: Place) -> Result<Self> {
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title(title);
        window.set_decorated(false);
        window.set_resizable(false);
        window.set_accept_focus(false);
        window.set_app_paintable(true);
        let screen = gtk::prelude::WidgetExt::screen(&window);
        window.set_visual(screen.and_then(|screen| screen.rgba_visual()).as_ref());
        // SAFETY: GTK runs, or there would be no window.
        let layered = unsafe { gtk_layer_is_supported() } != 0;
        let inner = Self {
            window,
            layered,
            place,
            moved: Cell::default(),
            mouse: Rc::default(),
        };
        if layered {
            inner.layer(title)?;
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
        let (layer, edges) = match self.place {
            // Without the left or the right edge, it is in the middle.
            Place::Bottom => (LAYER_OVERLAY, &[BOTTOM][..]),
            Place::Corner => (LAYER_TOP, &[BOTTOM, RIGHT][..]),
        };
        // SAFETY: the window is alive and not shown yet, and the name is copied.
        unsafe {
            gtk_layer_init_for_window(window);
            gtk_layer_set_namespace(window, name.as_ptr());
            gtk_layer_set_layer(window, layer);
            gtk_layer_set_keyboard_mode(window, NO_KEYBOARD);
            for edge in edges {
                gtk_layer_set_anchor(window, *edge, 1);
            }
        }
        if self.place == Place::Bottom {
            self.margin(BOTTOM, MARGIN);
        }
        Ok(())
    }

    fn margin(&self, edge: c_int, margin: i32) {
        // SAFETY: the window is alive, and a layer.
        unsafe { gtk_layer_set_margin(self.pointer(), edge, margin) };
    }

    fn pointer(&self) -> *mut ffi::GtkWindow {
        self.window.to_glib_none().0
    }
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
