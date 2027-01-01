//! Lets an agent read the parts of a meeting that the user approved, see docs/sharing.md.
//!
//! Neither the switch nor the shares are saved, so RYM always starts with sharing off. Titles and
//! texts never go to a log or an error, so the types that hold them have no `Debug`.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::thread;

use anyhow::Result;
use rym::archive::MeetingId;
use rym_mcp::{Active, Broker, Kind};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::dictation;

/// The event with the new [`View`] for every window.
const NAME: &str = "sharing";

const REMOVE: &str = "claude mcp remove --scope user rym";

pub struct Sharing {
    data_dir: PathBuf,
    /// Held for as long as shares begin or end, which can take half a second. The main thread waits
    /// for it only to quit, so nobody may wait for the main thread meanwhile.
    session: Mutex<Session>,
    /// What the windows and the menu bar show. Nobody holds it for long.
    view: Mutex<View>,
}

#[derive(Default)]
enum Session {
    #[default]
    Off,
    On(Broker),
    /// The app is exiting, so nothing may start.
    Quitting,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    enabled: bool,
    problem: Option<String>,
    /// The oldest first.
    shares: Vec<Share>,
    /// The commands that connect Claude Code, and disconnect it.
    add: String,
    remove: &'static str,
}

#[derive(Clone, Serialize)]
struct Share {
    id: String,
    title: String,
    /// Milliseconds since 1970.
    meeting: MeetingId,
    kind: Kind,
    /// Seconds since the start of the meeting.
    start: u64,
    end: u64,
}

impl Sharing {
    /// `app` is the program of the app, which has `rym-mcp` next to it.
    pub fn new(data_dir: PathBuf, app: &Path) -> Self {
        let program = app.with_file_name("rym-mcp");
        Self {
            data_dir,
            session: Mutex::default(),
            view: Mutex::new(View {
                enabled: false,
                problem: None,
                shares: Vec::new(),
                add: format!(
                    "claude mcp add --scope user rym -- {}",
                    quoted(&program.to_string_lossy())
                ),
                remove: REMOVE,
            }),
        }
    }

    fn view(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap()
    }

    /// How many shares a client can read now.
    pub fn count(&self) -> usize {
        self.view().shares.len()
    }

    /// Runs what begins or ends shares, and notes what is left. Not for the main thread.
    fn change<T>(&self, change: impl FnOnce(&mut Session) -> T) -> T {
        let mut session = self.session.lock().unwrap();
        let result = change(&mut session);
        let active = match &*session {
            Session::On(broker) => Some(broker.active()),
            Session::Off | Session::Quitting => None,
        };
        let mut view = self.view();
        view.enabled = active.is_some();
        view.shares = active.into_iter().flatten().map(Share::of).collect();
        result
    }

    fn enable(&self, enabled: bool) {
        self.change(|session| {
            let problem = match (&*session, enabled) {
                (Session::Off, true) => match Broker::start(&self.data_dir) {
                    Ok(broker) => {
                        *session = Session::On(broker);
                        None
                    }
                    Err(error) => Some(format!("RYM could not turn on sharing: {error}.")),
                },
                (Session::On(_), false) => {
                    *session = Session::Off;
                    None
                }
                _ => return,
            };
            self.view().problem = problem;
        });
    }

    fn stop(&self, id: &str) {
        self.change(|session| {
            if let Session::On(broker) = session {
                broker.revoke(id);
            }
        });
    }

    fn stop_all(&self) {
        self.change(|session| {
            if let Session::On(broker) = session {
                broker.revoke_all();
            }
        });
    }

    /// Ends all shares of a meeting, then runs `delete`. No share can begin until that is done.
    fn delete<T>(&self, meeting: MeetingId, delete: impl FnOnce() -> T) -> T {
        self.change(|session| {
            if let Session::On(broker) = session {
                broker.meeting_deleted(&meeting.0.to_string());
            }
            delete()
        })
    }

    /// Ends everything before the app exits.
    pub fn release(&self) {
        *self.session.lock().unwrap() = Session::Quitting;
    }
}

impl Share {
    fn of(active: Active) -> Self {
        let meeting = active.meeting.parse();
        Self {
            id: active.id,
            title: active.title,
            meeting: MeetingId(meeting.expect("RYM shares a meeting under its own id")),
            kind: active.kind,
            start: active.start.as_secs(),
            end: active.end.as_secs(),
        }
    }
}

/// As one word for a shell.
fn quoted(path: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-+@%:,".contains(c);
    if path.chars().all(is_plain) {
        path.into()
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

/// Deletes a meeting with `delete`, after its shares. Not for the main thread.
pub fn delete_meeting(
    app: &AppHandle,
    meeting: MeetingId,
    delete: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let deleted = app.state::<Sharing>().delete(meeting, delete);
    publish(app);
    deleted
}

/// Ends all shares, without a wait for that.
pub fn stop_all(app: &AppHandle) {
    let app = app.clone();
    thread::spawn(move || {
        app.state::<Sharing>().stop_all();
        publish(&app);
    });
}

/// Shows the shares at the time the main thread gets to it, so the last change always wins.
fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let view = handle.state::<Sharing>().view().clone();
        let _ = handle.emit(NAME, view);
    });
    // The menu bar shows them too.
    dictation::publish(app);
}

#[tauri::command]
pub fn sharing(sharing: State<Sharing>) -> View {
    sharing.view().clone()
}

// These can wait for a client, so they do not run on the main thread.

#[tauri::command(async)]
pub fn enable_sharing(app: AppHandle, enabled: bool) {
    app.state::<Sharing>().enable(enabled);
    publish(&app);
}

#[tauri::command(async)]
pub fn stop_share(app: AppHandle, id: String) {
    app.state::<Sharing>().stop(&id);
    publish(&app);
}

#[tauri::command]
pub fn stop_all_shares(app: AppHandle) {
    stop_all(&app);
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    use rym_mcp::{Material, Passage};

    use super::*;

    const MEETING: MeetingId = MeetingId(1_798_700_000_000);
    const OTHER: MeetingId = MeetingId(1_798_700_000_001);

    /// With a data folder of its own. The temporary folder of macOS is too long for a socket.
    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Self {
            let dir = PathBuf::from(format!("/tmp/rym-sharing-{}-{name}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn sharing(&self) -> Sharing {
            Sharing::new(
                self.0.clone(),
                Path::new("/Applications/RYM.app/rym-desktop"),
            )
        }

        /// What `rym-mcp` gets, or nothing if nobody listens.
        fn ask(&self, request: &str) -> Option<String> {
            let mut stream = UnixStream::connect(self.0.join("mcp/socket")).ok()?;
            writeln!(stream, "{request}").ok()?;
            let mut answer = String::new();
            BufReader::new(stream).read_line(&mut answer).ok()?;
            Some(answer)
        }

        fn read(&self, id: &str) -> Option<String> {
            self.ask(&format!("{{\"read\":\"{id}\"}}"))
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn share(sharing: &Sharing, meeting: MeetingId) -> String {
        let passage = |start, end| Passage {
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
            text: "Hello.".into(),
        };
        let material = Material {
            meeting: meeting.0.to_string(),
            title: "Budget".into(),
            kind: Kind::Transcript,
            passages: vec![passage(12_300, 15_000), passage(60_000, 184_900)],
        };
        sharing.change(|session| match session {
            Session::On(broker) => broker.share(material).unwrap(),
            _ => panic!("sharing is off"),
        })
    }

    fn ids(sharing: &Sharing) -> Vec<String> {
        let shares = &sharing.view().shares;
        shares.iter().map(|share| share.id.clone()).collect()
    }

    #[test]
    fn nobody_listens_until_the_user_turns_sharing_on() {
        let home = Home::new("on");
        let sharing = home.sharing();
        assert!(!sharing.view().enabled && home.ask("\"list\"").is_none());
        sharing.enable(true);
        assert!(sharing.view().enabled && home.ask("\"list\"").is_some());
        assert_eq!(sharing.count(), 0);

        let id = share(&sharing, MEETING);
        let view = sharing.view().clone();
        let shown = &view.shares[0];
        assert_eq!((shown.start, shown.end, shown.meeting), (12, 184, MEETING));
        assert!(home.read(&id).unwrap().contains("Hello."));
        // Turned on once more, it keeps what is shared.
        sharing.enable(true);
        assert_eq!(ids(&sharing), std::slice::from_ref(&id));

        sharing.enable(false);
        assert!(!sharing.view().enabled && home.read(&id).is_none());
        assert_eq!(sharing.count(), 0);
        sharing.enable(true);
        assert!(!home.read(&id).unwrap().contains("Hello."));
    }

    #[test]
    fn stops_one_share_or_all() {
        let home = Home::new("stop");
        let sharing = home.sharing();
        sharing.enable(true);
        let [one, two, three] = [MEETING, MEETING, OTHER].map(|it| share(&sharing, it));
        sharing.stop(&two);
        assert_eq!(ids(&sharing), [one.clone(), three]);
        assert!(!home.read(&two).unwrap().contains("Hello."));
        assert!(home.read(&one).unwrap().contains("Hello."));
        sharing.stop_all();
        assert_eq!(sharing.count(), 0);
        assert!(sharing.view().enabled && !home.read(&one).unwrap().contains("Hello."));
    }

    #[test]
    fn the_shares_of_a_meeting_end_before_it_is_deleted() {
        let home = Home::new("delete");
        let sharing = home.sharing();
        sharing.enable(true);
        let (deleted, kept) = (share(&sharing, MEETING), share(&sharing, OTHER));
        let while_deleting = sharing.delete(MEETING, || home.read(&deleted));
        assert!(!while_deleting.unwrap().contains("Hello."));
        assert_eq!(ids(&sharing), [kept]);
        // Also without a session.
        sharing.enable(false);
        assert!(sharing.delete(OTHER, || true));
    }

    #[test]
    fn nothing_starts_once_the_app_quits() {
        let home = Home::new("quit");
        let sharing = home.sharing();
        sharing.enable(true);
        sharing.release();
        assert!(home.ask("\"list\"").is_none());
        sharing.enable(true);
        assert!(!sharing.view().enabled && home.ask("\"list\"").is_none());
    }

    #[test]
    fn says_why_sharing_does_not_start() {
        let home = Home::new("problem");
        let (one, two) = (home.sharing(), home.sharing());
        one.enable(true);
        two.enable(true);
        let problem = two.view().problem.clone().unwrap();
        assert!(problem.contains("another RYM is sharing already"));
        assert!(!two.view().enabled);
        one.enable(false);
        two.enable(true);
        assert!(two.view().enabled && two.view().problem.is_none());
    }

    #[test]
    fn the_command_has_the_path_of_the_program_as_one_word() {
        let add = |app: &str| {
            Sharing::new(PathBuf::new(), Path::new(app))
                .view()
                .add
                .clone()
        };
        let start = "claude mcp add --scope user rym -- ";
        let plain = add("/Applications/RYM.app/Contents/MacOS/rym-desktop");
        assert_eq!(
            plain,
            format!("{start}/Applications/RYM.app/Contents/MacOS/rym-mcp")
        );
        let odd = add("/Users/a/It's $(new)/RYM.app/Contents/MacOS/rym-desktop");
        assert_eq!(
            odd,
            format!(r"{start}'/Users/a/It'\''s $(new)/RYM.app/Contents/MacOS/rym-mcp'")
        );
    }
}
