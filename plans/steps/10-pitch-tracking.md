# Step 10 — Pitch tracking

Status: todo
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

## Decisions

(fill in: crate used or own implementation, and why)

- Note from step 09: raise the `version` of the `Pitch` stage in
  `crates/mg-project/src/stages.rs` in the same pull request. Otherwise songs
  that were analysed with the stub keep its empty result.
