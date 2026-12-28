# Step 08 — App shell, single lane (milestone A)

Status: todo
Wave: 2 · Depends on: 02, 03, 04, 07, 22 · Parallel with: 05, 09, 10, 15
Owns: `crates/musicgraph/src/{main,app,cli,terminal}.rs`, `crates/musicgraph/tests/e2e_08_shell.rs`

## Goal

The first thing a human can run: open a file, hear it, and watch a cursor move
over its envelope. This is an integration step; give it one owner.

## Tasks

1. CLI with `clap`: `musicgraph <file> [--from T] [--to T] [--no-audio]`.
2. Load the file with `mg-io`, build an `EnvelopePyramid`, start the engine
   with a single Mix track. If the audio device fails, print a warning and
   fall back to `NullBackend` driven by wall-clock time.
3. Terminal setup and teardown with `crossterm`: alternate screen, raw mode,
   and a panic hook that restores the terminal.
4. Event loop at about 30 fps: poll input with a timeout, read
   `engine.position()`, render.
5. One lane: `LaneFrame` + `EnvelopeWidget` + `TimeRuler` + `CursorOverlay`,
   showing the whole range. Status bar with play state, time and key hints.
6. Keys: `space`, `←/→` (seek 5 s), `q`. Unknown keys are ignored.
7. Structure `app.rs` for what comes next: an `App` struct holding transport,
   a list of lanes (one for now), focus index and zoom level (Song only for
   now), with `update(event)` and `render(frame)` separated so both are
   testable without a terminal.
8. Below the minimum size (100×30), show a "terminal too small" message.
9. `--record-output <wav>` (only with `--no-audio`): turn on capture in the
   silent backend and write the captured audio as WAV on exit.
10. Errors before the TUI starts (missing file, unsupported format) print a
    readable message and exit non-zero without entering the alternate screen.

## Acceptance

- `App` can be driven in a test with `TestBackend` and `NullBackend`: after
  advancing 2 s of audio, the cursor column corresponds to 2 s (snapshot test).
- `space` toggles play; `→` moves the position by 5 s; `q` exits cleanly.
- A panic inside render leaves the terminal usable (test the hook function).
- `musicgraph --no-audio <file>` runs without an audio device.
- Render time for one frame on 200×50 is under 5 ms in release.
- For the milestone review (does not block merging): audio and cursor are in sync on a real file.

## End-to-end

Harness tests in `crates/musicgraph/tests/e2e_08_shell.rs`, each launching the
real binary with `--no-audio` on a generated 10-second WAV:

- The lane title, time ruler and key hints appear.
- `space` starts playback and the displayed time increases; `space` again and
  it stops increasing.
- `→` moves the displayed time forward by 5 s; `←` back.
- `q` exits with status 0.
- A missing file exits non-zero with a readable message.
- At 80×20 the "terminal too small" message appears; resizing to 160×45
  brings the lane back.
- With `--record-output`, play a 440 Hz file for about a second and quit: the
  bounce exists and contains a 440 Hz tone.

tmux run (session `mg-08`): open each recording in the assets folder, play,
seek and quit. Confirm the envelope looks like music (not flat, not pinned to
the frame edges), the cursor moves, the time readout advances, and MP3
decoding works on real files. This is the first time the real program runs on
real music, so look carefully.

## Notes

- Do not add stems, zoom levels or analysis here; step 14 does that.
- Keep all time-to-column mapping in `mg-tui::TimeAxis`.

## Decisions

(fill in)
