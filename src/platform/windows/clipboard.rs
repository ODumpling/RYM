//! What is on the clipboard of Windows, and a text that an app gets only when it asks for it.

use std::cell::Cell;
use std::ffi::c_void;
use std::rc::Rc;
use std::slice;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardOwner,
    OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{
    CF_BITMAP, CF_DIB, CF_DIBV5, CF_DSPBITMAP, CF_DSPENHMETAFILE, CF_DSPMETAFILEPICT,
    CF_ENHMETAFILE, CF_GDIOBJFIRST, CF_GDIOBJLAST, CF_METAFILEPICT, CF_OEMTEXT, CF_OWNERDISPLAY,
    CF_PALETTE, CF_PRIVATEFIRST, CF_PRIVATELAST, CF_TEXT, CF_UNICODETEXT,
};
use windows::Win32::UI::WindowsAndMessaging::WM_RENDERFORMAT;
use windows::core::{PCWSTR, w};

use super::window::{self, Window};

/// Each format, and its data.
pub type Contents = Vec<(u32, Vec<u8>)>;

pub const TEXT: u32 = CF_UNICODETEXT.0 as u32;

/// Tell clipboard managers and the history of Windows not to keep the contents. Password managers use
/// them too. The first two only have to be there, and the others say no with a zero.
const MARKS: [PCWSTR; 2] = [
    w!("ExcludeClipboardContentFromMonitorProcessing"),
    w!("Clipboard Viewer Ignore"),
];
const ANSWERS: [PCWSTR; 2] = [
    w!("CanIncludeInClipboardHistory"),
    w!("CanUploadToCloudClipboard"),
];

/// Another app has the clipboard only for a moment, unless it hangs.
const PATIENCE: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_millis(5);

/// The clipboard, for this process alone until this is dropped.
pub struct Clipboard(());

impl Clipboard {
    pub fn open() -> Result<Self> {
        Self::open_for(None)
    }

    fn open_for(owner: Option<&Window>) -> Result<Self> {
        let started = Instant::now();
        loop {
            // SAFETY: the window lives.
            let opened = unsafe { OpenClipboard(owner.map(Window::handle)) };
            match opened {
                Ok(()) => return Ok(Self(())),
                Err(error) if started.elapsed() >= PATIENCE => {
                    return Err(error).context("another app does not let go of the clipboard");
                }
                // The other app may wait for the text of this window.
                Err(_) if owner.is_some() => window::pump(RETRY),
                Err(_) => thread::sleep(RETRY),
            }
        }
    }

    /// In the order in which the app prefers them. Windows adds more at the end.
    pub fn formats(&self) -> Vec<u32> {
        // SAFETY: the clipboard is open.
        let next = |format: &u32| unsafe { EnumClipboardFormats(*format) };
        let all = std::iter::successors(Some(0), |format| Some(next(format)));
        all.skip(1).take_while(|format| *format != 0).collect()
    }

    /// `None` if it is not there, or not plain data.
    pub fn read(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: the clipboard owns the data, and is open. Windows checks the handle.
        unsafe {
            let data = HGLOBAL(GetClipboardData(format).ok()?.0);
            let start = GlobalLock(data);
            if start.is_null() {
                return None;
            }
            let bytes = slice::from_raw_parts(start.cast::<u8>(), GlobalSize(data)).to_vec();
            let _ = GlobalUnlock(data);
            Some(bytes)
        }
    }

    pub fn text(&self) -> Option<String> {
        let bytes = self.read(TEXT)?;
        let (units, _) = bytes.as_chunks();
        let units = units.iter().copied().map(u16::from_le_bytes);
        let text: Vec<u16> = units.take_while(|unit| *unit != 0).collect();
        Some(String::from_utf16_lossy(&text))
    }

    /// Whether the app that copied this asked others not to keep it.
    pub fn is_private(&self) -> bool {
        let formats = self.formats();
        let is_marked = MARKS.into_iter().map(register);
        let says_no = |name| {
            self.read(register(name))
                .is_some_and(|no| no.iter().all(|b| *b == 0))
        };
        is_marked.into_iter().any(|mark| formats.contains(&mark)) || says_no(ANSWERS[0])
    }

    /// All that can be given back later.
    fn contents(&self) -> Result<Contents> {
        let formats = self.formats();
        let wanted = formats.iter().filter(|format| is_kept(**format, &formats));
        let contents = wanted.filter_map(|format| Some((*format, self.read(*format)?)));
        let contents: Contents = contents.collect();
        ensure!(
            formats.is_empty() || !contents.is_empty(),
            "cannot read the clipboard"
        );
        Ok(contents)
    }

    fn replace(&self, contents: &Contents) -> Result<()> {
        // SAFETY: the clipboard is open.
        unsafe { EmptyClipboard()? };
        contents
            .iter()
            .try_for_each(|(format, data)| put(*format, data))
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: this opened it.
        let _ = unsafe { CloseClipboard() };
    }
}

/// Whether the data of this format is memory, and not what Windows makes from another one of `all`.
fn is_kept(format: u32, all: &[u32]) -> bool {
    let is = |kind: windows::Win32::System::Ole::CLIPBOARD_FORMAT| u32::from(kind.0) == format;
    // These are numbers of pictures, or have a meaning only for the app that copied.
    let objects = [
        CF_BITMAP,
        CF_PALETTE,
        CF_METAFILEPICT,
        CF_ENHMETAFILE,
        CF_OWNERDISPLAY,
        CF_DSPBITMAP,
        CF_DSPMETAFILEPICT,
        CF_DSPENHMETAFILE,
    ];
    let own = u32::from(CF_PRIVATEFIRST.0)..=u32::from(CF_PRIVATELAST.0);
    let drawn = u32::from(CF_GDIOBJFIRST.0)..=u32::from(CF_GDIOBJLAST.0);
    if objects.into_iter().any(is) || own.contains(&format) || drawn.contains(&format) {
        return false;
    }
    if is(CF_TEXT) || is(CF_OEMTEXT) {
        return !all.contains(&TEXT);
    }
    // Windows makes each of these two from the other, and lists it later.
    let images = [CF_DIB, CF_DIBV5].map(|kind| u32::from(kind.0));
    let first = all.iter().find(|format| images.contains(format));
    !images.contains(&format) || first == Some(&format)
}

fn register(name: PCWSTR) -> u32 {
    // SAFETY: the name is valid. It always gets the same number.
    unsafe { RegisterClipboardFormatW(name) }
}

/// Needs an open clipboard, or the message that asks for the data.
fn put(format: u32, data: &[u8]) -> Result<()> {
    // SAFETY: the memory has room for the data, and belongs to Windows afterwards, or to nobody.
    unsafe {
        // An empty one could not be locked.
        let memory = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1))?;
        let start: *mut c_void = GlobalLock(memory);
        ensure!(!start.is_null(), "no memory for the clipboard");
        start.cast::<u8>().write(0);
        start
            .cast::<u8>()
            .copy_from_nonoverlapping(data.as_ptr(), data.len());
        let _ = GlobalUnlock(memory);
        if let Err(error) = SetClipboardData(format, Some(HANDLE(memory.0))) {
            let _ = GlobalFree(Some(memory));
            return Err(error).context("cannot write to the clipboard");
        }
    }
    Ok(())
}

fn encode(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().chain([0]);
    units.flat_map(u16::to_le_bytes).collect()
}

/// Puts `text` there for the user. It stays when this process ends.
pub fn copy(text: &str) -> Result<()> {
    // Without one, Windows may refuse the text.
    let window = Window::new(|_, _, _| false)?;
    Clipboard::open_for(Some(&window))?.replace(&vec![(TEXT, encode(text))])
}

/// A text of RYM that is on the clipboard for a moment. Windows asks for it when the first app reads it,
/// which is while this thread is in [`pump`](window::pump).
pub struct Offered {
    window: Window,
    /// How often an app read it. Windows gives it to the next one by itself, until `offer_again`.
    reads: Rc<Cell<u32>>,
}

impl Offered {
    /// Takes the place of what is there, which it returns.
    pub fn new(text: &str) -> Result<(Self, Contents)> {
        let reads = Rc::new(Cell::new(0));
        let (read, text) = (reads.clone(), encode(text));
        let window = Window::new(move |message, format, _| {
            if message != WM_RENDERFORMAT || format.0 != TEXT as usize {
                return false;
            }
            if put(TEXT, &text).is_ok() {
                read.set(read.get() + 1);
            }
            true
        })?;
        let offered = Self { window, reads };
        let clipboard = Clipboard::open_for(Some(&offered.window))?;
        let old = clipboard.contents()?;
        // SAFETY: the clipboard is open.
        unsafe { EmptyClipboard()? };
        offered.promise();
        // It also works without them, but then others can keep the text.
        for name in MARKS.into_iter().chain(ANSWERS) {
            let _ = put(register(name), &0_u32.to_le_bytes());
        }
        Ok((offered, old))
    }

    /// Needs an open clipboard that belongs to the window.
    fn promise(&self) {
        // SAFETY: as above. It returns no handle, which looks like an error.
        let _ = unsafe { SetClipboardData(TEXT, None) };
    }

    pub fn reads(&self) -> u32 {
        self.reads.get()
    }

    /// Has Windows ask for the text again when the next app reads it.
    pub fn offer_again(&self) -> Result<()> {
        let _clipboard = Clipboard::open_for(Some(&self.window))?;
        if !self.is_replaced() {
            self.promise();
        }
        Ok(())
    }

    /// Whether somebody has copied something newer.
    pub fn is_replaced(&self) -> bool {
        // SAFETY: it only returns a number.
        let owner = unsafe { GetClipboardOwner() };
        owner.ok() != Some(self.window.handle())
    }

    /// Puts the old contents back, unless something newer was copied.
    pub fn give_back(self, old: &Contents) -> Result<()> {
        let clipboard = Clipboard::open_for(Some(&self.window))?;
        if !self.is_replaced() {
            clipboard.replace(old)?;
        }
        Ok(())
    }
}
