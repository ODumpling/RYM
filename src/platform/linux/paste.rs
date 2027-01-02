//! Pastes through the clipboards of Wayland, and gives back what was on them.

use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};

use crate::context::Unavailable;
use crate::paste::{Delivery, Skipped};
use crate::platform::target::Target;
use crate::platform::wayland::{Clipboard, Contents, Desktop, Offered};

/// How long an app has to read the text before the old clipboard returns.
const LOAN: Duration = Duration::from_secs(2);
/// Some apps read more than once for one paste.
const MORE: Duration = Duration::from_millis(100);
const POLL: Duration = Duration::from_millis(5);

const TEXT: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
];
/// Tells clipboard managers not to keep the contents. Password managers use it too.
const PRIVATE: &str = "x-kde-passwordManagerHint";

/// Terminals paste what was selected last, so the text goes there too. They would paste something else
/// otherwise. An X11 app then forgets its own selection, and gets the text beside it.
const BOTH: [Clipboard; 2] = [Clipboard::Copied, Clipboard::Selected];

/// Picks the focused window as the destination. The result pastes there, and blocks its thread for
/// up to `LOAN`.
pub fn aim() -> impl FnOnce(&str) -> Result<Delivery> + Send {
    let target = Target::current();
    move |text| deliver(text, target)
}

fn deliver(text: &str, target: Option<Target>) -> Result<Delivery> {
    ensure!(!text.is_empty(), "no text to paste");
    let desktop = Desktop::connect()?;
    let _loan = clipboard();
    let Some(target) = target else {
        return Ok(Delivery::Skipped(Skipped::FocusChanged));
    };
    if let Err(reason) = target.check(&desktop) {
        return Ok(Delivery::Skipped(reason));
    }
    let versions = || -> Result<_> { Ok([desktop.version(BOTH[0])?, desktop.version(BOTH[1])?]) };
    let version = versions()?;
    let old = BOTH.map(|clipboard| contents(&desktop, clipboard));
    let [copied, selected] = old;
    let old = [
        copied.context("cannot read the clipboard")?,
        // Nobody misses a selection that its app does not tell any more.
        selected.unwrap_or_default(),
    ];
    ensure!(
        versions()? == version,
        "the clipboard changed just before the paste"
    );
    let text = Arc::new(private(text));
    let mut ours = Vec::new();
    for clipboard in BOTH {
        ours.push(desktop.offer(clipboard, text.clone())?);
    }
    let delivery = send(&desktop, &target, &ours);
    give_back(&desktop, &ours, old)?;
    delivery
}

fn private(text: &str) -> Contents {
    let text = TEXT.map(|kind| (kind.to_owned(), text.as_bytes().to_vec()));
    let mark = (PRIVATE.to_owned(), b"secret".to_vec());
    text.into_iter().chain([mark]).collect()
}

/// Sends the paste shortcut and waits until an app takes the text.
fn send(desktop: &Desktop, target: &Target, ours: &[Offered]) -> Result<Delivery> {
    // A clipboard manager reads whatever is new at once. It is not the app that gets the paste.
    settle(ours);
    if let Err(reason) = target.check(desktop) {
        return Ok(Delivery::Skipped(reason));
    }
    ensure!(
        !ours.iter().any(Offered::is_replaced),
        "the clipboard changed just before the paste"
    );
    let count = || ours.iter().map(|ours| ours.reads().0).sum::<u32>();
    let before = count();
    desktop.press_paste()?;
    let deadline = Instant::now() + LOAN;
    while Instant::now() < deadline {
        if count() > before {
            settle(ours);
            return Ok(Delivery::Confirmed);
        }
        thread::sleep(POLL);
    }
    Ok(Delivery::Unconfirmed)
}

/// Returns when nobody has read the text for a moment.
fn settle(ours: &[Offered]) {
    let started = Instant::now();
    while started.elapsed() < LOAN {
        let last = ours.iter().filter_map(|ours| ours.reads().1).max();
        if last.unwrap_or(started).max(started).elapsed() >= MORE {
            return;
        }
        thread::sleep(POLL);
    }
}

/// Puts the old contents back, unless something newer was copied.
fn give_back(desktop: &Desktop, ours: &[Offered], old: [Contents; 2]) -> Result<()> {
    desktop.sync()?;
    for ((ours, clipboard), old) in ours.iter().zip(BOTH).zip(old) {
        // Without contents, the clipboard is empty again when `ours` is dropped.
        if !ours.is_replaced() && !old.is_empty() {
            keep(clipboard, &old).context("cannot restore the clipboard")?;
        }
    }
    Ok(())
}

/// All that the clipboard has now.
fn contents(desktop: &Desktop, clipboard: Clipboard) -> Result<Contents> {
    let types = desktop.types(clipboard)?;
    // An app offers the same image in many formats, and makes each of them when it is asked.
    let has_png = types.iter().any(|kind| kind == "image/png");
    let wanted = |kind: &&String| {
        !has_png || !kind.starts_with("image/") || *kind == "image/png" || *kind == "image/svg+xml"
    };
    let (mut contents, mut failed) = (Contents::new(), None);
    for kind in types.iter().filter(wanted) {
        match desktop.read(clipboard, kind) {
            Ok(data) => contents.push((kind.clone(), data)),
            Err(error) => {
                failed = Some(error);
                // The others would each take as long.
                break;
            }
        }
    }
    match failed {
        Some(error) if contents.is_empty() => Err(error),
        _ => Ok(contents),
    }
}

/// The argument that makes this program a [holder](hold_clipboard).
const HOLD: &str = "--hold-clipboard";

/// Leaves `contents` on the clipboard, even after this process ends. On Wayland, they are gone with the
/// process that put them there. So another one does.
fn keep(clipboard: Clipboard, contents: &Contents) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let name = match clipboard {
        Clipboard::Copied => "copied",
        Clipboard::Selected => "selected",
    };
    // The file may have been replaced by an update, and this is still the same program.
    let mut holder = Command::new("/proc/self/exe")
        .args([HOLD, name])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // Control-C in the terminal of RYM is not for it.
        .process_group(0)
        .spawn()?;
    let sent = write(holder.stdin.take().context("no input")?, contents);
    let mut ready = Vec::new();
    let output = holder.stdout.take().context("no output")?;
    let held = output.take(1).read_to_end(&mut ready);
    // It must not stay as a zombie when it ends.
    thread::spawn(move || holder.wait());
    sent?;
    held?;
    ensure!(!ready.is_empty(), "the clipboard cannot be kept");
    Ok(())
}

fn write(mut to: impl Write, contents: &Contents) -> io::Result<()> {
    for part in contents
        .iter()
        .flat_map(|(kind, data)| [kind.as_bytes(), data])
    {
        to.write_all(&(part.len() as u64).to_le_bytes())?;
        to.write_all(part)?;
    }
    Ok(())
}

fn read(mut from: impl Read) -> Result<Contents> {
    let mut all = Vec::new();
    from.read_to_end(&mut all)?;
    let (mut rest, mut parts) = (&all[..], Vec::new());
    while let Some((length, after)) = rest.split_first_chunk() {
        let length = usize::try_from(u64::from_le_bytes(*length))?;
        let (part, after) = after
            .split_at_checked(length)
            .context("the contents are cut off")?;
        parts.push(part.to_vec());
        rest = after;
    }
    let (pairs, []) = parts.as_chunks::<2>() else {
        anyhow::bail!("the contents are cut off");
    };
    let pair = |[kind, data]: &[Vec<u8>; 2]| Ok((String::from_utf8(kind.clone())?, data.clone()));
    pairs.iter().map(pair).collect()
}

/// A program that pastes must call this first. It does not return if this process was started only to
/// keep the contents of a clipboard, and ends with them.
pub fn hold_clipboard() {
    let mut arguments = std::env::args().skip(1);
    if arguments.next().as_deref() != Some(HOLD) {
        return;
    }
    let clipboard = match arguments.next().as_deref() {
        Some("selected") => Clipboard::Selected,
        _ => Clipboard::Copied,
    };
    let held = || -> Result<()> {
        let contents = Arc::new(read(io::stdin().lock())?);
        let desktop = Desktop::connect()?;
        let held = desktop.offer(clipboard, contents)?;
        io::stdout().write_all(b"1")?;
        io::stdout().flush()?;
        desktop.wait_until_replaced(&held);
        Ok(())
    };
    std::process::exit(held().is_err().into());
}

pub fn ensure_access() -> Result<()> {
    Desktop::connect().map(drop)
}

/// Held while the clipboard has a text of ours, so that no other take reads that as the user's.
fn clipboard() -> MutexGuard<'static, ()> {
    static LOAN: Mutex<()> = Mutex::new(());
    LOAN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The text that the user copied last, unless its app marked it as private, as password managers do.
pub(crate) fn copied_text() -> Result<String, Unavailable> {
    let _no_loan = clipboard();
    let desktop = Desktop::connect().map_err(|_| Unavailable::NoAnswer)?;
    let types = desktop.types(Clipboard::Copied);
    let types = types.map_err(|_| Unavailable::NoAnswer)?;
    let has = |kind: &str| types.iter().any(|has| has == kind);
    if types.is_empty() {
        return Err(Unavailable::Empty);
    }
    if has(PRIVATE) {
        return Err(Unavailable::Protected);
    }
    // File managers add the names of the files as text.
    if has("text/uri-list") {
        return Err(Unavailable::NotText);
    }
    let kind = TEXT.into_iter().find(|kind| has(kind));
    let text = desktop.read(Clipboard::Copied, kind.ok_or(Unavailable::NotText)?);
    String::from_utf8(text.map_err(|_| Unavailable::NoAnswer)?).map_err(|_| Unavailable::NotText)
}

/// Puts `text` on the clipboard for the user.
pub fn copy(text: &str) -> Result<()> {
    let text = TEXT.map(|kind| (kind.to_owned(), text.as_bytes().to_vec()));
    keep(Clipboard::Copied, &text.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_holder_gets_what_was_on_the_clipboard() {
        let contents = vec![
            ("text/plain".to_owned(), "caf\u{e9}".as_bytes().to_vec()),
            ("image/png".to_owned(), vec![0, 255, 1, 254]),
            ("empty".to_owned(), Vec::new()),
        ];
        let mut sent = Vec::new();
        write(&mut sent, &contents).unwrap();
        assert_eq!(read(&sent[..]).unwrap(), contents);
        assert!(read(&sent[..sent.len() - 9]).is_err());
    }
}
