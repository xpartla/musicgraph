//! `CpalBackend` against a pretend sound system. No test here opens a device.

use std::cell::RefCell;
use std::fmt;
use std::iter::{Empty, empty};
use std::sync::mpsc::{Receiver, channel};

use cpal::{
    Data, DeviceDescription, DeviceId, Error, InputCallbackInfo, OutputStreamTimestamp,
    SampleFormat, SizedSample, StreamInstant, SupportedStreamConfig, SupportedStreamConfigRange,
};

use super::*;

/// How the pretend device behaves, and what it was asked for.
#[derive(Default)]
struct Script {
    /// The default output of each host. An empty name means there is none.
    defaults: Vec<&'static str>,
    /// Further devices, the same on every host.
    others: Vec<&'static str>,
    /// Devices that cannot be opened.
    build_fails: Vec<&'static str>,
    /// Devices that open but do not start.
    play_fails: Vec<&'static str>,
    /// Every device that was opened, in order.
    opened: Vec<&'static str>,
    config: Option<StreamConfig>,
    playing: bool,
    callback: Option<Box<dyn FnMut(Duration, usize)>>,
    report: Option<Box<dyn FnMut(Error)>>,
}

thread_local! {
    static SCRIPT: RefCell<Script> = RefCell::default();
}

struct FakeHost(&'static str);
#[derive(Debug, PartialEq, Eq, Hash)]
struct FakeDevice(&'static str);
struct FakeStream(&'static str);

impl fmt::Display for FakeDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

fn failure(name: &str) -> Error {
    Error::with_message(
        ErrorKind::DeviceNotAvailable,
        format!("{name} is unplugged"),
    )
}

impl HostTrait for FakeHost {
    type Devices = std::vec::IntoIter<FakeDevice>;
    type Device = FakeDevice;

    fn is_available() -> bool {
        true
    }
    fn devices(&self) -> Result<Self::Devices, Error> {
        let names = SCRIPT.with_borrow(|script| script.others.clone());
        let devices: Vec<_> = names.into_iter().map(FakeDevice).collect();
        Ok(devices.into_iter())
    }
    fn default_input_device(&self) -> Option<FakeDevice> {
        None
    }
    fn default_output_device(&self) -> Option<FakeDevice> {
        (!self.0.is_empty()).then_some(FakeDevice(self.0))
    }
}

impl DeviceTrait for FakeDevice {
    type SupportedInputConfigs = Empty<SupportedStreamConfigRange>;
    type SupportedOutputConfigs = Empty<SupportedStreamConfigRange>;
    type Stream = FakeStream;

    fn description(&self) -> Result<DeviceDescription, Error> {
        Err(failure("unused"))
    }
    fn id(&self) -> Result<DeviceId, Error> {
        Ok(DeviceId::new(cpal::HostId::Alsa, self.0))
    }
    fn supported_input_configs(&self) -> Result<Self::SupportedInputConfigs, Error> {
        Ok(empty())
    }
    fn supported_output_configs(&self) -> Result<Self::SupportedOutputConfigs, Error> {
        Ok(empty())
    }
    fn default_input_config(&self) -> Result<SupportedStreamConfig, Error> {
        Err(failure("unused"))
    }
    fn default_output_config(&self) -> Result<SupportedStreamConfig, Error> {
        Err(failure("unused"))
    }

    fn build_output_stream<T, D, E>(
        &self,
        config: StreamConfig,
        mut data_callback: D,
        error_callback: E,
        _timeout: Option<Duration>,
    ) -> Result<FakeStream, Error>
    where
        T: SizedSample,
        D: FnMut(&mut [T], &OutputCallbackInfo) + Send + 'static,
        E: FnMut(Error) + Send + 'static,
    {
        assert_eq!(T::FORMAT, SampleFormat::F32);
        SCRIPT.with_borrow_mut(|script| {
            script.opened.push(self.0);
            if script.build_fails.contains(&self.0) {
                return Err(failure(self.0));
            }
            script.config = Some(config);
            script.report = Some(Box::new(error_callback));
            script.callback = Some(Box::new(move |latency, frames| {
                let callback = StreamInstant::from_millis(5_000);
                let playback = callback + latency;
                let info = OutputCallbackInfo::new(OutputStreamTimestamp { callback, playback });
                let mut out = vec![T::EQUILIBRIUM; frames * usize::from(config.channels)];
                data_callback(&mut out, &info);
            }));
            Ok(FakeStream(self.0))
        })
    }

    fn build_input_stream_raw<D, E>(
        &self,
        _: StreamConfig,
        _: SampleFormat,
        _: D,
        _: E,
        _: Option<Duration>,
    ) -> Result<FakeStream, Error>
    where
        D: FnMut(&Data, &InputCallbackInfo) + Send + 'static,
        E: FnMut(Error) + Send + 'static,
    {
        Err(failure("unused"))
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
        Err(failure("unused"))
    }
}

impl StreamTrait for FakeStream {
    fn play(&self) -> Result<(), Error> {
        SCRIPT.with_borrow_mut(|script| {
            if script.play_fails.contains(&self.0) {
                return Err(failure(self.0));
            }
            script.playing = true;
            Ok(())
        })
    }
    fn pause(&self) -> Result<(), Error> {
        Ok(())
    }
    fn now(&self) -> StreamInstant {
        StreamInstant::ZERO
    }
    fn buffer_size(&self) -> Result<cpal::FrameCount, Error> {
        Err(failure("unused"))
    }
}

type Calls = Receiver<(usize, u64)>;

/// Starts a backend whose render function reports each call it gets.
fn start(script: Script) -> (CpalBackend<FakeHost>, Result<(), PlaybackError>, Calls) {
    SCRIPT.set(script);
    let (calls, received) = channel();
    let mut backend = CpalBackend::on(|| {
        SCRIPT.with_borrow(|script| script.defaults.iter().copied().map(FakeHost).collect())
    });
    let result = backend.start(&|| {
        let calls = calls.clone();
        Box::new(move |out, latency| calls.send((out.len(), latency)).unwrap())
    });
    (backend, result, received)
}

fn working() -> Script {
    Script {
        defaults: vec!["speaker"],
        ..Script::default()
    }
}

#[test]
fn opens_a_stereo_stream_and_passes_the_latency_on() {
    let (mut backend, result, calls) = start(working());
    assert_eq!(result, Ok(()));
    SCRIPT.with_borrow_mut(|script| {
        assert!(script.playing);
        let config = script.config.unwrap();
        assert_eq!((config.channels, config.sample_rate), (2, 44_100));
        let callback = script.callback.as_mut().unwrap();
        callback(Duration::from_millis(100), 1_000);
        callback(Duration::ZERO, 200);
    });
    // 100 ms is 4410 frames, and half a block is still to be played.
    assert_eq!(calls.recv().unwrap(), (2_000, 4_910));
    assert_eq!(calls.recv().unwrap(), (400, 100));
    assert_eq!(backend.take_error(), None);
}

#[test]
fn no_sound_system_or_no_device_is_an_error() {
    for defaults in [vec![], vec![""], vec!["", ""]] {
        let (_, result, _) = start(Script {
            defaults,
            ..Script::default()
        });
        assert_eq!(result, Err(PlaybackError::NoDevice));
    }
}

#[test]
fn a_device_that_cannot_be_opened_or_started_is_an_error() {
    for (build_fails, play_fails) in [(vec!["speaker"], vec![]), (vec![], vec!["speaker"])] {
        let (_, result, _) = start(Script {
            build_fails,
            play_fails,
            ..working()
        });
        let message = result.unwrap_err().to_string();
        assert!(message.contains("speaker is unplugged"), "{message}");
    }
}

#[test]
fn every_output_is_tried_until_one_works() {
    let try_all = |play_fails| {
        let (_, result, _) = start(Script {
            defaults: vec!["server", "alsa"],
            others: vec!["null", "pulse"],
            play_fails,
            ..Script::default()
        });
        (result, SCRIPT.with_borrow(|script| script.opened.clone()))
    };
    // The plugin comes before the default of the same host; others are ignored.
    assert_eq!(try_all(vec![]), (Ok(()), vec!["pulse"]));
    assert_eq!(try_all(vec!["pulse"]), (Ok(()), vec!["pulse", "server"]));
    assert_eq!(
        try_all(vec!["pulse", "server"]),
        (Ok(()), vec!["pulse", "server", "pulse", "alsa"])
    );
    let (result, _) = try_all(vec!["pulse", "server", "alsa"]);
    assert!(result.unwrap_err().to_string().contains("alsa"));
}

#[test]
fn alsa_is_the_last_resort() {
    assert_eq!(
        system_hosts().last().map(cpal::Host::id),
        Some(cpal::HostId::Alsa)
    );
}

fn report(kind: ErrorKind, message: &'static str) {
    SCRIPT.with_borrow_mut(|script| {
        script.report.as_mut().unwrap()(Error::with_message(kind, message));
    });
}

#[test]
fn only_errors_that_end_the_stream_are_reported_and_only_once() {
    let (mut backend, _, _calls) = start(working());
    for kind in [
        ErrorKind::Xrun,
        ErrorKind::RealtimeDenied,
        ErrorKind::DeviceChanged,
        ErrorKind::BackendError,
    ] {
        report(kind, "hiccup");
        assert_eq!(backend.take_error(), None, "{kind:?}");
    }
    for kind in [
        ErrorKind::StreamInvalidated,
        ErrorKind::DeviceNotAvailable,
        ErrorKind::HostUnavailable,
    ] {
        report(kind, "first");
        report(kind, "second");
        let error = backend.take_error().unwrap().to_string();
        assert!(error.contains("first"), "{error}");
        assert_eq!(backend.take_error(), None);
    }
}

#[test]
fn a_device_counts_as_stalled_after_a_second() {
    assert!(!is_final(ErrorKind::BackendError, STALLED));
    let longer = STALLED + Duration::from_nanos(1);
    assert!(is_final(ErrorKind::BackendError, longer));
    assert!(is_final(ErrorKind::StreamInvalidated, Duration::ZERO));
}

#[test]
fn any_error_counts_once_the_device_has_stalled() {
    let (mut backend, _, _calls) = start(working());
    let wait = || std::thread::sleep(STALLED + Duration::from_millis(100));
    wait();
    SCRIPT.with_borrow_mut(|script| script.callback.as_mut().unwrap()(Duration::ZERO, 10));
    report(ErrorKind::BackendError, "hiccup");
    assert_eq!(backend.take_error(), None);
    wait();
    report(ErrorKind::BackendError, "gone");
    assert!(backend.take_error().is_some());
}
