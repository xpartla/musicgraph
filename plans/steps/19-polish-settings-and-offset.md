# Step 19 — Polish, settings and offset

Status: todo
Wave: 5 · Depends on: 16, 17, 18 · Parallel with: 20
Owns: `crates/musicgraph/src/{config,help,app}.rs`, root `README.md`, `crates/musicgraph/tests/e2e_19_polish.rs`

## Goal

Turn the working parts into something pleasant to use on the target machine.

## Tasks

1. Config file at `~/.config/musicgraph/config.toml` (respect
   `XDG_CONFIG_HOME`): audio-video offset, frame rate, colour mode, marker
   style, default window sizes. Missing file means defaults; unknown keys are
   ignored with a warning.
2. Audio-video offset: `[` and `]` adjust by 10 ms, shown in the status bar,
   saved to config on exit. Add `musicgraph --calibrate`: plays a click track
   and flashes a marker so the user can line them up by eye and ear.
3. Help overlay on `?` listing all keys, generated from one key table that the
   input handler also uses.
4. Terminal capabilities: use truecolor when `COLORTERM` says so, else the
   256-colour fallback. `--ascii` or config switches Braille off for fonts
   that lack it.
5. Beat grid correction keys: halve or double the tempo grid, and shift the
   downbeat by one beat, for when detection picked the wrong metrical level.
   The choice is stored per project in the cache.
6. In-app progress: replace the stderr progress with a simple TUI progress
   screen during analysis, with `q` to cancel cleanly.
7. Performance pass: measure frame time per view on 200×50, remove per-frame
   allocations in hot paths, confirm no audio dropouts while tiles compute.
8. README: install (including the system packages), usage, keys, what each
   zoom level shows, known limits, cache location and how to clear it.

## Acceptance

- Offset set to 120 ms persists across runs and shifts `position()` accordingly.
- `?` shows every key the input handler accepts (test compares the two).
- With `COLORTERM` unset, snapshot tests show 256-colour output and no panic.
- Halving the grid halves the bar-line count in the Song snapshot.
- Cancelling analysis leaves a resumable cache (next run continues).
- Frame time under 8 ms for every view on 200×50 in release, recorded in
  "Decisions".

## End-to-end

Harness tests in `crates/musicgraph/tests/e2e_19_polish.rs`:

- `?` opens the help overlay listing the keys; `Esc` closes it.
- `]` twice changes the offset readout by 20 ms. Quit and relaunch with the
  same config directory: the offset is still there.
- Launched without `COLORTERM`: the app runs and cells use indexed colours.
- `--ascii`: no Braille characters anywhere on screen.
- Cold cache: the progress screen appears; `q` cancels with exit status 0;
  relaunching resumes and reaches the UI.
- At Song zoom, the halve-tempo key halves the number of bar numbers shown.

tmux run (session `mg-19`): follow the README's usage section word for word on
a real recording from the assets folder. Anything in the README that does not
work as written is a failure of this step. Also run `--calibrate` with
`--no-audio` and confirm the marker flashes.

## Notes

- Do not change analysis algorithms here. File issues as notes in the relevant
  step file instead.

## Decisions

(fill in)
