//! The app in front, by its bundle identifier.

use std::path::Path;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSRunningApplication, NSWorkspace, NSWorkspaceDidActivateApplicationNotification,
};
use objc2_foundation::{NSBundle, NSNotification, NSString};
use rym::target;

/// Where the apps are, and how their names end.
pub const APPS: &str = "/Applications";
pub const EXTENSION: &str = "app";

fn id(app: Option<Retained<NSRunningApplication>>) -> Option<String> {
    Some(app?.bundleIdentifier()?.to_string())
}

/// Call it on the main thread.
pub fn in_front() -> Option<String> {
    id(NSWorkspace::sharedWorkspace().frontmostApplication())
}

/// The app that gets what is typed. It can be a panel over the one in front.
pub fn with_keyboard() -> Option<String> {
    id(target::app().and_then(NSRunningApplication::runningApplicationWithProcessIdentifier))
}

/// Calls back each time that another app is in front, for as long as RYM runs. Call it on the
/// main thread.
pub fn watch(changed: impl Fn() + Clone + Send + 'static) {
    let on_activation = RcBlock::new(move |_: NonNull<NSNotification>| changed());
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceDidActivateApplicationNotification),
            None,
            None,
            &on_activation,
        )
    };
    std::mem::forget(observer);
}

/// The identifier and the name of the app at `path`, or why RYM cannot recognize it.
pub fn identify(path: &Path) -> Result<(String, String), String> {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let bundle = NSBundle::bundleWithPath(&NSString::from_str(&path.to_string_lossy()));
    let app = bundle.and_then(|bundle| bundle.bundleIdentifier());
    let app =
        app.ok_or_else(|| format!("{name} has no bundle identifier, so RYM cannot recognize it."))?;
    Ok((app.to_string(), name.into()))
}
