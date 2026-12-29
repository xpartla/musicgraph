# Step 11 — Beat grid

Status: todo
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

(fill in)

- Note from step 09: raise the `version` of the `Beats` stage in
  `crates/mg-project/src/stages.rs` in the same pull request. Otherwise songs
  that were analysed with the stub keep its empty result.
