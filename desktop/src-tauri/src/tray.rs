//! The menu bar item.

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
use crate::meeting::{self, Meetings, Stage};
use crate::modes;
use crate::review;
use crate::show_settings;
use crate::status::Status;

/// Before the ID of a mode, in the ID of its item in each menu.
const DEFAULT: &str = "default:";
const ONCE: &str = "once:";
/// The item that leaves the mode of the next take to the app in use.
const AUTOMATIC: &str = "automatic";

/// The longest name next to the icon. macOS hides a menu bar item that has no room.
const TITLE_LENGTH: usize = 20;

struct Tray {
    icon: TrayIcon,
    status: MenuItem<Wry>,
    once: Submenu<Wry>,
    default: Submenu<Wry>,
    copy: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    meeting: MenuItem<Wry>,
    pause_meeting: MenuItem<Wry>,
    mute_meeting: MenuItem<Wry>,
    shown: Mutex<Option<ModeMenu>>,
}

/// What the menu bar says about modes.
#[derive(PartialEq)]
pub struct ModeMenu {
    pub modes: modes::Current,
    /// The ID of the mode that the user chose for the next take only.
    pub once: Option<String>,
    /// What the next take gets in the app in front.
    pub next: Mode,
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let item = |id, text, enabled, key| MenuItem::with_id(app, id, text, enabled, key);
    let status = item("status", "", false, None)?;
    let pause = item("pause", "Pause Dictation", false, None)?;
    let meeting = item("meeting", "Start Meeting", true, None)?;
    let pause_meeting = item("pause-meeting", "Pause Meeting", false, None)?;
    let mute_meeting = item("mute-meeting", "Mute Me in Meeting", false, None)?;
    let once = Submenu::new(app, "", true)?;
    let default = Submenu::new(app, "", true)?;
    let copy = item("copy", "Copy Last Transcript", false, None)?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &PredefinedMenuItem::separator(app)?,
            &once,
            &default,
            &copy,
            &pause,
            &PredefinedMenuItem::separator(app)?,
            &meeting,
            &pause_meeting,
            &mute_meeting,
            &item("meetings", "Meetings…", true, None)?,
            &PredefinedMenuItem::separator(app)?,
            &item("settings", "Settings…", true, Some("Cmd+,"))?,
            &PredefinedMenuItem::separator(app)?,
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
            "copy" => app.state::<LastTranscript>().copy(),
            "meetings" => review::show(app),
            "settings" => show_settings(app),
            "quit" => app.exit(0),
            id => {
                // macOS has already changed the check mark.
                app.state::<Tray>().shown.lock().unwrap().take();
                if let Some(mode) = id.strip_prefix(DEFAULT) {
                    modes::select(app, mode);
                } else {
                    apps::use_once(app, id.strip_prefix(ONCE));
                }
            }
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
        status,
        once,
        default,
        copy,
        pause,
        meeting,
        pause_meeting,
        mute_meeting,
        shown: Mutex::default(),
    });
    apps::show(app);
    Ok(())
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
    let tray = app.state::<Tray>();
    let can_copy = app.state::<LastTranscript>().exists();
    let shown = tray
        .icon
        .set_icon_templated(Some(icon))
        .and_then(|()| tray.icon.set_tooltip(Some(format!("RYM: {text}{about}"))))
        .and_then(|()| tray.status.set_text(text))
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
            tray.pause_meeting.set_enabled(on)?;
            let action = if muted {
                "Unmute Me in Meeting"
            } else {
                "Mute Me in Meeting"
            };
            tray.mute_meeting.set_text(action)?;
            tray.mute_meeting.set_enabled(on)
        });
    if let Err(error) = shown {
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
    let ModeMenu { modes, once, next } = &new;
    // A single & marks a shortcut on other systems, and macOS leaves it out.
    let label = |name: &str| name.replace('&', "&&");
    let item = |id: &str, name: &str, checked| {
        CheckMenuItem::with_id(app, id, label(name), true, checked, None::<&str>)
    };
    let fill = |menu: &Submenu<Wry>, prefix: &str, checked: Option<&str>| {
        let custom = modes.custom.iter().map(|mode| (&*mode.id, &*mode.name));
        std::iter::once((modes::PLAIN, modes::PLAIN_NAME))
            .chain(custom)
            .try_for_each(|(id, name)| {
                menu.append(&item(&format!("{prefix}{id}"), name, checked == Some(id))?)
            })
    };
    let show = || {
        for menu in [&tray.once, &tray.default] {
            while menu.remove_at(0)?.is_some() {}
        }
        let name = label(modes::name(next));
        tray.once.set_text(format!("Next Dictation: {name}"))?;
        tray.once
            .append(&item(AUTOMATIC, "Automatic", once.is_none())?)?;
        tray.once.append(&PredefinedMenuItem::separator(app)?)?;
        fill(&tray.once, ONCE, once.as_deref())?;
        let name = label(modes::name(&modes.default_mode()));
        tray.default.set_text(format!("Default Mode: {name}"))?;
        fill(&tray.default, DEFAULT, Some(&modes.selected))?;
        tray.icon.set_title(modes.label(next).map(title))
    };
    if let Err::<(), tauri::Error>(error) = show() {
        eprintln!("cannot update the modes in the menu bar: {error}");
    }
    *shown = Some(new);
}

fn title(name: &str) -> String {
    match name.char_indices().nth(TITLE_LENGTH) {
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
