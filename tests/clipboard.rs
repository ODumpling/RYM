use anyhow::bail;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSData, NSString};
use rym::paste::paste_with;

type Contents = Vec<Vec<(String, Vec<u8>)>>;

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
fn the_target_reads_the_text_and_the_old_contents_come_back() {
    let pasteboard = NSPasteboard::pasteboardWithUniqueName();
    write(&pasteboard, &two_mixed_items());
    let before = read(&pasteboard);
    assert_eq!(before, two_mixed_items());

    let mut seen = None;
    let pasted = paste_with(&pasteboard, "hello \u{1f44b}", || {
        let types = pasteboard.types().unwrap();
        assert!(
            types
                .iter()
                .any(|kind| kind.to_string() == "org.nspasteboard.TransientType")
        );
        seen = text(&pasteboard);
        Ok(())
    })
    .unwrap()
    .unwrap();

    assert_eq!(seen.as_deref(), Some("hello \u{1f44b}"));
    assert!(pasted.read_at.is_some() && pasted.restored);
    assert_eq!(read(&pasteboard), before);
}

#[test]
fn something_copied_meanwhile_is_kept() {
    let pasteboard = NSPasteboard::pasteboardWithUniqueName();
    write(&pasteboard, &two_mixed_items());
    let copied = vec![vec![(
        "public.utf8-plain-text".to_owned(),
        b"copied by the user".to_vec(),
    )]];
    let pasted = paste_with(&pasteboard, "hello", || {
        assert_eq!(text(&pasteboard).as_deref(), Some("hello"));
        write(&pasteboard, &copied);
        Ok(())
    })
    .unwrap()
    .unwrap();
    assert!(!pasted.restored);
    assert_eq!(read(&pasteboard), copied);
}

#[test]
fn a_failed_or_unread_paste_still_restores() {
    let pasteboard = NSPasteboard::pasteboardWithUniqueName();
    write(&pasteboard, &two_mixed_items());

    assert!(paste_with(&pasteboard, "hello", || bail!("no keyboard")).is_err());
    assert_eq!(read(&pasteboard), two_mixed_items());

    let pasted = paste_with(&pasteboard, "hello", || Ok(()))
        .unwrap()
        .unwrap();
    assert!(pasted.read_at.is_none() && pasted.restored);
    assert_eq!(read(&pasteboard), two_mixed_items());
}

#[test]
fn an_empty_clipboard_ends_empty() {
    let pasteboard = NSPasteboard::pasteboardWithUniqueName();
    pasteboard.clearContents();
    paste_with(&pasteboard, "hello", || Ok(())).unwrap();
    assert_eq!(read(&pasteboard), Contents::new());
}

#[test]
fn empty_text_touches_nothing() {
    let pasteboard = NSPasteboard::pasteboardWithUniqueName();
    write(&pasteboard, &two_mixed_items());
    let count = pasteboard.changeCount();
    let pasted = paste_with(&pasteboard, "", || unreachable!()).unwrap();
    assert!(pasted.is_none());
    assert_eq!(pasteboard.changeCount(), count);
}
