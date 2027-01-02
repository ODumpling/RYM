//! What `cpal` does not do with PulseAudio, or with PipeWire in its place.

use std::ffi::{CStr, CString};
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use anyhow::{Context, Result};
use pulseaudio::protocol::{
    self, AuthParams, AuthReply, Command, CommandReply, DEFAULT_SINK, GetSinkInfo, MAX_VERSION,
    Prop, Props, SetClientNameReply, SetDeviceMuteParams, SinkInfo,
};

/// A connection that asks one thing at a time.
pub struct Pulse {
    socket: BufReader<UnixStream>,
    version: u16,
}

/// It answers in about a millisecond, unless it hangs.
const LIMIT: Duration = Duration::from_secs(2);

/// The length of the file with which PulseAudio recognizes the user.
const COOKIE: usize = 256;

impl Pulse {
    pub fn connect() -> Result<Self> {
        let path = pulseaudio::socket_path_from_env().context("PulseAudio does not run")?;
        let socket = UnixStream::connect(path).context("cannot reach PulseAudio")?;
        socket.set_read_timeout(Some(LIMIT))?;
        let cookie = pulseaudio::cookie_path_from_env().and_then(|path| std::fs::read(path).ok());
        let mut pulse = Self {
            socket: BufReader::new(socket),
            version: MAX_VERSION,
        };
        let reply: AuthReply = pulse.ask(Command::Auth(AuthParams {
            version: MAX_VERSION,
            supports_shm: false,
            supports_memfd: false,
            // PipeWire 1.0 takes none of another length. It lets this user in without a right one.
            cookie: cookie.unwrap_or_else(|| vec![0; COOKIE]),
        }))?;
        pulse.version = MAX_VERSION.min(reply.version);
        let mut about = Props::new();
        about.set(Prop::ApplicationName, c"RYM");
        pulse.ask::<SetClientNameReply>(Command::SetClientName(about))?;
        Ok(pulse)
    }

    pub fn ask<R: CommandReply>(&mut self, command: Command) -> Result<R> {
        protocol::write_command_message(self.socket.get_mut(), 0, &command, self.version)?;
        Ok(protocol::read_reply_message(&mut self.socket, self.version)?.1)
    }

    fn tell(&mut self, command: Command) -> Result<()> {
        protocol::write_command_message(self.socket.get_mut(), 0, &command, self.version)?;
        protocol::read_ack_message(&mut self.socket)?;
        Ok(())
    }

    /// The connection and its version, to wait for what comes without a question.
    pub fn into_parts(self) -> Result<(BufReader<UnixStream>, u16)> {
        self.socket.get_ref().set_read_timeout(None)?;
        Ok((self.socket, self.version))
    }

    fn mute(&mut self, output: &CStr, mute: bool) -> Result<()> {
        self.tell(Command::SetSinkMute(SetDeviceMuteParams {
            device_index: None,
            device_name: Some(output.to_owned()),
            mute,
        }))
    }
}

/// The output that [`mute_output`] muted. Dropping it lets the sound go on.
pub struct Muted(CString);

/// Mutes the default output, or returns `None` if the user already has.
pub fn mute_output() -> Result<Option<Muted>> {
    let mut pulse = Pulse::connect()?;
    let output: SinkInfo = pulse.ask(Command::GetSinkInfo(GetSinkInfo {
        index: None,
        name: Some(DEFAULT_SINK.to_owned()),
    }))?;
    if output.muted {
        return Ok(None);
    }
    pulse.mute(&output.name, true)?;
    Ok(Some(Muted(output.name)))
}

impl Drop for Muted {
    fn drop(&mut self) {
        // With a new connection, because PulseAudio can have started again meanwhile, and it remembers
        // what is muted. Fails for an output that is gone, and then there is nothing to unmute.
        let _ = Pulse::connect().and_then(|mut pulse| pulse.mute(&self.0, false));
    }
}
