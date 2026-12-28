//! Decoding audio files into a canonical buffer.

use std::fs::File;
use std::io::{ErrorKind, Read, Seek};
use std::path::Path;

use mg_core::{AudioBuffer, SAMPLE_RATE, Seconds};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, Track, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::Packet;
use symphonia::core::units::Timestamp;

use crate::resample::{SUPPORTED_RATES, to_canonical};
use crate::{Error, Result, downmix};

/// Source frames decoded on either side of a range, so that the resampling
/// filter sees the same surroundings as when the whole file is loaded.
const MARGIN_FRAMES: u64 = 8_192;

/// Fraction of a second decoded and thrown away after a seek. The first packets
/// after a jump depend on earlier ones in MP3, AAC and Vorbis.
const PREROLL_DIVISOR: u32 = 2;

/// Loads an audio file, or a part of it, as 44.1 kHz stereo.
///
/// Reads WAV, FLAC, MP3, Ogg Vorbis and AAC (as `.m4a` or `.aac`), recognised by
/// content, not by name. Mono is copied to both sides and surround sound is
/// mixed down.
///
/// `range` is a start and an end in seconds, and time in the result counts from
/// that start. An end beyond the file is cut to the file, so
/// `(start, f64::INFINITY)` means "to the end"; a start before zero counts as
/// zero. The samples are the ones the same part of a full load has.
///
/// Damaged stretches are skipped, and a file that breaks off gives the audio up
/// to that point, except MP4, which is refused. The result is never empty: a
/// file without audio is [`Error::NoAudio`] and a range without audio is
/// [`Error::EmptyRange`].
pub fn load(path: &Path, range: Option<(Seconds, Seconds)>) -> Result<AudioBuffer> {
    let (from, to) = range.unwrap_or((0.0, f64::INFINITY));
    if from.is_nan() || to.is_nan() || from.max(0.0) >= to {
        return Err(Error::EmptyRange { from, to });
    }

    // The decoding library can panic on damaged headers. Nothing outside this
    // call sees its state, so the panic can be treated as any other bad file.
    std::panic::catch_unwind(|| load_span(path, from, to))
        .unwrap_or_else(|_| Err(Error::unsupported(path, "the file is damaged")))
}

/// Loads the audio between two times, neither of which is NaN.
fn load_span(path: &Path, from: Seconds, to: Seconds) -> Result<AudioBuffer> {
    let empty_range = || Error::EmptyRange { from, to };
    let source = Source::open(path)?;
    let span = Span::around(from, to, source.rate);
    let mut source = source.near(span.first)?;
    let samples = source.decode(span.first, span.last)?;
    if samples.is_empty() && span.first > 0 {
        return Err(empty_range());
    }
    if samples.is_empty() {
        return Err(Error::NoAudio {
            path: path.to_owned(),
        });
    }

    let mut audio = to_canonical(AudioBuffer::new(source.rate, 2, samples))?;
    let frame_at = |t: Seconds| {
        let frame = (t * f64::from(SAMPLE_RATE)).round() as u64;
        (frame.saturating_sub(span.offset) as usize).min(audio.frames())
    };
    let (start, end) = (frame_at(from), frame_at(to));
    audio.samples.truncate(end * 2);
    audio.samples.drain(..start * 2);
    if audio.samples.is_empty() {
        return Err(empty_range());
    }
    Ok(audio)
}

/// The part of a file to decode for a range.
#[derive(Debug, PartialEq)]
struct Span {
    /// First frame to decode, at the rate of the file.
    first: u64,
    /// Frame after the last one to decode, at the rate of the file.
    last: u64,
    /// Where `first` is at 44.1 kHz.
    offset: u64,
}

impl Span {
    /// The range from `from` to `to` with a margin on both sides. It starts on a
    /// frame that falls exactly on a 44.1 kHz frame; otherwise the result would
    /// be shifted by a fraction of a sample.
    fn around(from: Seconds, to: Seconds, rate: u32) -> Self {
        let common = gcd(rate, SAMPLE_RATE);
        let step = u64::from(rate / common);
        // Casts saturate, so an infinite end becomes the largest number.
        let frame_at = |t: Seconds| (t * f64::from(rate)) as u64;
        let steps = frame_at(from).saturating_sub(MARGIN_FRAMES) / step;
        Self {
            first: steps * step,
            last: frame_at(to).saturating_add(MARGIN_FRAMES),
            offset: steps.saturating_mul(u64::from(SAMPLE_RATE / common)),
        }
    }
}

/// Where to jump before decoding from `first`, or nothing when that is so close
/// to the start of the file that there is no point.
fn seek_target(first: u64, rate: u32) -> Option<u64> {
    first
        .checked_sub(u64::from(rate / PREROLL_DIVISOR))
        .filter(|&frame| frame > 0)
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// An open file with the decoder for its audio track.
struct Source<'a> {
    path: &'a Path,
    format: Box<dyn FormatReader>,
    track: Track,
    decoder: Box<dyn AudioDecoder>,
    /// Frames per second, before resampling.
    rate: u32,
    /// Set after a seek, when the position must be read from the next packet.
    /// Holds the timestamp from which frames are counted.
    jumped_from: Option<i64>,
}

impl<'a> Source<'a> {
    fn open(path: &'a Path) -> Result<Self> {
        let file = File::open(path)
            .and_then(|mut file| {
                // The probe reports a failing disk or a folder as an unknown
                // format, so try the file first.
                let _ = file.read(&mut [0])?;
                file.rewind()?;
                Ok(file)
            })
            .map_err(|error| Error::read(path, error))?;
        Self::from_media(path, Box::new(file))
    }

    /// `path` is used for messages and as a hint of the format.
    fn from_media(path: &'a Path, media: Box<dyn MediaSource>) -> Result<Self> {
        let stream = MediaSourceStream::new(media, MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(extension);
        }
        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                stream,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|error| describe(path, error))?;
        let (track, decoder, rate) = open_track(path, &*format)?;
        Ok(Self {
            path,
            format,
            track,
            decoder,
            rate,
            jumped_from: None,
        })
    }

    /// Skips most of what comes before the frame `first`, when the format allows
    /// it. Otherwise the source starts at the beginning.
    fn near(mut self, first: u64) -> Result<Self> {
        match seek_target(first, self.rate) {
            None => Ok(self),
            Some(frame) if self.seek(frame) => Ok(self),
            // A failed seek leaves the reader anywhere.
            Some(_) => Self::open(self.path),
        }
    }

    /// Moves to the packet that holds `frame`, or an earlier one. Call this only
    /// on a source that was just opened. When it returns false the source is no
    /// longer usable.
    fn seek(&mut self, frame: u64) -> bool {
        let Some(origin) = self.first_sound() else {
            return false;
        };
        let ticks = (frame as f64 / self.frames_per_tick()) as i64;
        let to = SeekTo::Timestamp {
            ts: Timestamp::new(origin.saturating_add(ticks)),
            track_id: self.track.id,
        };
        self.decoder.reset();
        self.jumped_from = Some(origin);
        self.format.seek(SeekMode::Accurate, to).is_ok()
    }

    /// Timestamp of the first frame that decoding the whole file would give. It
    /// is not zero in a recording cut from a longer stream, and what the file
    /// states about its start and padding differs from format to format.
    fn first_sound(&mut self) -> Option<i64> {
        loop {
            let packet = self.format.next_packet().ok()??;
            if packet.track_id != self.track.id {
                continue;
            }
            let Ok(audio) = self.decoder.decode(&packet) else {
                continue;
            };
            if audio.is_empty() {
                continue;
            }
            return Some(audible_from(&packet));
        }
    }

    /// Length of a tick of the track's timestamps. One for most formats.
    fn frames_per_tick(&self) -> f64 {
        self.track.time_base.map_or(1.0, |base| {
            f64::from(self.rate) * f64::from(base.numer.get()) / f64::from(base.denom.get())
        })
    }

    /// Decodes the frames from `first` up to but not including `last`, as far as
    /// they exist, as interleaved stereo.
    fn decode(&mut self, first: u64, last: u64) -> Result<Vec<f32>> {
        let mut out = Vec::new();
        let mut packet_samples = Vec::new();
        let mut position = 0;
        let mut decoded_any = false;
        let mut problem = None;
        loop {
            if last.saturating_sub(position) == 0 {
                break;
            }
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => break,
                Err(DecodeError::ResetRequired) => {
                    // Ogg files can be several recordings joined together.
                    let rate = self.rate;
                    (self.track, self.decoder, self.rate) = open_track(self.path, &*self.format)?;
                    if self.rate != rate {
                        let reason = "the sample rate changes partway";
                        return Err(Error::unsupported(self.path, reason));
                    }
                    continue;
                }
                Err(DecodeError::IoError(error)) if error.kind() != ErrorKind::UnexpectedEof => {
                    return Err(Error::read(self.path, error));
                }
                Err(error) => {
                    problem = Some(error);
                    break;
                }
            };
            if packet.track_id != self.track.id {
                continue;
            }
            let frames_per_tick = self.frames_per_tick();
            let audio = match self.decoder.decode(&packet) {
                Ok(audio) => audio,
                Err(error) => {
                    problem = Some(error);
                    continue;
                }
            };
            if audio.is_empty() {
                continue;
            }
            decoded_any = true;
            if let Some(origin) = self.jumped_from.take() {
                let ticks = audible_from(&packet).saturating_sub(origin);
                position = (ticks as f64 * frames_per_tick).round() as u64;
            }
            audio.copy_to_vec_interleaved(&mut packet_samples);
            let channels = audio.spec().channels();
            let frames = audio.frames() as u64;
            let from = first.saturating_sub(position).min(frames) as usize;
            let to = last.saturating_sub(position).min(frames) as usize;
            // Empty when the packet lies before or after the wanted frames.
            let wanted = from * channels.count()..to * channels.count();
            if let Some(kept) = packet_samples.get(wanted) {
                downmix::append_stereo(kept, channels, &mut out);
            }
            position += frames;
        }
        if let Some(error) = problem.filter(|_| !decoded_any) {
            return Err(describe(self.path, error));
        }
        // Files with floating-point samples can hold anything.
        for sample in out.iter_mut().filter(|sample| !sample.is_finite()) {
            *sample = 0.0;
        }
        Ok(out)
    }
}

/// Timestamp of the first frame of a packet that is not encoder padding.
fn audible_from(packet: &Packet) -> i64 {
    packet.pts.saturating_add(packet.trim_start).get()
}

fn open_track(
    path: &Path,
    format: &dyn FormatReader,
) -> Result<(Track, Box<dyn AudioDecoder>, u32)> {
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| Error::unsupported(path, "no audio track"))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or_else(|| Error::unsupported(path, "unknown codec"))?;
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|error| describe(path, error))?;
    let rate = decoder.codec_params().sample_rate.unwrap_or(0);
    if !SUPPORTED_RATES.contains(&rate) {
        return Err(Error::unsupported(
            path,
            format!("sample rate of {rate} Hz"),
        ));
    }
    Ok((track.clone(), decoder, rate))
}

/// Tells a disk problem from a file that is not usable audio.
fn describe(path: &Path, error: DecodeError) -> Error {
    match error {
        DecodeError::IoError(source) if source.kind() != ErrorKind::UnexpectedEof => {
            Error::read(path, source)
        }
        other => Error::unsupported(path, other),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Cursor, SeekFrom};

    use symphonia::core::units::TimeBase;

    use super::*;

    #[test]
    fn spans_start_on_a_shared_frame() {
        let span = |from, to, rate| {
            let Span {
                first,
                last,
                offset,
            } = Span::around(from, to, rate);
            (first, last, offset)
        };
        assert_eq!(span(1.0, 2.0, 44_100), (35_908, 96_392, 35_908));
        // 160 frames at 48 kHz last as long as 147 at 44.1 kHz.
        assert_eq!(span(1.0, 2.0, 48_000), (248 * 160, 104_192, 248 * 147));
        assert_eq!(span(1.0, 2.0, 22_050), (13_858, 52_292, 27_716));
        assert_eq!(span(0.1, f64::INFINITY, 48_000), (0, u64::MAX, 0));
        assert_eq!(span(-1.0, 0.0, 44_100), (0, 8_192, 0));
    }

    #[test]
    fn jumps_only_when_there_is_something_to_skip() {
        assert_eq!(seek_target(0, 44_100), None);
        assert_eq!(seek_target(22_050, 44_100), None);
        assert_eq!(seek_target(22_051, 44_100), Some(1));
        assert_eq!(seek_target(100_000, 48_000), Some(76_000));
    }

    fn wav_bytes(frames: usize) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::new(&mut bytes, spec).unwrap();
        for _ in 0..frames {
            writer.write_sample(1_000i16).unwrap();
        }
        writer.finalize().unwrap();
        bytes.into_inner()
    }

    #[test]
    fn a_seek_skips_what_is_not_needed() {
        let media = Box::new(Cursor::new(wav_bytes(200_000)));
        let mut source = Source::from_media(Path::new("a.wav"), media).unwrap();
        assert!(source.seek(150_000));
        let packet = source.format.next_packet().unwrap().unwrap();
        assert!((140_000..=150_000).contains(&packet.pts.get()));
        assert!(!source.seek(1_000_000), "past the end");
    }

    #[test]
    fn a_failed_seek_starts_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        std::fs::write(&path, wav_bytes(200_000)).unwrap();
        let first_packet = |first| {
            let mut source = Source::open(&path).unwrap().near(first).unwrap();
            let packet = source.format.next_packet().unwrap().unwrap();
            (packet.pts.get(), source.jumped_from)
        };
        assert_eq!(first_packet(1_000), (0, None));
        assert_eq!(first_packet(1_000_000), (0, None));
        let (pts, origin) = first_packet(150_000);
        assert!((120_000..=127_950).contains(&pts), "{pts}");
        assert_eq!(origin, Some(0));
    }

    #[test]
    fn ticks_are_converted_to_frames() {
        let media = Box::new(Cursor::new(wav_bytes(100)));
        let mut source = Source::from_media(Path::new("a.wav"), media).unwrap();
        assert_eq!(source.frames_per_tick(), 1.0);
        source.track.time_base = TimeBase::try_new(3, 22_050);
        assert_eq!(source.frames_per_tick(), 6.0);
        source.track.time_base = None;
        assert_eq!(source.frames_per_tick(), 1.0);
    }

    /// A disk with a bad spot in the middle.
    struct FailingDisk {
        contents: Cursor<Vec<u8>>,
        bad: std::ops::Range<u64>,
    }

    impl Read for FailingDisk {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.bad.contains(&self.contents.position()) {
                return Err(io::Error::other("disk failure"));
            }
            self.contents.read(buf)
        }
    }

    impl Seek for FailingDisk {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.contents.seek(to)
        }
    }

    impl MediaSource for FailingDisk {
        fn is_seekable(&self) -> bool {
            true
        }

        fn byte_len(&self) -> Option<u64> {
            Some(self.contents.get_ref().len() as u64)
        }
    }

    #[test]
    fn a_failing_disk_is_not_the_end_of_the_song() {
        let disk = FailingDisk {
            contents: Cursor::new(wav_bytes(400_000)),
            bad: 300_000..500_000,
        };
        let mut source = Source::from_media(Path::new("a.wav"), Box::new(disk)).unwrap();
        let error = source.decode(0, u64::MAX).unwrap_err();
        assert!(matches!(error, Error::Read { .. }), "{error}");
    }

    #[test]
    fn disk_problems_and_bad_files_are_told_apart() {
        let describe =
            |kind: ErrorKind| describe(Path::new("a.wav"), DecodeError::IoError(kind.into()));
        assert!(matches!(
            describe(ErrorKind::PermissionDenied),
            Error::Read { .. }
        ));
        assert!(matches!(
            describe(ErrorKind::UnexpectedEof),
            Error::Unsupported { .. }
        ));
    }
}
