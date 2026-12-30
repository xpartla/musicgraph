# Step 17 — Song view, rhythm and chords

Status: done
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
   confidence below 0.02 are dimmed. A label is omitted when its segment is too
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

**For steps 16, 18 and 19**

- `views::render` calls `overlays::add_chord` after each view, which puts the chord in
  front of the view's own readout. Bar lines are drawn over the finished plot by
  `overlays::tint`: a free cell gets `│`, half blocks and envelopes get a touch of the
  colour, a background is tinted only where there is one, and text and `●` stay. A
  view needs no code for this. A curve in Braille over a heatmap keeps its colour.
- `overlays::RULER_ROWS` is now `ruler_rows(ctx)`: two rows with a beat grid at Song and
  Phrase zoom, otherwise one. Cycle zoom has no beats, bars or chords.
- `overlays::column(ctx, t)` gives the column of a time, or `None` at the right edge and
  outside the song. Use it for everything that has a time.

**Behaviour the plan left open**

- What is thinned out goes by the tempo of the whole song and the length of the window.
  Beats have ticks from three columns apart. Bars are shown all, or every second, fourth,
  ... one, so that the largest number of the song fits; lines and numbers are the same bars.
- Tempo, bar and beat are in the status row after the zoom level, with the formula where
  there is room. At 100 columns the keys fill that row, so they are at the right end of
  the top row, without the formula. A notice such as "no sound" comes before them.
- Beats before the first full bar are in bar 0. Before the first beat and after the last
  one only the tempo is shown.
- A hit is compared with the nearest sixteenth, whatever lines are shown. Drums hit
  together are named together, with the strength of the strongest: `kick + hi-hat`.
- In the drum rows the brightness is relative to the strongest hit of the same drum. The
  number in the readout is the value of step 12, relative to the whole stem.
- At Song zoom, hits that share a column show the strongest one.
- "N" has no label in the strip, and the readout says `no chord`. A lane whose chords are
  all "N" has no strip. A label is shown while it is in view as a whole. The current
  chord is marked over its whole length, also when its label does not fit.

**Chord confidence.** Labels below `DIM_CHORD_BELOW` in `overlays.rs` are dimmed. The plan
had 0.3, and with it every label of both recordings was dimmed, because real songs give
only about 0 to 0.08:

| Recording | chords | lowest | median | highest |
|---|---|---|---|---|
| Let It Die, 2:00 to 2:30 | 10 | 0.00 | 0.040 | 0.077 |
| Aces High, 0:20 to 0:50 | 16 | 0.00 | 0.007 | 0.049 |

The user decided on 0.02 (2026-12-30). It leaves 7 of 10 and 4 of 16 labels bright, seen
in the colours on the screen for both ranges. The number in the readout is rounded, so a
chord of 0.019 reads 0.02 and is dimmed.

**Known limits**

- **Hits on a beat hardly ever read as late or early**, because the beats of step 11 are
  placed on the hits. In the two ranges, hits on a beat are 1.4 and 3.7 ms from it on
  average, and those between beats 8.5 and 9.8 ms. The first harness test had a snare on
  a beat, 20 ms late, and it read `+1 ms late`. The test now has it on an eighth. To
  show how a drummer plays around the beat, the readout would need a grid that is
  smoothed over several beats.
- Triplets and shuffles are compared with sixteenths, so they read as early or late.

**Changed outside "Owns"**

- `views/mod.rs`: the height of the ruler, the call of `add_chord`, and three
  `allow(dead_code)` less.
- `app.rs`: the tempo in the status row or the top row. One test recognised title rows by
  "not implemented", which the drums no longer say; it now looks for the title itself.
  Five snapshots lost that text.
- `e2e_08_shell.rs`: the title is in row 4 instead of 3, below the row with the beats.

**Measured (release build, 200×50, six lanes, ten minutes, new position each time):**
0.9 ms per frame at Phrase zoom and 1.2 ms at Song zoom (limit 8).

**Seen in tmux** (160×45 and 100×30, `--no-audio`, stems from the real model)

- Both recordings: bar lines evenly spaced, dots under the peaks, chords readable at both
  sizes, also with all six lanes at 100×30. While playing, lines, dots and chords move
  with the envelopes.
- "Let It Die" from 2:00: 124.2 BPM, plausible, and neither half nor double.
- "Aces High" from 0:20: 124.7 BPM. Later in the song step 11 finds 133 to 136, and says
  that the grid of the first 30 s is not to be trusted. The bars are therefore a little
  too long here, but not half or double.

Aces High, paused at 6 s of the range, left 104 columns:

```text
 │0:04.0      │0:04.5      │0:05.0      │0:05.5       │0:06.0      │0:06.5      │0:07.0      │0:07.5
         ╵            ╵             ╵             │3            ╵            ╵            ╵
▌ Drums
▌Kick    │  │   │  │  │   │  │  │   │  │   ●  │●  │   │  ●   ●  │  │   ●  ●  │  │   ●  ●  │   │  ●  ●
▌ │   │  │  │   │  │  │   │  │  │   │  │   │  │   │   │  │   │  │  │   │  │  │  │   │  │  │   │  │  │
▌Snare   │  │   │  │  │   │  │  │  ●│  │   │  │   │   │  │   │  ●  │   │  │  ●  │ ● │  │  ●   │  │  │
▌ │   │  │  │   │  │  │   │  │  │   │  │   │  │   │   │  │   │  │  │   │  │  │  │   │  │  │   │  │  │
▌Hi-hat  │  │   │  │  │   │  │  │   │  │   │  │   ●   │  ●   │  │  │   ●  │  │  │   ●  │  │   │  ●  ●
```

**Fixed later**

- Every chord name was dimmed: the limit was 0.3 and is now 0.02, see "Chord
  confidence" above. `chords_are_named_where_they_start` checks a label just below the
  limit and one exactly at it.
- The scrolling property test left out the chord strip and the bar lines through the
  pitched lanes. `one_column_further_on_the_picture_is_the_same_but_moved` now compares
  the labels, the mark of the current chord and the finished plots of all its lanes, and
  checks that the lines go through every row of the pitched plots. The code was right.
- `real_recordings_have_bars_hits_and_chords_everywhere` said nothing about chords. It now
  compares the chord in the title and the labels in the strip with the analysis.
- Two medians in the table of chord confidences were wrong: 0.034 is 0.040, and 0.004 is
  0.007. For an even number of chords the lower of the two middle values had been taken.
