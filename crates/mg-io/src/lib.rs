//! Audio file input and output: decoding, resampling and WAV files.
//!
//! [`decode::load`] is the way in for songs: it returns 44.1 kHz stereo whatever
//! the file holds. [`wav`] reads and writes stems without changing their format.
#![forbid(unsafe_code)]

pub mod decode;
mod downmix;
mod error;
pub mod resample;
mod timecode;
pub mod wav;

pub use error::{Error, Result};
pub use timecode::parse_timecode;
