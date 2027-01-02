//! Where a dictation should land: the window in front, and its control that has the keyboard. Many apps
//! have only one control for all their fields.

use std::path::Path;
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, HWINEVENTHOOK, IUIAutomation2, IUIAutomationElement, IUIAutomationTextPattern,
    SetWinEventHook, UIA_TextPatternId, UnhookWinEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_SYSTEM_FOREGROUND, EnumChildWindows, GUITHREADINFO, GetForegroundWindow,
    GetGUIThreadInfo, GetWindowThreadProcessId, PostMessageW, WINEVENT_OUTOFCONTEXT, WM_APP,
};
use windows::core::{BOOL, PWSTR, Result};

use super::window;
use crate::context::Unavailable;
use crate::paste::Skipped;

/// Limits each question to an app that does not respond.
const ANSWER_TIMEOUT: Duration = Duration::from_millis(500);

/// What receives keystrokes.
#[derive(Clone, PartialEq)]
pub struct Target {
    /// The numbers that Windows has for them.
    window: isize,
    control: isize,
}

impl Target {
    pub fn current() -> Option<Self> {
        let window = front()?;
        let mut thread = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: the pointer is valid. 0 is the thread of the window in front.
        let _ = unsafe { GetGUIThreadInfo(0, &mut thread) };
        Some(Self {
            window: window.0 as isize,
            control: thread.hwndFocus.0 as isize,
        })
    }

    /// Whether a paste would still go here.
    pub(super) fn check(&self) -> std::result::Result<(), Skipped> {
        if Self::current().as_ref() != Some(self) {
            return Err(Skipped::FocusChanged);
        }
        let is_secure = ask(|field| unsafe { field.CurrentIsPassword() });
        if is_secure.is_some_and(BOOL::as_bool) {
            return Err(Skipped::SecureField);
        }
        Ok(())
    }

    /// The thread that gets the keys.
    pub(super) fn thread(&self) -> u32 {
        // SAFETY: Windows checks the number.
        unsafe { GetWindowThreadProcessId(HWND(self.window as *mut _), None) }
    }
}

fn front() -> Option<HWND> {
    // SAFETY: it only returns a number.
    let window = unsafe { GetForegroundWindow() };
    (!window.is_invalid()).then_some(window)
}

/// The app that has the focus, by the name of its program, such as `notepad.exe`.
pub fn app() -> Option<String> {
    /// Has the windows of the apps from the store.
    const FRAME: &str = "applicationframehost.exe";
    let window = front()?;
    let host = process(window);
    let app = program(host)?;
    if app != FRAME {
        return Some(app);
    }
    /// Finds a process that is not this one, and puts it there.
    extern "system" fn other(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: the pointer of the caller, which waits.
        let found = unsafe { &mut *(found.0 as *mut u32) };
        let process = process(window);
        let is_other = process != *found;
        if is_other {
            *found = process;
        }
        (!is_other).into()
    }
    let mut inside = host;
    // SAFETY: the pointer is valid until this returns.
    unsafe {
        let _ = EnumChildWindows(Some(window), Some(other), LPARAM(&raw mut inside as isize));
    }
    program(inside)
}

fn process(window: HWND) -> u32 {
    let mut process = 0;
    // SAFETY: the pointer is valid, and Windows checks the window.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process
}

/// The file name of the program of a process, in lower case, because Windows does not tell them apart.
pub(super) fn program(process: u32) -> Option<String> {
    let mut path = [0; 1024];
    let mut length = path.len() as u32;
    // SAFETY: the length is that of `path`.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let path = PWSTR(path.as_mut_ptr());
        let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path, &mut length);
        let _ = CloseHandle(process);
        named.ok()?;
    }
    let path = String::from_utf16_lossy(&path[..length as usize]);
    Some(Path::new(&path).file_name()?.to_str()?.to_lowercase())
}

/// Calls back each time that another app has the focus. Returns at once if Windows does not tell.
pub fn watch_app(mut changed: impl FnMut()) {
    /// Windows calls this on the thread below, which then gets the message.
    extern "system" fn tell(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
        // SAFETY: without a window, it goes to this thread.
        let _ = unsafe { PostMessageW(None, WM_APP, WPARAM(0), LPARAM(0)) };
    }
    const EVENT: u32 = EVENT_SYSTEM_FOREGROUND;
    // SAFETY: the function stays, and this thread handles its messages below.
    let hook =
        unsafe { SetWinEventHook(EVENT, EVENT, None, Some(tell), 0, 0, WINEVENT_OUTOFCONTEXT) };
    if hook.is_invalid() {
        return;
    }
    let mut known = app();
    window::run(|message| {
        let now = app();
        if message == WM_APP && now != known {
            known = now;
            changed();
        }
    });
    // SAFETY: the hook is from above.
    let _ = unsafe { UnhookWinEvent(hook) };
}

/// The selection in the focused field, or the first one of several. Reads no more than `limit` UTF-16
/// units of it.
pub fn selected_text(limit: usize) -> std::result::Result<String, Unavailable> {
    let answer = ask(move |field| unsafe {
        if field.CurrentIsPassword()?.as_bool() {
            return Ok(Err(Unavailable::Protected));
        }
        let text: IUIAutomationTextPattern = field.GetCurrentPatternAs(UIA_TextPatternId)?;
        let selected = text.GetSelection()?;
        if selected.Length()? == 0 {
            return Ok(Err(Unavailable::Empty));
        }
        let selected = selected.GetElement(0)?.GetText(limit as i32)?;
        Ok(Ok(selected.to_string()))
    });
    answer.unwrap_or(Err(Unavailable::NoAnswer))
}

/// Asks the field that has the keyboard. `None` if its app does not tell, or not in time.
fn ask<T: Send + 'static>(
    question: impl FnOnce(&IUIAutomationElement) -> Result<T> + Send + 'static,
) -> Option<T> {
    let (sender, answer) = channel();
    // On a thread of its own, because nothing else can end a call to an app that hangs.
    thread::spawn(move || {
        let focused = || -> Result<IUIAutomationElement> {
            super::use_com()?;
            let limit = ANSWER_TIMEOUT.as_millis() as u32;
            // SAFETY: COM can be used now.
            unsafe {
                let automation: IUIAutomation2 =
                    CoCreateInstance(&CUIAutomation8, None, CLSCTX_ALL)?;
                automation.SetConnectionTimeout(limit)?;
                automation.SetTransactionTimeout(limit)?;
                automation.GetFocusedElement()
            }
        };
        let _ = sender.send(focused().and_then(|field| question(&field)));
    });
    answer.recv_timeout(ANSWER_TIMEOUT).ok()?.ok()
}
