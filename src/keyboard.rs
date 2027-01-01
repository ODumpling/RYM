use std::ffi::c_void;
use std::ptr::NonNull;

use anyhow::{Context, Result};
use core_graphics::event::CGKeyCode;
use objc2_core_foundation::{CFData, CFRetained, CFString, CFType};

const KEY_DOWN: u16 = 0;
const COMMAND: u32 = 1;
const NO_DEAD_KEYS: u32 = 1;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: &'static CFString;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> Option<NonNull<CFType>>;
    fn TISGetInputSourceProperty(source: &CFType, key: &CFString) -> Option<NonNull<c_void>>;
    fn LMGetKbdType() -> u8;
    fn KBGetLayoutType(keyboard: i16) -> u32;
    fn UCKeyTranslate(
        layout: *const u8,
        key: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead_keys: &mut u32,
        capacity: usize,
        length: &mut usize,
        output: *mut u16,
    ) -> i32;
}

/// The key that means V while Command is down. Call it on the main thread, as macOS requires.
pub fn paste_key() -> Result<CGKeyCode> {
    let layout = unsafe { TISCopyCurrentKeyboardLayoutInputSource() }
        .context("cannot read the keyboard layout")?;
    let layout = unsafe { CFRetained::from_raw(layout) };
    paste_key_in(&layout).context("the keyboard layout has no key for Command-V")
}

/// Whether the keyboard in use has the extra key beside the left Shift. Call it on the main thread.
pub fn is_iso() -> bool {
    unsafe { KBGetLayoutType(LMGetKbdType().into()) == u32::from_be_bytes(*b"ISO ") }
}

fn paste_key_in(layout: &CFType) -> Option<CGKeyCode> {
    (0..128).find(|&key| translate(layout, key, COMMAND).as_deref() == Some("v"))
}

/// What `key` types.
fn translate(layout: &CFType, key: CGKeyCode, modifiers: u32) -> Option<String> {
    let data = unsafe { TISGetInputSourceProperty(layout, kTISPropertyUnicodeKeyLayoutData) }?;
    let data = unsafe { data.cast::<CFData>().as_ref() };
    let (mut dead_keys, mut length, mut output) = (0, 0, [0; 4]);
    let status = unsafe {
        UCKeyTranslate(
            data.byte_ptr(),
            key,
            KEY_DOWN,
            modifiers,
            LMGetKbdType().into(),
            NO_DEAD_KEYS,
            &mut dead_keys,
            output.len(),
            &mut length,
            output.as_mut_ptr(),
        )
    };
    (status == 0).then(|| String::from_utf16_lossy(&output[..length]))
}

#[cfg(test)]
pub mod tests {
    use std::sync::Mutex;

    use objc2_core_foundation::{CFArray, CFDictionary};

    use super::*;

    const SHIFT: u32 = 2;
    /// macOS aborts when two threads ask for layouts at the same time, and each test has its own.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    unsafe extern "C" {
        static kTISPropertyInputSourceID: &'static CFString;
        fn TISCreateInputSourceList(
            filter: &CFDictionary<CFString, CFString>,
            all_installed: u8,
        ) -> Option<NonNull<CFArray<CFType>>>;
    }

    fn layout(layout: &str) -> CFRetained<CFType> {
        let id = CFString::from_str(&format!("com.apple.keylayout.{layout}"));
        let filter = CFDictionary::from_slices(&[unsafe { kTISPropertyInputSourceID }], &[&*id]);
        let found = unsafe { CFRetained::from_raw(TISCreateInputSourceList(&filter, 1).unwrap()) };
        found.get(0).expect(layout)
    }

    fn key(name: &str) -> Option<CGKeyCode> {
        let _guard = ONE_AT_A_TIME.lock().unwrap();
        paste_key_in(&layout(name))
    }

    /// What `key` types on a layout of macOS.
    pub fn character(name: &str, key: CGKeyCode, shift: bool) -> String {
        let _guard = ONE_AT_A_TIME.lock().unwrap();
        translate(&layout(name), key, if shift { SHIFT } else { 0 }).unwrap()
    }

    #[test]
    fn the_paste_key_follows_the_layout() {
        assert_eq!(key("US"), Some(9));
        assert_eq!(key("Dvorak"), Some(47));
        assert_eq!(key("DVORAK-QWERTYCMD"), Some(9));
        assert_eq!(key("Russian"), Some(9));
    }
}
