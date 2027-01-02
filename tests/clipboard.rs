#![cfg(target_os = "macos")]

use std::process;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::time::Duration;

use anyhow::bail;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSData, NSString};
use rym::audio::{Clip, Recording, Source};
use rym::context::Unavailable;
use rym::engine::{Engine, Event};
use rym::paste::{Delivery, Snapshot};

type Contents = Vec<Vec<(String, Vec<u8>)>>;

/// `pasteboardWithUniqueName` makes the name from the clock, so two tests that start at once can get the
/// same one.
fn new_pasteboard() -> Retained<NSPasteboard> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let name = format!("rym-test-{}-{count}", process::id());
    NSPasteboard::pasteboardWithName(&NSString::from_str(&name))
}

fn write(pasteboard: &NSPasteboard, contents: &Contents) {
    let items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = contents
        .iter()
        .map(|types| {
            let item = NSPasteboardItem::new();
            for (kind, data) in types {
                assert!(item.setData_forType(&NSData::with_bytes(data), &NSString::from_str(kind)));
            }
            ProtocolObject::from_retained(item)
        })
        .collect();
    pasteboard.clearContents();
    assert!(pasteboard.writeObjects(&NSArray::from_retained_slice(&items)));
}

fn read(pasteboard: &NSPasteboard) -> Contents {
    let items = pasteboard.pasteboardItems().unwrap();
    items
        .iter()
        .map(|item| {
            let types = item.types();
            types
                .iter()
                .map(|kind| (kind.to_string(), item.dataForType(&kind).unwrap().to_vec()))
                .collect()
        })
        .collect()
}

fn text(pasteboard: &NSPasteboard) -> Option<String> {
    let string = pasteboard.stringForType(unsafe { NSPasteboardTypeString })?;
    Some(string.to_string())
}

fn two_mixed_items() -> Contents {
    let entry = |kind: &str, data: &[u8]| (kind.to_owned(), data.to_vec());
    vec![
        vec![
            entry("public.utf8-plain-text", "caf\u{e9}".as_bytes()),
            entry("public.html", b"<b>caf&eacute;</b>"),
            entry("com.example.rym-test", &[0, 255, 1, 254]),
        ],
        vec![entry("public.png", b"\x89PNG\r\n\x1a\n\0\0")],
    ]
}

#[test]
fn the_text_is_lent_until_it_is_received() {
    let pasteboard = new_pasteboard();
    write(&pasteboard, &two_mixed_items());
    let before = read(&pasteboard);
    assert_eq!(before, two_mixed_items());

    let mut polls = 0;
    let send_paste = || {
        let types = pasteboard.types().unwrap();
        assert!(
            types
                .iter()
                .any(|kind| kind.to_string() == "org.nspasteboard.TransientType")
        );
        Ok(())
    };
    let received = || {
        polls += 1;
        assert_eq!(text(&pasteboard).as_deref(), Some("hello \u{1f44b}"));
        polls == 3
    };
    let delivery = Snapshot::take(&pasteboard)
        .unwrap()
        .lend("hello \u{1f44b}", send_paste, received)
        .unwrap();

    assert_eq!(delivery, Delivery::Confirmed);
    assert_eq!(read(&pasteboard), before);
}

fn copied_by_the_user() -> Contents {
    vec![vec![(
        "public.utf8-plain-text".to_owned(),
        b"copied by the user".to_vec(),
    )]]
}

#[test]
fn something_copied_meanwhile_is_kept() {
    let pasteboard = new_pasteboard();
    write(&pasteboard, &two_mixed_items());
    let send_paste = || {
        write(&pasteboard, &copied_by_the_user());
        Ok(())
    };
    Snapshot::take(&pasteboard)
        .unwrap()
        .lend("hello", send_paste, || true)
        .unwrap();
    assert_eq!(read(&pasteboard), copied_by_the_user());
}

#[test]
fn something_copied_just_before_is_kept() {
    let pasteboard = new_pasteboard();
    write(&pasteboard, &two_mixed_items());
    let snapshot = Snapshot::take(&pasteboard).unwrap();
    write(&pasteboard, &copied_by_the_user());
    assert!(
        snapshot
            .lend("hello", || unreachable!(), || unreachable!())
            .is_err()
    );
    assert_eq!(read(&pasteboard), copied_by_the_user());
}

#[test]
fn a_failed_paste_still_restores() {
    let pasteboard = new_pasteboard();
    write(&pasteboard, &two_mixed_items());
    let lend = |send_paste: fn() -> anyhow::Result<()>, received: fn() -> bool| {
        let delivery = Snapshot::take(&pasteboard)
            .unwrap()
            .lend("hello", send_paste, received);
        assert_eq!(read(&pasteboard), two_mixed_items());
        delivery
    };
    assert!(lend(|| bail!("no keyboard"), || true).is_err());
    assert!(lend(|| Ok(()), || panic!("no answer")).is_err());
    assert_eq!(lend(|| Ok(()), || false).unwrap(), Delivery::Unconfirmed);
}

#[test]
fn an_empty_clipboard_ends_empty() {
    let pasteboard = new_pasteboard();
    pasteboard.clearContents();
    Snapshot::take(&pasteboard)
        .unwrap()
        .lend("hello", || Ok(()), || true)
        .unwrap();
    assert_eq!(read(&pasteboard), Contents::new());
}

struct Silence;

impl Source for Silence {
    fn open(&mut self) -> anyhow::Result<Box<dyn Recording>> {
        Ok(Box::new(Silence))
    }
}

impl Recording for Silence {
    fn finish(self: Box<Self>) -> anyhow::Result<Clip> {
        Clip::from_interleaved(&[0.0], 1, Clip::RATE)
    }
}

/// Shuts an engine down while its paste is in progress, waits as a quitting host does, and returns
/// what is left on the clipboard.
fn quit_during_paste(meanwhile: impl FnOnce(&NSPasteboard)) -> Contents {
    let pasteboard = new_pasteboard();
    write(&pasteboard, &two_mixed_items());
    let name = pasteboard.name().to_string();
    let (sent_tx, sent) = channel();
    let aim = move || {
        let (name, sent) = (name.clone(), sent_tx.clone());
        move |text: &str| {
            let pasteboard = NSPasteboard::pasteboardWithName(&NSString::from_str(&name));
            Snapshot::take(&pasteboard)?.lend(text, || Ok(sent.send(())?), || false)
        }
    };
    let (engine, events) = Engine::new(Box::new(Silence), |_| Ok("hello".to_owned()), aim);
    engine.start();
    engine.stop();
    sent.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(text(&pasteboard).as_deref(), Some("hello"));
    engine.shutdown();
    meanwhile(&pasteboard);
    let last = events.iter().last();
    assert!(matches!(last, Some(Event::Delivered { .. })), "{last:?}");
    read(&pasteboard)
}

#[test]
fn quitting_during_a_paste_restores_the_clipboard() {
    assert_eq!(quit_during_paste(|_| {}), two_mixed_items());
}

#[test]
fn quitting_during_a_paste_keeps_something_newer() {
    let left = quit_during_paste(|pasteboard| write(pasteboard, &copied_by_the_user()));
    assert_eq!(left, copied_by_the_user());
}

#[test]
fn only_a_text_that_is_not_private_can_be_context() {
    let pasteboard = new_pasteboard();
    let entry = |kind: &str| (kind.to_owned(), b"text".to_vec());
    let plain = "public.utf8-plain-text";
    for (types, expected) in [
        (vec![], Err(Unavailable::Empty)),
        (vec![plain], Ok("text")),
        (vec!["public.png"], Err(Unavailable::NotText)),
        (vec![plain, "public.file-url"], Err(Unavailable::NotText)),
        (
            vec![plain, "org.nspasteboard.ConcealedType"],
            Err(Unavailable::Protected),
        ),
        (
            vec![plain, "org.nspasteboard.TransientType"],
            Err(Unavailable::Protected),
        ),
    ] {
        let items = if types.is_empty() {
            vec![]
        } else {
            vec![types.iter().map(|kind| entry(kind)).collect()]
        };
        write(&pasteboard, &items);
        assert_eq!(
            rym::paste::text(&pasteboard).as_deref(),
            expected.as_deref(),
            "{types:?}"
        );
    }
}
