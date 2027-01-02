//! The menu bar app: a host for `rym::engine` with a tray icon and a window with the pages and Settings.
//!
//! To add a feature, give it a module here for its commands and state, a section in
//! `desktop/src/sections` that `desktop/src/app` shows, and its own file in the [`store::Store`].

mod apps;
mod archive;
mod calls;
mod cloud;
mod dictation;
mod download;
mod early;
mod formatting;
mod history;
mod language_model;
mod library;
mod look;
mod meeting;
mod microphone;
mod model;
mod modes;
mod overlay;
mod panel;
mod permissions;
mod place;
mod preview;
mod process;
mod review;
mod sharing;
mod shortcuts;
mod speaker_model;
mod speakers;
mod speech;
mod status;
mod store;
mod summaries;
mod tray;
mod updates;
mod vocabulary;

use anyhow::{Context, Result};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use rym::claim::Claim;
use tauri::{ActivationPolicy, AppHandle, Manager, RunEvent, WebviewWindowBuilder, WindowEvent};

use crate::apps::Apps;
use crate::archive::SavedMeetings;
use crate::calls::Calls;
use crate::cloud::Cloud;
use crate::dictation::Dictation;
use crate::formatting::LastTranscript;
use crate::history::History;
use crate::language_model::LanguageModels;
use crate::library::Library;
use crate::look::LookSettings;
use crate::meeting::Meetings;
use crate::microphone::Microphones;
use crate::model::Model;
use crate::modes::Modes;
use crate::place::Place;
use crate::preview::Preview;
use crate::sharing::Sharing;
use crate::shortcuts::ShortcutSettings;
use crate::speaker_model::SpeakerModel;
use crate::store::Store;
use crate::summaries::Summaries;
use crate::updates::Updates;
use crate::vocabulary::Vocabulary;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some(permissions::ARGUMENT) {
        return permissions::answer(args.next());
    }
    let Some(_lock) = claim_instance()? else {
        eprintln!("RYM is already running");
        return Ok(());
    };
    let store = Store::new(rym::data_dir()?.join("settings"));
    let mut app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(ShortcutSettings::load(&store))
        .manage(Modes::load(&store))
        .manage(Apps::load(&store))
        .manage(Vocabulary::load(&store))
        .manage(Preview::load(&store))
        .manage(LookSettings::load(&store))
        .manage(Microphones::load(&store))
        .manage(Summaries::load(&store))
        .manage(Calls::load(&store))
        .manage(Updates::load(&store))
        .manage(store)
        .manage(Place::default())
        .manage(Dictation::default())
        .manage(Library::new(rym::data_dir()?.join("models")))
        .manage(Model::default())
        .manage(LastTranscript::default())
        .manage(LanguageModels::default())
        .manage(SpeakerModel::default())
        .manage(Cloud::default())
        .manage(Meetings::default())
        .manage(Sharing::new(rym::data_dir()?, &std::env::current_exe()?))
        // Without a window at launch, the activation would wait for the overlay and take the keyboard.
        .activate_ignoring_other_apps(false)
        .invoke_handler(tauri::generate_handler![
            place::place,
            dictation::status,
            dictation::start_dictation,
            dictation::set_paused,
            library::models,
            library::choose_model,
            library::use_model,
            library::load_model,
            library::unload_model,
            library::download_model,
            library::cancel_download,
            library::remove_model,
            archive::archive,
            archive::keep_meeting_audio,
            archive::resume_meeting,
            archive::find_speakers,
            archive::delete_meeting,
            archive::delete_meeting_audio,
            review::show_meetings,
            review::search_meetings,
            review::rename_meeting,
            review::meeting_audio,
            review::copy_meeting,
            review::export_meeting,
            sharing::sharing,
            sharing::preview_share,
            sharing::approve_share,
            sharing::show_sharing,
            sharing::enable_sharing,
            sharing::stop_share,
            sharing::stop_all_shares,
            speakers::speakers,
            speakers::edit_speakers,
            summaries::summary,
            summaries::write_summary,
            summaries::cancel_summary,
            summaries::edit_summary,
            summaries::choose_summary,
            summaries::export_summary,
            summaries::summary_instructions,
            summaries::save_summary_instructions,
            meeting::meeting,
            meeting::start_meeting,
            meeting::pause_meeting,
            meeting::mute_meeting,
            meeting::stop_meeting,
            meeting::meeting_sound,
            meeting::meeting_drawn,
            meeting::meeting_shifted,
            calls::calls,
            calls::record_calls,
            modes::modes,
            modes::select_mode,
            modes::save_mode,
            modes::save_clean,
            modes::duplicate_mode,
            modes::delete_mode,
            apps::apps,
            apps::add_app,
            apps::set_app_mode,
            apps::enable_app,
            apps::remove_app,
            cloud::cloud,
            cloud::enter_cloud_key,
            cloud::check_cloud_key,
            cloud::remove_cloud_key,
            preview::preview,
            preview::enable_preview,
            look::look,
            look::save_look,
            overlay::overlay,
            overlay::overlay_drawn,
            overlay::overlay_sound,
            overlay::overlay_copy,
            overlay::overlay_dismiss,
            shortcuts::shortcuts,
            shortcuts::pick_shortcut,
            shortcuts::cancel_pick,
            shortcuts::reset_shortcut,
            history::history,
            history::enable_history,
            history::search_history,
            history::delete_dictation,
            history::clear_history,
            updates::updates,
            updates::check_for_updates,
            updates::install_update,
            updates::enable_update_checks,
            vocabulary::vocabulary,
            vocabulary::save_word,
            vocabulary::enable_word,
            vocabulary::delete_word,
            vocabulary::preview_vocabulary,
            permissions::permissions,
            permissions::request_permission,
            permissions::open_permission,
        ])
        .setup(|app| {
            tray::create(app.handle())?;
            microphone::watch(app.handle());
            apps::watch(app.handle());
            overlay::create(app.handle())?;
            meeting::create(app.handle())?;
            history::create(app.handle())?;
            archive::create(app.handle())?;
            calls::watch(app.handle());
            permissions::watch(app.handle());
            dictation::start(app.handle(), true);
            updates::watch(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())?;
    // Not in `setup`, which is after the launch: an app with a Dock icon can take the keyboard then.
    app.set_activation_policy(ActivationPolicy::Accessory);
    app.run(|app, event| match event {
        // Without a code, this is the last window closing. Dictation goes on without one.
        RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        RunEvent::Reopen { .. } => place::show(app),
        RunEvent::WindowEvent {
            event: WindowEvent::Focused(true),
            ..
        } => {
            permissions::recheck(app);
            // The user can have moved a model meanwhile.
            library::check_files(app);
        }
        // What is typed in another app is not an answer to Settings.
        RunEvent::WindowEvent {
            event: WindowEvent::Focused(false) | WindowEvent::Destroyed,
            ..
        } => shortcuts::cancel(app),
        // Every way out ends here: Quit in either menu, or a logout.
        RunEvent::Exit => {
            // First, because the others can take a while.
            app.state::<Sharing>().release();
            app.state::<Meetings>().release();
            app.state::<SavedMeetings>().release();
            app.state::<Dictation>().release();
            app.state::<Library>().release();
            app.state::<LanguageModels>().release();
            app.state::<Model>().release();
            app.state::<History>().release();
        }
        _ => {}
    });
    Ok(())
}

/// Two apps would both write the settings and the meetings. Not the claim of the dictation, which
/// `rym run` can have while the app runs. `None` if another app has it.
fn claim_instance() -> Result<Option<Claim>> {
    Claim::take_in(&rym::data_dir()?, "app.lock")
}

/// Opens this window of `tauri.conf.json`, or brings it to the front. Call it on the main thread.
fn show_window(app: &AppHandle, label: &str) {
    let window = app.get_webview_window(label).map_or_else(
        || {
            let mut windows = app.config().app.windows.iter();
            let config = windows.find(|window| window.label == label);
            let config = config.context("it is not in tauri.conf.json")?;
            Ok(WebviewWindowBuilder::from_config(app, config)?.build()?)
        },
        anyhow::Ok,
    );
    if let Err(error) = window.and_then(|window| {
        window.unminimize()?;
        // Not `set_focus`, which does nothing while the window still leaves the Dock.
        window.show()?;
        let main = MainThreadMarker::new().context("not on the main thread")?;
        #[allow(deprecated)] // The new `activate` waits for the other app to give way.
        NSApplication::sharedApplication(main).activateIgnoringOtherApps(true);
        Ok(())
    }) {
        eprintln!("cannot open the window {label}: {error:#}");
    }
}
