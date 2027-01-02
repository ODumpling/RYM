//! Shows the words of a take while it records, if the user wants that.
//!
//! The text is only for the overlay and goes with the recording. What RYM pastes and saves comes from
//! the complete clip. That one, an unload and a new model wait for at most one pass of the model here.

use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use rym::audio::{Clip, Sound};
use rym::engine::{Event, TakeId};
use rym::live::{Live, Segment};
use rym::transcribe::Reading;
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
/// If the shortest pass takes longer, the preview would lag behind the voice, and the final text could
/// have to wait for it.
const TOO_SLOW: Duration = Duration::from_millis(500);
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
    /// Whether the speech model is too slow on this Mac. `None` until it was measured.
    too_slow: Option<bool>,
}

impl Preview {
    pub fn load(store: &Store) -> Self {
        let Saved { enabled } = store.load(NAME);
        Self {
            store: store.clone(),
            view: Mutex::new(View {
                enabled,
                too_slow: None,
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
    if enabled {
        return prepare(&app);
    }
    thread::spawn(move || {
        app.state::<Model>().adjust(|transcriber| {
            // The user can have changed their mind again.
            if !is_enabled(&app) {
                transcriber.release_live();
            }
        });
    });
}

/// Ends the preview until `prepare` has tried out the new model. Call it while nobody uses a model.
pub fn forget_speed(app: &AppHandle) {
    app.state::<Preview>().view().too_slow = None;
}

/// Finds out in a worker whether the loaded model is fast enough. Gives way to a take.
pub fn prepare(app: &AppHandle) {
    if !is_enabled(app) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        app.state::<Model>()
            .preview(&|| !is_enabled(&app), |transcriber, stop| {
                let pass = transcriber.prepare_live(stop);
                if stop() {
                    return;
                }
                let too_slow = match pass {
                    Ok(pass) => {
                        let ms = pass.as_millis();
                        dictation::log(format_args!("preview, a pass takes {ms} ms"));
                        pass > TOO_SLOW
                    }
                    Err(error) => {
                        eprintln!("{error:#}");
                        true
                    }
                };
                app.state::<Preview>().view().too_slow = Some(too_slow);
            });
        publish(&app);
    });
}

fn publish(app: &AppHandle) {
    let view = *app.state::<Preview>().view();
    let _ = app.emit(NAME, view);
}

pub fn is_enabled(app: &AppHandle) -> bool {
    app.state::<Preview>().view().enabled
}

/// It can change during a take.
fn check(app: &AppHandle) -> Result<()> {
    let View { enabled, too_slow } = *app.state::<Preview>().view();
    ensure!(enabled, "it is off");
    ensure!(
        too_slow == Some(false),
        "the speech model is too slow, or new"
    );
    let is_loaded = app.state::<Model>().is_loaded();
    ensure!(is_loaded, "no speech model is loaded");
    Ok(())
}

/// Call it with each event of the engine.
pub fn on(app: &AppHandle, event: &Event) {
    let Event::Recording { take, sound, .. } = event else {
        return;
    };
    if check(app).is_err() {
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
    let read = |samples: &[f32]| {
        let ended = || sound.has_ended();
        let model = app.state::<Model>();
        let text = model.preview(&ended, |transcriber, stop| {
            // Not after `release_live`, which must stay in effect.
            check(app)?;
            transcriber.read(samples, Reading::Provisional, stop)
        });
        text.context("the take has ended, or the speech model is unloaded")?
    };
    let mut listener = sound.listen()?;
    let mut live = Live::default();
    let mut heard = 0;
    let mut stable = String::new();
    while !sound.has_ended() {
        check(app)?;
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
