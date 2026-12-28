//! Loading files in every supported format, whole and in part.
#![allow(clippy::unwrap_used)]

mod common;

use std::ops::Range;
use std::path::Path;

use common::{aac, file, flac, m4a, mka, mp3, mp3_at, ogg, song, wav, wav_f32};
use mg_core::testsignal::sine;
use mg_core::{AudioBuffer, SAMPLE_RATE};
use mg_io::Error;
use mg_io::decode::load;
use proptest::prelude::*;

/// The same song in every format. The number is how far the encoder and decoder
/// may delay it, in frames of 44.1 kHz.
fn all_formats(seconds: f64) -> Vec<(&'static str, Vec<u8>, usize)> {
    let samples = song(seconds);
    vec![
        ("song.wav", wav(&samples, 2, 44_100), 0),
        ("song.flac", flac(&samples, 2, 44_100), 0),
        ("song.mp3", mp3(&samples, 44_100), 1_200),
        ("song.ogg", ogg(&samples, 44_100), 0),
        ("song.aac", aac(&samples, 44_100), 1_024),
        ("song.m4a", m4a(&samples, 44_100, 44_100), 1_024),
    ]
}

fn check_canonical(audio: &AudioBuffer) {
    assert_eq!((audio.sample_rate, audio.channels), (SAMPLE_RATE, 2));
    assert_eq!(audio.samples.len() % 2, 0);
    assert!(!audio.samples.is_empty());
    assert!(audio.samples.iter().all(|s| s.is_finite()));
}

fn largest_difference(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

/// Correlation of two signals; 1 when they are the same up to level.
fn similarity(a: &[f32], b: &[f32]) -> f32 {
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
}

#[test]
fn lossless_files_come_back_within_quantisation() {
    let samples = song(1.0);
    for (name, bytes) in [
        ("song.wav", wav(&samples, 2, 44_100)),
        ("song.flac", flac(&samples, 2, 44_100)),
    ] {
        let (_dir, path) = file(name, &bytes);
        let audio = load(&path, None).unwrap();
        check_canonical(&audio);
        assert_eq!(audio.frames(), 44_100, "{name}");
        let error = largest_difference(&audio.samples, &samples);
        assert!(error <= 0.5 / 32_768.0 + 1e-7, "{name}: {error}");
    }
}

#[test]
fn every_format_gives_back_the_song() {
    let original = AudioBuffer::new(SAMPLE_RATE, 2, song(2.0));
    for (name, bytes, max_delay) in all_formats(2.0) {
        let (_dir, path) = file(name, &bytes);
        let audio = load(&path, None).unwrap();
        check_canonical(&audio);
        // Lossy formats end on a whole packet.
        let extra = audio.frames() as i64 - 88_200;
        assert!((0..=4_096).contains(&extra), "{name}: {extra} extra frames");
        for channel in 0..2 {
            let (expected, actual) = (original.channel(channel), audio.channel(channel));
            let (delay, _) = (0..=max_delay)
                .map(|d| (d, similarity(&expected[..4_000], &actual[d..d + 4_000])))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            let match_all = similarity(&expected[..60_000], &actual[delay..delay + 60_000]);
            assert!(
                match_all > 0.999,
                "{name}: {match_all} at a delay of {delay}"
            );
            let error = largest_difference(&expected[5_000..60_000], &actual[delay + 5_000..]);
            assert!(error < 0.1, "{name}: {error} at a delay of {delay}");
        }
    }
}

#[test]
fn a_range_equals_the_same_part_of_the_whole_file() {
    let samples = song(4.0);
    let mut files = all_formats(4.0);
    files.extend([
        ("48k.wav", wav(&samples, 2, 48_000), 0),
        ("48k.mp3", mp3(&samples, 48_000), 0),
        ("48k.ogg", ogg(&samples, 48_000), 0),
        ("48k.m4a", m4a(&samples, 48_000, 48_000), 0),
        // Timestamps that do not count frames.
        ("ticks.m4a", m4a(&samples, 48_000, 24_000), 0),
        ("22k.flac", flac(&samples, 2, 22_050), 0),
        ("96k.flac", flac(&samples, 2, 96_000), 0),
    ]);
    for (name, bytes, _) in files {
        let (_dir, path) = file(name, &bytes);
        let whole = load(&path, None).unwrap();
        let end = whole.duration();
        for (from, to) in [
            (0.0, 0.5),
            (0.1, 0.35),
            (1.0, 1.5),
            (1.234_567, 1.876_543),
            (1.2, 1.200_1),
            (1.0, f64::INFINITY),
            (end - 0.01, end + 5.0),
            (-3.0, 0.25),
        ] {
            let part = load(&path, Some((from, to))).unwrap();
            check_canonical(&part);
            let expected = whole.slice(from, to);
            assert_eq!(part.frames(), expected.frames(), "{name} {from}..{to}");
            let error = largest_difference(&part.samples, &expected.samples);
            assert!(error < 1e-4, "{name} {from}..{to}: {error}");
        }
    }
}

#[test]
fn ranges_in_matroska_equal_the_whole_file() {
    // The index leads the reader past the wanted part, which it does not report.
    let (_dir, path) = file("song.mka", &mka(&song(8.0), 44_100));
    let whole = load(&path, None).unwrap();
    assert_eq!(whole.frames(), 352_800);
    for from in [0.5, 1.9, 2.5, 4.0, 5.3, 7.5] {
        let part = load(&path, Some((from, from + 0.4))).unwrap();
        assert_eq!(part, whole.slice(from, from + 0.4), "from {from}");
    }
}

#[test]
fn a_one_second_range_has_exactly_44100_frames() {
    let samples = song(3.0);
    for rate in [22_050, 44_100, 48_000] {
        let (_dir, path) = file("song.wav", &wav(&samples, 2, rate));
        let audio = load(&path, Some((0.3, 1.3))).unwrap();
        assert_eq!(audio.frames(), 44_100, "{rate}");
    }
    let (_dir, path) = file("song.wav", &wav(&samples, 2, 44_100));
    assert_eq!(load(&path, Some((1.0, 2.0))).unwrap().frames(), 44_100);
}

#[test]
fn mono_fills_both_channels() {
    let samples = sine(440.0, 0.5, 1.0);
    for bytes in [wav(&samples, 1, 44_100), flac(&samples, 1, 48_000)] {
        let (_dir, path) = file("mono", &bytes);
        let audio = load(&path, None).unwrap();
        check_canonical(&audio);
        assert_eq!(audio.channel(0), audio.channel(1));
        assert!(audio.channel(0).iter().any(|s| s.abs() > 0.45));
    }
}

#[test]
fn surround_is_mixed_down() {
    // Front left is steady, everything else is silent.
    let samples: Vec<f32> = [0.5, 0.0, 0.0, 0.0, 0.0, 0.0].repeat(1_000);
    let (_dir, path) = file("surround.wav", &wav(&samples, 6, 44_100));
    let audio = load(&path, None).unwrap();
    check_canonical(&audio);
    assert_eq!(audio.frames(), 1_000);
    assert!(audio.channel(0).iter().all(|&s| s > 0.1));
    assert!(audio.channel(1).iter().all(|&s| s == 0.0));
}

#[test]
fn the_content_decides_the_format_not_the_name() {
    let (_dir, path) = file("really-a-flac.mp3", &flac(&song(0.5), 2, 44_100));
    assert_eq!(load(&path, None).unwrap().frames(), 22_050);
}

#[test]
fn an_ogg_recording_that_starts_late_counts_from_its_first_sound() {
    let bytes = ogg(&song(20.0), 44_100);
    let pages = ogg_pages(&bytes);
    // Two pages of headers, then audio. Drop the first pages of audio, as when
    // someone tunes in to a stream.
    let late = [&bytes[..pages[2].start], &bytes[pages[4].start..]].concat();
    let (_dir, path) = file("late.ogg", &late);
    let whole = load(&path, None).unwrap();
    assert!(
        (3.0..19.0).contains(&whole.duration()),
        "{}",
        whole.duration()
    );
    for from in [2.0, 9.0] {
        let part = load(&path, Some((from, from + 0.5))).unwrap();
        assert_eq!(part.frames(), 22_050);
        let expected = whole.slice(from, from + 0.5);
        let error = largest_difference(&part.samples, &expected.samples);
        assert!(error < 1e-4, "{error}");
    }
}

#[test]
fn joined_ogg_recordings_play_one_after_the_other() {
    let part = ogg(&song(1.0), 44_100);
    let mut second = part.clone();
    renumber_ogg(&mut second);
    let (_dir, path) = file("joined.ogg", &[part.clone(), second.clone()].concat());
    let audio = load(&path, None).unwrap();
    let (_dir, single) = file("single.ogg", &part);
    let single = load(&single, None).unwrap();
    assert_eq!(audio.samples, single.samples.repeat(2));

    let mut other_rate = ogg(&song(1.0), 48_000);
    renumber_ogg(&mut other_rate);
    let (_dir, path) = file("mixed.ogg", &[part, other_rate].concat());
    let error = load(&path, None).unwrap_err();
    assert!(matches!(error, Error::Unsupported { .. }), "{error}");
}

/// Where each page of an Ogg file is.
fn ogg_pages(bytes: &[u8]) -> Vec<Range<usize>> {
    let mut pages = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        assert_eq!(&bytes[start..start + 4], b"OggS");
        let segments = usize::from(bytes[start + 26]);
        let table = &bytes[start + 27..start + 27 + segments];
        let end = start + 27 + segments + table.iter().map(|&n| usize::from(n)).sum::<usize>();
        pages.push(start..end);
        start = end;
    }
    pages
}

/// Gives every page another stream number, as a second recording would have.
fn renumber_ogg(bytes: &mut [u8]) {
    for range in ogg_pages(bytes) {
        let page = &mut bytes[range];
        page[14] ^= 0x55;
        page[22..26].fill(0);
        let mut crc = 0u32;
        for &byte in page.iter() {
            crc ^= u32::from(byte) << 24;
            for _ in 0..8 {
                let carry = if crc >> 31 == 1 { 0x04c1_1db7 } else { 0 };
                crc = (crc << 1) ^ carry;
            }
        }
        page[22..26].copy_from_slice(&crc.to_le_bytes());
    }
}

#[test]
fn a_file_that_breaks_off_gives_what_there_is() {
    // Long enough for several Ogg pages; a page that is cut off is lost.
    for (name, bytes, _) in all_formats(8.0) {
        let (_dir, path) = file(name, &bytes[..bytes.len() * 6 / 10]);
        let result = load(&path, None);
        if name == "song.m4a" {
            // The MP4 reader insists on the length that the file states.
            assert!(matches!(result, Err(Error::Unsupported { .. })));
            continue;
        }
        let audio = result.unwrap();
        check_canonical(&audio);
        let seconds = audio.duration();
        assert!((2.5..7.0).contains(&seconds), "{name}: {seconds}");
    }
}

#[test]
fn a_wrong_length_in_an_mp3_does_not_cut_the_song() {
    let samples = song(6.0);
    let (loud, quiet) = samples.split_at(44_100);
    // The length is guessed from the first frames, which are the largest.
    let variable = [mp3_at(loud, 44_100, 320), mp3_at(quiet, 44_100, 64)].concat();
    // The first of two joined files states only its own length.
    let mut stated = mp3(&samples, 44_100);
    let mut tag = stated[..626].to_vec();
    tag[4..].fill(0);
    tag[36..40].copy_from_slice(b"Info");
    tag[40..48].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 40]);
    stated.splice(..0, tag);
    for (name, bytes) in [("variable.mp3", variable), ("joined.mp3", stated)] {
        let (_dir, path) = file(name, &bytes);
        let whole = load(&path, None).unwrap();
        check_canonical(&whole);
        assert!(whole.duration() >= 5.9, "{name}: {}", whole.duration());
        let level = whole.samples[whole.samples.len() - 40_000..][..20_000]
            .iter()
            .fold(0.0f32, |max, s| max.max(s.abs()));
        assert!(level > 0.4, "{name}: the end is silent");
        for from in [0.5, 2.0, 5.0] {
            let part = load(&path, Some((from, from + 0.5))).unwrap();
            let expected = whole.slice(from, from + 0.5);
            assert_eq!(part.frames(), 22_050, "{name} from {from}");
            let error = largest_difference(&part.samples, &expected.samples);
            assert!(error < 1e-4, "{name} from {from}: {error}");
        }
    }
}

#[test]
fn damage_does_not_move_what_comes_after_it() {
    for (name, mut bytes, _) in all_formats(8.0) {
        let (_dir, path) = file(name, &bytes);
        let intact = load(&path, None).unwrap();
        let third = bytes.len() / 3;
        for (index, byte) in bytes[third..third + 3_000].iter_mut().enumerate() {
            *byte = (index * index / 7 + index * 31) as u8;
        }
        let (_dir, path) = file(name, &bytes);
        let whole = load(&path, None).unwrap();
        check_canonical(&whole);
        for from in [1.0, 2.0, 2.5, 3.0, 5.5, 6.0, 7.0] {
            let part = load(&path, Some((from, from + 0.4))).unwrap();
            let expected = whole.slice(from, from + 0.4);
            assert_eq!(part.frames(), expected.frames(), "{name} from {from}");
            let error = largest_difference(&part.samples, &expected.samples);
            assert!(error < 1e-4, "{name} from {from}: {error}");
        }
        // Bare streams of packets do not say when a packet was due.
        if name != "song.mp3" && name != "song.aac" {
            assert_eq!(whole.frames(), intact.frames(), "{name}");
            let error = largest_difference(
                &whole.slice(6.5, 7.5).samples,
                &intact.slice(6.5, 7.5).samples,
            );
            assert!(error < 1e-4, "{name}: {error}");
        }
    }
}

/// The memory a gap takes must follow from its length in seconds, also when a
/// low sample rate makes that few frames.
#[test]
fn a_gap_of_more_than_five_minutes_is_not_filled_in() {
    // The timestamps of a Matroska file at 1 kHz count frames.
    let bytes = mka(&song(4.0)[..8_000], 1_000);
    let time_of = |ms: u32| [&[0xe7, 1, 0, 0, 0, 0, 0, 0, 4][..], &ms.to_be_bytes()].concat();
    let second = time_of(2_000);
    let place = bytes
        .windows(second.len())
        .position(|part| part == second)
        .unwrap();
    for (gap_s, is_filled) in [(299, true), (301, false), (13_000, false)] {
        let mut bytes = bytes.clone();
        bytes[place..place + second.len()].copy_from_slice(&time_of(2_000 + gap_s * 1_000));
        let (_dir, path) = file("gap.mka", &bytes);
        // Only a short range, so that the gap itself needs no memory here.
        let range = load(&path, Some((200.0, 201.0))).map(|audio| audio.frames());
        assert_eq!(range.is_ok(), is_filled, "{gap_s} s: {range:?}");
        let end = if is_filled { f64::from(gap_s) } else { 0.0 };
        let audio = load(&path, Some((end + 3.0, end + 10.0))).unwrap();
        assert_eq!(audio.frames(), 44_100, "{gap_s} s");
        assert!(audio.samples.iter().any(|s| s.abs() > 0.1), "{gap_s} s");
    }
}

/// Packets in a Matroska file need not state their length. Those skipped on the
/// way to a range must not count as lost audio.
#[test]
fn a_late_range_in_a_slow_matroska_file_is_intact() {
    let samples = song(8.0);
    let (_dir, matroska) = file("slow.mka", &mka(&samples, 1_000));
    let (_dir, plain) = file("slow.wav", &wav(&samples, 2, 1_000));
    // Later than the longest silence.
    let range = Some((340.0, 341.0));
    let (matroska, plain) = (
        load(&matroska, range).unwrap(),
        load(&plain, range).unwrap(),
    );
    assert_eq!(matroska.frames(), plain.frames());
    assert!(largest_difference(&matroska.samples, &plain.samples) < 1e-4);
}

#[test]
fn a_damaged_packet_does_not_end_the_song() {
    let mut bytes = mp3(&song(2.0), 44_100);
    let middle = bytes.len() / 2;
    bytes[middle..middle + 2_000].fill(0x5a);
    let (_dir, path) = file("scratched.mp3", &bytes);
    let audio = load(&path, None).unwrap();
    check_canonical(&audio);
    assert!(audio.duration() > 1.8, "{}", audio.duration());
}

#[test]
fn numbers_that_are_not_numbers_become_silence() {
    let mut samples = vec![0.25; 2_000];
    samples[500] = f32::NAN;
    samples[501] = f32::INFINITY;
    for rate in [44_100, 48_000] {
        let (_dir, path) = file("broken.wav", &wav_f32(&samples, 2, rate));
        check_canonical(&load(&path, None).unwrap());
    }
    let (_dir, path) = file("broken.wav", &wav_f32(&samples, 2, 44_100));
    let audio = load(&path, None).unwrap();
    assert_eq!(audio.samples[498..504], [0.25, 0.25, 0.0, 0.0, 0.25, 0.25]);
}

#[test]
fn missing_and_unreadable_files() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("no such song.mp3");
    let error = load(&missing, None).unwrap_err();
    assert!(matches!(&error, Error::NotFound { path } if *path == missing));
    assert!(error.to_string().contains("no such song.mp3"), "{error}");
    // A folder opens but cannot be read.
    let error = load(dir.path(), None).unwrap_err();
    assert!(matches!(error, Error::Read { .. }), "{error}");
}

#[test]
fn files_that_are_not_audio() {
    for bytes in [
        &b""[..],
        b"x",
        b"RIFF",
        b"just some text, not a song",
        &[0; 5_000],
    ] {
        let (_dir, path) = file("song.wav", bytes);
        let error = load(&path, None).unwrap_err();
        assert!(matches!(error, Error::Unsupported { .. }), "{error}");
    }
}

#[test]
fn a_header_that_breaks_the_decoder_is_an_error() {
    let mut bytes = wav(&song(0.1), 2, 44_100);
    // 32 770 channels: the decoder overflows on this in debug builds.
    bytes[23] = 0x80;
    let (_dir, path) = file("damaged.wav", &bytes);
    let error = load(&path, None).unwrap_err();
    assert!(matches!(error, Error::Unsupported { .. }), "{error}");
}

#[test]
fn a_file_without_samples_has_no_audio() {
    let (_dir, path) = file("empty.wav", &wav(&[], 2, 44_100));
    let error = load(&path, None).unwrap_err();
    assert!(matches!(error, Error::NoAudio { .. }), "{error}");
}

#[test]
fn a_single_frame_is_enough() {
    for rate in [44_100, 48_000] {
        let (_dir, path) = file("click.wav", &wav(&[0.5, -0.5], 2, rate));
        assert_eq!(load(&path, None).unwrap().frames(), 1, "{rate}");
    }
}

#[test]
fn absurd_sample_rates_are_refused() {
    for rate in [1, 999, 768_001, 4_000_000_000] {
        let mut bytes = wav(&[0.5; 200], 2, 44_100);
        bytes[24..28].copy_from_slice(&u32::to_le_bytes(rate));
        let (_dir, path) = file("absurd.wav", &bytes);
        let error = load(&path, None).unwrap_err();
        assert!(
            matches!(error, Error::Unsupported { .. }),
            "{rate}: {error}"
        );
    }
}

#[test]
fn ranges_without_audio() {
    let check = |path: &Path, from: f64, to: f64| {
        let error = load(path, Some((from, to))).unwrap_err();
        assert!(
            matches!(error, Error::EmptyRange { .. }),
            "{from}..{to}: {error}"
        );
    };
    for (name, bytes, _) in all_formats(1.0) {
        let (_dir, path) = file(name, &bytes);
        for (from, to) in [
            (0.5, 0.5),
            (0.8, 0.2),
            (0.5, 0.4),
            (-2.0, -1.0),
            (-1.0, 0.0),
            (0.5, 0.500_001),
            (1.2, 1.4),
            (60.0, 70.0),
            (1e300, f64::INFINITY),
            (f64::INFINITY, f64::INFINITY),
            (f64::NAN, 1.0),
            (0.0, f64::NAN),
        ] {
            check(&path, from, to);
        }
    }
    let (_dir, path) = file("blip.wav", &wav(&[0.1; 200], 2, 44_100));
    check(&path, 0.05, 0.1);
}

proptest! {
    #[test]
    fn arbitrary_bytes_never_panic(
        bytes in prop::collection::vec(any::<u8>(), 0..4_096),
        start in prop::sample::select(vec![
            &b""[..], b"RIFF\x00\x10\x00\x00WAVEfmt ", b"fLaC", b"OggS", b"ID3", b"\xff\xfb\x90",
            b"\xff\xf1\x50", b"\x00\x00\x00\x14ftypM4A ",
        ]),
        from in 0.0f64..2.0,
    ) {
        let (_dir, path) = file("song", &[start, &bytes].concat());
        for range in [None, Some((from, from + 1.0))] {
            if let Ok(audio) = load(&path, range) {
                check_canonical(&audio);
            }
        }
        let _ = mg_io::wav::read(&path);
    }

    #[test]
    fn damaged_files_never_panic(
        format in 0usize..6,
        damage in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..20),
        in_header in any::<bool>(),
        from in 0.0f64..0.4,
    ) {
        thread_local! {
            static FILES: Vec<(&'static str, Vec<u8>, usize)> = all_formats(0.4);
        }
        let (name, mut bytes, _) = FILES.with(|files| files[format].clone());
        let reach = if in_header { 200 } else { bytes.len() };
        for (index, value) in damage {
            bytes[index.index(reach)] = value;
        }
        let (_dir, path) = file(name, &bytes);
        for range in [None, Some((from, from + 0.1))] {
            if let Ok(audio) = load(&path, range) {
                check_canonical(&audio);
            }
        }
        let _ = mg_io::wav::read(&path);
    }
}

#[test]
#[ignore = "performance; run in release mode"]
fn ten_minutes_load_in_under_five_seconds() {
    let minute = song(60.0);
    let samples = minute.repeat(11);
    for (name, bytes, frames) in [
        ("long.wav", wav(&samples, 2, 48_000), 26_741_138),
        ("long.flac", flac(&samples, 2, 44_100), 29_106_000),
        ("long.mp3", mp3(&samples, 44_100), 29_106_000),
    ] {
        let (_dir, path) = file(name, &bytes);
        let start = std::time::Instant::now();
        let audio = load(&path, None).unwrap();
        let elapsed = start.elapsed().as_secs_f64();
        println!(
            "{name}: {:.0} s of audio in {elapsed:.2} s",
            audio.duration()
        );
        assert!(
            audio.frames().abs_diff(frames) < 4_096,
            "{}",
            audio.frames()
        );
        assert!(elapsed < 5.0, "{name}: {elapsed}");
    }
}
