//! Asks for the API key in a password field of GTK, so that it never gets into a web page.

use std::cell::RefCell;

use anyhow::Result;
use gtk::prelude::*;
use gtk::{
    ButtonsType, DialogFlags, Entry, InputPurpose, MessageDialog, MessageType, ResponseType,
};
use tauri::WebviewWindow;

/// Call it on the main thread. `entered` gets what the user typed, unless they cancel.
pub fn ask(window: &WebviewWindow, entered: impl Fn(String) + 'static) -> Result<()> {
    let dialog = MessageDialog::new(
        Some(&window.gtk_window()?),
        DialogFlags::MODAL | DialogFlags::DESTROY_WITH_PARENT,
        MessageType::Question,
        ButtonsType::None,
        "Enter your Anthropic API key",
    );
    dialog.set_secondary_text(Some(
        "You can create one in the Claude Console, at platform.claude.com. RYM keeps it in the \
         keyring of this computer and sends it only to Anthropic.",
    ));
    dialog.add_button("Cancel", ResponseType::Cancel);
    dialog.add_button("Save", ResponseType::Accept);
    dialog.set_default_response(ResponseType::Accept);

    let field = Entry::new();
    field.set_visibility(false);
    field.set_input_purpose(InputPurpose::Password);
    field.set_placeholder_text(Some("sk-ant-…"));
    field.set_activates_default(true);
    if let Some(field) = field.accessible() {
        field.set_name("API key");
    }
    dialog.content_area().add(&field);
    let entered = RefCell::new(Some(entered));
    dialog.connect_response(move |dialog, response| {
        let typed = field.text().to_string();
        field.set_text("");
        dialog.close();
        if let (ResponseType::Accept, Some(entered)) = (response, entered.take()) {
            entered(typed);
        }
    });
    dialog.show_all();
    Ok(())
}
