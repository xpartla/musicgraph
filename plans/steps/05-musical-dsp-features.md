# Step 05 — Musical DSP features

Status: todo
Wave: 2 · Depends on: 04 · Parallel with: 08, 09, 10, 15
Owns: `crates/mg-dsp/src/{semitone,chroma,onset}.rs`

## Goal

Pitch-aligned and rhythm-aligned features: a spectrogram with one row per
semitone, chroma, and an onset envelope. A plain STFT cannot resolve bass notes
(E1 and F1 are 2.4 Hz apart), so this step exists.

## Tasks

1. `semitone.rs`: `SemitoneGram { hop_s, midi_lo, bins, frames, data: Vec<f32> }`
   in dB, one bin per semitone over a configurable MIDI range (default 24–108).
   Use two resolutions: a long window (16 384) for notes below MIDI 48 and a
   shorter one (4096) above, pooled into semitone bins with overlapping
   triangular weights. Common hop of 1024.
   `compute(mono, sr, cfg) -> SemitoneGram` and a ranged variant
   `compute_range(mono, sr, t0, t1, cfg)` for live use.
2. `chroma.rs`: fold a `SemitoneGram` into 12 pitch classes per frame,
   normalised per frame. `Chroma { hop_s, data: Vec<[f32; 12]> }`.
3. `onset.rs`: `onset_envelope(mono, sr, band: Option<(f32, f32)>) -> OnsetEnvelope`
   — log-compressed, half-wave-rectified spectral flux, optionally limited to a
   frequency band. `pick_peaks(env, cfg) -> Vec<Seconds>` with adaptive
   threshold and minimum spacing.

## Acceptance

- A 440 Hz sine peaks in the bin for MIDI 69.
- Tones at E1 (41.20 Hz) and F1 (43.65 Hz), tested separately, peak in adjacent
  bins 28 and 29.
- Chroma of a synthesised C major triad has C, E and G as its three largest classes.
- Onset envelope of a 120 BPM click track has peaks within one hop of each click;
  `pick_peaks` returns exactly one onset per click.
- Band-limited onset envelope (below 150 Hz) responds to the kick test sound
  and not to the hat test sound.
- Whole-song `compute` for 10 minutes of mono audio takes under 3 s in release.

## Notes

- This is not a true constant-Q transform; two STFT resolutions are enough for
  display and chord matching. Say so in the doc comment.

## Decisions

(fill in)
