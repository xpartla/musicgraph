# Step 08 — App shell, single lane (milestone A)

Status: done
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

**For the steps that build on this**

- `App` has `update(&Event)` for input, `tick(Instant)` for passing time and
  `render(&mut Frame)`, which only reads. `main.rs` holds the loop. Tests set the
  time through `tick`, so nothing in `app.rs` waits.
- `Transport` wraps the engine. `tick` moves the silent backend to the time given,
  or replaces a sound device that failed by the silent backend, at the same
  position. **Step 14:** it now builds the engine from one track and no separate
  mix; with stems it has to keep all tracks, and their mute and solo states, for
  that replacement.
- `Zoom` has one value, `Song`. The seek step and the visible range come from it.
- Every time is relative to the loaded range, as in PLAN.md section 4, also with
  `--from`. The header then says `from 7:42.0`. The time readout and the ruler start
  at 0:00.
- The lane is scaled so that the loudest sample reaches 95 % of its height; below
  -60 dB it is drawn at its true size. **Step 14:** use one scale for all lanes, or
  their levels cannot be compared.
- `mg_tui::TimeAxis` does all the mapping between time and columns. The ruler and
  every plot use the columns of `LaneFrame::inner`.
- **Step 19:** relative seeks use `position()` alone. With an offset they need
  `position() + offset`, and the comparison with the end in `Transport::toggle` needs
  it too.
- **Worker threads:** a panic on another thread than the one that draws leaves the
  terminal as it is, and its message appears in the middle of the screen until the
  next resize. Steps that add such threads should catch panics there.

**Behaviour the plan left open**

- The program starts paused. `space` at the end starts from the beginning.
- Control-C quits too, because raw mode turns off its usual effect.
- Without arguments the help is printed with exit code 0. The `package` job in CI
  starts the program that way and expects success.
- `--record-output` keeps the audio in memory until exit, silence while paused
  included (about 1.3 GB an hour). The file is opened before the screen is taken
  over, so a wrong path fails at once, and naming the song itself is refused.
- If the output is not a terminal, the program says so and exits with 1.
- A sound problem is printed before the screen is taken over, and shown at the top
  right while the program runs.

**Found while testing**: after a panic the terminal was restored twice, by the hook
and again on the way out. The second time moved the cursor back up, so the shell
wrote over the message. Covered by `a_panic_while_drawing_restores_the_terminal`,
which runs in a real pseudo-terminal, as do the other tests of `terminal.rs`.

**Found in review**

- Errors from reading and writing files gave their cause twice, because the messages
  of `mg-io` contain it already. `describe` in `main.rs` leaves out a cause that the
  message before it gives. Covered by `errors_give_each_cause_once`,
  `files_that_cannot_be_opened_give_a_message` and
  `a_recording_that_cannot_be_saved_is_reported`.
- The frame-time test was never run by `scripts/test-ignored.sh`. It is now marked
  with a plain `#[ignore]`.
- On a device with latency, `space` was lost when pressed after the last frame was
  rendered but before it was heard. `Transport` now remembers that playing was
  started, so it knows the end from a pause. Covered by
  `space_works_while_the_last_sound_is_still_on_its_way`.

**Found after merging**: sound that is opposite in the left and right channel was
drawn as silence, and wide stereo sound too small, because the envelope was built
from the average of the channels. The lane now shows the lowest and highest sample
of any channel. Covered by `a_lane_shows_the_lowest_and_highest_sample_of_any_channel`.

**Known limits**

- SIGTERM ends the program without restoring the terminal, and a recording that is
  still running is lost.
- The whole song is held in memory. A mono file of 30 minutes peaks at about 940 MB
  while loading and stays at about 630 MB.

**Measured in release:** a frame at 200×50 of a ten-minute signal, 256-colour
conversion included, takes 0.7 ms (limit 5 ms).

**tmux run** (`mg-08`, 160×45, release build, silent backend). Both recordings open
and look like music: "Let It Die" is quiet at first, gets louder at 1:40
and again at 2:40, "Aces High" is loud throughout with visible sections, and neither touches the
edges. Playing for 3 s shows 0:03.0, twelve presses of `→` then add a minute, the
cursor moves along (column 27 of 160 at 0:40 of 4:05, column 31 six seconds later), `q` and Control-C give `exit=0`. `--from 2:00 --to 2:20`
at 100×30, then 80×20 and 120×35, works as well. Part of the first one:

```text
 02 - Let It Die.mp3  from 2:00.0
 │0:00    │0:02     │0:04     │0:06     │0:08     │0:10     │0:12     │0:14     │0:16     │0:18    │
▌▸Mix
▌                ⡀⡀⢀                  ⢀                  ⢀
▌               ⢠⣇⣧⣿⣇                 ⢸⣿                 ⢸          ⢰         ⡄        ⢠         ⡇
▌               ⢸⣿⣿⣿⣿                 ⢸⣿⡇                ⢸         ⡄⢸         ⡇        ⢸         ⡇ ⢠
 ▶ playing  0:08.0 / 0:20.0                                space play/pause   ←/→ seek 5 s   q quit
```

**Not verified here:** the program with a real sound device. Agents run it only with
`--no-audio`, so opening a device, the fallback and a device that fails later are
tested with a pretend device.

**Outside "Owns":** the snapshot in `crates/musicgraph/src/snapshots/`. `README.md`
still says that the program does not play or show anything; the release should
correct that.
