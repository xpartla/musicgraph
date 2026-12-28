# Step 14 — Multi-lane stems UI (milestone B)

Status: todo
Wave: 3 · Depends on: 08, 09 · Parallel with: 11, 12, 13
Owns: `crates/musicgraph/src/{main,app,cli,lanes}.rs`, `crates/musicgraph/src/views/mod.rs`, `crates/musicgraph/tests/e2e_14_lanes.rs`

## Goal

Stems in stacked lanes with mute and solo, the three-level zoom state machine,
and a view-dispatch structure that lets steps 16, 17 and 18 work in parallel.
This is an integration step; give it one owner.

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
4. Zoom state machine: `Zoom::{Song, Phrase, Cycle}` with keys `1/2/3`, and a
   window length per level adjustable with `+/-` (Phrase 2–20 s, Cycle
   10–50 ms). `ViewCtx { zoom, window: (t0, t1), cursor, focus, theme }`.
   Paging: in Song and Phrase the window is static and flips when the cursor
   leaves it. Seek step scales with the window length.
5. View dispatch in `views/mod.rs`: for each lane call the function matching
   its zoom and kind:
   - `song::render_lane` (owned by step 17; implement the plain envelope here
     as the starting point)
   - `phrase_pitched::render_lane` (step 16), `phrase_drums::render_lane` (step 17)
   - `cycle::render_lane` (step 18)
   - `overlays::render` for rulers and strips shared across lanes (step 17)
   Until those steps land, the placeholders draw the envelope for the current
   window and a "not implemented" readout.
6. In Cycle zoom only the focused lane is expanded; the others collapse to a
   one-row envelope strip.
7. Background work helper: a small worker pool with a results channel and a
   per-lane cache keyed by window, for views that need tiles computed off the
   UI thread.

## Acceptance

- With `--stems` pointing at three WAVs, three lanes appear in the defined order.
- Snapshot tests at each zoom level with `TestBackend` and `NullBackend`.
- `m` on a lane mutes it in the engine (assert through the engine API);
  `s` solos; badges reflect state.
- `2` then `+` changes the phrase window; the cursor stays inside the window
  after a page flip.
- A lane with no analysis data renders without error.
- Frame time under 8 ms on 200×50 with six lanes in release.
- For the milestone review (does not block merging): mute and solo are audible and click-free.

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
- First launch shows analysis progress and then the UI; a second launch with
  the same cache directory reaches the UI without rerunning analysis.

tmux run (session `mg-14`): a 30-second range of each recording in the assets
folder through the full pipeline (the real separator if step 06 is merged,
otherwise the fake one; say which). Check the lanes, every zoom level, the
hidden-lanes key, and that the lane envelopes differ from each other.

## Notes

- The signatures of the view functions are the contract for steps 16–18.
  Write them down in "Decisions" once settled, and do not change them after.

## Decisions

(fill in: the exact `render_lane` signatures, `LaneData` and `ViewCtx` fields)
