//! Writing WAV files and reading them back.
#![allow(clippy::unwrap_used)]

mod common;

use std::io::ErrorKind;

use common::{file, wav_f32};
use hound::{SampleFormat, WavSpec, WavWriter};
use mg_core::AudioBuffer;
use mg_io::wav::{read, write_f32, write_i16};
use mg_io::{Error, decode};
use proptest::prelude::*;

#[test]
fn round_trip_is_exact_to_half_a_step() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stem.wav");
    let buffer = AudioBuffer::new(44_100, 2, common::song(0.5));
    write_i16(&path, &buffer).unwrap();
    for loaded in [read(&path).unwrap(), decode::load(&path, None).unwrap()] {
        assert_eq!((loaded.sample_rate, loaded.channels), (44_100, 2));
        assert_eq!(loaded.frames(), buffer.frames());
        for (a, b) in loaded.samples.iter().zip(&buffer.samples) {
            assert!((a - b).abs() <= 0.5 / 32_768.0 + 1e-7, "{a} and {b}");
        }
    }
    // A second round trip changes nothing.
    let first = read(&path).unwrap();
    write_i16(&path, &first).unwrap();
    assert_eq!(read(&path).unwrap(), first);
}

#[test]
fn extreme_samples_are_clipped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("loud.wav");
    let samples = vec![1.0, -1.0, 7.0, -7.0, f32::NAN, f32::INFINITY];
    write_i16(&path, &AudioBuffer::new(48_000, 1, samples)).unwrap();
    let top = 32_767.0 / 32_768.0;
    let loaded = read(&path).unwrap();
    assert_eq!(loaded.samples, [top, -1.0, top, -1.0, 0.0, top]);
    assert_eq!((loaded.sample_rate, loaded.channels), (48_000, 1));
}

#[test]
fn float_files_keep_samples_beyond_full_scale() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("loud.wav");
    let samples = vec![1.33, -7.0, 1e-9, -0.1, f32::NAN, f32::NEG_INFINITY, 0.5];
    write_f32(&path, &AudioBuffer::new(44_100, 2, samples)).unwrap();
    // The last frame was incomplete.
    let kept = AudioBuffer::new(44_100, 2, vec![1.33, -7.0, 1e-9, -0.1, 0.0, 0.0]);
    assert_eq!(read(&path).unwrap(), kept);
    assert_eq!(decode::load(&path, None).unwrap(), kept);
    let result = write_f32(&path, &AudioBuffer::new(0, 1, vec![0.0]));
    assert!(matches!(result, Err(Error::InvalidAudio(_))));
}

#[test]
fn an_incomplete_frame_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("odd.wav");
    write_i16(&path, &AudioBuffer::new(44_100, 2, vec![0.5; 5])).unwrap();
    assert_eq!(read(&path).unwrap().samples, [0.5; 4]);
    write_i16(&path, &AudioBuffer::new(44_100, 2, Vec::new())).unwrap();
    assert_eq!(read(&path).unwrap().frames(), 0);
}

#[test]
fn reads_every_bit_depth() {
    for bits in [8, 16, 24, 32] {
        let spec = WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: bits,
            sample_format: SampleFormat::Int,
        };
        let mut bytes = std::io::Cursor::new(Vec::new());
        let mut writer = WavWriter::new(&mut bytes, spec).unwrap();
        for quarter in [2i64, -4, 0, 1] {
            writer.write_sample((quarter << (bits - 3)) as i32).unwrap();
        }
        writer.finalize().unwrap();
        let (_dir, path) = file("int.wav", &bytes.into_inner());
        assert_eq!(
            read(&path).unwrap().samples,
            [0.5, -1.0, 0.0, 0.25],
            "{bits}"
        );
    }
    let (_dir, path) = file("float.wav", &wav_f32(&[0.1, -1.5], 2, 44_100));
    assert_eq!(read(&path).unwrap().samples, [0.1, -1.5]);
}

#[test]
fn errors_name_the_cause() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.wav");
    assert!(matches!(read(&missing), Err(Error::NotFound { .. })));
    assert!(matches!(read(dir.path()), Err(Error::Read { .. })));
    let whole = wav_f32(&[0.1; 100], 2, 44_100);
    for bytes in [&b""[..], b"not a wav file", &whole[..whole.len() - 50]] {
        let (_dir, path) = file("bad.wav", bytes);
        let error = read(&path).unwrap_err();
        assert!(matches!(error, Error::Unsupported { .. }), "{error}");
    }

    let buffer = AudioBuffer::new(44_100, 1, vec![0.0]);
    let nowhere = dir.path().join("no folder").join("a.wav");
    let error = write_i16(&nowhere, &buffer).unwrap_err();
    let Error::Write { path, source } = error else {
        panic!("{error}");
    };
    assert_eq!((path, source.kind()), (nowhere, ErrorKind::NotFound));
    for (rate, channels) in [(44_100, 0), (0, 1)] {
        let result = write_i16(&missing, &AudioBuffer::new(rate, channels, vec![0.0]));
        assert!(matches!(result, Err(Error::InvalidAudio(_))));
        assert!(!missing.exists());
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn any_samples_survive_a_round_trip(
        samples in prop::collection::vec(-1.0f32..0.9999, 0..500),
        channels in 1u16..7,
        rate in 1u32..200_000,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("any.wav");
        let buffer = AudioBuffer::new(rate, channels, samples);
        write_i16(&path, &buffer).unwrap();
        let loaded = read(&path).unwrap();
        prop_assert_eq!(loaded.frames(), buffer.frames());
        prop_assert_eq!((loaded.sample_rate, loaded.channels), (rate, channels));
        for (a, b) in loaded.samples.iter().zip(&buffer.samples) {
            prop_assert!((a - b).abs() <= 0.5 / 32_768.0 + 1e-7);
        }
        let loud = AudioBuffer::new(rate, channels, buffer.samples.iter().map(|s| s * 9.7).collect());
        write_f32(&path, &loud).unwrap();
        let whole = loud.frames() * usize::from(channels);
        prop_assert_eq!(&read(&path).unwrap().samples, &loud.samples[..whole]);
    }
}
