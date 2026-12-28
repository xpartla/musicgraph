//! Shared data types, traits, music helpers and test signals.
//!
//! Every other crate depends on this one, so it stays free of heavy
//! dependencies. The types here are the frozen contract described in section 4
//! of `plans/PLAN.md`; read section 7 there before changing any of them.
#![forbid(unsafe_code)]

mod analysis;
mod audio;
mod music;
mod separate;
mod stem;
pub mod testing;
pub mod testsignal;

pub use analysis::{
    BeatGrid, ChordSegment, DrumEvent, DrumKind, Partial, PitchFrame, PitchTrack, VibratoEstimate,
};
pub use audio::AudioBuffer;
pub use music::{cents_between, hz_to_midi, midi_to_hz, midi_to_name};
pub use separate::{SeparateError, Separator};
pub use stem::StemId;

/// Sample rate of all audio after decoding, in Hz.
pub const SAMPLE_RATE: u32 = 44_100;

/// A time in seconds, always relative to the start of the loaded range.
pub type Seconds = f64;
