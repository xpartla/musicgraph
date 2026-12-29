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
    /// Further devices, on the last host only: ALSA has its plugins, other sound
    /// systems do not.
    others: Vec<&'static str>,
    /// Devices that cannot be opened.
    build_fails: Vec<&'static str>,
    /// Devices that open but do not start.
    play_fails: Vec<&'static str>,
    /// Every device that was opened, in order.
    opened: Vec<&'static str>,
    /// Errors that a device reports while it is being opened.
    on_open: Vec<(&'static str, ErrorKind)>,
    /// How long opening takes after the first of those errors.
    open_takes: Duration,
    close_takes: Duration,
    config: Option<StreamConfig>,
    playing: bool,
    /// What each opened device was given, in order.
    callbacks: Vec<Box<dyn FnMut(Duration, usize)>>,
    reports: Vec<Box<dyn FnMut(Error)>>,
}

thread_local! {
    static SCRIPT: RefCell<Script> = RefCell::default();
}

struct FakeHost(&'static str);
#[derive(Debug, PartialEq, Eq, Hash)]
struct FakeDevice(&'static str);
struct FakeStream(&'static str, Duration);

impl Drop for FakeStream {
    fn drop(&mut self) {
        std::thread::sleep(self.1);
    }
}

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
        let names = SCRIPT.with_borrow(|script| {
            let last = script.defaults.last() == Some(&self.0);
            if last { script.others.clone() } else { vec![] }
        });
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
        mut error_callback: E,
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
            for (i, (_, kind)) in script.on_open.iter().filter(|e| e.0 == self.0).enumerate() {
                if i == 1 {
                    std::thread::sleep(script.open_takes);
                }
                error_callback(Error::new(*kind));
            }
            script.config = Some(config);
            script.reports.push(Box::new(error_callback));
            script.callbacks.push(Box::new(move |latency, frames| {
                let callback = StreamInstant::from_millis(5_000);
                let playback = callback + latency;
                let info = OutputCallbackInfo::new(OutputStreamTimestamp { callback, playback });
                let mut out = vec![T::EQUILIBRIUM; frames * usize::from(config.channels)];
                data_callback(&mut out, &info);
            }));
            // Like a device that opens after the timeout, a failed one keeps
            // what it was given.
            if script.build_fails.contains(&self.0) {
                return Err(failure(self.0));
            }
            Ok(FakeStream(self.0, script.close_takes))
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
        let callback = script.callbacks.last_mut().unwrap();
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
    // ALSA's plugin comes before the sound server itself, whose client freezes on
    // WSLg; the defaults follow in the order of the hosts, and others are ignored.
    assert_eq!(try_all(vec![]), (Ok(()), vec!["pulse"]));
    assert_eq!(try_all(vec!["pulse"]), (Ok(()), vec!["pulse", "server"]));
    assert_eq!(
        try_all(vec!["pulse", "server"]),
        (Ok(()), vec!["pulse", "server", "alsa"])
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

/// The device opened last reports an error.
fn report(kind: ErrorKind, message: &'static str) {
    SCRIPT.with_borrow_mut(|script| {
        script.reports.last_mut().unwrap()(Error::with_message(kind, message));
    });
}

/// The device opened as number `index` asks for a block.
fn ask(index: usize) {
    SCRIPT.with_borrow_mut(|script| script.callbacks[index](Duration::ZERO, 10));
}

fn outlast_a_stall() {
    std::thread::sleep(STALLED + Duration::from_millis(100));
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
        // A device that failed is closed, so each error needs a new one.
        let (mut backend, _, _calls) = start(working());
        report(kind, "first");
        report(kind, "second");
        let error = backend.take_error().unwrap().to_string();
        assert!(error.contains("first"), "{error}");
        assert_eq!(backend.take_error(), None);
    }
}

#[test]
fn errors_of_a_device_that_did_not_start_are_forgotten() {
    let (mut backend, result, _calls) = start(Script {
        defaults: vec!["broken", "speaker"],
        on_open: vec![("broken", ErrorKind::StreamInvalidated)],
        play_fails: vec!["broken"],
        ..Script::default()
    });
    assert_eq!(result, Ok(()));
    assert_eq!(backend.take_error(), None);
}

#[test]
fn a_device_that_did_not_start_no_longer_renders() {
    for (build_fails, play_fails) in [(vec!["late"], vec![]), (vec![], vec!["late"])] {
        let (_backend, result, calls) = start(Script {
            defaults: vec!["late", "speaker"],
            build_fails,
            play_fails,
            ..Script::default()
        });
        assert_eq!(result, Ok(()));
        ask(0);
        assert!(calls.try_recv().is_err(), "it would move the clock");
        ask(1);
        assert!(calls.try_recv().is_ok());
    }
}

#[test]
fn a_slow_start_is_not_a_stall() {
    let (mut backend, result, _calls) = start(Script {
        on_open: vec![("speaker", ErrorKind::BackendError); 2],
        open_takes: STALLED + Duration::from_millis(100),
        ..working()
    });
    assert_eq!(result, Ok(()));
    assert_eq!(backend.take_error(), None);
}

#[test]
fn a_device_that_recovers_from_a_stall_is_not_lost() {
    let (mut backend, _, _calls) = start(working());
    outlast_a_stall();
    report(ErrorKind::Xrun, "the machine was busy");
    assert_eq!(backend.take_error(), None);
    ask(0);
    outlast_a_stall();
    assert_eq!(backend.take_error(), None);
}

#[test]
fn an_error_followed_by_a_stall_is_reported() {
    let (mut backend, _, _calls) = start(working());
    ask(0);
    report(ErrorKind::BackendError, "gone");
    assert_eq!(backend.take_error(), None);
    outlast_a_stall();
    let error = backend.take_error().unwrap().to_string();
    assert!(error.contains("gone"), "{error}");
    assert_eq!(backend.take_error(), None);
}

#[test]
fn a_stall_is_measured_from_the_first_error_after_the_start() {
    let error = |message: &'static str| Error::with_message(ErrorKind::BackendError, message);
    let opened = Instant::now();
    let at = |ms| opened + Duration::from_millis(ms);

    let health = Health::default();
    health.report(error("first"), at(100));
    health.report(error("second"), at(900));
    // Started before the error: the error counts.
    assert_eq!(health.take_error(at(0), at(1_100)), None);
    // Started after it: the start counts.
    assert_eq!(health.take_error(at(500), at(1_101)), None);
    let taken = health.take_error(at(0), at(1_101)).unwrap().to_string();
    assert!(taken.contains("first"), "{taken}");

    // A block ends the doubt, and a later error starts a new one.
    health.report(error("third"), at(2_000));
    health.rendered.fetch_add(1, Ordering::Relaxed);
    health.report(error("fourth"), at(3_000));
    assert_eq!(health.take_error(at(0), at(4_000)), None);
    let taken = health.take_error(at(0), at(4_001)).unwrap().to_string();
    assert!(taken.contains("fourth"), "{taken}");
}

/// Looks at the backend every 100 ms for `seconds`, while the device asks for
/// `frames` in between. Returns the time of the first error and the error.
fn watch(
    backend: &mut CpalBackend<FakeHost>,
    from: Instant,
    seconds: u64,
    frames: usize,
) -> Option<(Duration, PlaybackError)> {
    (1..=seconds * 10).find_map(|i| {
        if frames > 0 {
            SCRIPT.with_borrow_mut(|script| script.callbacks[0](Duration::ZERO, frames));
        }
        let passed = Duration::from_millis(100 * i);
        let error = backend.take_error_at(from + passed)?;
        Some((passed, error))
    })
}

#[test]
fn a_device_that_silently_stops_asking_is_reported_once_and_closed() {
    // Not at all, and a little now and then: 10 % and 49 % of real time.
    for frames in [0, 441, 2_160] {
        let (mut backend, _, calls) = start(working());
        let from = backend.output.as_ref().unwrap().started;
        let (after, error) = watch(&mut backend, from, 60, frames).unwrap();
        assert_eq!(error, PlaybackError::NotResponding);
        assert_eq!(after, PACE_WINDOW, "{frames}");

        assert!(backend.output.is_none());
        assert_eq!(watch(&mut backend, from + after, 60, 0), None);
        // Should it wake up again, it must not move the clock.
        while calls.try_recv().is_ok() {}
        ask(0);
        assert!(calls.try_recv().is_err());
    }
}

#[test]
fn a_device_that_stops_after_a_while_is_reported() {
    let (mut backend, _, _calls) = start(working());
    let from = backend.output.as_ref().unwrap().started;
    assert_eq!(watch(&mut backend, from, 60, 4_410), None);
    let from = from + Duration::from_secs(60);
    let (after, _) = watch(&mut backend, from, 60, 0).unwrap();
    assert_eq!(after, PACE_WINDOW);
}

#[test]
fn a_device_that_keeps_up_or_drops_out_shortly_is_kept() {
    let (mut backend, _, _calls) = start(working());
    let mut from = backend.output.as_ref().unwrap().started;
    // Half of real time is just enough.
    for (seconds, frames) in [(60, 4_410), (60, 2_205), (2, 0), (2, 4_410), (60, 4_410)] {
        assert_eq!(watch(&mut backend, from, seconds, frames), None);
        from += Duration::from_secs(seconds);
    }
}

#[test]
fn time_in_which_the_program_was_stopped_does_not_count() {
    let opened = Instant::now();
    let at = |ms| opened + Duration::from_millis(ms);
    let mut pace = Pace::new(opened);
    // Stopped for an hour, then the measurement starts afresh.
    assert!(!pace.too_slow(0, at(1_000)));
    assert!(!pace.too_slow(0, at(3_600_000)));
    for ms in (3_601_000..3_604_000).step_by(1_000) {
        assert!(!pace.too_slow(0, at(ms)), "{ms}");
    }
    assert!(pace.too_slow(0, at(3_604_000)));

    // Looking once a second is often enough, a little less is not.
    let mut pace = Pace::new(opened);
    for ms in (1_001..60_000).step_by(1_001) {
        assert!(!pace.too_slow(0, at(ms)), "{ms}");
    }
}

/// Closing a device can take as long as the sound server does not answer.
#[test]
fn closing_a_device_that_failed_is_not_waited_for() {
    // It fell silent, fell silent after an error, or said that it ended.
    for kind in [
        None,
        Some(ErrorKind::Xrun),
        Some(ErrorKind::DeviceNotAvailable),
    ] {
        let (mut backend, _, calls) = start(Script {
            close_takes: Duration::from_secs(2),
            ..working()
        });
        if let Some(kind) = kind {
            report(kind, "failed");
        }
        let from = Instant::now();
        assert!(watch(&mut backend, from, 60, 0).is_some());
        drop(backend);
        assert!(from.elapsed() < Duration::from_secs(1), "{kind:?}");
        ask(0);
        assert!(calls.try_recv().is_err(), "it would move the clock");
    }
}
