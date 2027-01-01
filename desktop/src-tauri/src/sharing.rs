//! Lets an agent read the parts of a meeting that the user approved, see docs/sharing.md.
//!
//! Neither the switch nor the shares are saved, so RYM always starts with sharing off. Titles and
//! texts never go to a log or an error, so the types that hold them have no `Debug`.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rym::archive::{MeetingId, Record, SegmentId};
use rym::review::{self, Format, Style, Text};
use rym::summary::kept;
use rym_mcp::{Active, Broker, Kind, Material, Passage};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::archive::SavedMeetings;
use crate::{dictation, show_settings};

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
    /// What the user looks at before they approve it. Comes after `session` if somebody needs both.
    draft: Mutex<Draft>,
}

/// Only the last one can be approved, and it is shared as it is here.
#[derive(Default)]
struct Draft {
    number: u64,
    material: Option<Material>,
}

/// Everything that a client would get.
#[derive(Serialize)]
pub struct Preview {
    draft: u64,
    title: String,
    kind: Kind,
    passages: Vec<Shown>,
}

#[derive(Serialize)]
struct Shown {
    /// Seconds since the start of the meeting.
    start: u64,
    end: u64,
    text: String,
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
            draft: Mutex::default(),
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

    /// Keeps the material until the user approves it, or looks at something else.
    fn draft(&self, material: Material) -> Preview {
        let mut draft = self.draft.lock().unwrap();
        draft.number += 1;
        let shown = |passage: &Passage| Shown {
            start: passage.start.as_secs(),
            end: passage.end.as_secs(),
            text: passage.text.clone(),
        };
        let preview = Preview {
            draft: draft.number,
            title: material.title.clone(),
            kind: material.kind,
            passages: material.passages.iter().map(shown).collect(),
        };
        draft.material = Some(material);
        preview
    }

    /// Shares the draft with this number, which is the only way to share anything.
    fn approve(&self, number: u64) -> Result<()> {
        self.change(|session| {
            let Session::On(broker) = session else {
                bail!("sharing is off");
            };
            let mut draft = self.draft.lock().unwrap();
            let material = draft.material.as_ref().filter(|_| draft.number == number);
            broker.share(material.context("it is not there any more")?.clone())?;
            draft.material = None;
            Ok(())
        })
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
            let material = &mut self.draft.lock().unwrap().material;
            material.take_if(|material| material.meeting == meeting.0.to_string());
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

/// What the user wants to share of a meeting.
#[derive(Clone, Copy, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Part {
    /// The one that the user has, and not a newer one that waits for their decision.
    Summary,
    Transcript {
        first: SegmentId,
        last: SegmentId,
        speakers: bool,
    },
}

/// The longest title that a share can have.
const TITLE: usize = 200;

/// What a client would get, with the title that the meeting has now.
fn material(record: &Record, part: Part) -> Result<Material> {
    let (kind, passage) = match part {
        // As the user would export it, with every warning. It is about the whole meeting.
        Part::Summary => {
            let (start, end) = (Duration::ZERO, record.meeting()?.length);
            let text = kept::markdown(record)?;
            (Kind::Summary, Passage { start, end, text })
        }
        // As the user would copy it, but always with its times.
        Part::Transcript {
            first,
            last,
            speakers,
        } => {
            let range = first..=last;
            let style = Style {
                format: Format::Plain,
                times: true,
                speakers,
            };
            let (start, end) = review::times(record, &range)?;
            let text = review::text(record, &Text::Part(range), style)?;
            (Kind::Transcript, Passage { start, end, text })
        }
    };
    let title = review::title(record)?;
    Ok(Material {
        meeting: record.id().0.to_string(),
        title: match title.char_indices().nth(TITLE) {
            Some(_) => title.chars().take(TITLE - 1).chain(['…']).collect(),
            None => title,
        },
        kind,
        passages: vec![passage],
    })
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

/// Shows what a share of this part would have. Nothing is shared before [`approve_share`].
#[tauri::command(async)]
pub fn preview_share(
    sharing: State<Sharing>,
    meetings: State<SavedMeetings>,
    id: MeetingId,
    part: Part,
) -> Result<Preview, String> {
    // Not while somebody changes the meeting, or deletes it, which ends its draft too.
    let preview = meetings.correct(|| {
        let material = material(&meetings.open(id)?, part)?;
        anyhow::Ok(sharing.draft(material))
    });
    preview.map_err(|error| format!("RYM could not prepare this: {error:#}."))
}

/// Shares exactly what the preview with this number showed.
#[tauri::command(async)]
pub fn approve_share(app: AppHandle, draft: u64) -> Result<(), String> {
    let approved = app.state::<Sharing>().approve(draft);
    publish(&app);
    approved.map_err(|error| format!("RYM could not share this: {error:#}."))
}

/// Opens Settings, where the user turns sharing on.
#[tauri::command]
pub fn show_sharing(app: AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || show_settings(&handle));
}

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

    fn hello(meeting: MeetingId) -> Material {
        let passage = |start, end| Passage {
            start: Duration::from_millis(start),
            end: Duration::from_millis(end),
            text: "Hello.".into(),
        };
        Material {
            meeting: meeting.0.to_string(),
            title: "Budget".into(),
            kind: Kind::Transcript,
            passages: vec![passage(12_300, 15_000), passage(60_000, 184_900)],
        }
    }

    /// As the user does.
    fn share(sharing: &Sharing, meeting: MeetingId) -> String {
        let preview = sharing.draft(hello(meeting));
        sharing.approve(preview.draft).unwrap();
        ids(sharing).pop().unwrap()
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
    fn shares_only_the_draft_that_the_user_approved() {
        let home = Home::new("draft");
        let sharing = home.sharing();
        let old = sharing.draft(hello(MEETING)).draft;
        let preview = sharing.draft(hello(OTHER));
        assert!(sharing.approve(preview.draft).is_err(), "sharing is off");
        sharing.enable(true);
        assert!(sharing.approve(old).is_err(), "another one is shown");
        assert_eq!(sharing.count(), 0);
        sharing.approve(preview.draft).unwrap();
        assert!(sharing.approve(preview.draft).is_err(), "only once");
        assert_eq!(sharing.view().shares[0].meeting, OTHER);

        // The client gets what the preview had.
        let answer = home.read(&ids(&sharing)[0]).unwrap();
        let share = &serde_json::from_str::<serde_json::Value>(&answer).unwrap()["share"];
        assert_eq!(share["title"], preview.title);
        for (sent, shown) in preview.passages.iter().enumerate() {
            assert_eq!(share["passages"][sent]["text"], shown.text);
        }
    }

    #[test]
    fn a_draft_goes_with_its_meeting() {
        let home = Home::new("gone");
        let sharing = home.sharing();
        // Also if sharing is turned on only after that.
        let (kept, gone) = (hello(OTHER), hello(MEETING));
        let preview = sharing.draft(gone).draft;
        sharing.delete(MEETING, || {});
        sharing.enable(true);
        assert!(sharing.approve(preview).is_err());
        let preview = sharing.draft(kept).draft;
        sharing.delete(MEETING, || {});
        sharing.approve(preview).unwrap();
        assert_eq!(sharing.count(), 1);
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
