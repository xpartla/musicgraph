# Step 02 — Decode and resample

Status: done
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

**For the steps that use this crate**

- `decode::load` does everything: decode, mix to stereo, cut, resample. It never
  returns an empty buffer. `(start, f64::INFINITY)` means "to the end", so
  `--from` without `--to` needs no special case.
- A range gives the samples that the same part of a full load has, also when the
  file is resampled. It is decoded with a margin and starts on a frame that
  exists at both rates; tests compare the two in every format. One exception: the
  first packet after a damaged stretch (about 20 ms) can differ when the range
  starts less than half a second after it, because the decoder then starts fresh.
- For a range, the packets before it are read but not decoded. The seek functions
  of `symphonia` are not used: in Matroska they land after the target and still
  report success, and after damage they disagree with a full load. In files of one
  minute, a range took 0.02 s at most.
- `resample::to_canonical` returns a `Result`, unlike in the task above. A buffer
  can have no channels or an absurd rate (damaged headers do), and `rubato` can
  fail. Rates from 1 kHz to 768 kHz are accepted. The channels stay as they are.
- `wav::write_i16` and `wav::read` keep rate and channels. Writing clips; it does
  not write to a temporary file first, so step 09 has to do that if a cache file
  must never be half written.
- Samples can go slightly beyond full scale: both recordings peak near 1.1,
  because they are mastered to the limit and MP3 is lossy. Nothing is clipped on
  loading.
- `mg_io::parse_timecode` accepts any size for the leading part (`90:00`), but
  requires the following parts to be below 60.

**Behaviour**

- More than two channels: sides stay, centres go to both at -3 dB, the
  low-frequency channel is dropped, and one scale prevents clipping.
- Audio is never dropped because of a stated length. For an MP3 without a Xing
  header `symphonia` guesses the length from the first frames, and in joined files
  it uses that of the first, then cuts the rest. `decode` undoes this for MP3, so
  the padding at the end of an MP3 (less than 0.1 s) is kept too.
- Lost audio becomes silence, using the timestamps, so later audio keeps its time.
  MP3 and bare AAC streams have no timestamps: there the damaged part is left out,
  in a full load and in a range alike. At most five minutes are filled in, because
  damaged timestamps can claim any gap.
- Matroska and WebM also load, since `symphonia` includes them by default. Their
  timestamps are rounded to milliseconds, so everything before a range is decoded.
- MP3 delay is not corrected here. `symphonia` itself removes it when the file
  states it (LAME tag); otherwise the audio starts about 1 100 frames late.
- HE-AAC and AAC with more than two channels are not supported by `symphonia` and
  give the "unsupported" error. So does an MP4 file that breaks off; other
  formats give the audio up to the break.
- `symphonia` panics on some damaged headers (integer overflow, in debug builds).
  Random damage in the property test found this. `load` catches the panic and
  reports a damaged file. The panic hook still runs, so step 08 should not load
  files while its terminal hook would clear a running screen.

**Tests**

- FLAC, MP3, Vorbis and AAC fixtures are encoded in the tests by pure-Rust crates
  (`flacenc`, `shine-rs`, `vorbis-enc`, `rust-motion-aacenc`), so no format is
  left to an ignored test. They are development dependencies only; `shine-rs` is
  LGPL and is not part of the program. A small MP4 writer is in `tests/common`.
- `flacenc` counts a short last block as the smallest one, which the format does
  not allow and `symphonia` then finds no audio. The fixture corrects the header.
- The review found lost audio in variable-bit-rate MP3 files, wrong ranges in
  Matroska and shifted audio after damage. Now covered by
  `a_wrong_length_in_an_mp3_does_not_cut_the_song`,
  `ranges_in_matroska_equal_the_whole_file` and
  `damage_does_not_move_what_comes_after_it`.
- Eleven minutes load in at most 1.7 s (48 kHz WAV), 0.9 s (FLAC) and 1.4 s (MP3) in
  release mode.
- Real recordings: 245.35 s and 269.48 s, -12 dB on average, identical when
  decoded twice, and ranges equal the full load.
- This step has no program to run, so there was no tmux run.

**Fixed later**

- Small damaged files could use gigabytes. The longest silence was counted in
  frames at the rate of the file, so at 1 kHz it was 3.7 hours, which became
  4.6 GB at 44.1 kHz. It is now five minutes at every rate up to 192 kHz, and as
  many frames as that above it. `five_minutes_of_silence_at_any_usual_rate` and
  `a_gap_of_more_than_five_minutes_is_not_filled_in` cover this.
- Packets skipped before a range counted as silence when a Matroska file did not
  state their length. They are now decoded. Covered by
  `a_late_range_in_a_slow_matroska_file_is_intact`.
- The PCM decoder reserved memory for as many frames per packet as an MP4 file
  claimed, up to 34 GB per channel, which ended the program. Covered by
  `a_claimed_packet_length_reserves_little_memory`.
