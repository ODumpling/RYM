//! How the overlay looks. The page draws it, so this only keeps what the user chose.

use std::sync::Mutex;

use anyhow::{Error, ensure};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::store::Store;

/// The name of the settings file, and of the event with the new [`Look`] for every window.
const NAME: &str = "look";

pub struct LookSettings {
    store: Store,
    look: Mutex<Look>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Look {
    theme: Theme,
    /// Only for Horizon. `None` is ink, which depends on whether the system is light or dark.
    colors: Option<Colors>,
    /// Whether Horizon shows the ear.
    ear: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Theme {
    Chronograph,
    Cove,
    Dots,
    /// Also stands for one that a newer version saved.
    #[serde(other)]
    Horizon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Colors {
    middle: Color,
    edges: Color,
}

/// Red, green and blue. Written as "#rrggbb".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct Color([u8; 3]);

impl Default for Look {
    fn default() -> Self {
        Self {
            theme: Theme::Horizon,
            colors: None,
            ear: true,
        }
    }
}

impl TryFrom<String> for Color {
    type Error = Error;

    fn try_from(text: String) -> Result<Self, Error> {
        let digits = text.strip_prefix('#').unwrap_or_default();
        ensure!(
            digits.len() == 6 && digits.bytes().all(|digit| digit.is_ascii_hexdigit()),
            "a color looks like #15151c"
        );
        let [_, red, green, blue] = u32::from_str_radix(digits, 16)?.to_be_bytes();
        Ok(Self([red, green, blue]))
    }
}

impl From<Color> for String {
    fn from(Color([red, green, blue]): Color) -> Self {
        format!("#{red:02x}{green:02x}{blue:02x}")
    }
}

impl LookSettings {
    pub fn load(store: &Store) -> Self {
        Self {
            store: store.clone(),
            look: Mutex::new(store.load(NAME)),
        }
    }
}

#[tauri::command]
pub fn look(settings: State<LookSettings>) -> Look {
    *settings.look.lock().unwrap()
}

#[tauri::command]
pub fn save_look(app: AppHandle, look: Look) {
    let settings = app.state::<LookSettings>();
    if let Err(error) = settings.store.save(NAME, &look) {
        eprintln!("{error:#}");
    }
    *settings.look.lock().unwrap() = look;
    let _ = app.emit(NAME, look);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(json: &str) -> Result<Look, serde_json::Error> {
        serde_json::from_str(json)
    }

    #[test]
    fn what_is_missing_or_unknown_does_not_lose_the_rest() {
        assert_eq!(read("{}").unwrap(), Look::default());
        let look = read(r#"{"theme": "cove", "glitter": 3}"#).unwrap();
        assert_eq!((look.theme, look.ear), (Theme::Cove, true));
        let look = read(r#"{"theme": "sundial", "ear": false}"#).unwrap();
        assert_eq!((look.theme, look.ear), (Theme::Horizon, false));
    }

    #[test]
    fn reads_what_it_writes() {
        for theme in ["horizon", "chronograph", "cove", "dots"] {
            let json = format!(
                r##"{{"theme":"{theme}","colors":{{"middle":"#0b5fff","edges":"#00000a"}},"ear":false}}"##
            );
            assert_eq!(serde_json::to_string(&read(&json).unwrap()).unwrap(), json);
        }
        let json = serde_json::to_string(&Look::default()).unwrap();
        assert_eq!(json, r#"{"theme":"horizon","colors":null,"ear":true}"#);
    }

    #[test]
    fn takes_only_six_digits_for_a_color() {
        let color = |text: &str| {
            read(&format!(
                r##"{{"colors": {{"middle": "{text}", "edges": "#ffffff"}}}}"##
            ))
        };
        assert!(color("#0B5FFF").is_ok());
        for text in [
            "",
            "0b5fff",
            "#fff",
            "#0b5fff00",
            "#0b5ffg",
            "#+b5fff",
            "#ééé",
            "red",
        ] {
            assert!(color(text).is_err(), "{text}");
        }
        assert!(read(r##"{"colors": {"middle": "#0b5fff"}}"##).is_err());
    }
}
