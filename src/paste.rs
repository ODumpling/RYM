use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use core_graphics::event::{CGEvent, CGEventFlags, CGKeyCode};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting};
use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary};
use objc2_foundation::{NSArray, NSData, NSString, ns_string};

use crate::context::Unavailable;
use crate::engine::caught;
use crate::target::Target;
use crate::{keyboard, run_loop};

/// How long an app has to read the text before the old clipboard returns.
const LOAN: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(10);

/// What happened to a text. Unless it is `Confirmed`, offer the text to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// The text is in the intended field.
    Confirmed,
    /// The paste shortcut was sent, but the field does not show the text. It may still have
    /// arrived, so pasting again could duplicate it.
    Unconfirmed,
    /// Nothing was sent.
    Skipped(Skipped),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skipped {
    FocusChanged,
    SecureField,
    /// The formatted text comes from only the start of the selection, and would replace all of it.
    SelectionTruncated,
}

impl fmt::Display for Delivery {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Confirmed => "pasted",
            Self::Unconfirmed => "sent the paste, but cannot confirm that it arrived",
            Self::Skipped(Skipped::FocusChanged) => "not pasted: the focus changed",
            Self::Skipped(Skipped::SecureField) => "not pasted: this is a password field",
            Self::Skipped(Skipped::SelectionTruncated) => {
                "not pasted: the selected text is too long"
            }
        })
    }
}

/// Picks the focused field as the destination. The result pastes there, and blocks its thread for
/// up to `LOAN`. Off the main thread, it needs the main run loop for a moment before it starts.
pub fn aim() -> impl FnOnce(&str) -> Result<Delivery> + Send {
    let target = Target::current();
    move |text| autoreleasepool(|_| deliver(text, target))
}

fn deliver(text: &str, target: Option<Target>) -> Result<Delivery> {
    ensure!(!text.is_empty(), "no text to paste");
    ensure_access()?;
    let key = run_loop::on_main_thread(keyboard::paste_key)?;
    let _loan = clipboard();
    let pasteboard = NSPasteboard::generalPasteboard();
    let snapshot = Snapshot::take(&pasteboard)?;
    let Some(target) = target else {
        return Ok(Delivery::Skipped(Skipped::FocusChanged));
    };
    let cursor = match target.check(Target::current) {
        Ok(cursor) => cursor,
        Err(reason) => return Ok(Delivery::Skipped(reason)),
    };
    let received = || cursor.as_ref().is_some_and(|cursor| cursor.received(text));
    snapshot.lend(text, || press_command(key, target.app), received)
}

pub fn ensure_access() -> Result<()> {
    let prompt = unsafe { kAXTrustedCheckOptionPrompt };
    let options = CFDictionary::from_slices(&[prompt], &[CFBoolean::new(true)]);
    if !unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) } {
        bail!(
            "cannot send the paste shortcut; allow the app that launched rym in \
             System Settings > Privacy & Security > Accessibility, then restart it"
        );
    }
    Ok(())
}

/// The contents of a clipboard, to put back after a paste.
pub struct Snapshot<'a> {
    pasteboard: &'a NSPasteboard,
    version: isize,
    items: Vec<Retained<NSPasteboardItem>>,
}

impl<'a> Snapshot<'a> {
    pub fn take(pasteboard: &'a NSPasteboard) -> Result<Self> {
        let version = pasteboard.changeCount();
        let copies = pasteboard
            .pasteboardItems()
            .context("cannot read the clipboard")?
            .into_iter()
            .map(|item| {
                let copy = NSPasteboardItem::new();
                for kind in item.types() {
                    if let Some(data) = item.dataForType(&kind) {
                        copy.setData_forType(&data, &kind);
                    }
                }
                copy
            });
        let items = copies.collect();
        Ok(Self {
            pasteboard,
            version,
            items,
        })
    }

    /// Holds `text` on the clipboard until `received`, or for `LOAN`. Then puts the old contents
    /// back, unless something newer was copied.
    pub fn lend(
        self,
        text: &str,
        send_paste: impl FnOnce() -> Result<()>,
        mut received: impl FnMut() -> bool,
    ) -> Result<Delivery> {
        let offer = offer(text);
        ensure!(
            self.pasteboard.changeCount() == self.version,
            "the clipboard changed just before the paste"
        );
        let ours = self.pasteboard.clearContents();
        let delivery = caught(|| {
            write(self.pasteboard, vec![offer])?;
            ensure!(
                self.pasteboard.changeCount() == ours,
                "the clipboard changed just before the paste"
            );
            send_paste()?;
            let deadline = Instant::now() + LOAN;
            while Instant::now() < deadline {
                if received() {
                    return Ok(Delivery::Confirmed);
                }
                thread::sleep(POLL);
            }
            Ok(Delivery::Unconfirmed)
        });
        if self.pasteboard.changeCount() == ours {
            self.pasteboard.clearContents();
            write(self.pasteboard, self.items).context("cannot restore the clipboard")?;
        }
        delivery
    }
}

/// Held while the clipboard has a text of ours, so that no other take reads that as the user's.
fn clipboard() -> MutexGuard<'static, ()> {
    static LOAN: Mutex<()> = Mutex::new(());
    LOAN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The text that the user copied last.
pub(crate) fn copied_text() -> Result<String, Unavailable> {
    let _no_loan = clipboard();
    autoreleasepool(|_| text(&NSPasteboard::generalPasteboard()))
}

/// The text on a clipboard, unless its app marked it as private, as password managers do.
pub fn text(pasteboard: &NSPasteboard) -> Result<String, Unavailable> {
    let version = pasteboard.changeCount();
    let items = pasteboard.pasteboardItems().ok_or(Unavailable::NoAnswer)?;
    let has = |kind| items.iter().any(|item| item.types().containsObject(kind));
    if has(ns_string!("org.nspasteboard.ConcealedType"))
        || has(ns_string!("org.nspasteboard.TransientType"))
    {
        return Err(Unavailable::Protected);
    }
    // Finder adds the names of the files as text.
    if has(ns_string!("public.file-url")) {
        return Err(Unavailable::NotText);
    }
    let text = pasteboard.stringForType(unsafe { NSPasteboardTypeString });
    // Then the checks were about something else, and the text can be private.
    if pasteboard.changeCount() != version {
        return Err(Unavailable::NoAnswer);
    }
    match text {
        Some(text) => Ok(text.to_string()),
        None if items.is_empty() => Err(Unavailable::Empty),
        None => Err(Unavailable::NotText),
    }
}

/// Puts `text` on the clipboard for the user.
pub fn copy(text: &str) -> Result<()> {
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    let kind = unsafe { NSPasteboardTypeString };
    ensure!(
        pasteboard.setString_forType(&NSString::from_str(text), kind),
        "cannot write to the clipboard"
    );
    Ok(())
}

fn offer(text: &str) -> Retained<NSPasteboardItem> {
    let item = NSPasteboardItem::new();
    item.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
    item.setData_forType(&NSData::new(), ns_string!("org.nspasteboard.TransientType"));
    item
}

fn write(pasteboard: &NSPasteboard, items: Vec<Retained<NSPasteboardItem>>) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    let items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = items
        .into_iter()
        .map(ProtocolObject::from_retained)
        .collect();
    ensure!(
        pasteboard.writeObjects(&NSArray::from_retained_slice(&items)),
        "cannot write to the clipboard"
    );
    Ok(())
}

fn press_command(key: CGKeyCode, app: i32) -> Result<()> {
    let source = CGEventSource::new(CGEventSourceStateID::Private)
        .map_err(|()| anyhow!("cannot create a keyboard event source"))?;
    let events = [true, false].map(|down| {
        CGEvent::new_keyboard_event(source.clone(), key, down)
            .map_err(|()| anyhow!("cannot create the paste shortcut"))
    });
    for event in events {
        let event = event?;
        event.set_flags(CGEventFlags::CGEventFlagCommand);
        event.post_to_pid(app);
    }
    Ok(())
}
