//! A window that nobody sees. Windows sends some things only to a window.

use std::sync::Once;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, HWND_MESSAGE, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx,
    PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassW, SetWindowLongPtrW, WINDOW_EX_STYLE,
    WINDOW_STYLE, WNDCLASSW,
};
use windows::core::{Result, w};

/// Gets a message and its two parameters. Returns whether it has dealt with it.
type Handler = dyn Fn(u32, WPARAM, LPARAM) -> bool;

/// It gets its messages while its thread is in [`pump`] or [`run`].
pub struct Window {
    handle: HWND,
    /// In a box of its own, because the window has the address.
    _handler: Box<Box<Handler>>,
}

impl Window {
    pub fn new(handler: impl Fn(u32, WPARAM, LPARAM) -> bool + 'static) -> Result<Self> {
        static CLASS: Once = Once::new();
        let class = w!("RYM");
        let handler: Box<Box<Handler>> = Box::new(Box::new(handler));
        // SAFETY: the class stays as long as the process, and the handler as long as the window.
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            CLASS.call_once(|| {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(receive),
                    lpszClassName: class,
                    hInstance: instance,
                    ..Default::default()
                });
            });
            let handle = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )?;
            SetWindowLongPtrW(handle, GWLP_USERDATA, &raw const *handler as isize);
            Ok(Self {
                handle,
                _handler: handler,
            })
        }
    }

    pub fn handle(&self) -> HWND {
        self.handle
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: the window is of this thread, because its handle keeps this from any other.
        let _ = unsafe { DestroyWindow(self.handle) };
    }
}

extern "system" fn receive(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: it is zero, or the handler that lives as long as the window.
    unsafe {
        let handler = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Box<Handler>;
        if let Some(handler) = handler.as_ref()
            && handler(message, w, l)
        {
            return LRESULT(0);
        }
        DefWindowProcW(window, message, w, l)
    }
}

/// Hands the windows of this thread their messages for this long.
pub fn pump(time: Duration) {
    let end = Instant::now() + time;
    let mut message = MSG::default();
    loop {
        let left = end.saturating_duration_since(Instant::now());
        // SAFETY: the pointer is valid.
        unsafe {
            let left = left.as_millis() as u32;
            MsgWaitForMultipleObjectsEx(None, left, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        if left.is_zero() {
            return;
        }
    }
}

/// Hands the windows of this thread their messages until `WM_QUIT`. The others come to `other`.
pub fn run(mut other: impl FnMut(u32)) {
    let mut message = MSG::default();
    // SAFETY: the pointer is valid. Without a window, there is no error either.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        if message.hwnd.is_invalid() {
            other(message.message);
        }
        // SAFETY: the message is one from Windows.
        unsafe { DispatchMessageW(&message) };
    }
}
