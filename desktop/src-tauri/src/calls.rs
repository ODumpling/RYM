//! Records the calls in Teams and Slack by itself, if the user wants that.
//!
//! An app that uses the microphone and plays sound at the same time has a call. macOS says which apps
//! do, without a permission and without any sound.

use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use rym::meeting::{AudioUser, audio_users};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::meeting::{self, Meetings};
use crate::permissions::{self, Access, Permission};
use crate::store::Store;
use crate::{archive, place};

/// The name of the settings file, and of the event with the new [`View`] for every window.
const NAME: &str = "calls";

/// How often RYM looks.
const PACE: Duration = Duration::from_secs(1);
/// A call has both sounds for this long. A test of the devices or a notification is shorter.
const BEGIN: Duration = Duration::from_secs(3);
/// A call is over after this long with neither. It can lose both for a moment, such as with a new headset.
const END: Duration = Duration::from_secs(10);

/// The bundle identifiers of each app. Its helpers have longer ones, which begin the same.
const APPS: [&[&str]; 2] = [
    &["com.microsoft.teams2", "com.microsoft.teams"],
    &["com.tinyspeck.slackmacgap"],
];

pub struct Calls {
    store: Store,
    view: Mutex<View>,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    automatic: bool,
}

#[derive(Clone, Serialize)]
pub struct View {
    automatic: bool,
    /// Why the user could not turn it on.
    problem: Option<String>,
}

impl Calls {
    pub fn load(store: &Store) -> Self {
        let Saved { automatic } = store.load(NAME);
        Self {
            store: store.clone(),
            view: Mutex::new(View {
                automatic,
                problem: None,
            }),
        }
    }

    fn view(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap()
    }
}

/// What one app does with sound now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Use {
    input: bool,
    output: bool,
}

/// Each of [`APPS`], with all of its helpers together.
fn uses(users: &[AudioUser]) -> [Use; APPS.len()] {
    APPS.map(|bundles| {
        let is_part = |user: &&AudioUser| {
            bundles.iter().any(|bundle| {
                let rest = user.bundle.strip_prefix(bundle);
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
            })
        };
        let parts = users.iter().filter(is_part);
        parts.fold(Use::default(), |all, part| Use {
            input: all.input || part.input,
            output: all.output || part.output,
        })
    })
}

/// An app is its index in [`APPS`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Line {
    #[default]
    Quiet,
    /// The app has had both sounds since then.
    Opening { app: usize, since: Instant },
    /// The app last had a sound then.
    Call { app: usize, last: Instant },
}

impl Line {
    fn look(self, now: Instant, uses: &[Use]) -> Self {
        match self {
            Self::Call { app, .. } if uses[app].input || uses[app].output => {
                return Self::Call { app, last: now };
            }
            Self::Call { last, .. } if now - last < END => return self,
            _ => {}
        }
        let has_both = |app: &usize| uses[*app].input && uses[*app].output;
        match self {
            Self::Opening { app, since } if has_both(&app) => {
                if now - since < BEGIN {
                    self
                } else {
                    Self::Call { app, last: now }
                }
            }
            _ => (0..uses.len())
                .find(has_both)
                .map_or(Self::Quiet, |app| Self::Opening { app, since: now }),
        }
    }
}

/// Follows the calls for as long as the app runs. Call it after `archive::create`.
pub fn watch(app: &AppHandle) {
    let app = app.clone();
    thread::spawn(move || {
        let mut line = Line::default();
        // Each call starts at most one meeting, so that the user can stop it.
        let mut is_done = false;
        loop {
            let automatic = app.state::<Calls>().view().automatic;
            let recorded = app.state::<Meetings>().follows_call();
            // A meeting that began with a call also ends with it if the user has turned this off since.
            line = if automatic || recorded {
                line.look(Instant::now(), &uses(&audio_users()))
            } else {
                Line::Quiet
            };
            if !matches!(line, Line::Call { .. }) {
                is_done = false;
                if recorded {
                    meeting::stop(&app);
                }
            } else if automatic && !is_done {
                is_done = meeting::start_for_call(&app);
            }
            thread::sleep(PACE);
        }
    });
}

#[tauri::command]
pub fn calls(calls: State<Calls>) -> View {
    calls.view().clone()
}

/// Asks for all that a meeting needs before it is on, because nobody wants to answer that in a call.
#[tauri::command(async)]
pub fn record_calls(app: AppHandle, automatic: bool) {
    let problem = if automatic {
        match prepare(&app) {
            Ok(true) => None,
            Ok(false) => return,
            Err(problem) => Some(problem),
        }
    } else {
        None
    };
    let calls = app.state::<Calls>();
    let automatic = automatic && problem.is_none();
    if let Err(error) = calls.store.save(NAME, &Saved { automatic }) {
        eprintln!("{error:#}");
    }
    let view = View { automatic, problem };
    *calls.view() = view.clone();
    let _ = app.emit(NAME, view);
}

/// Returns false if the user does not want it after all.
fn prepare(app: &AppHandle) -> Result<bool, String> {
    if !archive::explain(app, place::MEETING_SETTINGS, "Record Calls") {
        return Ok(false);
    }
    let wanted = [Permission::Microphone, Permission::SystemAudio];
    let [microphone, _] =
        permissions::request_all(app, wanted).map_err(|error| format!("{error:#}"))?;
    if microphone != Access::Allowed {
        return Err(
            "RYM is not allowed to use the microphone. Allow it under Permissions, then try again."
                .into(),
        );
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTHING: Use = Use {
        input: false,
        output: false,
    };
    const SPEAKS: Use = Use {
        input: true,
        output: false,
    };
    const PLAYS: Use = Use {
        input: false,
        output: true,
    };
    const BOTH: Use = Use {
        input: true,
        output: true,
    };

    /// Looks once a second, and returns for each second whether there is a call.
    fn follow(seconds: &[[Use; 2]]) -> Vec<bool> {
        let start = Instant::now();
        let mut line = Line::default();
        let looks = seconds.iter().zip(0..).map(|(uses, second)| {
            line = line.look(start + Duration::from_secs(second), uses);
            matches!(line, Line::Call { .. })
        });
        looks.collect()
    }

    #[test]
    fn the_helpers_of_an_app_count_as_the_app() {
        let user = |bundle: &str, input, output| AudioUser {
            bundle: bundle.into(),
            input,
            output,
        };
        let teams = [
            user("com.microsoft.teams2.modulehost", true, false),
            user("com.microsoft.teams2", false, true),
        ];
        assert_eq!(uses(&teams), [BOTH, NOTHING]);
        let slack = [user("com.tinyspeck.slackmacgap.helper", true, true)];
        assert_eq!(uses(&slack), [NOTHING, BOTH]);
        let others = [
            user("com.google.Chrome.helper", true, true),
            user("com.microsoft.teamsters", true, true),
        ];
        assert_eq!(uses(&others), [NOTHING, NOTHING]);
    }

    #[test]
    fn a_call_begins_once_both_sounds_lasted() {
        for uses in [[BOTH, NOTHING], [NOTHING, BOTH]] {
            assert_eq!(follow(&[uses; 5]), [false, false, false, true, true]);
        }
    }

    #[test]
    fn a_voice_message_a_ringtone_and_a_short_test_are_no_calls() {
        for uses in [[SPEAKS, NOTHING], [PLAYS, NOTHING], [SPEAKS, PLAYS]] {
            assert_eq!(follow(&[uses; 20]), [false; 20]);
        }
        let test = [[BOTH, NOTHING], [BOTH, NOTHING], [SPEAKS, NOTHING]].repeat(5);
        assert!(!follow(&test).contains(&true));
    }

    #[test]
    fn a_call_goes_on_while_muted_and_through_a_short_gap() {
        let mut seconds = vec![[BOTH, NOTHING]; 4];
        seconds.extend([[PLAYS, NOTHING]; 30]);
        seconds.extend([[NOTHING, NOTHING]; 9]);
        seconds.push([BOTH, NOTHING]);
        seconds.extend([[NOTHING, NOTHING]; 10]);
        let calls = follow(&seconds);
        assert!(calls[3..calls.len() - 1].iter().all(|call| *call));
        assert_eq!(calls.last(), Some(&false));
    }

    #[test]
    fn a_call_in_the_other_app_is_another_call() {
        let mut seconds = vec![[BOTH, NOTHING]; 4];
        seconds.extend([[NOTHING, BOTH]; 20]);
        let calls = follow(&seconds);
        let breaks = calls[3..].iter().filter(|call| !**call).count();
        assert_eq!((breaks, calls.last()), (3, Some(&true)));
    }
}
