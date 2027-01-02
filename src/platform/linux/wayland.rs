//! The connection to the Wayland desktop: which window has the focus, the clipboards, and a keyboard
//! to send the paste with.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use wayland_client::backend::ObjectId;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_keyboard::KeymapFormat;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::{
    self, ZwpVirtualKeyboardManagerV1,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::{
    self, ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_device_v1::{
    self as device, ZwlrDataControlDeviceV1 as Device,
};
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_manager_v1::{
    self, ZwlrDataControlManagerV1,
};
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_offer_v1::{
    self, ZwlrDataControlOfferV1 as Offer,
};
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_source_v1::{
    self, ZwlrDataControlSourceV1 as Source,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
    self as toplevel, ZwlrForeignToplevelHandleV1 as Toplevel,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{
    self as toplevels, ZwlrForeignToplevelManagerV1 as Toplevels,
};

/// How long the desktop has to answer. It usually takes less than a millisecond.
const ANSWER: Duration = Duration::from_secs(1);
/// How long an app has to go on with the contents of a clipboard.
const PIECE: Duration = Duration::from_millis(500);

/// A window for as long as it is open.
#[derive(Clone, Debug, PartialEq)]
pub struct Window(ObjectId);

/// What was copied, and what was selected last, which a middle click pastes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clipboard {
    Copied,
    Selected,
}

/// The contents of a clipboard in all of their types.
pub type Contents = Vec<(String, Vec<u8>)>;

/// One connection, with a thread that reads the events. Every process has at most one that works.
pub struct Desktop {
    connection: Connection,
    queue: QueueHandle<Events>,
    clipboards: ZwlrDataControlManagerV1,
    device: Device,
    keyboards: ZwpVirtualKeyboardManagerV1,
    seat: WlSeat,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// What the desktop has said so far can be half of a change. So this is kept until it is `Done`.
    windows: HashMap<ObjectId, Focus>,
    copied: Selection,
    selected: Selection,
    /// The types of the offers, which come before it is known what they are for.
    offers: HashMap<ObjectId, Vec<String>>,
    /// The number of the last question that was answered.
    answered: u32,
    asked: u32,
    /// The connection is of no more use.
    lost: bool,
}

#[derive(Default)]
struct Focus {
    next: bool,
    now: bool,
    /// The ID of the app, which its windows give to the desktop.
    app: String,
}

#[derive(Default)]
struct Selection {
    offer: Option<(Offer, Vec<String>)>,
    /// Counts the changes.
    version: u64,
}

impl State {
    fn app(&self) -> Option<&str> {
        let focused = self.windows.values().find(|window| window.now)?;
        Some(&focused.app)
    }

    fn selection(&mut self, clipboard: Clipboard) -> &mut Selection {
        match clipboard {
            Clipboard::Copied => &mut self.copied,
            Clipboard::Selected => &mut self.selected,
        }
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Desktop {
    /// The connection of this process. It is made the first time, and again if the desktop restarted.
    pub fn connect() -> Result<Arc<Self>> {
        static DESKTOP: Mutex<Option<Arc<Desktop>>> = Mutex::new(None);
        let mut desktop = DESKTOP.lock().unwrap_or_else(PoisonError::into_inner);
        match &*desktop {
            Some(desktop) if !desktop.shared.state().lost => Ok(desktop.clone()),
            _ => Ok(desktop.insert(Arc::new(Self::new()?)).clone()),
        }
    }

    fn new() -> Result<Self> {
        let connection = Connection::connect_to_env()
            .context("RYM needs a Wayland desktop, and cannot connect to one")?;
        let (globals, mut events) = registry_queue_init::<Events>(&connection)
            .context("cannot talk to the Wayland desktop")?;
        let queue = events.handle();
        let missing = |what: &str| {
            format!(
                "this desktop does not let RYM {what}; Hyprland, Sway and others with the protocols \
                 of wlroots do"
            )
        };
        let clipboards: ZwlrDataControlManagerV1 = globals
            .bind(&queue, 2..=2, ())
            .with_context(|| missing("use the clipboard"))?;
        let keyboards = globals
            .bind(&queue, 1..=1, ())
            .with_context(|| missing("send the paste shortcut"))?;
        let _: Toplevels = globals
            .bind(&queue, 1..=3, ())
            .with_context(|| missing("see which window has the focus"))?;
        let seat = globals
            .bind(&queue, 1..=1, ())
            .with_context(|| missing("find the keyboard"))?;
        let device = clipboards.get_data_device(&seat, &queue, ());
        let shared = Arc::new(Shared::default());
        let desktop = Self {
            connection,
            queue,
            clipboards,
            device,
            keyboards,
            seat,
            shared: shared.clone(),
        };
        thread::Builder::new()
            .name("wayland".to_owned())
            .spawn(move || {
                let mut state = Events(shared.clone());
                while events.blocking_dispatch(&mut state).is_ok() {}
                shared.state().lost = true;
                shared.changed.notify_all();
            })?;
        desktop.sync()?;
        Ok(desktop)
    }

    /// Returns once the desktop has done all that came before, and RYM knows about it.
    pub fn sync(&self) -> Result<()> {
        let question = {
            let mut state = self.shared.state();
            state.asked += 1;
            // While the lock is held, so that the questions are sent in order.
            self.connection.display().sync(&self.queue, state.asked);
            state.asked
        };
        self.connection
            .flush()
            .context("the Wayland desktop is gone")?;
        let waiting = |state: &mut State| !state.lost && state.answered < question;
        let changed = &self.shared.changed;
        let (state, waited) = changed
            .wait_timeout_while(self.shared.state(), ANSWER, waiting)
            .unwrap_or_else(PoisonError::into_inner);
        ensure!(!state.lost, "the Wayland desktop is gone");
        ensure!(!waited.timed_out(), "the Wayland desktop does not answer");
        Ok(())
    }

    pub fn focused(&self) -> Result<Option<Window>> {
        self.sync()?;
        let state = self.shared.state();
        let mut windows = state.windows.iter();
        let focused = windows.find(|(_, focus)| focus.now);
        Ok(focused.map(|(id, _)| Window(id.clone())))
    }

    /// The app that has the focus.
    pub fn app(&self) -> Result<Option<String>> {
        self.sync()?;
        Ok(self.shared.state().app().map(str::to_owned))
    }

    /// Waits until another app than `known` has the focus. An error if the desktop is gone.
    pub fn next_app(&self, known: Option<&str>) -> Result<Option<String>> {
        let same = |state: &mut State| !state.lost && state.app() == known;
        let state = self.shared.changed.wait_while(self.shared.state(), same);
        let state = state.unwrap_or_else(PoisonError::into_inner);
        ensure!(!state.lost, "the Wayland desktop is gone");
        Ok(state.app().map(str::to_owned))
    }

    /// Changes whenever anything is put on this clipboard.
    pub fn version(&self, clipboard: Clipboard) -> Result<u64> {
        self.sync()?;
        Ok(self.shared.state().selection(clipboard).version)
    }

    /// The types that the clipboard has now.
    pub fn types(&self, clipboard: Clipboard) -> Result<Vec<String>> {
        self.sync()?;
        let mut state = self.shared.state();
        let offer = &state.selection(clipboard).offer;
        Ok(offer
            .as_ref()
            .map_or_else(Vec::new, |(_, types)| types.clone()))
    }

    /// What the clipboard has now in one of its types. The app that it is from must answer.
    pub fn read(&self, clipboard: Clipboard, kind: &str) -> Result<Vec<u8>> {
        let (reader, writer) = io::pipe()?;
        {
            let mut state = self.shared.state();
            let offer = &state.selection(clipboard).offer;
            let (offer, _) = offer.as_ref().context("the clipboard is empty")?;
            offer.receive(kind.to_owned(), writer.as_fd());
        }
        self.connection.flush()?;
        // Only the app may have it now, or the end never comes.
        drop(writer);
        read_all(reader)
    }

    /// Puts `contents` on the clipboard until something else comes, or this is dropped.
    pub fn offer(&self, clipboard: Clipboard, contents: Arc<Contents>) -> Result<Offered> {
        let reads = Arc::<Reads>::default();
        let held = Held {
            contents: contents.clone(),
            reads: reads.clone(),
        };
        let source = self.clipboards.create_data_source(&self.queue, held);
        for (kind, _) in contents.iter() {
            source.offer(kind.clone());
        }
        match clipboard {
            Clipboard::Copied => self.device.set_selection(Some(&source)),
            Clipboard::Selected => self.device.set_primary_selection(Some(&source)),
        }
        let offered = Offered {
            source,
            reads,
            connection: self.connection.clone(),
        };
        self.sync()?;
        Ok(offered)
    }

    /// Returns when something else is on the clipboard, or the desktop is gone.
    pub fn wait_until_replaced(&self, offered: &Offered) {
        let held = |state: &mut State| !state.lost && !offered.is_replaced();
        let waited = self.shared.changed.wait_while(self.shared.state(), held);
        drop(waited);
    }

    /// Presses Shift and Insert, which pastes in every layout, and in terminals too. Most of them take
    /// what was selected last, and other apps what was copied.
    pub fn press_paste(&self) -> Result<()> {
        const SHIFT: u32 = 42;
        const INSERT: u32 = 110;
        const SHIFT_DOWN: u32 = 1;
        /// A whole keyboard, because GTK 3 runs no shortcut of one that has only these two keys.
        const KEYMAP: &str = r#"xkb_keymap {
            xkb_keycodes { include "evdev+aliases(qwerty)" };
            xkb_types { include "complete" };
            xkb_compatibility { include "complete" };
            xkb_symbols { include "pc+us+inet(evdev)" };
        };"#;
        let keymap = in_memory(&[KEYMAP.as_bytes(), &[0]].concat())?;
        let keyboard = self
            .keyboards
            .create_virtual_keyboard(&self.seat, &self.queue, ());
        let format = KeymapFormat::XkbV1.into();
        keyboard.keymap(format, keymap.as_fd(), KEYMAP.len() as u32 + 1);
        let started = Instant::now();
        let key = |key, down| {
            keyboard.key(started.elapsed().as_millis() as u32, key, u32::from(down));
        };
        key(SHIFT, true);
        keyboard.modifiers(SHIFT_DOWN, 0, 0, 0);
        key(INSERT, true);
        key(INSERT, false);
        key(SHIFT, false);
        keyboard.modifiers(0, 0, 0, 0);
        // The desktop has to know the keymap and the keys before the keyboard goes.
        let pressed = self.sync();
        keyboard.destroy();
        self.connection.flush()?;
        pressed
    }
}

/// A file without a name, which the desktop can map.
fn in_memory(bytes: &[u8]) -> Result<File> {
    // SAFETY: the name is valid, and the new descriptor belongs to nobody else.
    let mut file = unsafe {
        let file = libc::memfd_create(c"rym".as_ptr(), libc::MFD_CLOEXEC);
        if file < 0 {
            return Err(io::Error::last_os_error()).context("cannot make a keymap");
        }
        File::from(OwnedFd::from_raw_fd(file))
    };
    file.write_all(bytes)?;
    Ok(file)
}

fn read_all(mut pipe: io::PipeReader) -> Result<Vec<u8>> {
    let (mut all, mut piece) = (Vec::new(), [0; 1 << 16]);
    loop {
        let mut poll = libc::pollfd {
            fd: pipe.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: the pointer is to one `pollfd`.
        match unsafe { libc::poll(&mut poll, 1, PIECE.as_millis() as i32) } {
            0 => bail!("the app that was copied from does not answer"),
            1.. => match pipe.read(&mut piece)? {
                0 => return Ok(all),
                length => all.extend_from_slice(&piece[..length]),
            },
            _ => {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error.into());
                }
            }
        }
    }
}

/// Contents of ours on a clipboard.
pub struct Offered {
    source: Source,
    reads: Arc<Reads>,
    connection: Connection,
}

impl Offered {
    /// How often an app took the contents, and when it last did.
    pub fn reads(&self) -> (u32, Option<Instant>) {
        let taken = self.reads.taken();
        (taken.count, taken.last)
    }

    /// Whether something else is on the clipboard now. Call [`Desktop::sync`] first.
    pub fn is_replaced(&self) -> bool {
        let taken = self.reads.taken();
        taken.replaced
    }
}

impl Drop for Offered {
    fn drop(&mut self) {
        self.source.destroy();
        let _ = self.connection.flush();
    }
}

/// What belongs to a source.
struct Held {
    contents: Arc<Contents>,
    reads: Arc<Reads>,
}

#[derive(Default)]
struct Reads(Mutex<Taken>);

impl Reads {
    fn taken(&self) -> MutexGuard<'_, Taken> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Default)]
struct Taken {
    count: u32,
    last: Option<Instant>,
    replaced: bool,
}

/// Gets the events, on the thread of the connection.
struct Events(Arc<Shared>);

impl Dispatch<WlCallback, u32> for Events {
    fn event(
        events: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        question: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            events.0.state().answered = *question;
            events.0.changed.notify_all();
        }
    }
}

impl Dispatch<Toplevels, ()> for Events {
    fn event(
        events: &mut Self,
        _: &Toplevels,
        event: toplevels::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let toplevels::Event::Toplevel { toplevel } = event {
            let mut state = events.0.state();
            state.windows.insert(toplevel.id(), Focus::default());
        }
    }

    event_created_child!(Self, Toplevels, [
        toplevels::EVT_TOPLEVEL_OPCODE => (Toplevel, ()),
    ]);
}

impl Dispatch<Toplevel, ()> for Events {
    fn event(
        events: &mut Self,
        window: &Toplevel,
        event: toplevel::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut state = events.0.state();
        match event {
            toplevel::Event::State { state: states } => {
                let activated = toplevel::State::Activated as u32;
                let (states, _) = states.as_chunks::<4>();
                let next = states
                    .iter()
                    .any(|state| u32::from_ne_bytes(*state) == activated);
                state.windows.entry(window.id()).or_default().next = next;
            }
            toplevel::Event::Done => {
                let focus = state.windows.entry(window.id()).or_default();
                focus.now = focus.next;
                events.0.changed.notify_all();
            }
            toplevel::Event::AppId { app_id } => {
                state.windows.entry(window.id()).or_default().app = app_id;
            }
            toplevel::Event::Closed => {
                state.windows.remove(&window.id());
                events.0.changed.notify_all();
                window.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<Device, ()> for Events {
    fn event(
        events: &mut Self,
        _: &Device,
        event: device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut state = events.0.state();
        let (clipboard, offer) = match event {
            device::Event::DataOffer { id } => {
                state.offers.insert(id.id(), Vec::new());
                return;
            }
            device::Event::Selection { id } => (Clipboard::Copied, id),
            device::Event::PrimarySelection { id } => (Clipboard::Selected, id),
            _ => return,
        };
        let offer = offer.map(|offer| {
            let types = state.offers.remove(&offer.id()).unwrap_or_default();
            (offer, types)
        });
        let selection = state.selection(clipboard);
        selection.version += 1;
        if let Some((old, _)) = std::mem::replace(&mut selection.offer, offer) {
            old.destroy();
        }
    }

    event_created_child!(Self, Device, [
        device::EVT_DATA_OFFER_OPCODE => (Offer, ()),
    ]);
}

impl Dispatch<Offer, ()> for Events {
    fn event(
        events: &mut Self,
        offer: &Offer,
        event: zwlr_data_control_offer_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_data_control_offer_v1::Event::Offer { mime_type } = event
            && let Some(types) = events.0.state().offers.get_mut(&offer.id())
        {
            types.push(mime_type);
        }
    }
}

impl Dispatch<Source, Held> for Events {
    fn event(
        events: &mut Self,
        _: &Source,
        event: zwlr_data_control_source_v1::Event,
        held: &Held,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let (contents, reads) = (held.contents.clone(), held.reads.clone());
        match event {
            // An app can read slowly, or never, so this has its own thread.
            zwlr_data_control_source_v1::Event::Send { mime_type, fd } => {
                thread::spawn(move || {
                    let wanted = contents.iter().find(|(kind, _)| *kind == mime_type);
                    let sent = wanted.map(|(_, data)| File::from(fd).write_all(data));
                    if matches!(sent, Some(Ok(()))) {
                        let mut taken = reads.taken();
                        taken.count += 1;
                        taken.last = Some(Instant::now());
                    }
                });
            }
            zwlr_data_control_source_v1::Event::Cancelled => {
                // While the lock is held, so that it does not come between a look and a wait.
                let _state = events.0.state();
                reads.taken().replaced = true;
                events.0.changed.notify_all();
            }
            _ => {}
        }
    }
}

/// These say nothing that matters here.
macro_rules! ignore {
    ($($interface:ty, $module:ident, $data:ty;)*) => {$(
        impl Dispatch<$interface, $data> for Events {
            fn event(
                _: &mut Self,
                _: &$interface,
                _: $module::Event,
                _: &$data,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}

ignore! {
    WlRegistry, wl_registry, GlobalListContents;
    WlSeat, wl_seat, ();
    ZwlrDataControlManagerV1, zwlr_data_control_manager_v1, ();
    ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_manager_v1, ();
    ZwpVirtualKeyboardV1, zwp_virtual_keyboard_v1, ();
}
