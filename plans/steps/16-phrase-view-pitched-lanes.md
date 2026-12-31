# Step 16 — Phrase view, pitched lanes

Status: done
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

**What is on the screen**

- The colours cover 60 dB, up to the largest sample of the lane in the whole song. The
  scale is in decibels, so quiet notes show that hardly move the loudness bars. A lane
  whose largest sample is below -60 dB stays dark.
- The rows go from the 5th to the 95th percentile of the voiced pitch, 3 semitones more
  on each side, and are at least an octave, so there is always a C with a label.
  Without any voiced frame: the ranges of the plan, and C2 to C6 for other and piano.
- A lane has two pixels per terminal row. With more semitones than pixels, the loudest one
  wins. A semitone is in the pixel that holds its middle, which is where the contour is.
- The names of the notes stand still at the left edge, also before the start of the
  song, like the names of the drums.
- A Braille cell has only one background. Under the contour it has the colour of the
  brighter of the two pixels.
- Everything is computed for columns counted from the start of the song. A column shorter
  than a frame of the spectrogram (23 ms) shows the nearest frame.
- The readout leaves out the formulas first, that of the pitch only if both do not fit. It
  reckons with the chord in front of it and with both badges, so it does not change when
  a lane is muted.
- The cents and the number come from the same rounded value, so they always agree.

**How it works**

- A tile is 128 frames (2.97 s) and holds the levels and the vibrato of that stretch.
  `pitch::vibrato` takes 0.4 s for ten minutes, which would hold up the first picture.
  In tiles it gives exactly the same estimates.
- A tile gets only the samples it needs, from a frame on, so its levels are bit by bit those
  of the whole song. The power is the average of the channels: a stem with opposite
  channels is seen, although the tracker, which uses a mono mix, finds no pitch there.
- 64 tiles are kept for each lane, which is three minutes and at most 3 MB.
- Until a tile is finished, its columns show the envelope, without the contour.

**Known limits**

- The rows follow the contour. A guitar that plays chords is voiced only in places, so
  notes above those can be cut off at the top, as in Let It Die around 2:21.
- Vibrato is not reported in the first and last 0.25 s of a note (step 10).
- A leap of the tracker by an octave or more shows as a vertical line, as in the vocals of
  Let It Die at 2:22.

**Changed outside "Owns"**

- `lanes.rs`: `Tiles::is_idle`, for tests only, and one `allow(dead_code)` less.
- `views/mod.rs`: `Lane::is_idle`, for tests only. The scrolling test waits for the tiles.
- `app.rs`, tests only: those about the envelope at Phrase zoom use the drums, which still
  have one. Pictures are compared when all tiles are finished. The test for the empty space
  outside the song allows the names of the notes at the left edge, and checks that the
  spectrogram fills exactly the song. Five snapshots changed.

**Measured** (release build, 200×48, five lanes with contours, ten minutes, a new position
each time, while tiles are computed): 2.1 to 2.5 ms per frame on average, and 2.9 to 3.9 ms
while other programs were using the machine (limit 8). Single frames took up to 14 ms then, and
the first one, which finds the rows of every lane, 6 to 11 ms.

**Seen in tmux** (`--no-audio`, stems from the real model, 160×45 and 100×30)

- "Let It Die" from 2:00: the contour of the bass lies on the bright band all the time (D#2 at
  2:21), that of the vocals on the band around A3 to C4. Both have gaps where the stem is
  silent. While playing, spectrogram, contour, bars and dots move together.
- The quiet guitar of that range, 2:07 to 2:12: the bars at Song zoom are an even strip, two
  rows tall. The spectrogram shows a steady bright band at G2 and above it, around D#3, a
  note that is struck again about four times a second, each one apart. The contour lies on
  G2 in short pieces, at 97 to 98 Hz, with gaps where two notes sound together. From about
  2:14 the notes are higher and the contour is mostly gone; the bands stay.
- "Aces High" from 0:20, at 100×30 with all six lanes: three or four rows for each lane, with
  readable names. The contour of the bass is nearly unbroken. The distorted guitar has no
  contour, only the spectrogram. Here an overtone of the bass is brighter than the note
  that the contour follows. Vocals: `B3 -29¢ · 242.8 Hz · … · vibrato 5.7 Hz ±35¢ · …`.

The left 76 columns of the vocals in "Let It Die", paused at 2:00:

```text
▌▸Vocals
▌                                                     ▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀
▌C4                                                   ▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀
▌                                                     ▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀
▌                                                     ▀▀⢀⣀⠤⠤⠤⠤⠤⠤⠤⡀▀▀▀⠐⠤⠤⡄▀▀▀
▌                                                     ⠉⠉⠁▀▀▀▀▀▀▀▀⠈▀▀▀▀▀▀⠈▀▀▀
```

**Fixed later**

- No test noticed which of the two pixels of a cell is kept as the background of the
  contour: where they were compared, both were the same semitone. Now
  `the_brighter_pixel_is_behind_the_contour` has two semitones in each cell and one note in
  the upper and one in the lower pixel. The code was right.
