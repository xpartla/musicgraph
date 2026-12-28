# Step 14 — Multi-lane stems UI (milestone B)

Status: todo
Wave: 3 · Depends on: 08, 09 · Parallel with: 11, 12, 13
Owns: `crates/musicgraph/src/{main,app,cli,lanes}.rs`, `crates/musicgraph/src/views/{mod,overview}.rs`, `crates/musicgraph/tests/e2e_14_lanes.rs`, `crates/musicgraph/tests/e2e_08_shell.rs` (task 10 only), `crates/mg-dsp/src/envelope.rs` and `crates/mg-tui/src/envelope.rs` (additions only), and the snapshots of these files

## Goal

Stems in stacked lanes with mute and solo, a view that scrolls with the music,
the three-level zoom state machine, and a view-dispatch structure that lets
steps 16, 17 and 18 work in parallel. This is an integration step; give it one
owner.

## Tasks

1. Wire `mg-project` into the app: on open, run the pipeline if the cache is
   cold (stderr progress before the TUI starts), then `load` the project.
   Add `--stems <dir>`. Use the real separator if step 06 is merged, else
   `FakeSeparator`.
2. Build one lane per available stem in the order vocals, guitar, bass, drums,
   other, piano. Hide lanes whose RMS is more than 40 dB below the mix (key
   `h` toggles hidden lanes). Each lane holds its stem audio, envelope
   pyramid and optional analysis results (`LaneData`).
3. Engine: one track per stem plus the original mix. Keys `↑/↓` focus, `m`
   mute, `s` solo. Badges in `LaneFrame`.
4. Zoom state machine: `Zoom::{Song, Phrase, Cycle}` with keys `1/2/3`, opening
   in Phrase, and a window length for Phrase (2–20 s, at first 6 s) and Cycle
   (10–50 ms) adjustable with `+/-`; `+` lengthens it. Song always shows the
   whole range. `ViewCtx { zoom, window: (t0, t1), song_columns, cursor, focus,
   theme }`, where `song_columns` are the columns that lie inside the song.
   `←/→` seek 5 s in Song, half a window in Phrase, one window in Cycle.
   Scrolling in Phrase zoom follows the rules in PLAN.md section 6. Count
   columns from the start of the song, each `window length / width` long, and
   put the one that holds the position at column `width / 3`.
5. View dispatch in `views/mod.rs`: for each lane call the function matching
   its zoom and kind:
   - `song::render_lane` (owned by step 17; implement the plain envelope here
     as the starting point)
   - `phrase_pitched::render_lane` (step 16), `phrase_drums::render_lane` (step 17)
   - `cycle::render_lane` (step 18)
   - `overlays::render` for rulers and strips shared across lanes (step 17;
     draw a plain `TimeRuler` until then)
   Until those steps land, the placeholders draw the envelope for the current
   window and a "not implemented" readout.
6. In Cycle zoom only the focused lane is expanded; the others collapse to a
   one-row envelope strip.
7. Background work helper: a small worker pool with a results channel and a
   per-lane cache of limited size, for views that need tiles computed off the
   UI thread. A tile is keyed by a fixed stretch of the song, and the tiles
   that scroll into view next are requested ahead of time.
8. Loudness bars: add the RMS queries and `EnvelopeWidget::body` listed in
   PLAN.md section 4, and use them in every envelope. Body and peaks share one
   scale, the same for all lanes. Where the edge of the body and the peaks
   share a cell, the body's colour wins.
9. `views/overview.rs`: the strip above the ruler, one row, on the same columns
   as the lanes. It draws the loudness (RMS) of the original mix, whatever is
   muted, marks the visible window by its background, at least one cell wide,
   and the position by a brighter cell.
10. Bring the tests of step 08 in line: those about the still picture, the
    moving cursor and seeking by 5 s press `1` first and keep what they assert.
    Change only the rows, lane titles and key hints that this step changes.

## Acceptance

- With `--stems` pointing at three WAVs, three lanes appear in the defined order.
- Snapshot tests at each zoom level with `TestBackend` and `NullBackend`.
- `m` on a lane mutes it in the engine (assert through the engine API);
  `s` solos; badges reflect state.
- `+` changes the phrase window; the cursor keeps its column and its time.
- Movement: a kick every half second (120 BPM), opened and played for one second
  in steps of 1/30 s, gives at least 15 different pictures of the lane at
  100×30 and at 160×45, all with the cursor in the same column.
- Separate hits: in the same view at 100×30, any two neighbouring hits have at
  least three columns between them in which the peaks are below a quarter of
  the hit's height.
- Average loudness: of two passages with equal peaks and RMS levels 12 dB apart,
  the peaks are equally tall and the quieter body is a quarter as tall as the
  louder one, each within one dot.
- Snapshots of Phrase zoom at the start, in the middle and at the end of a song,
  and of a one-second song: the cursor is in the same column in all of them,
  and there is no mark, line or time label outside the song.
- After a seek the next frame shows the new position; while paused, two frames
  are identical.
- The strip marks position and window in the right cells at the start, in the
  middle and at the end, at all three zoom levels.
- A lane with no analysis data renders without error.
- Frame time under 8 ms on 200×50 with six lanes in release, at a new scroll
  position in every frame.
- For the milestone review (does not block merging):
  - mute and solo are audible and click-free;
  - a real song, played with sound, scrolls evenly and the hits pass the cursor
    when they are heard;
  - the solid body is tall enough to read with all lanes open.

## End-to-end

Harness tests in `crates/musicgraph/tests/e2e_14_lanes.rs`, using a generated
stems folder (bass: 110 Hz tone; vocals: 440 Hz tone; drums: clicks) passed
with `--stems`:

- Three lanes appear, in the defined order, with their titles.
- `↓` moves the focus highlight to the next lane.
- `m` shows the mute badge on the focused lane; `s` shows the solo badge.
- Bounce check: mute the 440 Hz lane, play about a second, quit. The bounce
  contains the 110 Hz tone, and the 440 Hz tone is at least 40 dB lower.
- Bounce check: solo the 440 Hz lane instead. The reverse holds.
- `1`, `2`, `3` change the zoom indicator; `+` and `-` change the window readout.
- The song opens in Phrase zoom. While it plays, ten different pictures of the
  drums lane appear before the displayed time has moved on by 2 s, and the
  cursor stays in its column. After `space` the picture stands still.
- `→` moves the displayed time and the mark in the strip; the cursor stays.
- First launch shows analysis progress and then the UI; a second launch with
  the same cache directory reaches the UI without rerunning analysis.

tmux run (session `mg-14`): a 30-second range of each recording in the assets
folder through the full pipeline (the real separator if step 06 is merged,
otherwise the fake one; say which). Check the lanes, every zoom level, the
hidden-lanes key, and that the lane envelopes differ from each other. In Phrase
zoom capture three times during playback, a fraction of a second apart: the
same shapes must have moved to the left, single drum hits must be visible, and
body and peaks must differ in colour (`-e`). Also look at the start, the end
and a seek.

## Notes

- The signatures of the view functions are the contract for steps 16–18.
  Write them down in "Decisions" once settled, and do not change them after.

## Contract changes

- Planned, additive: the RMS queries of `EnvelopePyramid` and
  `EnvelopeWidget::body`, as listed in PLAN.md section 4. Existing results and
  signatures stay as they are, and so does step 04's limit of 200 ms for
  building the pyramid of ten minutes.

## Decisions

(fill in: the exact `render_lane` signatures, `LaneData` and `ViewCtx` fields)
