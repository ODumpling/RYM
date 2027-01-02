//! Asks for the API key in a native password field, so that it never gets into a web page.

use anyhow::{Context, Result};
use block2::RcBlock;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertFirstButtonReturn, NSSecureTextField, NSWindow,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use tauri::WebviewWindow;

use crate::cloud::Api;

/// Call it on the main thread. `entered` gets what the user typed, unless they cancel.
pub fn ask(window: &WebviewWindow, api: &Api, entered: impl Fn(String) + 'static) -> Result<()> {
    let main = MainThreadMarker::new().context("not on the main thread")?;
    let window = window.ns_window()?;
    // Alive as long as `window`, and only used here.
    let window: &NSWindow = unsafe { &*window.cast() };

    let text = NSString::from_str;
    let size = NSSize::new(300.0, 24.0);
    let field = NSRect::new(NSPoint::ZERO, size);
    let field = NSSecureTextField::initWithFrame(NSSecureTextField::alloc(main), field);
    field.setPlaceholderString(Some(&text(api.placeholder)));
    field.setAccessibilityLabel(Some(&text("API key")));

    let alert = NSAlert::new(main);
    let Api {
        name,
        console,
        keys,
        ..
    } = api;
    alert.setMessageText(&text(&format!("Enter your {name} API key")));
    alert.setInformativeText(&text(&format!(
        "You can create one in {console}, at {keys}. RYM keeps it in the keychain of this Mac and \
         sends it only to {name}."
    )));
    alert.addButtonWithTitle(&text("Save"));
    alert.addButtonWithTitle(&text("Cancel"));
    alert.setAccessoryView(Some(&field));
    alert.layout();
    alert.window().setInitialFirstResponder(Some(&field));

    let answered = RcBlock::new(move |button| {
        let typed = field.stringValue().to_string();
        field.setStringValue(&text(""));
        if button == NSAlertFirstButtonReturn {
            entered(typed);
        }
    });
    alert.beginSheetModalForWindow_completionHandler(window, Some(&answered));
    Ok(())
}
