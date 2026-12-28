# Step 02 — Decode and resample

Status: todo
Wave: 1 · Depends on: 01, 23 · Parallel with: 03, 04, 06, 07, 22
Owns: `crates/mg-io/`

## Goal

Turn any common audio file into a 44.1 kHz stereo `AudioBuffer`, and read and
write WAV stems. This removes the need for FFmpeg.

## Tasks

1. `decode::load(path, range: Option<(Seconds, Seconds)>) -> Result<AudioBuffer>`
   using `symphonia`. Support WAV, FLAC, MP3, OGG Vorbis and AAC/M4A.
2. Channel handling: mono is duplicated to stereo; more than two channels are
   down-mixed to stereo.
3. `resample::to_canonical(buf) -> AudioBuffer` using `rubato` when the source
   rate is not 44.1 kHz.
4. Range loading: decode only what is needed where the format allows seeking;
   otherwise decode and trim. Times in the result start at zero.
5. `wav::write_i16(path, &AudioBuffer)` and `wav::read(path)` using `hound`.
6. `parse_timecode("7:42") -> Seconds`, accepting `ss`, `mm:ss`, `hh:mm:ss` and
   fractional seconds.
7. Clear error types: file not found, unsupported format, empty range.

## Acceptance

- Round trip: write a test signal as WAV, load it, samples match within 16-bit
  quantisation.
- A 48 kHz sine at 1 kHz, resampled, still measures 1 kHz within 0.1 Hz and
  its level changes by less than 0.1 dB.
- Mono input yields identical left and right channels.
- Range `(1.0, 2.0)` yields exactly 44 100 frames.
- MP3 and FLAC fixtures are generated in the test (encode is not required; if
  no pure-Rust encoder is practical, test those formats behind an ignored test
  that reads files from `assets/`, and say so in "Decisions").
- Loading a 10-minute file takes under 5 s in release mode (ignored benchmark test).

## Notes

- MP3 decoders add encoder delay padding; do not try to correct it in the prototype.

## Decisions

(fill in)
