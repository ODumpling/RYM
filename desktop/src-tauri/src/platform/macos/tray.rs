//! The menu bar item, as far as Tauri leaves something to do.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use tauri::tray::TrayIcon;

/// Call it on the main thread.
pub fn finish_tray(icon: &TrayIcon) -> tauri::Result<()> {
    let opener = icon.clone();
    icon.with_inner_tray_icon(move |inner| {
        let main = MainThreadMarker::new()?;
        let button = inner.ns_status_item()?.button(main)?;
        let opener = MenuOpener::new(main, opener);
        unsafe {
            button.setTarget(Some(&opener));
            button.setAction(Some(sel!(open:)));
        }
        // The button does not retain its target, and both last as long as the app.
        std::mem::forget(opener);
        Some(())
    })
    .map(drop)
}

define_class!(
    /// Opens the menu for VoiceOver and other accessibility presses. Tauri opens it only for a
    /// mouse, whose clicks do not reach the button.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TrayIcon]
    struct MenuOpener;

    impl MenuOpener {
        #[unsafe(method(open:))]
        fn open(&self, _: Option<&AnyObject>) {
            let _ = self.ivars().show_menu();
        }
    }
);

impl MenuOpener {
    fn new(main: MainThreadMarker, icon: TrayIcon) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(icon);
        unsafe { msg_send![super(this), init] }
    }
}
