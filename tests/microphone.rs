//! `Microphone` on an audio host that the tests control.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use cpal::platform::CustomHost;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Data, DeviceDescription, DeviceDescriptionBuilder, DeviceId, Error, ErrorKind, FrameCount,
    InputCallbackInfo, InputStreamTimestamp, OutputCallbackInfo, SampleFormat, StreamConfig,
    StreamInstant, SupportedBufferSize, SupportedStreamConfig, SupportedStreamConfigRange,
};
use rym::audio::{Clip, Microphone, Source};
use rym::engine::{Engine, Event};

/// What each start delivers first: sound from when the input last ran.
const STALE: [f32; 512] = [9.0; 512];

#[derive(Clone, Debug)]
struct Device {
    name: &'static str,
    rate: u32,
}

const BUILT_IN: Device = Device {
    name: "built-in",
    rate: Clip::RATE,
};

const HEADSET: Device = Device {
    name: "headset",
    rate: 48_000,
};

/// The fake hardware.
#[derive(Clone, Default)]
struct Hardware(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    /// The default input.
    plugged_in: Option<Device>,
    /// Another one.
    second: Option<Device>,
    streams: Vec<Weak<Stream>>,
    built: usize,
    next_start_fails: bool,
    stops_fail: bool,
}

impl State {
    fn devices(&self) -> impl Iterator<Item = Device> + use<> {
        let devices = [self.plugged_in.clone(), self.second.clone()];
        devices.into_iter().flatten()
    }
}

type OnData = dyn FnMut(&Data, &InputCallbackInfo) + Send;
type OnError = dyn FnMut(Error) + Send;

struct Stream {
    device: &'static str,
    on_data: Mutex<Box<OnData>>,
    on_error: Mutex<Box<OnError>>,
    runs: AtomicBool,
    hardware: Hardware,
}

impl Hardware {
    fn with(device: Device) -> Self {
        let hardware = Self::default();
        hardware.plug_in(device);
        hardware
    }

    fn microphone(&self) -> Microphone {
        Microphone::new(CustomHost::from_host(Host(self.clone())).into())
    }

    /// A microphone that asks for the chosen input, and that choice.
    fn choosing(&self, device: Device) -> (Microphone, Arc<Mutex<Option<String>>>) {
        let chosen = Arc::new(Mutex::new(Some(device.name.to_string())));
        let (host, choice) = (CustomHost::from_host(Host(self.clone())), chosen.clone());
        let microphone = Microphone::choosing(host.into(), move || choice.lock().unwrap().clone());
        (microphone, chosen)
    }

    fn plug_in(&self, device: Device) {
        self.0.lock().unwrap().plugged_in = Some(device);
    }

    fn unplug(&self) {
        self.0.lock().unwrap().plugged_in = None;
        self.fail(ErrorKind::DeviceNotAvailable);
    }

    fn streams(&self) -> Vec<Arc<Stream>> {
        let state = self.0.lock().unwrap();
        state.streams.iter().filter_map(Weak::upgrade).collect()
    }

    fn built(&self) -> usize {
        self.0.lock().unwrap().built
    }

    fn runs(&self) -> bool {
        let runs = |stream: &Arc<Stream>| stream.runs.load(Ordering::SeqCst);
        self.streams().iter().any(runs)
    }

    /// The input that records.
    fn records(&self) -> Option<&'static str> {
        let streams = self.streams();
        let mut streams = streams.iter();
        let stream = streams.find(|stream| stream.runs.load(Ordering::SeqCst));
        stream.map(|stream| stream.device)
    }

    /// Delivers samples to every stream, even one that is stopped: a buffer can come late.
    fn hear(&self, samples: &[f32]) {
        let mut samples = samples.to_vec();
        let data = unsafe {
            Data::from_parts(
                samples.as_mut_ptr().cast(),
                samples.len(),
                SampleFormat::F32,
            )
        };
        let info = InputCallbackInfo::new(InputStreamTimestamp {
            callback: StreamInstant::ZERO,
            capture: StreamInstant::ZERO,
        });
        for stream in self.streams() {
            stream.on_data.lock().unwrap()(&data, &info);
        }
    }

    fn fail(&self, kind: ErrorKind) {
        for stream in self.streams() {
            stream.on_error.lock().unwrap()(kind.into());
        }
    }
}

struct Host(Hardware);

impl HostTrait for Host {
    type Devices = std::vec::IntoIter<FakeDevice>;
    type Device = FakeDevice;

    fn is_available() -> bool {
        true
    }

    fn devices(&self) -> Result<Self::Devices, Error> {
        let devices = self.0.0.lock().unwrap().devices();
        let devices = devices.map(|device| FakeDevice(device, self.0.clone()));
        Ok(devices.collect::<Vec<_>>().into_iter())
    }

    fn default_input_device(&self) -> Option<FakeDevice> {
        let device = self.0.0.lock().unwrap().plugged_in.clone()?;
        Some(FakeDevice(device, self.0.clone()))
    }

    fn default_output_device(&self) -> Option<FakeDevice> {
        None
    }
}

#[derive(Clone)]
struct FakeDevice(Device, Hardware);

impl PartialEq for FakeDevice {
    fn eq(&self, other: &Self) -> bool {
        self.0.name == other.0.name
    }
}

impl Eq for FakeDevice {}

impl std::hash::Hash for FakeDevice {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.name.hash(state);
    }
}

impl std::fmt::Debug for FakeDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::fmt::Display for FakeDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.name)
    }
}

impl DeviceTrait for FakeDevice {
    type SupportedInputConfigs = std::iter::Empty<SupportedStreamConfigRange>;
    type SupportedOutputConfigs = std::iter::Empty<SupportedStreamConfigRange>;
    type Stream = FakeStream;

    fn description(&self) -> Result<DeviceDescription, Error> {
        Ok(DeviceDescriptionBuilder::new(self.0.name).build())
    }

    fn id(&self) -> Result<DeviceId, Error> {
        Ok(DeviceId::new(cpal::HostId::Custom, self.0.name))
    }

    fn supported_input_configs(&self) -> Result<Self::SupportedInputConfigs, Error> {
        Ok(std::iter::empty())
    }

    fn supported_output_configs(&self) -> Result<Self::SupportedOutputConfigs, Error> {
        Ok(std::iter::empty())
    }

    fn default_input_config(&self) -> Result<SupportedStreamConfig, Error> {
        let mut devices = self.1.0.lock().unwrap().devices();
        let device = devices.find(|device| device.name == self.0.name);
        Ok(SupportedStreamConfig::new(
            1,
            device.ok_or(ErrorKind::DeviceNotAvailable)?.rate,
            SupportedBufferSize::Unknown,
            SampleFormat::F32,
        ))
    }

    fn default_output_config(&self) -> Result<SupportedStreamConfig, Error> {
        Err(ErrorKind::UnsupportedOperation.into())
    }

    fn build_input_stream_raw<D, E>(
        &self,
        _: StreamConfig,
        _: SampleFormat,
        on_data: D,
        on_error: E,
        _: Option<Duration>,
    ) -> Result<FakeStream, Error>
    where
        D: FnMut(&Data, &InputCallbackInfo) + Send + 'static,
        E: FnMut(Error) + Send + 'static,
    {
        let stream = Arc::new(Stream {
            device: self.0.name,
            on_data: Mutex::new(Box::new(on_data)),
            on_error: Mutex::new(Box::new(on_error)),
            runs: AtomicBool::new(false),
            hardware: self.1.clone(),
        });
        let mut state = self.1.0.lock().unwrap();
        state.built += 1;
        state.streams.push(Arc::downgrade(&stream));
        Ok(FakeStream(stream))
    }

    fn build_output_stream_raw<D, E>(
        &self,
        _: StreamConfig,
        _: SampleFormat,
        _: D,
        _: E,
        _: Option<Duration>,
    ) -> Result<FakeStream, Error>
    where
        D: FnMut(&mut Data, &OutputCallbackInfo) + Send + 'static,
        E: FnMut(Error) + Send + 'static,
    {
        Err(ErrorKind::UnsupportedOperation.into())
    }
}

struct FakeStream(Arc<Stream>);

impl StreamTrait for FakeStream {
    fn play(&self) -> Result<(), Error> {
        let mut state = self.0.hardware.0.lock().unwrap();
        if std::mem::take(&mut state.next_start_fails) {
            return Err(ErrorKind::DeviceNotAvailable.into());
        }
        self.0.runs.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn pause(&self) -> Result<(), Error> {
        if self.0.hardware.0.lock().unwrap().stops_fail {
            return Err(ErrorKind::BackendError.into());
        }
        self.0.runs.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn now(&self) -> StreamInstant {
        StreamInstant::ZERO
    }

    fn buffer_size(&self) -> Result<FrameCount, Error> {
        Ok(STALE.len() as FrameCount)
    }
}

/// Records one take that hears `samples`.
#[track_caller]
fn take(hardware: &Hardware, microphone: &mut Microphone, samples: &[f32]) -> Vec<f32> {
    let recording = microphone.open().unwrap();
    hardware.hear(&STALE);
    hardware.hear(samples);
    recording.finish().unwrap().samples().to_vec()
}

#[test]
fn the_input_runs_only_during_a_take() {
    let hardware = Hardware::with(BUILT_IN);
    let mut microphone = hardware.microphone();
    assert_eq!((hardware.built(), hardware.runs()), (1, false));

    let recording = microphone.open().unwrap();
    assert!(hardware.runs());
    hardware.hear(&STALE);
    hardware.hear(&[0.1]);
    recording.finish().unwrap();
    assert!(!hardware.runs());

    let recording = microphone.open().unwrap();
    assert!(hardware.runs());
    drop(recording);
    assert!(!hardware.runs());

    assert_eq!(hardware.built(), 1);
    drop(microphone);
    assert!(hardware.streams().is_empty());
}

#[test]
fn a_take_holds_only_what_was_heard_while_it_was_open() {
    let hardware = Hardware::with(BUILT_IN);
    let mut microphone = hardware.microphone();
    hardware.hear(&[0.9; 1000]);
    assert_eq!(take(&hardware, &mut microphone, &[0.1; 700]), [0.1; 700]);

    hardware.hear(&[0.9; 1000]);
    let cancelled = microphone.open().unwrap();
    hardware.hear(&[0.2; 1000]);
    drop(cancelled);

    hardware.hear(&[0.9; 1000]);
    assert_eq!(take(&hardware, &mut microphone, &[0.3; 20]), [0.3; 20]);
}

#[test]
fn a_level_follows_only_its_own_take() {
    let hardware = Hardware::with(BUILT_IN);
    let mut microphone = hardware.microphone();
    let first = microphone.open().unwrap();
    let level = first.level();
    hardware.hear(&STALE);
    assert_eq!(level.take_peak(), 0.0);
    hardware.hear(&[0.1, -0.5]);
    hardware.hear(&[0.2]);
    assert_eq!(level.take_peak(), 0.5);
    assert_eq!(level.take_peak(), 0.0);
    first.finish().unwrap();

    let second = microphone.open().unwrap();
    hardware.hear(&STALE);
    hardware.hear(&[0.3]);
    assert_eq!((level.take_peak(), second.level().take_peak()), (0.0, 0.3));
}

#[test]
fn an_error_fails_its_take_and_the_next_one_starts_clean() {
    for kind in [ErrorKind::DeviceNotAvailable, ErrorKind::StreamInvalidated] {
        let hardware = Hardware::with(BUILT_IN);
        let mut microphone = hardware.microphone();
        let recording = microphone.open().unwrap();
        hardware.hear(&STALE);
        hardware.hear(&[0.1; 100]);
        hardware.fail(kind);
        let error = format!("{:#}", recording.finish().unwrap_err());
        assert!(error.contains("recording failed"), "{error}");
        assert!(!hardware.runs());

        assert_eq!(take(&hardware, &mut microphone, &[0.2; 50]), [0.2; 50]);
        assert_eq!(hardware.built(), 2);
    }
}

#[test]
fn a_take_fails_if_its_input_is_gone_before_the_error_arrives() {
    let changed = Device {
        rate: 48_000,
        ..BUILT_IN
    };
    for after in [None, Some(changed)] {
        let hardware = Hardware::with(BUILT_IN);
        let mut microphone = hardware.microphone();
        let recording = microphone.open().unwrap();
        hardware.hear(&STALE);
        hardware.hear(&[0.1; 100]);
        hardware.0.lock().unwrap().plugged_in = after;
        assert!(recording.finish().is_err());
        assert!(hardware.streams().is_empty());

        hardware.plug_in(BUILT_IN);
        assert_eq!(take(&hardware, &mut microphone, &[0.2; 50]), [0.2; 50]);
    }
}

#[test]
fn a_take_fails_if_its_input_went_quiet_before_the_end() {
    let hardware = Hardware::with(BUILT_IN);
    let mut microphone = hardware.microphone();
    let recording = microphone.open().unwrap();
    hardware.hear(&STALE);
    hardware.hear(&[0.1; 100]);
    std::thread::sleep(Duration::from_millis(300));
    let error = recording.finish().unwrap_err().to_string();
    assert!(error.contains("stopped during the take"), "{error}");
    assert!(hardware.streams().is_empty());
    assert_eq!(take(&hardware, &mut microphone, &[0.2; 50]), [0.2; 50]);
}

#[test]
fn a_glitch_does_not_fail_a_take() {
    let hardware = Hardware::with(BUILT_IN);
    let recording = hardware.microphone().open().unwrap();
    hardware.hear(&STALE);
    hardware.hear(&[0.1; 10]);
    hardware.fail(ErrorKind::Xrun);
    hardware.hear(&[0.2; 10]);
    let clip = recording.finish().unwrap();
    assert_eq!(clip.samples(), [[0.1; 10], [0.2; 10]].concat());
}

#[test]
fn a_take_uses_the_input_and_format_of_the_moment() {
    let hardware = Hardware::with(BUILT_IN);
    let mut microphone = hardware.microphone();
    take(&hardware, &mut microphone, &[0.1; 100]);

    let headset = |rate| Device { rate, ..HEADSET };
    for (built, rate) in [(2, BUILT_IN.rate), (3, HEADSET.rate)] {
        hardware.plug_in(headset(rate));
        // One second at this rate is one second of a clip.
        let samples = take(&hardware, &mut microphone, &vec![0.5; rate as usize]);
        assert_eq!(samples.len(), Clip::RATE as usize);
        assert_eq!(hardware.built(), built);
    }
}

#[test]
fn a_take_records_the_input_that_was_chosen_before_it() {
    let hardware = Hardware::with(BUILT_IN);
    hardware.0.lock().unwrap().second = Some(HEADSET);
    let (mut microphone, chosen) = hardware.choosing(HEADSET);
    let recording = microphone.open().unwrap();
    assert_eq!(hardware.records(), Some("headset"));
    // It was built before the take.
    assert_eq!(hardware.built(), 1);

    *chosen.lock().unwrap() = None;
    assert_eq!(hardware.records(), Some("headset"));
    drop(recording);
    let _recording = microphone.open().unwrap();
    assert_eq!(hardware.records(), Some("built-in"));
}

#[test]
fn the_default_input_stands_in_while_the_chosen_one_is_gone() {
    let hardware = Hardware::with(BUILT_IN);
    let (mut microphone, _) = hardware.choosing(HEADSET);
    for (second, records) in [
        (None, "built-in"),
        (Some(HEADSET), "headset"),
        (None, "built-in"),
        (Some(HEADSET), "headset"),
    ] {
        hardware.0.lock().unwrap().second = second;
        let _recording = microphone.open().unwrap();
        assert_eq!(hardware.records(), Some(records));
    }
}

#[test]
fn an_input_that_fails_between_takes_is_replaced() {
    let hardware = Hardware::with(BUILT_IN);
    let mut microphone = hardware.microphone();
    hardware.fail(ErrorKind::StreamInvalidated);
    assert_eq!(take(&hardware, &mut microphone, &[0.1; 10]), [0.1; 10]);
    assert_eq!(hardware.built(), 2);

    hardware.0.lock().unwrap().next_start_fails = true;
    assert_eq!(take(&hardware, &mut microphone, &[0.2; 10]), [0.2; 10]);
    assert_eq!(hardware.built(), 3);
}

#[test]
fn takes_work_again_once_an_input_is_connected() {
    let hardware = Hardware::default();
    let mut microphone = hardware.microphone();
    for _ in 0..2 {
        let error = microphone.open().err().unwrap().to_string();
        assert!(error.contains("connect or enable a microphone"), "{error}");
        hardware.plug_in(BUILT_IN);
        assert_eq!(take(&hardware, &mut microphone, &[0.1; 10]), [0.1; 10]);
        hardware.unplug();
    }
}

#[test]
fn an_input_without_audio_is_an_error_and_is_replaced() {
    let hardware = Hardware::with(BUILT_IN);
    let mut microphone = hardware.microphone();
    let recording = microphone.open().unwrap();
    hardware.hear(&STALE);
    let error = recording.finish().unwrap_err().to_string();
    assert!(error.contains("no audio"), "{error}");
    take(&hardware, &mut microphone, &[0.1; 10]);
    assert_eq!(hardware.built(), 2);
}

#[test]
fn an_input_that_does_not_stop_is_closed() {
    let hardware = Hardware::with(BUILT_IN);
    let mut microphone = hardware.microphone();
    hardware.0.lock().unwrap().stops_fail = true;
    let recording = microphone.open().unwrap();
    drop(recording);
    assert!(hardware.streams().is_empty());
    assert_eq!(take(&hardware, &mut microphone, &[0.1; 10]), [0.1; 10]);
    assert!(hardware.streams().is_empty());
}

#[test]
fn the_engine_releases_the_input_on_cancel_and_on_shutdown() {
    let hardware = Hardware::with(BUILT_IN);
    let (engine, events) = Engine::new(
        Box::new(hardware.microphone()),
        |_| Ok(String::new()),
        || |_: &str| unreachable!("nothing was said"),
    );
    let next = || events.recv_timeout(Duration::from_secs(5)).unwrap();

    engine.start();
    assert!(matches!(next(), Event::Recording { .. }));
    assert!(hardware.runs());
    engine.cancel();
    assert!(matches!(next(), Event::Cancelled { .. }));
    assert!(!hardware.runs());

    engine.start();
    assert!(matches!(next(), Event::Recording { .. }));
    hardware.unplug();
    engine.stop();
    assert!(matches!(next(), Event::Failed { .. }));
    assert!(!hardware.runs());
    hardware.plug_in(BUILT_IN);

    engine.start();
    assert!(matches!(next(), Event::Recording { .. }));
    assert!(hardware.runs());
    engine.shutdown();
    assert!(matches!(next(), Event::Cancelled { .. }));
    assert!(events.recv_timeout(Duration::from_secs(5)).is_err());
    assert!(hardware.streams().is_empty());
}

#[test]
fn live_sound_is_the_sound_of_its_own_take() {
    let hardware = Hardware::with(BUILT_IN);
    let mut microphone = hardware.microphone();
    let first = microphone.open().unwrap();
    let mut listener = first.sound().listen().unwrap();
    hardware.hear(&STALE);
    assert_eq!(listener.hear().unwrap().unwrap(), [0.0; 0]);
    hardware.hear(&[0.1; 3]);
    hardware.hear(&[0.2; 2]);
    let heard = listener.hear().unwrap().unwrap();
    assert_eq!(heard, [0.1, 0.1, 0.1, 0.2, 0.2]);
    assert_eq!(listener.hear().unwrap().unwrap(), [0.0; 0]);

    // A slow listener gets a second at a time.
    hardware.hear(&vec![0.3; 2 * Clip::RATE as usize]);
    assert_eq!(listener.hear().unwrap().unwrap().len(), Clip::RATE as usize);
    let (sound, late) = (first.sound(), Clip::RATE as usize * 2 + 5);
    assert!(!sound.has_ended());
    assert_eq!(first.finish().unwrap().samples().len(), late);
    assert!(sound.has_ended() && listener.hear().unwrap().is_none());

    // The next take uses the same stream.
    let second = microphone.open().unwrap();
    hardware.hear(&STALE);
    hardware.hear(&[0.4]);
    assert!(sound.has_ended() && listener.hear().unwrap().is_none());
    let mut listener = second.sound().listen().unwrap();
    assert_eq!(listener.hear().unwrap().unwrap(), [0.4]);
    drop(second);
    assert!(listener.hear().unwrap().is_none());
}

/// Built-in microphones run at 48 kHz.
#[test]
fn live_sound_in_pieces_is_the_sound_of_the_clip() {
    let rate = 48_000;
    let hardware = Hardware::with(Device { rate, ..BUILT_IN });
    let mut microphone = hardware.microphone();
    let recording = microphone.open().unwrap();
    let mut listener = recording.sound().listen().unwrap();
    hardware.hear(&STALE);
    let tone = |i: usize| (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5;
    let samples: Vec<f32> = (0..2 * rate as usize).map(tone).collect();
    let mut live = Vec::new();
    for piece in samples.chunks(1700) {
        hardware.hear(piece);
        live.extend(listener.hear().unwrap().unwrap());
    }
    let clip = recording.finish().unwrap();
    let late = clip.samples().len() - live.len();
    assert!(late < Clip::RATE as usize / 20, "{late}");
    for (i, (live, clip)) in live.iter().zip(clip.samples()).enumerate() {
        assert!((live - clip).abs() < 1e-4, "{live} and {clip} at {i}");
    }
}
