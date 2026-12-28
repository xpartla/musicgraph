//! Decoding audio files into a canonical buffer.

use std::fs::File;
use std::io::{ErrorKind, Read, Seek};
use std::path::Path;

use mg_core::{AudioBuffer, SAMPLE_RATE, Seconds};
use symphonia::core::codecs::audio::well_known::CODEC_ID_MP3;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, Track, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Duration;

use crate::resample::{SUPPORTED_RATES, to_canonical};
use crate::{Error, Result, downmix};

/// Source frames decoded on either side of a range, so that the resampling
/// filter sees the same surroundings as when the whole file is loaded.
const MARGIN_FRAMES: u64 = 8_192;

/// Fraction of a second decoded before the wanted part and thrown away. The first
/// packets after a gap depend on earlier ones in MP3, AAC and Vorbis.
const PREROLL_DIVISOR: u32 = 2;

/// Most silence put in place of lost audio. Damaged timestamps can claim gaps of
/// any length.
const MAX_SILENCE_SECONDS: u32 = 300;

/// Highest sample rate at which all of that is filled in; above it, the silence
/// is as many frames as here. Music does not use higher rates, but a damaged
/// header can claim one, and the memory needed grows with it.
const MAX_SILENCE_RATE: u32 = 192_000;

/// Most frames per packet that a decoder may reserve memory for in advance. Some
/// formats state the number in the header, where damage can turn it into billions.
/// The most a real file needs is 131 063, in ADPCM; PCM packets may be longer, since
/// their decoder reserves more when it meets one.
const MAX_RESERVED_FRAMES: u64 = 1 << 18;

/// Loads an audio file, or a part of it, as 44.1 kHz stereo.
///
/// Reads WAV, FLAC, MP3, Ogg Vorbis and AAC (as `.m4a` or `.aac`), also inside
/// Matroska, recognised by content, not by name. Mono is copied to both sides and surround sound is
/// mixed down.
///
/// `range` is a start and an end in seconds, and time in the result counts from
/// that start. An end beyond the file is cut to the file, so
/// `(start, f64::INFINITY)` means "to the end"; a start before zero counts as
/// zero. The samples are the ones the same part of a full load has, except that
/// the first packet after a damaged stretch can differ when the range starts
/// less than half a second after it.
///
/// Damaged stretches become silence where the format says how long they are, and
/// are left out in MP3 and bare AAC, which do not. A file that breaks off gives the audio up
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
    let mut source = Source::open(path)?;
    let span = Span::around(from, to, source.rate);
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

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Finds the place of each packet, counted in frames from the first sound.
#[derive(Debug, PartialEq)]
struct Timeline {
    /// Where the next packet belongs when nothing is lost.
    position: u64,
    /// Timestamp of frame zero. Unknown until something was decoded.
    origin: Option<i64>,
    /// Whether timestamps count frames. Otherwise they are rounded, and packets
    /// are simply placed one after the other.
    is_exact: bool,
    /// Frames of silence that may still be filled in.
    silence_left: u64,
}

impl Timeline {
    fn new(track: &Track, rate: u32) -> Self {
        Self {
            position: 0,
            origin: None,
            is_exact: track
                .time_base
                .is_some_and(|base| (base.numer.get(), base.denom.get()) == (1, rate)),
            silence_left: u64::from(MAX_SILENCE_SECONDS * rate.min(MAX_SILENCE_RATE)),
        }
    }

    /// Continues with another recording in the same file.
    fn join(&mut self, next: Self) {
        self.origin = None;
        self.is_exact = next.is_exact;
    }

    /// Whether the place of a packet is known without decoding it.
    fn is_known(&self) -> bool {
        self.is_exact && self.origin.is_some()
    }

    /// First frame of a packet with this timestamp and length. A packet that
    /// comes later than expected leaves a gap where audio was lost; one that
    /// comes slightly earlier overlaps the one before. Any other jump means that
    /// the timestamps started again, and the packet simply comes next.
    fn start_of(&self, timestamp: i64, frames: u64) -> u64 {
        let stated = match self.origin {
            Some(origin) if self.is_exact => timestamp.saturating_sub(origin),
            _ => return self.position,
        };
        let start = u64::try_from(stated).unwrap_or(0);
        let is_repeated = start.saturating_add(frames) <= self.position;
        let is_too_far = start.saturating_sub(self.position) > self.silence_left;
        if is_repeated || is_too_far {
            self.position
        } else {
            start
        }
    }

    /// Records where a packet was put.
    fn place(&mut self, timestamp: i64, start: u64, frames: u64) {
        self.silence_left -= start.saturating_sub(self.position);
        self.origin = Some(timestamp.saturating_sub_unsigned(start));
        self.position = start.saturating_add(frames);
    }
}

/// An open file with the decoder for its audio track.
struct Source<'a> {
    path: &'a Path,
    format: Box<dyn FormatReader>,
    track: Track,
    decoder: Box<dyn AudioDecoder>,
    /// Frames per second, before resampling.
    rate: u32,
    timeline: Timeline,
    /// Packets decoded so far.
    #[cfg(test)]
    decoded: usize,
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
            timeline: Timeline::new(&track, rate),
            track,
            decoder,
            rate,
            #[cfg(test)]
            decoded: 0,
        })
    }

    /// Decodes the frames from `first` up to but not including `last`, as far as
    /// they exist, as interleaved stereo.
    ///
    /// Reads every packet before `first` without decoding it. The seek functions
    /// of the formats are faster, but some land after the frame asked for, and
    /// none finds the same place as a full load once timestamps are damaged.
    fn decode(&mut self, first: u64, last: u64) -> Result<Vec<f32>> {
        let preroll = u64::from(self.rate / PREROLL_DIVISOR);
        let mut out = Vec::new();
        let mut packet_samples = Vec::new();
        let mut has_skipped = false;
        let mut problem = None;
        loop {
            if last.saturating_sub(self.timeline.position) == 0 {
                break;
            }
            let mut packet = match self.format.next_packet() {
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
                    self.timeline.join(Timeline::new(&self.track, rate));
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
            // Timestamp of the first frame that is not encoder padding.
            let timestamp = packet.pts.saturating_add(packet.trim_start).get();
            let frames = packet.dur.get();
            // Zero when the file does not state it. Then only decoding tells.
            if self.timeline.is_known() && frames > 0 {
                let start = self.timeline.start_of(timestamp, frames);
                if start.saturating_add(frames).saturating_add(preroll) < first {
                    self.timeline.place(timestamp, start, frames);
                    has_skipped = true;
                    continue;
                }
            }
            if has_skipped {
                self.decoder.reset();
                has_skipped = false;
            }
            if self.decoder.codec_params().codec == CODEC_ID_MP3 {
                // The length of an MP3 file is often a guess, or that of the
                // first of several joined files. What lies beyond it is audio.
                packet.trim_end = Duration::ZERO;
            }
            let audio = match self.decoder.decode(&packet) {
                Ok(audio) => audio,
                Err(error) => {
                    problem = Some(error);
                    continue;
                }
            };
            #[cfg(test)]
            {
                self.decoded += 1;
            }
            if audio.is_empty() {
                continue;
            }
            let frames = audio.frames() as u64;
            let expected = self.timeline.position;
            let start = self.timeline.start_of(timestamp, frames);
            self.timeline.place(timestamp, start, frames);

            let gap = start.min(last).saturating_sub(expected.max(first));
            out.resize(out.len() + 2 * gap as usize, 0.0);
            audio.copy_to_vec_interleaved(&mut packet_samples);
            let channels = audio.spec().channels();
            // An overlap with the packet before is left out.
            let from = first.max(expected).saturating_sub(start).min(frames) as usize;
            let to = last.saturating_sub(start).min(frames) as usize;
            // Empty when the packet lies before or after the wanted frames.
            let wanted = from * channels.count()..to * channels.count();
            if let Some(kept) = packet_samples.get(wanted) {
                downmix::append_stereo(kept, channels, &mut out);
            }
        }
        if let Some(error) = problem.filter(|_| self.timeline.origin.is_none()) {
            return Err(describe(self.path, error));
        }
        // Files with floating-point samples can hold anything.
        for sample in out.iter_mut().filter(|sample| !sample.is_finite()) {
            *sample = 0.0;
        }
        Ok(out)
    }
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
    let decoder = make_decoder(params).map_err(|error| describe(path, error))?;
    let rate = decoder.codec_params().sample_rate.unwrap_or(0);
    if !SUPPORTED_RATES.contains(&rate) {
        return Err(Error::unsupported(
            path,
            format!("sample rate of {rate} Hz"),
        ));
    }
    Ok((track.clone(), decoder, rate))
}

fn make_decoder(
    params: &AudioCodecParameters,
) -> symphonia::core::errors::Result<Box<dyn AudioDecoder>> {
    let mut params = params.clone();
    params.max_frames_per_packet = params
        .max_frames_per_packet
        .map(|frames| frames.min(MAX_RESERVED_FRAMES));
    symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default())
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

    use symphonia::core::audio::Position;
    use symphonia::core::codecs::audio::well_known::CODEC_ID_PCM_S16LE;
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
    fn only_the_wanted_part_is_decoded() {
        let decoded = |first, last| {
            let media = Box::new(Cursor::new(wav_bytes(200_000)));
            let mut source = Source::from_media(Path::new("a.wav"), media).unwrap();
            let samples = source.decode(first, last).unwrap();
            (samples.len(), source.decoded)
        };
        // Packets of 1 152 frames.
        assert_eq!(decoded(0, u64::MAX), (400_000, 174));
        assert_eq!(decoded(0, 1_000), (2_000, 1));
        // The first packet, half a second before frame 150 000, and 1 000 frames.
        assert_eq!(decoded(150_000, 151_000), (2_000, 1 + 21));
        assert_eq!(decoded(1_000_000, 1_001_000), (0, 1));
        // The second packet ends exactly half a second before the wanted frame,
        // then one frame earlier than that.
        let wanted = 2 * 1_152 + 22_050;
        assert_eq!(decoded(wanted, wanted + 1), (2, 22));
        assert_eq!(decoded(wanted + 1, wanted + 2), (2, 21));
    }

    fn timeline() -> Timeline {
        Timeline {
            position: 1_000,
            origin: Some(500),
            is_exact: true,
            silence_left: 300,
        }
    }

    #[test]
    fn packets_go_where_their_timestamp_says() {
        let line = timeline();
        assert_eq!(line.start_of(1_500, 100), 1_000);
        // Up to 300 frames may be missing.
        assert_eq!(line.start_of(1_800, 100), 1_300);
        assert_eq!(line.start_of(1_801, 100), 1_000);
        // An overlap is kept, a repetition is not.
        assert_eq!(line.start_of(1_401, 100), 901);
        assert_eq!(line.start_of(1_400, 100), 1_000);
        assert_eq!(line.start_of(i64::MIN, 100), 1_000);
        assert_eq!(line.start_of(i64::MAX, u64::MAX), 1_000);
    }

    #[test]
    fn placing_a_packet_moves_the_timeline() {
        let mut line = timeline();
        line.place(1_700, 1_200, 100);
        let expected = Timeline {
            position: 1_300,
            silence_left: 100,
            ..timeline()
        };
        assert_eq!(line, expected);
        // The timestamps start again.
        line.place(0, 1_300, 50);
        assert_eq!((line.position, line.origin), (1_350, Some(-1_300)));
        assert_eq!(line.start_of(50, 50), 1_350);
    }

    #[test]
    fn rounded_or_unknown_timestamps_are_not_used() {
        assert!(timeline().is_known());
        let mut line = timeline();
        line.is_exact = false;
        assert!(!line.is_known());
        assert_eq!(line.start_of(1_600, 100), 1_000);
        let mut line = timeline();
        line.origin = None;
        assert!(!line.is_known());
        assert_eq!(line.start_of(1_600, 100), 1_000);
    }

    #[test]
    fn timestamps_are_exact_when_they_count_frames() {
        let mut track = Track::new(0);
        let mut is_exact = |base| {
            track.time_base = base;
            Timeline::new(&track, 48_000).is_exact
        };
        assert!(is_exact(TimeBase::try_new(1, 48_000)));
        assert!(!is_exact(TimeBase::try_new(1, 1_000)));
        assert!(!is_exact(TimeBase::try_new(2, 48_000)));
        assert!(!is_exact(None));
    }

    #[test]
    fn five_minutes_of_silence_at_any_usual_rate() {
        let seconds =
            |rate: u32| Timeline::new(&Track::new(0), rate).silence_left as f64 / f64::from(rate);
        for rate in [1_000, 8_000, 44_100, 48_000, 96_000, 192_000] {
            assert_eq!(seconds(rate), 300.0, "{rate}");
        }
        // Higher rates occur in damaged files, not in music, and may not take
        // more memory than 192 kHz does.
        assert_eq!(seconds(768_000), 75.0);
    }

    #[test]
    fn a_claimed_packet_length_reserves_little_memory() {
        let capacity = |claimed| {
            let mut params = AudioCodecParameters::new();
            params
                .for_codec(CODEC_ID_PCM_S16LE)
                .with_sample_rate(44_100)
                .with_channels(Position::FRONT_LEFT.into())
                .with_max_frames_per_packet(claimed);
            make_decoder(&params).unwrap().last_decoded().capacity()
        };
        assert_eq!(capacity(1_152), 1_152);
        assert_eq!(capacity(100_000_000), 262_144);
    }

    #[test]
    fn a_joined_recording_continues() {
        let mut line = timeline();
        let mut next = timeline();
        (next.position, next.is_exact) = (0, false);
        line.join(next);
        assert_eq!((line.position, line.origin), (1_000, None));
        assert_eq!((line.is_exact, line.silence_left), (false, 300));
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
