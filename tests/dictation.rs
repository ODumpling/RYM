//! Whole takes, from a recording to an app, with the default model. Nothing here needs a desktop:
//! the clipboard is a private one, and the app is a function that reads it.
#![cfg(target_os = "macos")]

use std::path::Path;
use std::sync::mpsc::channel;
use std::time::Duration;

use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;
use rym::audio::{Clip, Recording, Source};
use rym::engine::{Engine, Event};
use rym::paste::Snapshot;
use rym::transcribe::{Transcriber, default_model};

/// Hears these clips, one after the other.
struct Clips(std::vec::IntoIter<Clip>);

impl Source for Clips {
    fn open(&mut self) -> anyhow::Result<Box<dyn Recording>> {
        self.0.next().unwrap().open()
    }
}

fn text(pasteboard: &NSPasteboard) -> String {
    let text = pasteboard.stringForType(unsafe { NSPasteboardTypeString });
    text.unwrap().to_string()
}

#[test]
fn only_a_finished_take_with_speech_inserts_its_text_and_does_so_once() {
    let wav = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/meeting.wav");
    let speech = || Clip::from_wav(&wav).unwrap();
    let silence = Clip::from_interleaved(&[0.0; 2 * Clip::RATE as usize], 1, Clip::RATE).unwrap();
    let clips = Clips(vec![speech(), silence, speech(), speech()].into_iter());

    let clipboard = NSPasteboard::pasteboardWithUniqueName();
    clipboard.clearContents();
    let kind = unsafe { NSPasteboardTypeString };
    assert!(clipboard.setString_forType(&NSString::from_str("keep me"), kind));
    let name = clipboard.name().to_string();
    let (pasted_tx, pasted) = channel();
    let aim = move || {
        let (name, pasted) = (name.clone(), pasted_tx.clone());
        move |text_: &str| {
            let clipboard = NSPasteboard::pasteboardWithName(&NSString::from_str(&name));
            let paste = || Ok(pasted.send(text(&clipboard))?);
            Snapshot::take(&clipboard)?.lend(text_, paste, || true)
        }
    };
    let mut transcriber = Transcriber::load(&default_model().unwrap()).unwrap();
    let (engine, events) = Engine::new(
        Box::new(clips),
        move |clip| transcriber.transcribe(clip),
        aim,
    );

    engine.start();
    engine.cancel();
    engine.start();
    engine.stop();
    // Back to back: the second starts while the first is transcribed.
    for _ in 0..2 {
        engine.start();
        engine.stop();
    }
    let mut outcomes = Vec::new();
    while outcomes.len() < 4 {
        // A busy machine needs more than a minute for a take. Only a real hang reaches this.
        match events.recv_timeout(Duration::from_secs(600)).unwrap() {
            Event::Cancelled { take } => outcomes.push((take.0, "cancelled")),
            Event::NoSpeech { take } => outcomes.push((take.0, "no speech")),
            Event::Delivered { take, .. } => outcomes.push((take.0, "delivered")),
            Event::Failed { error, .. } => panic!("{error:#}"),
            _ => {}
        }
    }
    drop(engine);
    assert_eq!(events.iter().count(), 0);
    outcomes.sort();
    assert_eq!(
        outcomes,
        [
            (1, "cancelled"),
            (2, "no speech"),
            (3, "delivered"),
            (4, "delivered")
        ]
    );
    let expected = include_str!("fixtures/meeting.txt").trim_end();
    assert_eq!(pasted.iter().collect::<Vec<_>>(), [expected, expected]);
    assert_eq!(text(&clipboard), "keep me");
}
