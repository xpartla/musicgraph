# Step 16 — Phrase view, pitched lanes

Status: todo
Wave: 4 · Depends on: 14, 10, 05 · Parallel with: 17, 18
Owns: `crates/musicgraph/src/views/phrase_pitched.rs`, `crates/musicgraph/tests/e2e_16_phrase.rs`

## Goal

At Phrase zoom, show where the notes are: a spectrogram with one row per
semitone, the pitch contour drawn over it, and readouts in musical units.
"Pitch is logarithms."

## Tasks

1. For vocals, bass, guitar, other and piano lanes at Phrase zoom, draw a
   `HeatmapWidget` of the `SemitoneGram` for the current window, scrolling as
   described in PLAN.md section 6. Compute tiles off the UI thread with the
   worker helper from step 14. Each tile covers a fixed stretch of the song, so
   scrolling and `+/-` reuse it, and tiles meet without a visible seam.
2. Vertical range per lane: fit to the lane's pitch range (5th to 95th
   percentile of voiced f0 over the whole song, padded by a few semitones, so
   the rows stay put while the picture scrolls), falling back to a
   per-stem default (bass E1–G3, vocals E2–C6, guitar E2–E6). Label the rows
   with note names at octave boundaries.
3. Overlay the pitch contour with `LineWidget`: bright where confidence is at
   least 0.5, a gap otherwise. Sub-row precision from Braille dots.
   `LineWidget` joins a value to the next one inside the earlier column, so draw
   one cell more than is visible and cut it off; otherwise the last column
   changes while scrolling.
4. Readout line at the cursor:
   `A4 +12¢ · 443.1 Hz · n = 69 + 12·log₂(f/440) = 69.12 · conf 0.93`
   and, when vibrato is present at the cursor,
   `vibrato 5.8 Hz ±35¢ · f(t) = f₀ + Δf·sin(2π·5.8t)`.
   When unvoiced, show `—` instead of inventing a value.
5. Lanes without a pitch track (other, piano) show the heatmap only.

## Acceptance

- Snapshot test: a synthetic stem playing A3 then C4 shows the contour on the
  right rows, and the readout at a cursor inside the first note reads `A3`.
- Unvoiced stretches render as gaps in the contour, and the readout shows `—`.
- The readout formula's numeric value equals `hz_to_midi(f0)` to 2 decimals.
- A tone with vibrato shows the vibrato line; a steady tone does not.
- While a tile is still computing, its part of the lane shows the envelope
  instead of blocking; the frame time stays under 8 ms, also while scrolling.
- Scrolling within finished tiles computes no new ones.
- Works at the minimum terminal size without overlapping text.

## End-to-end

Harness tests in `crates/musicgraph/tests/e2e_16_phrase.rs`, with generated
stems passed through `--stems`, at Phrase zoom, paused:

- A lead that plays A3 then C4: with the cursor in the first note the readout
  contains `A3`; in the second it contains `C4`.
- A stem with a silent stretch: with the cursor there the readout shows `—`.
- A note with vibrato: the readout contains `vibrato`; on a steady note it
  does not.
- Cells inside the lane have a non-default background colour, which shows the
  spectrogram was really drawn.
- A lane without a pitch track still renders.

tmux run (session `mg-16`): a 30-second range of each recording in the assets
folder, Phrase zoom, vocals and bass lanes. Capture with colour codes. Check
that the contour lies on the bright band of the spectrogram, note names are
plausible for the instrument, gaps appear where the instrument is silent, and
the readout fits the width. Capture again during playback: spectrogram and
contour move together.

## Notes

- Do not draw rulers, bar lines or chord strips here; `overlays` (step 17)
  does that for all lanes.
- Guitar chords make the contour drop out. That is intended.

## Decisions

(fill in)
