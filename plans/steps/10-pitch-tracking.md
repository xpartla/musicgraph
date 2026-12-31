# Step 10 — Pitch tracking

Status: done
Wave: 2 · Depends on: 04 · Parallel with: 05, 08, 09, 15
Owns: `crates/mg-analysis/src/pitch.rs` (and a `pitch/` submodule directory if needed)

## Goal

A continuous fundamental-frequency contour with honest confidence for
monophonic stems (bass, vocals, guitar melody). No note transcription.

## Tasks

1. Implement `pitch::track` using probabilistic YIN (pYIN). First evaluate the
   `pyin` and `pyin-rs` crates; use one if it is correct, maintained and
   license-compatible, otherwise implement pYIN directly (YIN difference
   function, multiple threshold candidates, Viterbi smoothing with a voiced
   and unvoiced state).
2. `PitchConfig { fmin, fmax, frame, hop }`. Hop 512 for all stems. Frame 2048
   by default and 4096 when `fmin` is below 60 Hz.
3. Confidence gating: confidence = voiced probability, forced to zero when the
   frame's level is more than 50 dB below the stem's peak level. A frame is
   unvoiced (`f0_hz = 0.0`) when confidence is below 0.5.
4. Octave-error guard: penalise jumps of an octave between adjacent voiced
   frames in the Viterbi transition cost.
5. `pitch::vibrato(track)`: over a sliding 0.5 s window of the contour in
   cents with its mean removed, find the dominant modulation between 4 and
   8 Hz. Report rate and depth only where the modulation is clear.
6. Must process 10 minutes of mono audio in under 30 s in release; use
   threads across chunks if needed.

## Acceptance

Using `mg-core::testsignal`:

- Sine and harmonic tones at 41.2, 110, 440 and 880 Hz: median error under
  5 cents, at least 98 % of frames voiced.
- A glide from 220 to 330 Hz over 1 s is followed within 20 cents.
- A harmonic tone with a weak fundamental (first harmonic 20 dB down) has
  under 2 % octave errors.
- A tone with 6 Hz, ±50 cent vibrato: `vibrato` reports rate within 0.5 Hz
  and depth within 10 cents.
- Silence is 100 % unvoiced; seeded white noise is at least 95 % unvoiced.
- A tone that starts at 1.0 s is unvoiced before it and voiced within 50 ms
  after it.

## Notes

- Guitar stems contain chords. The tracker will lock on or drop out; low
  confidence there is the correct behaviour, and the UI draws gaps.

## Contract changes

- `PitchConfig::for_range(fmin, fmax)`, a `const fn` that gives the framing of
  task 2. Additive; `mg-project` uses it.

## Decisions

**For steps 16 and 18 (using the results)**

- Frame `i` is centred on `i · hop_s`, and there is one for every hop that starts
  inside the signal. No offset has to be added.
- `f0_hz` is 0.0 exactly where `confidence` is below 0.5, so either can be tested.
  An unvoiced frame can have a confidence of up to 0.49.
- The confidence is the probability that the frame has *some* pitch in the range,
  not that the chosen one is right.
- `vibrato` gives one estimate per frame, for the middle of a window of 0.5 s that
  has to be voiced throughout. There is none in the first and last quarter of a
  second of a note, nor near a gap. It takes 0.4 s for ten minutes: call it once,
  not for every picture.
- The depth of a vibrato comes out a little too small, because the pitch is averaged
  over a short stretch. For ±50 cents with the bass configuration it reads 46
  to 48 at 6 Hz, and at worst 43.5 (8 Hz on a 41 Hz note).

**How it works**

- **Own implementation, with `realfft`.** Two crates were read:
  - `pyin` 1.2.0 (MIT, last release July 2024) is a port of librosa. It rounds every
    pitch to a bin, 10 cents wide by default, panics on a range that makes no
    sense, and its matrix of transitions is private, so the octave guard of task 4
    cannot be added.
  - `pyin-rs` 0.1.0 (MIT, one release) looks at one buffer at a time and has no
    contour.
- **No threshold steps.** The usual form tries 100 thresholds. Here the weight of the
  thresholds that choose a trough is taken straight from the distribution, which
  is exact and needs no table.
- **The pitch is measured twice.** The window of task 2 finds it, and then a stretch of
  about 23 ms plus one period around the frame gives its value, at most a semitone
  away. The long window alone read a 6 Hz, ±50 cent vibrato on the bass as
  32 to 35 cents, and the ends of the 220 to 330 Hz glide were 32 cents off. Tests:
  `vibrato_of_a_bass_is_measured`, `a_glide_is_followed_with_the_long_window`.
- **The second measurement counts only where the sound repeats well.** Its weight falls
  from 1 to 0 as the mismatch rises from 0.02 to 0.04, and moving the pitch adds to the
  mismatch, up to 0.04 for a semitone. Without the first, frames across a new pluck
  were up to a semitone off, although the note was steady; without the second, two
  guitar strings that beat against each other had the same effect. Tests:
  `a_note_that_is_plucked_again_stays_steady`,
  `the_nearest_of_equal_periods_is_measured`. On steady stretches of the real bass
  stems (30 s each), this many frames are more than 20 cents from the median of
  their neighbours:

  | Song | First measurement only | Second always | Now |
  |---|---|---|---|
  | Let It Die | 0.1 % | 3.7 % | 0.3 % |
  | Aces High | 0 % | 11.5 % | 0.3 % |

  The price: next to noise 15 dB below the note, the bass depth of a 7 Hz, ±50 cent
  vibrato reads 33 to 35 cents instead of about 46.
- **The path runs over the candidates themselves**, not over pitch bins, so the pitch
  keeps its full precision. Steady tones are within 0.4 cents.
- **The thresholds have a mean of 0.25**, where the paper uses 0.1 to 0.2. Separated
  stems are not clean: with 0.15, the bass line of "Aces High" had 112 separate
  runs in 30 s, with 0.25 it has 60 and the same notes. White noise is still
  100 % unvoiced. The cost is the first of the known limits below: with 0.2 or less,
  its example comes out right.
- **A candidate outside the range keeps its share of the probability.** Otherwise a
  note above `fmax` would be shown an octave lower.
- **The level of a frame is that of its quieter half**, around its mean. A note then
  starts at its first sample rather than half a window before it, and a constant
  offset does not count as sound.
- **At the ends of the signal** the first and last whole windows are used, so a tone
  is voiced from the first frame on.
- **The octave guard is only moderate** (2 on top of 3 for any leap). With 4, the path
  put an unvoiced frame into the middle of a true octave leap. It still corrects
  errors of a few frames.
- **Threads** share the frames; the path is found afterwards over all of them, so
  the number of threads makes no difference.
- **Outside "Owns":** `mg-analysis` depends on `realfft`, and for the test with real stems
  on `mg-io` and `mg-separate` (tests only). In `mg-project`, the pitch stage is
  now version 2 and uses `PitchConfig::for_range`; the ranges and windows are the
  same as before.

**Known limits**

- A tone whose odd harmonics are all weak next to the even ones is reported an octave
  too high. With the fundamental 20 dB below the second harmonic, that happens when
  the third is about 10 dB below it or weaker: amplitudes 0.03, 0.3, 0.09 are wrong,
  0.03, 0.3, 0.105 are right.
- Distorted guitar chords are mostly unvoiced, as the notes above expect.

**Measured** (release build, 16 threads)

- Ten minutes of mono audio, voiced throughout: 1.2 to 1.6 s with a window of 2048,
  1.5 to 1.9 s with 4096, while other programs were using the machine.
- Real stems, 1:00 to 1:10 of each recording. All values are in range, 1, 3 and 16
  threads agree exactly, and halves tracked separately agree with the whole:

  | Song | Stem | Voiced | Same in halves |
  |---|---|---|---|
  | Let It Die | bass / vocals / guitar | 7 / 15 / 64 % | 98.8 / 100 / 99.8 % |
  | Aces High | bass / vocals / guitar | 82 / 51 / 0 % | 99.7 / 99.8 / 100 % |
- Ran the program in tmux on the first 30 s of "Aces High" with separated stems
  (`--stems`, `--no-audio`, a temporary cache): it starts and quits with status 0,
  and the three pitch files have 2584 frames each, 82 % (bass), 6 % (vocals) and
  5 % (guitar) of them voiced. Nothing on screen shows the pitch before step 16.

- Note from step 09: raise the `version` of the `Pitch` stage in
  `crates/mg-project/src/stages.rs` in the same pull request. Otherwise songs
  that were analysed with the stub keep its empty result.
