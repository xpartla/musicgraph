//! Input files for the program under test.

use std::path::Path;

use hound::{SampleFormat, WavSpec, WavWriter};
use mg_core::SAMPLE_RATE;
use tempfile::TempDir;

use crate::{Error, Result};

/// Writes interleaved samples as a 16-bit WAV file at [`SAMPLE_RATE`], the
/// format of cached stems. Fails when a sample is outside -1 to 1 or the
/// samples do not divide evenly between the channels.
pub fn write_wav(path: impl AsRef<Path>, samples: &[f32], channels: u16) -> Result<()> {
    if channels == 0 || !samples.len().is_multiple_of(usize::from(channels)) {
        return Err(Error::InvalidSamples(format!(
            "{} samples do not divide between {channels} channels",
            samples.len()
        )));
    }
    if let Some(i) = samples.iter().position(|s| !(-1.0..=1.0).contains(s)) {
        return Err(Error::InvalidSamples(format!(
            "sample {i} is {}, outside -1 to 1",
            samples[i]
        )));
    }

    let path = path.as_ref();
    let write = || -> hound::Result<()> {
        let spec = WavSpec {
            channels,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::create(path, spec)?;
        for sample in samples {
            // Full scale is 32768, one more than the largest value.
            writer.write_sample((sample * 32_768.0).round().min(32_767.0) as i16)?;
        }
        writer.finalize()
    };
    write().map_err(|source| Error::Wav {
        path: path.into(),
        source,
    })
}

/// Creates a directory for `--stems`, with one `<name>.wav` for each stem. The
/// samples are mono; the files are stereo, like cached stems, with the same
/// signal on both sides. The directory is deleted when the result is dropped.
pub fn temp_stems(stems: &[(&str, &[f32])]) -> Result<TempDir> {
    let dir = TempDir::with_prefix("mg-e2e-stems-")?;
    for (name, mono) in stems {
        let stereo: Vec<f32> = mono.iter().flat_map(|s| [*s, *s]).collect();
        write_wav(dir.path().join(format!("{name}.wav")), &stereo, 2)?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_wav;
    use mg_core::testsignal::sine;

    #[test]
    fn a_written_file_reads_back_the_same() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.wav");
        let samples = [0.0, 0.5, -0.5, 1.0, -1.0, 0.25];
        write_wav(&path, &samples, 2).unwrap();
        let read = read_wav(&path).unwrap();
        assert_eq!((read.sample_rate, read.channels), (44_100, 2));
        assert_eq!(read.samples.len(), samples.len());
        for (a, b) in read.samples.iter().zip(samples) {
            assert!((a - b).abs() <= 1.0 / 32_768.0, "{a} {b}");
        }
    }

    #[test]
    fn unusable_samples_are_refused() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a.wav");
        for (samples, channels) in [
            (&[0.0, 1.5][..], 1),
            (&[f32::NAN], 1),
            (&[0.0; 3], 2),
            (&[0.0], 0),
        ] {
            let error = write_wav(&path, samples, channels).unwrap_err();
            assert!(matches!(error, Error::InvalidSamples(_)), "{error}");
            assert!(!path.exists());
        }
    }

    #[test]
    fn stems_are_stereo_files_that_vanish_with_the_directory() {
        let (bass, vocals) = (sine(110.0, 0.5, 0.1), sine(440.0, 0.25, 0.2));
        let dir = temp_stems(&[("bass", &bass), ("vocals", &vocals)]).unwrap();
        let path = dir.path().to_owned();
        for (name, mono) in [("bass", &bass), ("vocals", &vocals)] {
            let stem = read_wav(path.join(format!("{name}.wav"))).unwrap();
            assert_eq!((stem.channels, stem.frames()), (2, mono.len()));
            for (frame, expected) in stem.samples.chunks(2).zip(mono) {
                assert_eq!(frame[0], frame[1]);
                assert!((frame[0] - expected).abs() < 1e-4);
            }
        }
        assert_eq!(std::fs::read_dir(&path).unwrap().count(), 2);
        drop(dir);
        assert!(!path.exists());
    }
}
