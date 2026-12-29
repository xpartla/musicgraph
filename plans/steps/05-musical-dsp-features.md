# Step 05 — Musical DSP features

Status: done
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

- **Frame times.** Frame `i` of a `SemitoneGram` is centred on the time
  `(first_frame + i) · hop_s`; there is no half-window offset to add. The signal
  counts as silent outside its ends.
- **Tiles (step 16).** `compute_range(t0, t1)` returns the frames whose times are in
  `t0..t1`, taken from one fixed grid for the whole song, so tiles that share an
  edge join exactly. `SemitoneGram` has one field more than planned,
  `first_frame`, which says where a tile belongs.
- **Levels.** A steady sine of amplitude `A` on a note reads `20·log₁₀ A` in its row,
  to within 0.2 dB, with either window. `FLOOR_DB` (−100 dB) is the least value,
  so there is no infinity and no NaN.
- **Both windows are zero-padded to twice their length.** Without it, a note 35 to
  45 cents out of tune at the bottom of a window's range landed in the wrong row.
- **The long window works on a signal with one sample for every 16.** It is still
  16 384 samples long in time. A padded transform at the full rate took 2.2 s for
  ten minutes, too close to the limit of 3 s; this takes 0.6 s in all.
- **Known limits of the two windows.** Semitones that sound together melt into one
  band near C1 and near C3. At the change of window, a B2 more than about 20
  cents sharp shows up in the row of C3.
- **Chroma (step 13).** `chroma::fold` adds up amplitudes and scales each frame so that
  its squares add up to 1; the product of two frames is their cosine similarity.
  Loudness is lost: a frame barely above −100 dB looks as strong as a loud one.
  Decide "N" for low energy from the signal's level, not from the chroma.
- **Onset envelope (steps 11 and 12).** Hop 256, window 1024. Three choices that a
  plain spectral flux does not have, each because the test sounds needed it:
  - A level counts as a rise only above the highest of the last *three* frames.
    The window holds about one period of a bass note, so the level of a steady
    one goes up and down; at 55 Hz the false rises were 36 % of the real one.
  - Every octave counts the same. With equal weight per bin, a kick reached less
    than a tenth of a snare, because almost all bins are above it.
  - The window lies mostly before the time of its frame (704 of 1024 samples), so
    that the peak is on the hit. Measured with clicks, kicks, snares and hats
    from full level to −30 dB: within 6 ms after `pick_peaks`, clicks within 3 ms.
- **A song that starts in the middle of a sound has an onset at 0.** One that ends in
  the middle of a sound has none there: the last windows stop at the end.
- **A band is not a filter.** Bins are 43 Hz wide, so a loud sound up to two bins
  outside a band still shows. The low band (below 150 Hz) hears a snare's 200 Hz
  tone; step 12 must tell the two apart by energy.
- **`pick_peaks`** compares with the average of 0.1 s to each side plus 10 % of the
  highest value in the whole envelope (`PeakConfig`). One very loud hit therefore
  hides hits below a tenth of it; lower `threshold` if that matters.
- **Outside "Owns":** `mg-dsp` has `mg-io` as a dev-dependency, to read the recordings.
  The older `decode` helper in the tests of `envelope.rs` could use it too, and
  `symphonia` could then go.
- `hann_response` in `semitone.rs` repeats a private function of `peaks.rs`, which this
  step does not own.
- **Measured in release, ten minutes of audio:** semitones 0.6 s (limit 3 s), onset
  envelope 0.5 s for all frequencies, peak picking 2 ms.
- **Real recordings:** all invariants hold. Onsets per second over the whole song:

  | Recording | all | below 150 Hz | 150–2500 Hz | above 6 kHz |
  |---|---|---|---|---|
  | Let It Die | 3.8 | 4.8 | 4.0 | 2.3 |
  | Aces High | 6.7 | 7.1 | 3.4 | 4.1 |

- No tmux run: this step has no "End-to-end" section and nothing on screen.
