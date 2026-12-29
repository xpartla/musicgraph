# Step 14 — Multi-lane stems UI (milestone B)

Status: done
Wave: 3 · Depends on: 08, 09 · Parallel with: 11, 12, 13
Owns: `crates/musicgraph/src/{main,app,cli,lanes,clock}.rs`, `crates/musicgraph/src/views/{mod,overview}.rs`, `crates/musicgraph/tests/e2e_14_lanes.rs`, `crates/musicgraph/tests/e2e_08_shell.rs` (task 10 only), `crates/mg-dsp/src/envelope.rs` and `crates/mg-tui/src/envelope.rs` (additions only), and the snapshots of these files

## Goal

Stems in stacked lanes with mute and solo, a view that scrolls with the music,
the three-level zoom state machine, and a view-dispatch structure that lets
steps 16, 17 and 18 work in parallel. This is an integration step; give it one
owner.

## Tasks

1. Wire `mg-project` into the app: on open, run the pipeline if the cache is
   cold (stderr progress before the TUI starts), then `load` the project.
   Add `--stems <dir>`. Use the real separator if step 06 is merged, else
   `FakeSeparator`. What can fail without the analysis (a song that cannot be
   opened, no terminal, a wrong recording path) is checked before it and still
   prints only its message. A warm cache prints no progress.
2. Build one lane per available stem in the order vocals, guitar, bass, drums,
   other, piano. Hide lanes whose RMS (over all channels, as in PLAN.md
   section 4) is more than 40 dB below the mix (key `h` toggles hidden lanes).
   Each lane holds its stem audio, envelope pyramid and optional analysis
   results (`LaneData`).
3. Engine: one track per stem plus the original mix. Keys `↑/↓` focus, `m`
   mute, `s` solo. Badges in `LaneFrame`.
4. Zoom state machine: `Zoom::{Song, Phrase, Cycle}` with keys `1/2/3`, opening
   in Phrase, and a window length for Phrase (2–20 s, at first 6 s) and Cycle
   (10, 20, 30, 40 or 50 ms, at first 20 ms) adjustable with `+/-`; `+`
   lengthens it. Song always shows the whole range. `ViewCtx { zoom, window:
   (t0, t1), song_columns, cursor, focus, theme }`, where `song_columns` are the
   columns that hold any part of the song, a partly filled last one included.
   `←/→` seek 5 s in Song, half a window in Phrase, one window in Cycle.
   Scrolling in Phrase zoom follows the rules in PLAN.md section 6. Count
   columns from the start of the song, each `window length / width` long, and
   put the one that holds the position at column `width / 3`. A time exactly at
   the right edge is not in view yet.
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
   one-row strip of the current window, with the lane's name over its left end.
   It uses the symbols of task 9, relative to the loudest 256-sample block of
   that lane.
7. Background work helper: a small worker pool with a results channel and a
   per-lane cache of limited size, for views that need tiles computed off the
   UI thread. A tile is keyed by a fixed stretch of the song, and the tiles
   that scroll into view next are requested ahead of time.
8. Loudness bars: add the RMS queries and `EnvelopeWidget::body` listed in
   PLAN.md section 4, and use them in every envelope taller than one row. Body
   and peaks share one linear scale for all lanes, set once at load: the loudest
   sample of any stem, hidden ones included, reaches 95 % of the height. The
   body is rounded to the nearest dot. Where the edge of the body and the peaks
   share a cell, the body's colour wins.
9. `views/overview.rs`: the strip above the ruler, one row, on the same columns
   as the lanes. Each cell shows the loudness (RMS, as in task 2) of the original
   mix, whatever is muted, as one of `▁▂▃▄▅▆▇`, linear and relative to the loudest
   cell of the strip; only digital silence is empty. Cells outside the visible
   window are dim. Those inside, at least one, have a brighter symbol and a
   highlighted background, so the window shows behind loud and silent parts
   alike. The cell of the position has the cursor's colour in both.
10. Bring the tests of step 08 in line, here and in `app.rs`, without dropping
    or loosening an assertion:
    - Tests that open a song pass it together with `--stems` and a folder that
      holds the same audio as its only stem (`other.wav`), which gives one lane
      and needs no model. Tests of files that cannot be opened stay as they are.
    - Those about the still picture, the moving cursor and seeking by 5 s press
      `1` first.
    - The key hints are the same text at every zoom level, without the length
      of the seek step, so the random-key test still waits for all of it.
    - The test that compares the whole screen with one error message opens the
      song once before, with the same cache, so no progress is printed.
    - Only row numbers, the lane title and the text of the hints may change.
11. `clock.rs`: smooth the displayed position as described in PLAN.md section 5,
    from `Engine::position()`, `is_playing()` and the time given to `tick`. It
    waits until the clock first moves after a start or a seek, shows a seek
    target at once, and after a pause settles on the clock's own position. The
    silent backend already moves evenly and is shown as it is. Everything on
    screen uses the smoothed position; seeks are still computed from the
    engine's.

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
  louder one, each within one dot, measured from the centre line upwards.
- The strip for the same two passages, each half of a song: the quieter half is
  at least four steps lower than the louder one.
- A stereo stem whose channels are opposite is not hidden, and its loudness body
  and its part of the overview strip are as tall as for the same sound with equal
  channels.
- The strip of a song that is equally loud throughout, and of a silent one: the
  cells inside the window differ in colour from those outside, and the
  position's cell from both.
- Snapshots of Phrase zoom at the start, in the middle and at the end of a song,
  and of a one-second song: the cursor is in the same column in all of them,
  and there is no mark, line or time label outside the song.
- After a seek the next frame shows the new position; while paused on the silent
  backend, two frames are identical.
- Smoothing, with a pretend device whose clock moves in blocks of 2048 frames and
  runs 0.1 % fast or slow against the time given to `tick`, for 60 s at 30 fps:
  from the second block on, every frame moves the displayed position by between
  half and one and a half times the frame time, never backwards, and it is
  never more than one block from the clock. After a pause it equals the clock
  within 0.1 s of the clock's last move, and then stands still.
- The strip marks position and window in the right cells at the start, in the
  middle and at the end, at all three zoom levels.
- A lane with no analysis data renders without error.
- Frame time under 8 ms on 200×50 with six lanes in release, at a new scroll
  position in every frame.
- For the milestone review (does not block merging):
  - mute and solo are audible and click-free;
  - a real song, played with sound, scrolls evenly and the hits pass the cursor
    when they are heard; after a pause it stops within a moment;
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
  cursor stays in its column. After `space` the picture comes to a stop.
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

- Additive, as listed in PLAN.md section 4: `EnvelopePyramid::query_rms` and
  `query_rms_into`, and `EnvelopeWidget::body`. Existing results and signatures
  are unchanged. Building the pyramid of ten minutes takes 31 ms (limit 200 ms).

## Decisions

### Contract for steps 16, 17 and 18

One function per zoom and kind of lane, each in its own file:

```rust
// song.rs, phrase_drums.rs
render_lane(frame: &mut Frame<'_>, plot: Rect, ctx: &ViewCtx<'_>, lane: &LaneData) -> Caption
// phrase_pitched.rs, cycle.rs: with a `State: Default` of their own, kept per lane
render_lane(frame: &mut Frame<'_>, plot: Rect, ctx: &ViewCtx<'_>, lane: &LaneData, state: &mut State) -> Caption
// overlays.rs
const RULER_ROWS: u16
rows_above(ctx: &ViewCtx<'_>, lane: &LaneData) -> u16  // kept free between title and plot
render(frame: &mut Frame<'_>, ctx: &ViewCtx<'_>, ruler: Rect, lanes: &[Placed<'_>])  // over the finished plots
```

- `ViewCtx { zoom, window: (t0, t1), columns, song_columns, cursor, focus, theme,
  duration, full_scale, beats }`. `axis()` gives the time axis, `cursor_column()`
  the column of the cursor, `parts_with_song(parts)` the dots or columns that hold
  the song. In Phrase zoom the window can reach outside the song: draw nothing
  there.
- `LaneData { id, title, audio, envelope, peak, loudest, quiet, pitch, drums,
  chords }`. The last three are `None` without a result, and a view must cope.
- `Caption { readout, badge }` is what the title row shows on the right.
- `State` is the place for `lanes::Tiles`: `Tiles::new(length, capacity, compute)`
  and once per frame `view(window, duration)`, which never waits and gives `None`
  for tiles that are not ready. Tiles are fixed stretches of the song. The next two
  are requested ahead of time. A tile whose computation panics stays `None`.
- `views::render_envelope` draws bars and body for any view that wants them.
- The Cycle window starts at the displayed position.
- Step 18 needs keys of its own (`e`, `k`), which means a small edit in `app.rs`.

### Behaviour the plan left open

- The body is not cut off where the peaks are lopsided and lower on one side.
- A song whose loudest stem sample is at most -60 dB is drawn at its true size.
  Stretching it to 95 % would show noise as music.
- `+` also works as `=`, without shift. `↑/↓` stop at the first and last lane.
- With lanes hidden, the header says how many and which key shows them.
- The zoom level and the window length are in the status row, after the time.
- Mute and solo are kept if the sound device fails.
- The smoothed clock is pulled to the engine's with a time constant of 0.5 s, by
  at most 40 % of the frame time. It follows any clock that never runs backwards.
  A jump backwards without a seek is followed at once, which is what changing the
  offset (step 19) will look like.
- `stem_source` in `main.rs` is the one place that chooses the separator.
- If another run on the same song does the work, its waiting line ends with "done
  by another run". Progress is cut to the width of a narrow terminal.
- `Owns` leaves out `song.rs`, `phrase_pitched.rs`, `phrase_drums.rs`, `cycle.rs`
  and `overlays.rs`, but task 5 asks for their first version, so they changed too.
- README.md still describes v0.1.0. The release has to correct it.

### Measured (release build)

- A frame of 200×50 with six lanes, at a new position each time: 1.3 ms (limit 8).
- A second start of a 30 s range reaches the screen in about 0.2 s.

### Seen in tmux

160×45, 30 s of each recording, `--no-audio`. The stems came from `FakeSeparator`,
because step 06 was not on `develop` yet.

- Six lanes whose envelopes differ from each other, all with a body in a stronger
  colour than the peaks (drums: 250,200,90 against 113,90,41).
- Three captures 0.2 s apart in Phrase zoom show the same shapes further to the
  left each time, single drum hits with gaps between them, and the cursor in the
  same column. The drums lane of Let It Die, 0.4 s apart:

```text
       │0:02.0      │0:02.5      │0:03.0      │0:03.5       │0:04.0      │0:
▌
▌      ⢀⣤⡄          ⢰⣆    ⢀⡀    ⢀⣴⡄    ⢀⡀    ⢀⣦⡀    ⢀     ⢠⣦     ⣀     ⢰⣦⡀
▌⠶⠶⠶⠶⠶⠶⣿⣿⣿⠶⠶⠶⠾⣿⠶⠶⠶⠶⠶⢾⣿⣿⠶⠶⠶⢾⣿⠶⠶⠶⠶⢾⣿⣿⡷⠶⠶⠶⢾⣿⠶⠶⠶⠶⢾⣿⣿⠶⠶⠶⠶⣿⣿⠶⠶⠶⠶⢾⣿⣿⠶⠶⠶⠶⣿⡷⠶⠶⠶⠶⣿⣿⣿⠶⠶
▌      ⠉⠛⠃          ⠸⠟    ⠈⠁     ⠻⠃    ⠈⠁    ⠈⠿⠁    ⠉     ⠘⠛     ⠈     ⠸⠟⠁
 ▶ playing  0:03.7 / 0:30.0  Phrase 6 s

         │0:02.5      │0:03.0      │0:03.5       │0:04.0      │0:04.5      │
▌
▌        ⢰⣆    ⢀⡀    ⢀⣴⡄    ⢀⡀    ⢀⣦⡀    ⢀     ⢠⣦     ⣀     ⢰⣦⡀    ⣀     ⣰⣄
▌⠶⠾⣿⠶⠶⠶⠶⠶⢾⣿⣿⠶⠶⠶⢾⣿⠶⠶⠶⠶⢾⣿⣿⡷⠶⠶⠶⢾⣿⠶⠶⠶⠶⢾⣿⣿⠶⠶⠶⠶⣿⣿⠶⠶⠶⠶⢾⣿⣿⠶⠶⠶⠶⣿⡷⠶⠶⠶⠶⣿⣿⣿⠶⠶⠶⢾⣿⣷⠶⠶⠶⠶⣿⣿⣿
▌        ⠸⠟    ⠈⠁     ⠻⠃    ⠈⠁    ⠈⠿⠁    ⠉     ⠘⠛     ⠈     ⠸⠟⠁    ⠉     ⠹⠏
 ▶ playing  0:04.1 / 0:30.0  Phrase 6 s
```

- The overview strip marks the window with a lighter background, and the position
  in white, also at the end of the song. Nothing is drawn beyond the end.
- Song zoom shows the whole range. Cycle zoom opens the focused lane and reduces
  the others to one row.
- `h` changed nothing in these two ranges: no fake stem is quiet enough to be
  hidden. The tests cover hidden lanes.
- A second start with a warm cache shows no progress.
