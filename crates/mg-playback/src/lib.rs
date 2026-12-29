//! Playback: output devices, the mixer, transport and the audio clock.
//!
//! An [`Engine`] mixes several tracks in sync and hands the result to a
//! [`Backend`]: [`CpalBackend`] for a real device, [`NullBackend`] for tests and
//! `--no-audio`. The clock counts frames given to the backend, so the cursor
//! follows the sound and not a timer.
#![forbid(unsafe_code)]

pub mod backend;
pub mod engine;
mod mixer;

pub use backend::{Backend, CpalBackend, NullBackend, RenderFn};
pub use engine::{Engine, Track};

use mg_core::StemId;

/// Samples per output frame. The engine always renders interleaved stereo.
pub const CHANNELS: u16 = 2;

/// Length in frames of the 5 ms gain ramp at every change that would click.
pub const RAMP_FRAMES: usize = mg_core::SAMPLE_RATE as usize / 200;

/// Why playback could not start or continue.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PlaybackError {
    /// The machine has no sound output.
    #[error("no audio output device found")]
    NoDevice,
    /// The output device could not be opened, or failed while playing.
    #[error("audio output failed: {0}")]
    Device(String),
    /// The output device was opened but takes hardly any audio.
    #[error("the sound device is not responding")]
    NotResponding,
    /// A buffer was not converted to the common sample rate first.
    #[error("audio must be at {expected} Hz, got {0} Hz", expected = mg_core::SAMPLE_RATE)]
    SampleRate(u32),
    /// The engine has no track with this id.
    #[error("no {0} track is loaded")]
    UnknownTrack(StemId),
    /// Two tracks were given the same id.
    #[error("more than one {0} track")]
    DuplicateTrack(StemId),
}
