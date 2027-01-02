//! The keys that press the buttons of a notice, because the overlay never takes the keyboard.
//!
//! `platform/*/overlay_keys.rs` gets them from the system. RYM has them only while a notice shows.

use serde::Serialize;

use super::takes::View;

/// The page shows the same letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Key {
    Copy,
    Dismiss,
}

impl Key {
    fn spoken(self) -> &'static str {
        match self {
            Self::Copy => "Control Shift Command C copies.",
            Self::Dismiss => "Control Shift Command D dismisses.",
        }
    }
}

pub fn keys_of(view: &View) -> Vec<Key> {
    match view {
        View::Notice { can_copy: true, .. } => vec![Key::Copy, Key::Dismiss],
        View::Notice { .. } => vec![Key::Dismiss],
        _ => Vec::new(),
    }
}

/// What VoiceOver says about a notice. An error in `detail` can lack its period.
pub fn announcement(title: &str, detail: &str, keys: &[Key]) -> String {
    let mut text = format!("{title}. {}.", detail.trim_end_matches('.'));
    for key in keys {
        text.push(' ');
        text.push_str(key.spoken());
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(can_copy: bool) -> View {
        View::Notice {
            title: "Not pasted",
            detail: "The focus moved.".into(),
            can_copy,
            brief: false,
        }
    }

    #[test]
    fn only_a_notice_has_keys() {
        assert_eq!(keys_of(&notice(true)), [Key::Copy, Key::Dismiss]);
        assert_eq!(keys_of(&notice(false)), [Key::Dismiss]);
        for view in [
            View::Hidden,
            View::Recording {
                context: vec![],
                preview: Default::default(),
            },
            View::Transcribing { context: vec![] },
            View::Formatting {
                service: None,
                context: vec![],
            },
            View::Pasting,
        ] {
            assert_eq!(keys_of(&view), [], "{view:?}");
        }
    }

    #[test]
    fn voiceover_hears_only_the_keys_that_work() {
        assert_eq!(
            announcement("Not pasted", "The focus moved.", &[Key::Copy, Key::Dismiss]),
            "Not pasted. The focus moved. Control Shift Command C copies. \
             Control Shift Command D dismisses."
        );
        assert_eq!(
            announcement("Could not record", "unplugged", &[Key::Dismiss]),
            "Could not record. unplugged. Control Shift Command D dismisses."
        );
        assert_eq!(
            announcement("Not pasted", "The focus moved.", &[]),
            "Not pasted. The focus moved."
        );
    }
}
