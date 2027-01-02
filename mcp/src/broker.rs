//! The approved shares, and who may read them. Everything is in memory only.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::protocol::{
    ANSWER_LIMIT, Answer, Kind, Listed, MAX_ANSWER, MAX_REQUEST, PROGRAM_LIMIT, Quote, Request,
    Shared, line,
};
use crate::socket::{self, Identity};

const MAX_SHARES: usize = 32;
const MAX_TITLE: usize = 200;
const MAX_CLIENTS: usize = 8;
/// In each second, for all clients together. Enough to read everything at once.
const MAX_REQUESTS: usize = 40;
/// For a client to say what it wants.
const REQUEST_LIMIT: Duration = Duration::from_secs(1);
/// How long a client can hold up a revocation.
const REVOKE_LIMIT: Duration = Duration::from_millis(500);
const _: () =
    assert!(PROGRAM_LIMIT.as_millis() + REVOKE_LIMIT.as_millis() < ANSWER_LIMIT.as_millis());

/// What the user saw and approved.
#[derive(Clone)]
pub struct Material {
    /// The app's own id, which it must not use again for another meeting. No client gets to see it.
    pub meeting: String,
    pub title: String,
    pub kind: Kind,
    pub passages: Vec<Passage>,
}

/// A part of a transcript, or of a summary with the time that it is about.
#[derive(Clone)]
pub struct Passage {
    /// From the start of the meeting.
    pub start: Duration,
    pub end: Duration,
    pub text: String,
}

/// A share for the app to show.
#[derive(Clone)]
pub struct Active {
    pub id: String,
    pub meeting: String,
    pub title: String,
    pub kind: Kind,
    /// From the start of the meeting.
    pub start: Duration,
    pub end: Duration,
}

/// Sharing is on for as long as this exists. That is the session: all shares end with it, and the
/// next one starts without any.
pub struct Broker {
    state: Arc<State>,
    path: PathBuf,
    /// Of the socket at `path`.
    identity: Identity,
    /// Dropping the first ends the second.
    accepting: Option<(UnixStream, JoinHandle<()>)>,
    /// Keeps other apps away from the socket.
    _claim: File,
}

struct State {
    inner: Mutex<Inner>,
    disconnected: Condvar,
}

#[derive(Default)]
struct Inner {
    shares: Vec<Share>,
    /// The meetings that were deleted in this session.
    deleted: HashSet<String>,
    connections: HashMap<u64, Connection>,
    connected: u64,
    /// The start of the current second, and the requests since then.
    second: Option<Instant>,
    requests: usize,
}

struct Share {
    active: Active,
    /// Made once, so that what a client gets cannot change after the approval.
    answer: Arc<[u8]>,
}

struct Connection {
    stream: Arc<UnixStream>,
    /// The ids of the shares in its answer.
    carries: Vec<String>,
}

impl Broker {
    /// Starts to listen in the app's data folder, with nothing shared.
    pub fn start(data_dir: &Path) -> io::Result<Self> {
        let path = socket::path(data_dir);
        socket::check_length(&path)?;
        let claim = socket::claim(&socket::folder(data_dir))?;
        let listener = socket::listen(&path)?;
        let identity = socket::identity(&path)?;
        let state = Arc::new(State {
            inner: Mutex::default(),
            disconnected: Condvar::new(),
        });
        let (stop, stopped) = UnixStream::pair()?;
        let thread = thread::Builder::new().name("sharing".into()).spawn({
            let state = state.clone();
            move || accept(&state, &listener, &stopped)
        })?;
        Ok(Self {
            state,
            path,
            identity,
            accepting: Some((stop, thread)),
            _claim: claim,
        })
    }

    /// Shares a copy, which later changes to the meeting do not reach. Returns the id of the share.
    /// Fails for a meeting that was deleted, also if that happened just before.
    pub fn share(&self, material: Material) -> io::Result<String> {
        let too_long = || {
            let error = "this is too long to share. Choose a shorter part";
            io::Error::new(ErrorKind::FileTooLarge, error)
        };
        let text: usize = material.passages.iter().map(|it| it.text.len()).sum();
        if text > MAX_ANSWER || material.title.chars().count() > MAX_TITLE {
            return Err(too_long());
        }
        let start = material.passages.iter().map(|passage| passage.start).min();
        let end = material.passages.iter().map(|passage| passage.end).max();
        let answer = line(&Answer::Share(Shared {
            title: material.title.clone(),
            kind: material.kind,
            passages: material.passages.into_iter().map(quote).collect(),
        }));
        // The times and the JSON take space too.
        if answer.len() > MAX_ANSWER {
            return Err(too_long());
        }
        let id = random_id()?;
        let mut inner = self.state.inner.lock().unwrap();
        if inner.deleted.contains(&material.meeting) {
            let error = "this meeting was deleted";
            return Err(io::Error::new(ErrorKind::NotFound, error));
        }
        if inner.shares.len() == MAX_SHARES {
            let error = "too much is shared already. Stop sharing something first";
            return Err(io::Error::new(ErrorKind::QuotaExceeded, error));
        }
        inner.shares.push(Share {
            active: Active {
                id: id.clone(),
                meeting: material.meeting,
                title: material.title,
                kind: material.kind,
                start: start.unwrap_or_default(),
                end: end.unwrap_or_default(),
            },
            answer: answer.into(),
        });
        Ok(id)
    }

    /// The oldest first.
    pub fn active(&self) -> Vec<Active> {
        let inner = self.state.inner.lock().unwrap();
        let active = inner.shares.iter().map(|share| share.active.clone());
        active.collect()
    }

    /// Once this returns, no answer with the text or the title of the share starts. It waits for an
    /// answer that is on its way, for at most half a second, so do not call it on the main thread.
    pub fn revoke(&self, id: &str) {
        let inner = self.state.inner.lock().unwrap();
        self.state.end(inner, |share| share.id == id);
    }

    /// Like [`revoke`](Self::revoke), for all shares. Sharing stays on.
    pub fn revoke_all(&self) {
        self.state.end(self.state.inner.lock().unwrap(), |_| true);
    }

    /// Like [`revoke`](Self::revoke), for all shares of a meeting that is being deleted. It cannot
    /// be shared again in this session.
    pub fn meeting_deleted(&self, meeting: &str) {
        let mut inner = self.state.inner.lock().unwrap();
        inner.deleted.insert(meeting.into());
        self.state.end(inner, |share| share.meeting == meeting);
    }
}

/// Ends all shares like [`Broker::revoke_all`]. Nothing listens afterwards.
impl Drop for Broker {
    fn drop(&mut self) {
        self.revoke_all();
        if let Some((stop, thread)) = self.accepting.take() {
            drop(stop);
            let _ = thread.join();
        }
        // Those that asked for nothing yet. Their threads end by themselves.
        for connection in self.state.inner.lock().unwrap().connections.values() {
            let _ = connection.stream.shutdown(Shutdown::Both);
        }
        if socket::identity(&self.path).is_ok_and(|identity| identity == self.identity) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl State {
    fn end(&self, mut inner: MutexGuard<Inner>, which: impl Fn(&Active) -> bool) {
        inner.shares.retain(|share| !which(&share.active));
        let Inner {
            shares,
            connections,
            ..
        } = &*inner;
        // Also those that another thread is ending right now.
        let ended = |id: &String| !shares.iter().any(|share| share.active.id == *id);
        let late: Vec<u64> = connections
            .iter()
            .filter(|(_, connection)| connection.carries.iter().any(ended))
            .map(|(number, connection)| {
                // Cuts off an answer in the middle. `rym-mcp` looks for this before it passes on a
                // complete one.
                let _ = connection.stream.shutdown(Shutdown::Write);
                *number
            })
            .collect();
        // Then `rym-mcp` has passed the answer on, or never will.
        let _ = self
            .disconnected
            .wait_timeout_while(inner, REVOKE_LIMIT, |inner| {
                late.iter()
                    .any(|number| inner.connections.contains_key(number))
            });
    }

    /// Looks the share up and notes who gets it in one step, so `end` misses no answer.
    fn answer(&self, number: u64, request: Request) -> Arc<[u8]> {
        let mut inner = self.inner.lock().unwrap();
        let now = Instant::now();
        let second = inner.second.filter(|it| now - *it < Duration::from_secs(1));
        if second.is_none() {
            inner.requests = 0;
        }
        inner.second = second.or(Some(now));
        if inner.requests == MAX_REQUESTS {
            return line(&Answer::TooManyRequests).into();
        }
        inner.requests += 1;
        let Inner {
            shares,
            connections,
            ..
        } = &mut *inner;
        let (carries, answer) = match request {
            Request::List => {
                let listed = shares.iter().map(|share| Listed {
                    share_id: share.active.id.clone(),
                    title: share.active.title.clone(),
                    kind: share.active.kind,
                    start: clock(share.active.start),
                    end: clock(share.active.end),
                });
                (
                    shares.iter().map(|share| share.active.id.clone()).collect(),
                    line(&Answer::Shares(listed.collect())).into(),
                )
            }
            Request::Read(id) => match shares.iter().find(|share| share.active.id == id) {
                Some(share) => (vec![id], share.answer.clone()),
                None => (Vec::new(), line(&Answer::NotShared).into()),
            },
        };
        if let Some(connection) = connections.get_mut(&number) {
            connection.carries = carries;
        }
        answer
    }
}

fn accept(state: &Arc<State>, listener: &UnixListener, stop: &UnixStream) {
    while socket::wait(listener, stop) {
        match listener.accept() {
            Ok((stream, _)) if socket::same_user(&stream) => admit(state, stream),
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            // Such as too many open files. The client still waits, so do not spin.
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Serves the client on a thread of its own, or hangs up if there are too many.
fn admit(state: &Arc<State>, stream: UnixStream) {
    // macOS passes this on from the listener.
    if stream.set_nonblocking(false).is_err() {
        return;
    }
    let stream = Arc::new(stream);
    let number = {
        let mut inner = state.inner.lock().unwrap();
        if inner.connections.len() == MAX_CLIENTS {
            return;
        }
        inner.connected += 1;
        let number = inner.connected;
        let connection = Connection {
            stream: stream.clone(),
            carries: Vec::new(),
        };
        inner.connections.insert(number, connection);
        number
    };
    let connected = Connected(state.clone(), number);
    let _ = thread::Builder::new()
        .name("sharing-client".into())
        .spawn(move || serve(&connected, &stream));
}

fn serve(Connected(state, number): &Connected, stream: &UnixStream) {
    let request = socket::receive(stream, MAX_REQUEST, Instant::now() + REQUEST_LIMIT);
    let Some(request) = request.ok().and_then(|it| serde_json::from_slice(&it).ok()) else {
        return;
    };
    let answer = state.answer(*number, request);
    let until = Instant::now() + ANSWER_LIMIT;
    if socket::send(stream, &answer, until).is_ok() {
        socket::closed(stream, until);
    }
}

/// Forgets the connection when its thread ends, or never starts.
struct Connected(Arc<State>, u64);

impl Drop for Connected {
    fn drop(&mut self) {
        self.0.inner.lock().unwrap().connections.remove(&self.1);
        self.0.disconnected.notify_all();
    }
}

fn quote(passage: Passage) -> Quote {
    Quote {
        start: clock(passage.start),
        end: clock(passage.end),
        text: passage.text,
    }
}

/// A time as the client gets it, such as 0:12:03.250.
pub fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    let (seconds, millis) = (seconds % 60, time.subsec_millis());
    format!("{hours}:{minutes:02}:{seconds:02}.{millis:03}")
}

/// Says nothing about the meeting, and cannot be guessed.
fn random_id() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    if unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), bytes.len()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(format!("{:032x}", u128::from_ne_bytes(bytes)))
}
