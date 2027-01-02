//! Where a dictation should land, read through the Accessibility API.

use std::ffi::c_void;
use std::ptr::{NonNull, null};

use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFDictionary, CFNumber, CFRange, CFRetained, CFString, CFType, ConcreteType,
};

use crate::context::Unavailable;
use crate::paste::Skipped;
use crate::platform::run_loop::on_main_thread;

/// Limits each question to an app that does not respond.
const ANSWER_TIMEOUT: f32 = 0.25;

/// What receives keystrokes. An app may not say which window or field that is. Chromium does not
/// until some time after the first question.
#[derive(PartialEq)]
pub struct Target {
    pub app: i32,
    window: Option<Element>,
    field: Option<Element>,
}

#[derive(Clone, PartialEq)]
struct Element(CFRetained<AXUIElement>);

// An `AXUIElement` is an immutable reference to an object in some process.
unsafe impl Send for Element {}

impl Target {
    pub fn current() -> Option<Self> {
        let app = app()?;
        ask(app, move || {
            let element = unsafe { AXUIElement::new_application(app) };
            Some(Self {
                app,
                window: read(&element, "AXFocusedWindow").map(Element),
                field: read(&element, "AXFocusedUIElement").map(Element),
            })
        })
    }

    /// Whether a paste would still go here. If so, returns the state of the field, or `None` when
    /// nothing could prove that a text reached it.
    ///
    /// An app can be slow, or name its field late. So this looks again until two answers agree.
    pub fn check(&self, mut now: impl FnMut() -> Option<Self>) -> Result<Option<Cursor>, Skipped> {
        let mut focused = now().ok_or(Skipped::FocusChanged)?;
        loop {
            if self.differs(&focused) {
                return Err(Skipped::FocusChanged);
            }
            if focused.is_secure() {
                return Err(Skipped::SecureField);
            }
            let cursor = self.field.as_ref().and_then(|_| focused.cursor());
            let latest = now().ok_or(Skipped::FocusChanged)?;
            if latest == focused {
                // The window has closed, and the app has no other.
                if self.window.is_some() && focused.window.is_none() {
                    return Err(Skipped::FocusChanged);
                }
                return Ok(cursor);
            }
            focused = latest;
        }
    }

    /// True when the two are known to differ.
    fn differs(&self, other: &Self) -> bool {
        fn differ(a: &Option<Element>, b: &Option<Element>) -> bool {
            a.is_some() && b.is_some() && a != b
        }
        self.app != other.app
            || differ(&self.window, &other.window)
            || differ(&self.field, &other.field)
    }

    /// True when the field is known to hold a secret.
    fn is_secure(&self) -> bool {
        let field = self.field.clone();
        let subrole = ask(self.app, move || {
            Some(read::<CFString>(&field?.0, "AXSubrole")?.to_string())
        });
        subrole.as_deref() == Some("AXSecureTextField") || secure_input_app() == Some(self.app)
    }

    /// `None` when the field does not describe its text.
    fn cursor(&self) -> Option<Cursor> {
        let (app, field) = (self.app, self.field.clone()?);
        ask(app, move || {
            let length = length(&field.0)?;
            Some(Cursor {
                app,
                selection: selection(&field.0)?,
                length,
                blank: length == 1
                    && read::<CFString>(&field.0, "AXValue")
                        .is_some_and(|value| value.to_string() == "\n"),
                field,
            })
        })
    }
}

/// The selection in the focused field. Reads no more than `limit` UTF-16 units of it from an app that
/// can give a part.
pub fn selected_text(limit: usize) -> Result<String, Unavailable> {
    let target = Target::current().ok_or(Unavailable::NoAnswer)?;
    if target.is_secure() {
        return Err(Unavailable::Protected);
    }
    let field = target.field.ok_or(Unavailable::NoAnswer)?;
    let limit = limit.cast_signed();
    ask(target.app, move || field.selected_text(limit)).ok_or(Unavailable::NoAnswer)
}

impl Element {
    fn selected_text(&self, limit: isize) -> Option<String> {
        selection(&self.0)
            .filter(|range| range.length > limit)
            .and_then(|range| string(&self.0, CFRange::new(range.location, limit)))
            .or_else(|| Some(read::<CFString>(&self.0, "AXSelectedText")?.to_string()))
    }
}

/// The state of a text field before a paste.
#[derive(Clone)]
pub struct Cursor {
    app: i32,
    field: Element,
    selection: CFRange,
    length: isize,
    /// The field has only a line break. In an empty rich text editor in Chromium, that is a
    /// placeholder, which goes away with the first text.
    blank: bool,
}

impl Cursor {
    /// Whether `text` has since replaced the selection. An app may add spaces around it.
    pub fn received(&self, text: &str) -> bool {
        let before = self.clone();
        let inserted = ask(self.app, move || before.inserted());
        inserted.is_some_and(|(inserted, surplus)| is_paste(text, &inserted, surplus, self.blank))
    }

    /// The text from the old cursor to the new one, and how much more the field has grown than that
    /// text explains.
    fn inserted(&self) -> Option<(String, isize)> {
        let field = &self.field.0;
        let now = selection(field)?;
        let added = now.location - self.selection.location;
        if now.length != 0 || added <= 0 {
            return None;
        }
        let surplus = length(field)? - (self.length - self.selection.length + added);
        let inserted = string(field, CFRange::new(self.selection.location, added))?;
        Some((inserted, surplus))
    }
}

/// Chromium counts the breaks between paragraphs in the length of a rich text field, but leaves them
/// out of positions and strings. So this ignores whitespace, and allows for the breaks in `text`. The
/// length still has to grow, or a cursor that moved over the same text would look like a paste.
fn is_paste(text: &str, inserted: &str, surplus: isize, blank: bool) -> bool {
    let breaks = text.trim().matches('\n').count().cast_signed();
    let solid = |text: &str| -> String { text.split_whitespace().collect() };
    (-isize::from(blank)..=breaks).contains(&surplus) && solid(inserted) == solid(text)
}

/// The process that receives keystrokes. This asks for nothing in its windows, and takes at most
/// `ANSWER_TIMEOUT`.
pub fn app() -> Option<i32> {
    let mut app = front_app()?;
    // A panel such as Spotlight can have the keyboard without being in front. When this process is
    // in front, macOS answers by calling AppKit on this thread, so do not ask.
    if !is_this_process(app) {
        let system = unsafe { AXUIElement::new_system_wide() };
        unsafe { system.set_messaging_timeout(ANSWER_TIMEOUT) };
        if let Some(focused) = read::<AXUIElement>(&system, "AXFocusedApplication") {
            unsafe { focused.pid((&mut app).into()) };
        }
    }
    Some(app)
}

fn is_this_process(app: i32) -> bool {
    app.cast_unsigned() == std::process::id()
}

/// Runs `question` about `app`. macOS answers one about this process by calling AppKit on the
/// asking thread, so that must be the main thread.
fn ask<T: Send + 'static>(
    app: i32,
    question: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    if is_this_process(app) {
        on_main_thread(|| Ok(question())).ok()?
    } else {
        question()
    }
}

fn selection(field: &AXUIElement) -> Option<CFRange> {
    let value = read::<AXValue>(field, "AXSelectedTextRange")?;
    let mut range = CFRange::new(0, 0);
    let read = unsafe { value.value(AXValueType::CFRange, NonNull::from(&mut range).cast()) };
    read.then_some(range)
}

fn length(field: &AXUIElement) -> Option<isize> {
    read::<CFNumber>(field, "AXNumberOfCharacters")?.as_isize()
}

fn string(field: &AXUIElement, mut range: CFRange) -> Option<String> {
    let range: NonNull<c_void> = NonNull::from(&mut range).cast();
    let range = unsafe { AXValue::new(AXValueType::CFRange, range) }?;
    let name = CFString::from_static_str("AXStringForRange");
    let string =
        copy(|value| unsafe { field.copy_parameterized_attribute_value(&name, &range, value) })?;
    Some(string.downcast::<CFString>().ok()?.to_string())
}

fn read<T: ConcreteType>(element: &AXUIElement, name: &'static str) -> Option<CFRetained<T>> {
    let name = CFString::from_static_str(name);
    copy(|value| unsafe { element.copy_attribute_value(&name, value) })?
        .downcast()
        .ok()
}

fn copy(request: impl FnOnce(NonNull<*const CFType>) -> AXError) -> Option<CFRetained<CFType>> {
    let mut value = null();
    let answer = request(NonNull::from(&mut value));
    let value = NonNull::new(value.cast_mut())?;
    // The caller owns a copied value.
    let value = unsafe { CFRetained::from_raw(value) };
    (answer == AXError::Success).then_some(value)
}

/// Unlike `NSWorkspace`, this stays current in a process without an AppKit event loop.
fn front_app() -> Option<i32> {
    unsafe extern "C" {
        fn GetFrontProcess(process: &mut [u32; 2]) -> i16;
        fn GetProcessPID(process: &[u32; 2], pid: &mut i32) -> i32;
    }
    let (mut process, mut pid) = ([0; 2], 0);
    let found =
        unsafe { GetFrontProcess(&mut process) == 0 && GetProcessPID(&process, &mut pid) == 0 };
    found.then_some(pid)
}

/// The app that has asked macOS to hide its keystrokes, as browsers do for a password field.
fn secure_input_app() -> Option<i32> {
    unsafe extern "C" {
        fn CGSessionCopyCurrentDictionary() -> Option<NonNull<CFDictionary<CFString, CFType>>>;
    }
    let session = unsafe { CFRetained::from_raw(CGSessionCopyCurrentDictionary()?) };
    session
        .get(&CFString::from_static_str("kCGSSessionSecureInputPID"))?
        .downcast::<CFNumber>()
        .ok()?
        .as_i32()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(app: i32, window: Option<i32>, field: Option<i32>) -> Target {
        let element = |id| Element(unsafe { AXUIElement::new_application(id) });
        Target {
            app,
            window: window.map(element),
            field: field.map(element),
        }
    }

    #[test]
    fn only_a_known_change_of_focus_counts() {
        let start = target(1, Some(10), Some(20));
        assert!(!start.differs(&target(1, Some(10), Some(20))));
        assert!(start.differs(&target(2, Some(10), Some(20))));
        assert!(start.differs(&target(1, Some(11), None)));
        assert!(start.differs(&target(1, Some(10), Some(21))));

        let unknown_field = target(1, Some(10), None);
        assert!(!unknown_field.differs(&start) && !start.differs(&unknown_field));
        let unknown = target(1, None, None);
        assert!(!unknown.differs(&start) && !start.differs(&unknown));
    }

    #[test]
    fn a_field_that_is_named_late_is_still_checked() {
        let start = target(1, Some(10), Some(20));
        let check = |fields: &[Option<i32>]| {
            let mut fields = fields.iter();
            start
                .check(|| Some(target(1, Some(10), *fields.next()?)))
                .err()
        };
        assert_eq!(check(&[None, Some(20), Some(20)]), None);
        assert_eq!(check(&[None, Some(21)]), Some(Skipped::FocusChanged));
        assert_eq!(check(&[Some(20), Some(21)]), Some(Skipped::FocusChanged));
    }

    #[test]
    fn a_paste_is_known_by_its_text_and_the_growth_of_the_field() {
        let text = "hello there";
        assert!(is_paste(text, text, 0, false));
        assert!(is_paste(text, " hello there ", 0, false));
        assert!(!is_paste(text, "hello", 0, false));
        // The cursor only moved over the same text.
        assert!(!is_paste(text, text, -11, false));
        assert!(!is_paste("x", "x", -1, false));
        // Something else arrived as well.
        assert!(!is_paste(text, text, 1, false));
    }

    /// The values are what Chromium gives for a ProseMirror editor.
    #[test]
    fn a_paste_into_a_rich_text_editor_is_known() {
        // The placeholder of the empty editor went away.
        assert!(is_paste("hello there", "hello there", -1, true));
        let paragraphs = "Hi Bob,\n\nThanks!";
        assert!(is_paste(paragraphs, "Hi Bob,Thanks!", 0, true));
        assert!(is_paste(paragraphs, "Hi Bob,Thanks!", 1, false));
    }

    #[test]
    fn a_window_that_is_gone_gets_no_paste() {
        let start = target(1, Some(10), Some(20));
        let check = |start: &Target| start.check(|| Some(target(1, None, None))).err();
        assert_eq!(check(&start), Some(Skipped::FocusChanged));
        assert_eq!(check(&target(1, None, None)), None);
    }
}
