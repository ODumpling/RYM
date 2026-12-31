//! Shows the words of a take while it records, if the user wants that.
//!
//! The text is only for the overlay and goes with the recording. What RYM pastes and saves comes from
//! the complete clip. That one, an unload and a new model wait for at most one pass of the model here.

use std::cell::Cell;
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use rym::audio::{Clip, Sound};
use rym::engine::{Event, TakeId};
use rym::live::{Live, Segment};
use rym::transcribe::{Reading, Transcriber};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::dictation;
use crate::model::Model;
use crate::overlay;
use crate::store::Store;

/// The name of the settings file, and of the event with the new [`View`] for every window.
const NAME: &str = "preview";

/// The least time between two readings.
const PACE: Duration = Duration::from_millis(500);
/// A pass can hold up the final text this long, so a slower model gets no preview.
const TOO_SLOW: Duration = Duration::from_secs(1);
/// The overlay has no room for more characters of the stable text.
const ROOM: usize = 300;

pub struct Preview {
    store: Store,
    view: Mutex<View>,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    enabled: bool,
    /// The speech model is too slow on this Mac.
    too_slow: bool,
}

impl Preview {
    pub fn load(store: &Store) -> Self {
        let Saved { enabled } = store.load(NAME);
        Self {
            store: store.clone(),
            view: Mutex::new(View {
                enabled,
                too_slow: false,
            }),
        }
    }

    fn view(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap()
    }
}

#[tauri::command]
pub fn preview(preview: State<Preview>) -> View {
    *preview.view()
}

#[tauri::command]
pub fn enable_preview(app: AppHandle, enabled: bool) {
    let preview = app.state::<Preview>();
    if let Err(error) = preview.store.save(NAME, &Saved { enabled }) {
        eprintln!("{error:#}");
    }
    preview.view().enabled = enabled;
    publish(&app);
    let app = app.clone();
    thread::spawn(move || {
        app.state::<Model>().adjust(|transcriber| {
            if enabled {
                prepare(&app, transcriber);
            } else {
                transcriber.release_live();
            }
        });
    });
}

/// Finds out whether a model is fast enough, before a take needs it.
pub fn prepare(app: &AppHandle, transcriber: &mut Transcriber) {
    let preview = app.state::<Preview>();
    if !preview.view().enabled {
        return;
    }
    let too_slow = match transcriber.prepare_live() {
        Ok(pass) => {
            dictation::log(format_args!(
                "preview, a pass takes {} ms",
                pass.as_millis()
            ));
            pass > TOO_SLOW
        }
        Err(error) => {
            eprintln!("{error:#}");
            true
        }
    };
    preview.view().too_slow = too_slow;
    publish(app);
}

fn publish(app: &AppHandle) {
    let view = *app.state::<Preview>().view();
    let _ = app.emit(NAME, view);
}

fn is_on(app: &AppHandle) -> bool {
    let View { enabled, too_slow } = *app.state::<Preview>().view();
    enabled && !too_slow
}

/// Call it with each event of the engine.
pub fn on(app: &AppHandle, event: &Event) {
    let Event::Recording { take, sound, .. } = event else {
        return;
    };
    if !is_on(app) {
        return;
    }
    let (app, take, sound) = (app.clone(), *take, sound.clone());
    thread::spawn(move || {
        if let Err(error) = follow(&app, take, &sound)
            && !sound.has_ended()
        {
            eprintln!("no preview: {error:#}");
            // Old words would look like all that RYM hears.
            overlay::preview(&app, take, "", String::new());
        }
    });
}

/// Reads the take until it ends. A slow model gives fewer updates: the audio waits in the take, where
/// it is anyway, and the next reading has all of it.
fn follow(app: &AppHandle, take: TakeId, sound: &Sound) -> Result<()> {
    let read = |samples: &[f32]| loop {
        let gave_way = Cell::new(false);
        let text = app.state::<Model>().preview(|transcriber, wanted| {
            // It can change during a take. This comes after `release_live`, which must stay in effect.
            ensure!(is_on(app), "it is off, or the new speech model is too slow");
            transcriber.read(samples, Reading::Provisional, &|| {
                gave_way.set(gave_way.get() || wanted());
                gave_way.get() || sound.has_ended()
            })
        });
        // An unloaded model stays so until a take needs it, and a new one goes on with the window.
        let text = text.context("the speech model is unloaded")?;
        if !gave_way.get() || sound.has_ended() {
            return text;
        }
    };
    let mut listener = sound.listen()?;
    let mut live = Live::default();
    let mut heard = 0;
    let mut stable = String::new();
    while !sound.has_ended() {
        let started = Instant::now();
        while let Some(new) = listener.hear()? {
            let at = Duration::from_secs_f64(heard as f64 / f64::from(Clip::RATE));
            let update = live.feed(at, &new, read)?;
            heard += new.len();
            append(&mut stable, &update.stable);
            // Less than what it returns at once, so there is no more.
            if new.len() < Clip::RATE as usize / 2 {
                break;
            }
        }
        let mut provisional = String::new();
        let segments = live.provisional(read)?;
        append(&mut provisional, segments);
        let start = stable.char_indices().rev().nth(ROOM);
        stable.drain(..start.map_or(0, |(start, _)| start));
        overlay::preview(app, take, &stable, provisional);
        // The model rests most of the time, so that the end of the take rarely finds it busy.
        thread::sleep((2 * started.elapsed()).clamp(PACE, 4 * PACE));
    }
    Ok(())
}

fn append(text: &mut String, segments: &[Segment]) {
    for segment in segments {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&segment.text);
    }
}
