//! Output backends: a real device and a silent one.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, ErrorKind, OutputCallbackInfo, StreamConfig};
use mg_core::{AudioBuffer, SAMPLE_RATE};

use crate::{CHANNELS, PlaybackError};

/// Renders the next block of interleaved stereo at 44.1 kHz.
///
/// The second argument is the device latency: how many frames, counted up to
/// the end of this block, will not have been heard yet.
pub type RenderFn = Box<dyn FnMut(&mut [f32], u64) + Send>;

/// Somewhere to send audio.
pub trait Backend: Send {
    /// Starts asking for audio. Called once, by the engine.
    ///
    /// `render` makes the function that fills the blocks. It can be called again
    /// when one attempt to open a device has failed and used up its function.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no output or it cannot be opened.
    fn start(&mut self, render: &dyn Fn() -> RenderFn) -> Result<(), PlaybackError>;

    /// Returns, once, the error that stopped the output after it had started.
    fn take_error(&mut self) -> Option<PlaybackError> {
        None
    }
}

/// Frames asked for per block, 46 ms. The clock moves in steps of this size, so
/// smaller is smoother, but at 1024 WSLg's sound server drops out.
const BLOCK_FRAMES: u32 = 2_048;

/// How long the device may go without asking for audio after an error before that
/// error counts as final.
const STALLED: Duration = Duration::from_secs(1);

/// How long the pace of the device is measured before it is judged. Dropouts of
/// up to half of this are forgiven.
const PACE_WINDOW: Duration = Duration::from_secs(4);

/// A device that asks for less than this part of real time is not responding.
const SLOWEST_PACE: f64 = 0.5;

/// A longer time between two looks at the device says that this program, or the
/// whole machine, was stopped. What the device did meanwhile proves nothing.
const UNWATCHED: Duration = Duration::from_secs(1);

const ALSA_PULSE_PLUGIN: &str = "pulse";

/// Samples per block of the silent backend: 1024 stereo frames.
const NULL_BLOCK_SAMPLES: usize = 2_048;

const OPEN_TIMEOUT: Duration = Duration::from_secs(3);

/// Plays on the default output device.
///
/// Tries ALSA's route to PulseAudio, then PulseAudio directly, then the ALSA
/// default. Directly is not first because on WSLg that freezes: after the sound
/// server has been idle, it soon stops asking for audio. The type parameter exists so that tests can supply a pretend sound
/// system.
pub struct CpalBackend<H: HostTrait = cpal::Host> {
    hosts: fn() -> Vec<H>,
    output: Option<Output<<H::Device as DeviceTrait>::Stream>>,
}

/// A device that was opened and started. Plays until it is dropped.
struct Output<S> {
    stream: S,
    health: Arc<Health>,
    started: Instant,
    pace: Pace,
}

impl CpalBackend {
    /// Prepares the backend. The device is opened by [`Engine::new`](crate::Engine::new).
    // No `Default`: opening a sound device should be spelled out.
    #[expect(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::on(system_hosts)
    }
}

impl<H: HostTrait> CpalBackend<H> {
    fn on(hosts: fn() -> Vec<H>) -> Self {
        Self {
            hosts,
            output: None,
        }
    }
}

impl<H: HostTrait> Backend for CpalBackend<H>
where
    <H::Device as DeviceTrait>::Stream: Send + 'static,
{
    fn start(&mut self, render: &dyn Fn() -> RenderFn) -> Result<(), PlaybackError> {
        let mut result = Err(PlaybackError::NoDevice);
        for device in outputs(&(self.hosts)()) {
            match open(&device, render()) {
                Ok(output) => {
                    self.output = Some(output);
                    return Ok(());
                }
                Err(e) => result = Err(device_error(e)),
            }
        }
        result
    }

    fn take_error(&mut self) -> Option<PlaybackError> {
        self.take_error_at(Instant::now())
    }
}

impl<H: HostTrait> CpalBackend<H>
where
    <H::Device as DeviceTrait>::Stream: Send + 'static,
{
    fn take_error_at(&mut self, now: Instant) -> Option<PlaybackError> {
        let output = self.output.as_mut()?;
        let error = output.health.take_error(output.started, now);
        if error.is_some() {
            return error;
        }
        let rendered = output.health.rendered.load(Ordering::Relaxed);
        if !output.pace.too_slow(rendered, now) {
            return None;
        }
        if let Some(Output { stream, health, .. }) = self.output.take() {
            health.abandoned.store(true, Ordering::Relaxed);
            // Closing waits for the sound server, which does not answer.
            // Without a thread to spare it is closed right here.
            let _ = std::thread::Builder::new().spawn(move || drop(stream));
        }
        Some(PlaybackError::NotResponding)
    }
}

/// Every sound system on this machine that answers, best first.
fn system_hosts() -> Vec<cpal::Host> {
    cpal::available_hosts()
        .into_iter()
        .filter_map(|id| cpal::host_from_id(id).ok())
        .collect()
}

/// The outputs worth trying, best first.
///
/// ALSA has no default output on a machine where nobody configured one, WSL
/// included, but its PulseAudio plugin can still be opened by name. ALSA is the
/// last host, so the others are not asked for their devices if it has the plugin.
fn outputs<H: HostTrait>(hosts: &[H]) -> impl Iterator<Item = H::Device> {
    let plugin = hosts.iter().rev().find_map(|host| {
        let mut devices = host.devices().ok()?;
        devices.find(|device| device.id().is_ok_and(|id| id.id() == ALSA_PULSE_PLUGIN))
    });
    let defaults = hosts.iter().filter_map(H::default_output_device);
    plugin.into_iter().chain(defaults)
}

/// Opens a device and starts it.
///
/// Every attempt has a [`Health`] of its own, so that a device that failed to
/// open or start cannot speak for the one used instead.
fn open<D: DeviceTrait>(
    device: &D,
    mut render: RenderFn,
) -> Result<Output<D::Stream>, cpal::Error> {
    let config = StreamConfig {
        channels: CHANNELS,
        sample_rate: SAMPLE_RATE,
        buffer_size: BufferSize::Fixed(BLOCK_FRAMES),
    };
    let health = Arc::new(Health::default());
    let (blocks, errors) = (Arc::clone(&health), Arc::clone(&health));
    let stream = device
        .build_output_stream(
            config,
            move |out: &mut [f32], info: &OutputCallbackInfo| {
                if blocks.abandoned.load(Ordering::Relaxed) {
                    out.fill(0.0);
                    return;
                }
                let frames = out.len() / usize::from(CHANNELS);
                render(out, latency_frames(info, frames));
                blocks.rendered.fetch_add(frames as u64, Ordering::Relaxed);
            },
            move |e: cpal::Error| errors.report(e, Instant::now()),
            Some(OPEN_TIMEOUT),
        )
        .and_then(|stream| stream.play().map(|()| stream))
        .inspect_err(|_| health.abandoned.store(true, Ordering::Relaxed))?;
    let started = Instant::now();
    Ok(Output {
        stream,
        health,
        started,
        pace: Pace::new(started),
    })
}

/// What one attempt to use a device has told us.
#[derive(Default)]
struct Health {
    /// The attempt failed. A device that opens after its timeout must not render,
    /// because that would move the clock of the device used instead.
    abandoned: AtomicBool,
    /// Frames rendered so far.
    rendered: AtomicU64,
    // Never locked while audio is rendered.
    errors: Mutex<Errors>,
}

#[derive(Default)]
struct Errors {
    /// The device said that no more audio will come.
    ended: Option<PlaybackError>,
    /// The first error since the last block that the device may recover from.
    doubt: Option<Doubt>,
}

struct Doubt {
    error: PlaybackError,
    since: Instant,
    /// [`Health::rendered`] at that moment.
    rendered: u64,
}

impl Health {
    fn report(&self, e: cpal::Error, now: Instant) {
        let rendered = self.rendered.load(Ordering::Relaxed);
        let mut errors = lock(&self.errors);
        if ends_the_stream(e.kind()) {
            errors.ended.get_or_insert(device_error(e));
        } else if errors.doubt.as_ref().is_none_or(|d| d.rendered != rendered) {
            errors.doubt = Some(Doubt {
                error: device_error(e),
                since: now,
                rendered,
            });
        }
    }

    /// The error that stopped the output, if any. An error the device may recover
    /// from counts when no block has followed it for longer than [`STALLED`],
    /// not counting the time before the device was started.
    fn take_error(&self, started: Instant, now: Instant) -> Option<PlaybackError> {
        let rendered = self.rendered.load(Ordering::Relaxed);
        let mut errors = lock(&self.errors);
        if errors.ended.is_some() {
            return errors.ended.take();
        }
        let doubt = errors.doubt.take_if(|d| {
            d.rendered != rendered || now.saturating_duration_since(d.since.max(started)) > STALLED
        })?;
        (doubt.rendered == rendered).then_some(doubt.error)
    }
}

/// Compares the audio a device asks for with the time that passes. A device asks
/// all the time, also while the engine is paused.
///
/// Some sound servers stop asking without reporting an error, or ask for a block
/// only now and then, so neither errors nor the time since the last block tell.
struct Pace {
    /// Start of the present measurement, and [`Health::rendered`] at that moment.
    since: Instant,
    rendered: u64,
    looked: Instant,
}

impl Pace {
    fn new(now: Instant) -> Self {
        Self {
            since: now,
            rendered: 0,
            looked: now,
        }
    }

    /// Whether the device was too slow in a measurement that ends now. Call often.
    fn too_slow(&mut self, rendered: u64, now: Instant) -> bool {
        let unwatched = now.saturating_duration_since(self.looked) > UNWATCHED;
        self.looked = now;
        let passed = now.saturating_duration_since(self.since);
        if !unwatched && passed < PACE_WINDOW {
            return false;
        }
        let asked = (rendered - self.rendered) as f64 / f64::from(SAMPLE_RATE);
        self.since = now;
        self.rendered = rendered;
        !unwatched && asked < passed.as_secs_f64() * SLOWEST_PACE
    }
}

fn device_error(e: cpal::Error) -> PlaybackError {
    PlaybackError::Device(e.to_string())
}

/// Whether an error reported while playing always means that no more audio will
/// come. The device recovers from most others: ALSA's PulseAudio plugin, for
/// one, reports a few while it connects.
fn ends_the_stream(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated | ErrorKind::HostUnavailable
    )
}

/// Frames not yet heard at the end of a block of `block` frames.
///
/// The device reports when the block's first frame will be heard. The clock is
/// read at any time until the next block, during which the device plays about
/// one block, so half a block is the best single correction.
fn latency_frames(info: &OutputCallbackInfo, block: usize) -> u64 {
    let time = info.timestamp();
    let ahead = time.playback.duration_since(time.callback);
    (ahead.as_secs_f64() * f64::from(SAMPLE_RATE)).round() as u64 + block as u64 / 2
}

/// Renders without a device, only when told to.
///
/// Clones share one output, so keep a clone and give the other to the engine:
///
/// ```
/// use std::sync::Arc;
/// use mg_core::{AudioBuffer, StemId};
/// use mg_playback::{Engine, NullBackend, Track};
///
/// let output = NullBackend::new().with_capture();
/// let audio = Arc::new(AudioBuffer::new(44_100, 1, vec![0.1; 88_200]));
/// let engine = Engine::new(output.clone(), None, vec![Track { id: StemId::Mix, audio }])?;
/// engine.play();
/// output.advance(44_100);
/// assert_eq!(engine.position(), 1.0);
/// assert_eq!(output.take_captured().frames(), 44_100);
/// # Ok::<(), mg_playback::PlaybackError>(())
/// ```
#[derive(Clone, Default)]
pub struct NullBackend {
    state: Arc<Mutex<NullState>>,
}

#[derive(Default)]
struct NullState {
    render: Option<RenderFn>,
    capture: Option<Vec<f32>>,
}

impl NullBackend {
    /// Creates a silent output that keeps nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps everything rendered from now on, in memory, for
    /// [`NullBackend::take_captured`].
    #[must_use]
    pub fn with_capture(self) -> Self {
        lock(&self.state).capture = Some(Vec::new());
        self
    }

    /// Renders `frames` frames, as if the device had played them. Does nothing
    /// before an engine uses this backend.
    pub fn advance(&self, frames: usize) {
        let mut state = lock(&self.state);
        let NullState { render, capture } = &mut *state;
        let Some(render) = render else { return };
        // In blocks like a real device, so memory use does not depend on `frames`.
        let mut block = [0.0; NULL_BLOCK_SAMPLES];
        let mut left = frames * usize::from(CHANNELS);
        while left > 0 {
            let block = &mut block[..left.min(NULL_BLOCK_SAMPLES)];
            render(block, 0);
            if let Some(capture) = capture {
                capture.extend_from_slice(block);
            }
            left -= block.len();
        }
    }

    /// Takes what was rendered since the last call, silence while paused
    /// included. Empty unless [`NullBackend::with_capture`] was used.
    pub fn take_captured(&self) -> AudioBuffer {
        let mut state = lock(&self.state);
        let samples = state.capture.as_mut().map(std::mem::take);
        AudioBuffer::new(SAMPLE_RATE, CHANNELS, samples.unwrap_or_default())
    }
}

impl Backend for NullBackend {
    fn start(&mut self, render: &dyn Fn() -> RenderFn) -> Result<(), PlaybackError> {
        lock(&self.state).render = Some(render());
        Ok(())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
