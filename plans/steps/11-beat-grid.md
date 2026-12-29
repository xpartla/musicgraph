# Step 11 — Beat grid

Status: done
Wave: 3 · Depends on: 05 · Parallel with: 12, 13, 14
Owns: `crates/mg-analysis/src/beat.rs`

## Goal

Tempo, beat times and a best-effort bar grid, so every lane can draw bar lines
and drum hits can be measured against the grid.

## Tasks

1. Tempo: autocorrelation (or a comb-filter bank) of the onset envelope from
   `mg-dsp::onset`, with a prior centred near 120 BPM and a search range of
   60–200 BPM.
2. Beat tracking: dynamic programming over the onset envelope (Ellis 2007):
   maximise onset strength at beat times with a penalty for deviating from the
   tempo period. This follows gradual tempo drift.
3. Downbeats, best effort: assume 4 beats per bar; choose the phase whose
   beats carry the most low-band (below 150 Hz) onset energy.
4. Report `bpm` as the median of 60 ÷ inter-beat interval.
5. Helper: `nearest_beat(grid, t) -> (index, deviation_seconds)` and
   `subdivision_deviation(grid, t, subdivisions)` for the drum lanes.
6. Optionally evaluate the `beat-this` crate (an ONNX beat tracker) as an
   alternative; only adopt it if it needs no Python and no extra system setup.

## Acceptance

- Click tracks at 90, 120 and 140 BPM: `bpm` within 1 %, every beat within 20 ms.
- A synthetic drum pattern (kick on 1 and 3, snare on 2 and 4, hats on eighths)
  at 100 BPM: `bpm` within 1 % or exactly double/half (record which), beats
  within 30 ms, downbeats land on kicks.
- A click track that speeds up from 100 to 110 BPM over 20 s is followed with
  no beat more than 40 ms off.
- Silence or a pure sustained tone returns an empty grid with `bpm = 0`, no panic.
- 10 minutes of audio in under 5 s in release.

## Notes

- Half-tempo and double-tempo answers are an accepted limitation; the UI will
  later offer keys to halve or double the grid (step 19).

## Decisions

**For steps 12, 13, 17 and 19**

- The beats reach from the first onset to the last one. There are none in a silent
  intro or outro, but they go on through a break in between. One lone onset, or a
  steady tone, gives the empty grid.
- `nearest_beat(grid, t)` returns `Option<(usize, Seconds)>` and
  `subdivision_deviation(grid, t, subdivisions)` `Option<Seconds>`, because a grid can be
  empty. Positive means late. Outside the beats, the second one goes on with the
  length of the nearest beat.
- `downbeats` marks every fourth beat from one phase chosen for the whole song. If a
  beat is missed or added somewhere, or a bar has another length, the bars after it
  are off.
- There is no measure of how sure the grid is. Sound without a beat, such as steady
  noise, also gets one.

**How it works**

- One tempo for the whole signal, between 60 and 200 BPM. A lag is scored by the
  autocorrelation of the onset envelope at half, one, two and four times the lag,
  times a bell curve over octaves around 120 BPM (0.7 octaves wide).
- One lag alone was not enough: in "Aces High" it chose 107 BPM, which is no beat of
  that song, whose bars take 1.8 s (4 beats at 133 to 136 BPM). Tried on 265 windows
  of 20 to 60 s from both recordings: with one lag at least 50 were wrong, whatever
  the width of the curve; with four, 13. All 13 start in the first 30 s of "Aces
  High", so the grid of its beginning is not to be trusted.
- Beat times are the top of the smoothed envelope between frames. On the test signals
  they are within 6 ms.
- `PeakConfig` with a threshold of 0.05 instead of 0.1 for the first and last onset:
  with the default, hats after the last kick did not count.

**Half and double tempo**

- The drum pattern at 100 BPM gives 100, neither half nor double.
- Bare clicks have nothing between them, so the bell curve decides: 60 BPM comes out
  as 120 and 200 as 100.

**`beat-this` was looked at and not adopted.** Its default backend is pure Rust and
needs no Python or system setup, but its models are not in the crate, so it would add
a second download that CI does not have, and a second inference engine (or an `ort`
version other than ours). The published accuracy may well be better, above all for
downbeats. It is worth another look if those disappoint at the milestone review.

**Outside "Owns":** `mg-analysis` has `mg-io` as a dev-dependency, to read the
recordings. The `Beats` stage has version 2 (see the note below). A pipeline test took
version 2 for a newer one than the real one; it now uses 7, like the test beside it.

**Measured:** ten minutes of audio in 0.8 s in release (limit 5 s).

| Recording | whole | 60–120 s | 90–150 s | 120–180 s | 150–210 s | 180–240 s |
|---|---|---|---|---|---|---|
| Let It Die | 124.4 | 124.1 | 124.2 | 124.6 | 124.6 | 124.9 |
| Aces High | 135.1 | 132.5 | 134.2 | 136.0 | 136.1 | 136.3 |

No tmux run: this step has no "End-to-end" section, and nothing on the screen shows the
grid before step 17.

- Note from step 09: raise the `version` of the `Beats` stage in
  `crates/mg-project/src/stages.rs` in the same pull request. Otherwise songs
  that were analysed with the stub keep its empty result.
