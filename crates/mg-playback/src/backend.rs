//! Output backends: a real device and a silent one.

use std::sync::atomic::{AtomicU64, Ordering};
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

/// How long the device may go without asking for audio before an error that it
/// could have recovered from counts as final.
const STALLED: Duration = Duration::from_secs(1);

const ALSA_PULSE_PLUGIN: &str = "pulse";

/// Samples per block of the silent backend: 1024 stereo frames.
const NULL_BLOCK_SAMPLES: usize = 2_048;

const OPEN_TIMEOUT: Duration = Duration::from_secs(3);

/// Plays on the default output device.
///
/// Tries PulseAudio directly, then ALSA's route to PulseAudio, then the ALSA
/// default. The type parameter exists so that tests can supply a pretend sound
/// system.
pub struct CpalBackend<H: HostTrait = cpal::Host> {
    hosts: fn() -> Vec<H>,
    stream: Option<<H::Device as DeviceTrait>::Stream>,
    error: Arc<Mutex<Option<PlaybackError>>>,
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
            stream: None,
            error: Arc::default(),
        }
    }
}

impl<H: HostTrait> Backend for CpalBackend<H>
where
    <H::Device as DeviceTrait>::Stream: Send,
{
    fn start(&mut self, render: &dyn Fn() -> RenderFn) -> Result<(), PlaybackError> {
        let mut result = Err(PlaybackError::NoDevice);
        for host in (self.hosts)() {
            for device in outputs(&host) {
                match open(&device, render(), &self.error) {
                    Ok(stream) => {
                        self.stream = Some(stream);
                        return Ok(());
                    }
                    Err(e) => result = Err(device_error(e)),
                }
            }
        }
        result
    }

    fn take_error(&mut self) -> Option<PlaybackError> {
        lock(&self.error).take()
    }
}

/// Every sound system on this machine that answers, best first.
fn system_hosts() -> Vec<cpal::Host> {
    cpal::available_hosts()
        .into_iter()
        .filter_map(|id| cpal::host_from_id(id).ok())
        .collect()
}

/// The outputs of a host worth trying, best first.
///
/// ALSA has no default output on a machine where nobody configured one, WSL
/// included, but its PulseAudio plugin can still be opened by name.
fn outputs<H: HostTrait>(host: &H) -> impl Iterator<Item = H::Device> {
    let plugin = host.devices().ok().and_then(|mut devices| {
        devices.find(|device| device.id().is_ok_and(|id| id.id() == ALSA_PULSE_PLUGIN))
    });
    plugin.into_iter().chain(host.default_output_device())
}

/// Opens a device and starts it.
fn open<D: DeviceTrait>(
    device: &D,
    mut render: RenderFn,
    error: &Arc<Mutex<Option<PlaybackError>>>,
) -> Result<D::Stream, cpal::Error> {
    let config = StreamConfig {
        channels: CHANNELS,
        sample_rate: SAMPLE_RATE,
        buffer_size: BufferSize::Fixed(BLOCK_FRAMES),
    };
    let error = Arc::clone(error);
    let opened = Instant::now();
    // When the device last asked for audio, in milliseconds since `opened`.
    let asked = Arc::new(AtomicU64::new(0));
    let last_asked = Arc::clone(&asked);
    let stream = device.build_output_stream(
        config,
        move |out: &mut [f32], info: &OutputCallbackInfo| {
            let latency = latency_frames(info, out.len() / usize::from(CHANNELS));
            render(out, latency);
            asked.store(opened.elapsed().as_millis() as u64, Ordering::Relaxed);
        },
        move |e: cpal::Error| {
            let asked = Duration::from_millis(last_asked.load(Ordering::Relaxed));
            let quiet = opened.elapsed().saturating_sub(asked);
            if is_final(e.kind(), quiet) {
                lock(&error).get_or_insert(device_error(e));
            }
        },
        Some(OPEN_TIMEOUT),
    )?;
    stream.play()?;
    Ok(stream)
}

fn device_error(e: cpal::Error) -> PlaybackError {
    PlaybackError::Device(e.to_string())
}

/// Whether an error reported while playing means that no more audio will come,
/// given how long ago the device last asked for some.
///
/// The device recovers from most errors: ALSA's PulseAudio plugin, for one,
/// reports a few while it connects.
fn is_final(kind: ErrorKind, quiet: Duration) -> bool {
    let ends_the_stream = matches!(
        kind,
        ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated | ErrorKind::HostUnavailable
    );
    ends_the_stream || quiet > STALLED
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
