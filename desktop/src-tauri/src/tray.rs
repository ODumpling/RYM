//! The menu bar item.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use rym::mode::Mode;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Manager, Wry, include_image};

use crate::apps;
use crate::dictation::{self, Dictation};
use crate::formatting::LastTranscript;
use crate::library;
use crate::meeting::{self, Meetings, Stage};
use crate::microphone::{self, Choices};
use crate::modes;
use crate::place;
use crate::review;
use crate::sharing::{self, Sharing};
use crate::status::Status;
use crate::updates;

/// Before the ID of a mode, in the ID of its item in each menu.
const DEFAULT: &str = "default:";
const ONCE: &str = "once:";
/// The item that leaves the mode of the next take to the app in use.
const AUTOMATIC: &str = "automatic";
/// Before the ID of a microphone, and before the path of a speech model.
const MICROPHONE: &str = "microphone:";
const SPEECH: &str = "speech:";
/// The item that leaves the microphone to macOS.
const DEFAULT_MICROPHONE: &str = "default-microphone";

/// The longest name next to the icon. macOS hides a menu bar item that has no room.
const TITLE_LENGTH: usize = 20;
const SHARING: &str = "Sharing";
const CHECK_FOR_UPDATES: &str = "Check for Updates…";

struct Tray {
    icon: TrayIcon,
    menu: Menu<Wry>,
    status: MenuItem<Wry>,
    microphone: Submenu<Wry>,
    speech: Submenu<Wry>,
    once: Submenu<Wry>,
    default: Submenu<Wry>,
    copy: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    meeting: MenuItem<Wry>,
    meetings: MenuItem<Wry>,
    pause_meeting: MenuItem<Wry>,
    mute_meeting: MenuItem<Wry>,
    stop_sharing: MenuItem<Wry>,
    update: MenuItem<Wry>,
    shown: Mutex<Option<ModeMenu>>,
    shown_microphones: Mutex<Option<Choices>>,
    shown_speech: Mutex<Option<SpeechMenu>>,
}

/// The speech models that the menu offers, which are on this Mac.
#[derive(PartialEq)]
pub struct SpeechMenu {
    pub models: Vec<(PathBuf, String)>,
    pub used: Option<PathBuf>,
}

/// What the menu bar says about modes, and next to its icon.
#[derive(PartialEq)]
pub struct ModeMenu {
    pub modes: modes::Current,
    /// The ID of the mode that the user chose for the next take only.
    pub once: Option<String>,
    /// What the next take gets in the app in front.
    pub next: Mode,
    /// Whether an agent can read something now.
    pub is_sharing: bool,
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let item = |id, text, enabled, key| MenuItem::with_id(app, id, text, enabled, key);
    let separator = || PredefinedMenuItem::separator(app);
    let submenu = || Submenu::new(app, "", true);
    let status = item("status", "", false, None)?;
    let pause = item("pause", "Pause Dictation", false, None)?;
    let meeting = item("meeting", "Start Meeting", true, None)?;
    let pause_meeting = item("pause-meeting", "Pause Meeting", true, None)?;
    let mute_meeting = item("mute-meeting", "Mute Me in Meeting", true, None)?;
    let meetings = item("meetings", "Meetings…", true, None)?;
    let stop_sharing = item("stop-sharing", "Stop Sharing", true, None)?;
    let update = item("update", CHECK_FOR_UPDATES, true, None)?;
    let (microphone, speech) = (submenu()?, submenu()?);
    let (once, default) = (submenu()?, submenu()?);
    let copy = item("copy", "Copy Last Transcript", false, None)?;
    let menu = Menu::with_items(
        app,
        &[
            &item("open", "Open RYM", true, None)?,
            &meeting,
            &meetings,
            &item("history", "History…", true, None)?,
            &separator()?,
            &copy,
            &pause,
            &separator()?,
            &microphone,
            &speech,
            &once,
            &default,
            &separator()?,
            &status,
            &item("settings", "Settings…", true, Some("Cmd+,"))?,
            &update,
            &item("quit", "Quit RYM", true, Some("Cmd+Q"))?,
        ],
    )?;
    let icon = TrayIconBuilder::new()
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "pause" => {
                let paused = app.state::<Dictation>().status() == Status::Paused;
                dictation::pause(app, !paused);
            }
            "meeting" => meeting::toggle(app),
            "pause-meeting" => app.state::<Meetings>().toggle_pause(app),
            "mute-meeting" => app.state::<Meetings>().toggle_mute(app),
            "stop-sharing" => sharing::stop_all(app),
            "copy" => app.state::<LastTranscript>().copy(),
            "meetings" => review::show(app),
            "open" => place::show(app),
            "history" => place::open(app, place::HOME),
            "library" => place::open(app, place::LIBRARY),
            "settings" => place::open(app, place::SETTINGS),
            "update" => updates::show(app),
            "quit" => app.exit(0),
            id => choose(app, id),
        })
        .build(app)?;
    let opener = icon.clone();
    icon.with_inner_tray_icon(move |inner| {
        let main = MainThreadMarker::new()?;
        let button = inner.ns_status_item()?.button(main)?;
        let opener = MenuOpener::new(main, opener);
        unsafe {
            button.setTarget(Some(&opener));
            button.setAction(Some(sel!(open:)));
        }
        // The button does not retain its target, and both last as long as the app.
        std::mem::forget(opener);
        Some(())
    })?;
    app.manage(Tray {
        icon,
        menu,
        status,
        microphone,
        speech,
        once,
        default,
        copy,
        pause,
        meeting,
        meetings,
        pause_meeting,
        mute_meeting,
        stop_sharing,
        update,
        shown: Mutex::default(),
        shown_microphones: Mutex::default(),
        shown_speech: Mutex::default(),
    });
    apps::show(app);
    library::publish(app);
    Ok(())
}

/// Does what an item with a check mark says. macOS has already changed the mark, so the menu has to be
/// filled again, also if nothing else changes.
fn choose(app: &AppHandle, id: &str) {
    let tray = app.state::<Tray>();
    if let Some(path) = id.strip_prefix(SPEECH) {
        tray.shown_speech.lock().unwrap().take();
        library::use_speech_model(app, Path::new(path));
    } else if id == DEFAULT_MICROPHONE || id.starts_with(MICROPHONE) {
        tray.shown_microphones.lock().unwrap().take();
        microphone::select(app, id.strip_prefix(MICROPHONE));
    } else {
        tray.shown.lock().unwrap().take();
        if let Some(mode) = id.strip_prefix(DEFAULT) {
            modes::select(app, mode);
        } else {
            apps::use_once(app, id.strip_prefix(ONCE));
        }
    }
}

impl Tray {
    /// Has `item` in the menu only if it can do something now, below `above`.
    fn offer(
        &self,
        item: &MenuItem<Wry>,
        above: &MenuItem<Wry>,
        wanted: bool,
    ) -> tauri::Result<()> {
        let items = self.menu.items()?;
        let position =
            |item: &MenuItem<Wry>| items.iter().position(|other| other.id() == item.id());
        match (position(item), position(above)) {
            (None, Some(above)) if wanted => self.menu.insert(item, above + 1),
            (Some(_), _) if !wanted => self.menu.remove(item),
            _ => Ok(()),
        }
    }
}

define_class!(
    /// Opens the menu for VoiceOver and other accessibility presses. Tauri opens it only for a
    /// mouse, whose clicks do not reach the button.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TrayIcon]
    struct MenuOpener;

    impl MenuOpener {
        #[unsafe(method(open:))]
        fn open(&self, _: Option<&AnyObject>) {
            let _ = self.ivars().show_menu();
        }
    }
);

impl MenuOpener {
    fn new(main: MainThreadMarker, icon: TrayIcon) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(icon);
        unsafe { msg_send![super(this), init] }
    }
}

pub fn show(app: &AppHandle, status: &Status) {
    let (icon, text) = face(status);
    let meeting = app.state::<Meetings>().view();
    // The icon says whether RYM records, whatever for.
    let (icon, about) = match meeting.stage {
        Stage::Recording => (
            include_image!("icons/tray/recording.png"),
            ". Recording a meeting",
        ),
        Stage::Paused => (icon, ". A meeting is paused"),
        Stage::Idle | Stage::Starting => (icon, ""),
    };
    let on = matches!(meeting.stage, Stage::Recording | Stage::Paused);
    let (paused, muted) = (meeting.stage == Stage::Paused, meeting.muted);
    let can_pause = !matches!(
        status,
        Status::SetupRequired { .. } | Status::RelaunchRequired | Status::Starting
    );
    let action = match status {
        Status::Paused => "Resume Dictation",
        _ => "Pause Dictation",
    };
    let shares = app.state::<Sharing>().count();
    let items = if shares == 1 { "Item" } else { "Items" };
    let shared = match shares {
        0 => "",
        _ => ". Agents can read what you share",
    };
    let version = &app.package_info().version;
    let tray = app.state::<Tray>();
    let can_copy = app.state::<LastTranscript>().exists();
    let shown = tray
        .icon
        .set_icon_templated(Some(icon))
        .and_then(|()| {
            tray.icon
                .set_tooltip(Some(format!("RYM: {text}{about}{shared}")))
        })
        .and_then(|()| tray.status.set_text(format!("Version {version} · {text}")))
        .and_then(|()| tray.copy.set_enabled(can_copy))
        .and_then(|()| tray.pause.set_text(action))
        .and_then(|()| tray.pause.set_enabled(can_pause))
        .and_then(|()| {
            let action = if on { "Stop Meeting" } else { "Start Meeting" };
            tray.meeting.set_text(action)?;
            tray.meeting.set_enabled(meeting.stage != Stage::Starting)?;
            let action = if paused {
                "Resume Meeting"
            } else {
                "Pause Meeting"
            };
            tray.pause_meeting.set_text(action)?;
            tray.offer(&tray.pause_meeting, &tray.meeting, on)?;
            let action = if muted {
                "Unmute Me in Meeting"
            } else {
                "Mute Me in Meeting"
            };
            tray.mute_meeting.set_text(action)?;
            tray.offer(&tray.mute_meeting, &tray.pause_meeting, on)?;
            let stop_sharing = format!("Stop Sharing {shares} {items}");
            tray.stop_sharing.set_text(stop_sharing)?;
            tray.offer(&tray.stop_sharing, &tray.meetings, shares > 0)
        });
    if let Err(error) = shown {
        eprintln!("cannot update the menu bar: {error}");
    }
}

/// Offers the version that RYM can install, if it found one.
pub fn show_update(app: &AppHandle, found: Option<&str>) {
    let text = found.map_or(CHECK_FOR_UPDATES.into(), |version| {
        format!("Update to RYM {version}…")
    });
    if let Err(error) = app.state::<Tray>().update.set_text(text) {
        eprintln!("cannot update the menu bar: {error}");
    }
}

/// Does nothing if the menu bar already says so, because the menu can be open.
pub fn show_modes(app: &AppHandle, new: ModeMenu) {
    let tray = app.state::<Tray>();
    let mut shown = tray.shown.lock().unwrap();
    if shown.as_ref() == Some(&new) {
        return;
    }
    let ModeMenu {
        modes,
        once,
        next,
        is_sharing,
    } = &new;
    let item = |id: &str, name: &str, checked| check_item(app, id, name, checked);
    let fill = |menu: &Submenu<Wry>, prefix: &str, checked: Option<&str>| {
        let custom = modes.custom.iter().map(|mode| (&*mode.id, &*mode.name));
        std::iter::once((modes::PLAIN, modes::PLAIN_NAME))
            .chain(custom)
            .try_for_each(|(id, name)| {
                menu.append(&item(&format!("{prefix}{id}"), name, checked == Some(id))?)
            })
    };
    let show = || {
        clear(&tray.once)?;
        clear(&tray.default)?;
        let name = label(modes::name(next));
        tray.once.set_text(format!("Next Dictation: {name}"))?;
        tray.once
            .append(&item(AUTOMATIC, "Automatic", once.is_none())?)?;
        tray.once.append(&PredefinedMenuItem::separator(app)?)?;
        fill(&tray.once, ONCE, once.as_deref())?;
        let name = label(modes::name(&modes.default_mode()));
        tray.default.set_text(format!("Default Mode: {name}"))?;
        fill(&tray.default, DEFAULT, Some(&modes.selected))?;
        tray.icon.set_title(title(modes.label(next), *is_sharing))
    };
    if let Err::<(), tauri::Error>(error) = show() {
        eprintln!("cannot update the modes in the menu bar: {error}");
    }
    *shown = Some(new);
}

/// Does nothing if the menu already says so, as [`show_modes`].
pub fn show_microphones(app: &AppHandle, new: Choices) {
    let tray = app.state::<Tray>();
    let mut shown = tray.shown_microphones.lock().unwrap();
    if shown.as_ref() == Some(&new) {
        return;
    }
    let Choices {
        inputs,
        default,
        chosen,
    } = &new;
    let show = || {
        let menu = &tray.microphone;
        clear(menu)?;
        let default = match default {
            Some(name) => format!("{name} (Default)"),
            None => "None".into(),
        };
        let is_there =
            |chosen: &&microphone::Input| inputs.iter().any(|input| input.id == chosen.id);
        let used = chosen.as_ref().filter(is_there);
        let name = used.map_or(&default, |input| &input.name);
        menu.set_text(label(&format!("Microphone: {name}")))?;
        menu.append(&check_item(
            app,
            DEFAULT_MICROPHONE,
            &default,
            chosen.is_none(),
        )?)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        for input in inputs {
            let id = format!("{MICROPHONE}{}", input.id);
            let checked = chosen.as_ref().is_some_and(|chosen| chosen.id == input.id);
            menu.append(&check_item(app, &id, &input.name, checked)?)?;
        }
        if let (Some(missing), None) = (chosen, used) {
            let id = format!("{MICROPHONE}{}", missing.id);
            let name = format!("{} (Not Connected)", missing.name);
            menu.append(&check_item(app, &id, &name, true)?)?;
        }
        Ok(())
    };
    if let Err::<(), tauri::Error>(error) = show() {
        eprintln!("cannot update the microphones in the menu bar: {error}");
    }
    *shown = Some(new);
}

/// Does nothing if the menu already says so, as [`show_modes`].
pub fn show_speech_models(app: &AppHandle, new: SpeechMenu) {
    let tray = app.state::<Tray>();
    let mut shown = tray.shown_speech.lock().unwrap();
    if shown.as_ref() == Some(&new) {
        return;
    }
    let show = || {
        let menu = &tray.speech;
        clear(menu)?;
        let is_used = |path: &PathBuf| new.used.as_ref() == Some(path);
        let used = new.models.iter().find(|(path, _)| is_used(path));
        let name = used.map_or("None", |(_, title)| title);
        menu.set_text(label(&format!("Speech Model: {name}")))?;
        for (path, title) in &new.models {
            let id = format!("{SPEECH}{}", path.display());
            menu.append(&check_item(app, &id, title, is_used(path))?)?;
        }
        if !new.models.is_empty() {
            menu.append(&PredefinedMenuItem::separator(app)?)?;
        }
        let library = MenuItem::with_id(app, "library", "Model Library…", true, None::<&str>)?;
        menu.append(&library)
    };
    if let Err::<(), tauri::Error>(error) = show() {
        eprintln!("cannot update the speech models in the menu bar: {error}");
    }
    *shown = Some(new);
}

fn clear(menu: &Submenu<Wry>) -> tauri::Result<()> {
    while menu.remove_at(0)?.is_some() {}
    Ok(())
}

fn check_item(
    app: &AppHandle,
    id: &str,
    name: &str,
    checked: bool,
) -> tauri::Result<CheckMenuItem<Wry>> {
    CheckMenuItem::with_id(app, id, label(name), true, checked, None::<&str>)
}

/// A single & marks a shortcut on other systems, and macOS leaves it out.
fn label(name: &str) -> String {
    name.replace('&', "&&")
}

/// Next to the icon. What an agent can read must be in sight without the menu.
fn title(mode: Option<&str>, is_sharing: bool) -> Option<String> {
    match (mode, is_sharing) {
        (None, false) => None,
        (Some(mode), false) => Some(shorten(mode, TITLE_LENGTH)),
        (None, true) => Some(SHARING.into()),
        (Some(mode), true) => {
            let room = TITLE_LENGTH - SHARING.len() - 3;
            Some(format!("{} · {SHARING}", shorten(mode, room)))
        }
    }
}

fn shorten(name: &str, length: usize) -> String {
    match name.char_indices().nth(length) {
        Some((end, _)) => format!("{}…", name[..end].trim_end()),
        None => name.into(),
    }
}

/// Each state has its own shape, because macOS tints menu bar icons.
fn face(status: &Status) -> (Image<'static>, &'static str) {
    match status {
        Status::SetupRequired { .. } => (include_image!("icons/tray/setup.png"), "Setup required"),
        Status::RelaunchRequired => (include_image!("icons/tray/setup.png"), "Relaunch required"),
        Status::Starting => (include_image!("icons/tray/setup.png"), "Starting…"),
        Status::Ready => (include_image!("icons/tray/ready.png"), "Ready"),
        Status::Recording => (include_image!("icons/tray/recording.png"), "Recording"),
        Status::Processing => (include_image!("icons/tray/processing.png"), "Processing"),
        Status::Paused => (include_image!("icons/tray/paused.png"), "Paused"),
        Status::Error { .. } => (include_image!("icons/tray/error.png"), "A dictation failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_says_that_something_is_shared_and_stays_short() {
        assert_eq!(title(None, false), None);
        assert_eq!(title(None, true).unwrap(), "Sharing");
        assert_eq!(title(Some("Email"), true).unwrap(), "Email · Sharing");
        let long = "Minutes for the board of the club";
        assert_eq!(title(Some(long), false).unwrap(), "Minutes for the boar…");
        assert_eq!(title(Some(long), true).unwrap(), "Minutes fo… · Sharing");
    }
}
