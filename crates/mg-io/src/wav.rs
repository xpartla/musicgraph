//! Reading and writing WAV files.
//!
//! These functions keep the sample rate and channels as they are. Use
//! [`crate::decode::load`] for a song in an unknown format.

use std::io;
use std::path::Path;

use hound::{Sample, SampleFormat, WavReader, WavSpec, WavWriter};
use mg_core::AudioBuffer;

use crate::{Error, Result};

/// Full scale of a 16-bit sample. The same factor is used for reading and
/// writing, so a round trip is exact to half a step.
const FULL_SCALE_I16: f32 = 32_768.0;

/// Writes a 16-bit WAV file, replacing any file at `path`.
///
/// Samples outside -1..1 are clipped. An incomplete last frame is left out.
/// Fails when the buffer has no channels or no sample rate.
pub fn write_i16(path: &Path, buffer: &AudioBuffer) -> Result<()> {
    // The cast saturates, and turns NaN into silence.
    write(path, buffer, 16, SampleFormat::Int, |sample| {
        (sample * FULL_SCALE_I16).round() as i16
    })
}

/// Writes a WAV file of 32-bit float samples, replacing any file at `path`.
///
/// Samples are kept exactly, also outside -1..1. Those that are infinite or not
/// a number become silence, as in [`crate::decode::load`]. An incomplete last
/// frame is left out. Fails when the buffer has no channels or no sample rate.
pub fn write_f32(path: &Path, buffer: &AudioBuffer) -> Result<()> {
    write(path, buffer, 32, SampleFormat::Float, |sample| {
        if sample.is_finite() { sample } else { 0.0 }
    })
}

fn write<S: Sample>(
    path: &Path,
    buffer: &AudioBuffer,
    bits_per_sample: u16,
    sample_format: SampleFormat,
    convert: impl Fn(f32) -> S,
) -> Result<()> {
    if buffer.channels == 0 || buffer.sample_rate == 0 {
        let reason = "a WAV file needs channels and a sample rate";
        return Err(Error::InvalidAudio(reason.to_owned()));
    }
    let failed = |error| Error::Write {
        path: path.to_owned(),
        source: io_error(error),
    };
    let spec = WavSpec {
        channels: buffer.channels,
        sample_rate: buffer.sample_rate,
        bits_per_sample,
        sample_format,
    };
    let mut writer = WavWriter::create(path, spec).map_err(failed)?;
    let samples = buffer.frames() * usize::from(buffer.channels);
    for sample in &buffer.samples[..samples] {
        writer.write_sample(convert(*sample)).map_err(failed)?;
    }
    writer.finalize().map_err(failed)
}

/// Reads a WAV file with integer samples of up to 32 bits or 32-bit float
/// samples.
pub fn read(path: &Path) -> Result<AudioBuffer> {
    let failed = |error| match error {
        // Only errors from the system carry a code. A file that stops too early
        // is damaged; the disk is fine.
        hound::Error::IoError(source) if source.raw_os_error().is_some() => {
            Error::read(path, source)
        }
        other => Error::unsupported(path, other),
    };
    let mut reader = WavReader::open(path).map_err(failed)?;
    let spec = reader.spec();
    let samples = match spec.sample_format {
        SampleFormat::Float => reader.samples::<f32>().collect(),
        SampleFormat::Int => {
            let scale = 1.0 / 2f32.powi(i32::from(spec.bits_per_sample) - 1);
            reader
                .samples::<i32>()
                .map(|sample| Ok(sample? as f32 * scale))
                .collect::<hound::Result<_>>()
        }
    }
    .map_err(failed)?;
    Ok(AudioBuffer::new(spec.sample_rate, spec.channels, samples))
}

fn io_error(error: hound::Error) -> io::Error {
    match error {
        hound::Error::IoError(source) => source,
        other => io::Error::other(other),
    }
}
