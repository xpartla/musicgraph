# Step 17 — Song view, rhythm and chords

Status: todo
Wave: 4 · Depends on: 14, 11, 12, 13 · Parallel with: 16, 18
Owns: `crates/musicgraph/src/views/{song,phrase_drums,overlays}.rs`, `crates/musicgraph/tests/e2e_17_rhythm.rs`

## Goal

Everything tied to the time grid: bar lines across all lanes, drum hits as
events with their deviation from the grid, and chord labels. "Rhythm is
arithmetic."

## Tasks

1. `overlays.rs`: a shared `TimeRuler` at the top with seconds, beat ticks and
   bar numbers from the `BeatGrid`; faint bar lines through every lane at Song
   and Phrase zoom. With no beat grid, show seconds only. At Phrase zoom all
   of this scrolls with the lanes (PLAN.md section 6); which ticks are shown
   depends on the window length, not on what is in view, or they would flicker.
   `TimeRuler` thins beats and bars by the number in view, so draw that row in
   `overlays.rs`. `TimeAxis::column` puts a time exactly at the right edge into
   the last column; leave such ticks and hits out until they are in view.
2. Chord strip: a one-row strip of chord labels above the guitar lane (and the
   other lane if it has chords), at Song and Phrase zoom. Labels with
   confidence below 0.3 are dimmed. A label is omitted when its segment is too
   narrow to fit.
3. `song.rs`: envelope per lane (already there from step 14), plus for the
   drums lane a row of hit dots under the envelope, coloured by kind.
4. `phrase_drums.rs`: an `EventLaneWidget` with rows Kick, Snare, Hi-hat, and
   Other (dimmed). Grid lines at beats and at eighth or sixteenth subdivisions,
   chosen so lines are at least three columns apart. The row names lie over
   the left end of the lane and do not move its time axis, so the cursor is in
   the same column as in the other lanes.
5. Readouts at the cursor:
   - Global status: `118.4 BPM · bar 12 beat 3 · tₙ = t₀ + 60n/BPM`
   - Drums lane: the most recent hit, for example `snare · +14 ms late · strength 0.8`,
     using the grid helpers from step 11.
   - Guitar lane: current chord and confidence.
6. Highlight events and the chord under the cursor.

## Acceptance

- Snapshot test at Song zoom with a 120 BPM grid: bar lines fall on the
  expected columns; bar numbers are correct.
- Snapshot test at Phrase zoom with a synthetic drum pattern: dots are in the
  right rows and columns.
- A hit placed 20 ms after a beat reads `+20 ms late` (within 2 ms); one placed
  early reads `early`.
- No beat grid: no bar lines, no deviation text, no panic.
- Chord strip never overlaps neighbouring labels at the minimum terminal size.
- Frame time under 8 ms on 200×50 in release, also while scrolling.

## End-to-end

Harness tests in `crates/musicgraph/tests/e2e_17_rhythm.rs`, with generated
stems passed through `--stems`:

- A drum pattern at 120 BPM: the status line shows a tempo within 1 BPM of
  120 and a bar and beat number.
- At Phrase zoom on the drums lane, the rows are labelled Kick, Snare and
  Hi-hat and each row contains dots.
- A pattern with one snare hit placed 20 ms late: with the cursor just after
  it, the readout contains `late`.
- A chord pad cycling C, G, Am, F: the chord strip shows those labels in order.
- Stems with no percussive content: the app runs, with no bar numbers shown.

tmux run (session `mg-17`): a 30-second range of each recording in the assets
folder, Song and Phrase zoom. Check that the tempo is plausible for the track,
bar lines are evenly spaced, drum dots sit under the envelope's peaks, and the
chord strip is readable. Capture Phrase zoom during playback too: bar lines,
dots and chords move with the envelopes. Say in your report if the grid looks
half or double the felt tempo.

## Notes

- Do not modify `phrase_pitched.rs` or `cycle.rs`. Overlays are drawn by the
  dispatcher in `views/mod.rs` around whatever the lane view drew.

## Decisions

(fill in)
