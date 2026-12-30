use std::cell::Cell;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use core_foundation::runloop::{CFRunLoop, CFRunLoopRunResult, kCFRunLoopDefaultMode};
use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation, KeyCode};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_app_kit::{
    NSPasteboard, NSPasteboardItem, NSPasteboardItemDataProvider, NSPasteboardType,
    NSPasteboardTypeString, NSPasteboardWriting,
};
use objc2_foundation::{NSArray, NSData, NSString, ns_string};

use crate::run_loop;

const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// A clipboard manager may read first, so leave time for the target app to read too.
const READ_GRACE: Duration = Duration::from_millis(250);

unsafe extern "C" {
    fn CGRequestPostEventAccess() -> bool;
}

#[derive(Debug)]
pub struct Pasted {
    /// When an app first read the text, or `None` if none did in time.
    pub read_at: Option<Instant>,
    /// False when someone else changed the clipboard first and theirs was kept.
    pub restored: bool,
}

/// Pastes into the focused app. Call it on the main thread, where AppKit asks for the text.
/// Returns `None` for empty text.
pub fn paste(text: &str) -> Result<Option<Pasted>> {
    ensure_access()?;
    paste_with(&NSPasteboard::generalPasteboard(), text, press_command_v)
}

/// Pastes from any other thread and waits for the result. The host must be running the main
/// thread's run loop.
pub fn paste_on_main_thread(text: &str) -> Result<Pasted> {
    let (tx, rx) = channel();
    let text = text.to_owned();
    run_loop::perform(&CFRunLoop::get_main(), move || {
        let _ = tx.send(paste(&text));
    });
    rx.recv()
        .context("the main thread stopped before the paste")??
        .context("no text to paste")
}

pub fn ensure_access() -> Result<()> {
    if !unsafe { CGRequestPostEventAccess() } {
        bail!(
            "cannot send the paste shortcut; allow the app that launched rym in \
             System Settings > Privacy & Security > Accessibility, then restart it"
        );
    }
    Ok(())
}

pub fn paste_with(
    pasteboard: &NSPasteboard,
    text: &str,
    send_paste: impl FnOnce() -> Result<()>,
) -> Result<Option<Pasted>> {
    if text.is_empty() {
        return Ok(None);
    }
    autoreleasepool(|_| {
        let snapshot = Snapshot::take(pasteboard);
        let provider = TextProvider::new(text);
        let ours = pasteboard.clearContents();
        let sent = offer(pasteboard, &provider).and_then(|()| send_paste());
        if sent.is_ok() {
            pump_until(READ_TIMEOUT, || provider.ivars().read_at.get().is_some());
            if provider.ivars().read_at.get().is_some() {
                pump_until(READ_GRACE, || false);
            }
        }
        let restored = pasteboard.changeCount() == ours;
        if restored {
            snapshot.restore(pasteboard)?;
        }
        sent?;
        Ok(Some(Pasted {
            read_at: provider.ivars().read_at.get(),
            restored,
        }))
    })
}

struct Snapshot(Vec<Vec<(Retained<NSPasteboardType>, Retained<NSData>)>>);

impl Snapshot {
    fn take(pasteboard: &NSPasteboard) -> Self {
        let items = pasteboard.pasteboardItems().into_iter().flatten();
        Self(
            items
                .map(|item| {
                    let types = item.types().into_iter();
                    types
                        .filter_map(|kind| item.dataForType(&kind).map(|data| (kind, data)))
                        .collect()
                })
                .collect(),
        )
    }

    fn restore(&self, pasteboard: &NSPasteboard) -> Result<()> {
        let items: Vec<_> = self
            .0
            .iter()
            .map(|contents| {
                let item = NSPasteboardItem::new();
                for (kind, data) in contents {
                    item.setData_forType(data, kind);
                }
                item
            })
            .collect();
        pasteboard.clearContents();
        write(pasteboard, items)
    }
}

fn offer(pasteboard: &NSPasteboard, provider: &TextProvider) -> Result<()> {
    let item = NSPasteboardItem::new();
    let string = NSArray::from_slice(&[unsafe { NSPasteboardTypeString }]);
    item.setDataProvider_forTypes(ProtocolObject::from_ref(provider), &string);
    item.setData_forType(&NSData::new(), ns_string!("org.nspasteboard.TransientType"));
    write(pasteboard, vec![item])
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

fn pump_until(limit: Duration, done: impl Fn() -> bool) {
    let deadline = Instant::now() + limit;
    let slice = Duration::from_millis(5);
    while !done() && Instant::now() < deadline {
        let ran = CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, slice, true);
        if matches!(ran, CFRunLoopRunResult::Finished) {
            std::thread::sleep(slice);
        }
    }
}

fn press_command_v() -> Result<()> {
    let source = CGEventSource::new(CGEventSourceStateID::Private)
        .map_err(|()| anyhow!("cannot create a keyboard event source"))?;
    let events = [true, false].map(|down| {
        CGEvent::new_keyboard_event(source.clone(), KeyCode::ANSI_V, down)
            .map_err(|()| anyhow!("cannot create the paste shortcut"))
    });
    for event in events {
        let event = event?;
        event.set_flags(CGEventFlags::CGEventFlagCommand);
        event.post(CGEventTapLocation::Session);
    }
    Ok(())
}

struct Offer {
    text: Retained<NSString>,
    read_at: Cell<Option<Instant>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = Offer]
    struct TextProvider;

    unsafe impl NSObjectProtocol for TextProvider {}

    unsafe impl NSPasteboardItemDataProvider for TextProvider {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn provide(
            &self,
            _: Option<&NSPasteboard>,
            item: &NSPasteboardItem,
            kind: &NSPasteboardType,
        ) {
            item.setString_forType(&self.ivars().text, kind);
            self.ivars().read_at.set(Some(Instant::now()));
        }
    }
);

impl TextProvider {
    fn new(text: &str) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Offer {
            text: NSString::from_str(text),
            read_at: Cell::new(None),
        });
        unsafe { msg_send![super(this), init] }
    }
}
