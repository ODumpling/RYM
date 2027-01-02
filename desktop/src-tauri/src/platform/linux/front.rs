//! The app in front, by the ID that its windows give to the desktop. That is the name of its desktop
//! file, or the `StartupWMClass` in there. Some apps write it in another case, so RYM has them in lower
//! case.

use std::fs;
use std::path::Path;
use std::thread;

use rym::target;

/// Where the apps are, and how their names end.
pub const APPS: &str = "/usr/share/applications";
pub const EXTENSION: &str = "desktop";

pub fn in_front() -> Option<String> {
    Some(target::app()?.to_lowercase())
}

/// The app that gets what is typed, which is the same.
pub fn with_keyboard() -> Option<String> {
    in_front()
}

/// Calls back on another thread each time that another app is in front, for as long as RYM runs.
pub fn watch(changed: impl Fn() + Clone + Send + 'static) {
    thread::spawn(move || target::watch_app(changed));
}

/// The identifier and the name of the app at `path`, or why RYM cannot recognize it.
pub fn identify(path: &Path) -> Result<(String, String), String> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let about = fs::read_to_string(path)
        .map_err(|error| format!("RYM cannot read the file of {stem}: {error}."))?;
    Ok(read(&stem, &about))
}

fn read(stem: &str, about: &str) -> (String, String) {
    let entry = about
        .lines()
        .skip_while(|line| line.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['));
    let value = |key| {
        let mut lines = entry.clone().filter_map(|line| line.split_once('='));
        let (_, value) = lines.find(|(name, _)| name.trim() == key)?;
        Some(value.trim()).filter(|value| !value.is_empty())
    };
    let app = value("StartupWMClass").unwrap_or(stem).to_lowercase();
    (app, value("Name").unwrap_or(stem).to_owned())
}

#[cfg(test)]
mod tests {
    use super::read;

    #[test]
    fn a_desktop_file_has_the_name_and_the_id() {
        let code = "[Desktop Entry]\nName=Visual Studio Code\nName[de]=Anders\nStartupWMClass=Code\n\
                    [Desktop Action new]\nName=New Window\n";
        assert_eq!(
            read("code", code),
            ("code".into(), "Visual Studio Code".into())
        );
        let files = "# A comment\n[Desktop Entry]\nName = Files\n";
        let id = "org.gnome.Nautilus";
        assert_eq!(read(id, files), (id.to_lowercase(), "Files".into()));
        assert_eq!(read("foot", ""), ("foot".into(), "foot".into()));
    }
}
