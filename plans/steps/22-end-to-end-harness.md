# Step 22 — End-to-end harness

Status: done
Wave: 1 · Depends on: 01, 23 · Parallel with: 02, 03, 04, 06, 07
Owns: `crates/mg-e2e/`

## Goal

A Rust test harness that runs a real binary in a pseudo-terminal, sends keys,
reads the screen and checks bounced audio. It is the project's equivalent of a
browser-automation tool: every later UI step writes tests with it, and they run
under `cargo test` locally and in CI. Numbered 22 because it was added late; it
belongs to wave 1 and step 08 depends on it.

## Tasks

1. `Session::spawn(program, args, SessionConfig)` using `portable-pty`, with a
   screen model from the `vt100` crate. Defaults: 160×45, `TERM=xterm-256color`,
   `COLORTERM=truecolor`, and an isolated `XDG_CACHE_HOME` and `XDG_CONFIG_HOME`
   in a temporary directory so tests never touch the user's cache or each other.
2. Input: `send_key(Key)` for named keys (arrows, space, tab, escape, enter),
   `send_text(&str)`, `resize(cols, rows)`.
3. Reading the screen: `screen_text()`, `row_text(row)`, `cell(row, col)` with
   symbol, foreground and background colour, `find_text(&str) -> Option<(row, col)>`.
4. Waiting, never sleeping: `wait_for_text(&str, timeout)`,
   `wait_until(|screen| bool, timeout)`, `wait_for_exit(timeout) -> ExitStatus`.
   On timeout the error includes the full current screen text.
5. Cleanup: dropping a `Session` kills the child. A panic in a test must not
   leave a process behind.
6. Fixtures: `write_wav(path, &[f32], channels)` and `temp_stems(&[(name, samples)])`
   that writes a stems directory for `--stems`. Use `hound`.
7. Audio assertions for bounced output: `read_wav`, `rms_db`, `correlation(a, b)`,
   `tone_level_db(samples, sr, freq)` (Goertzel).
8. `bin(name)` helper documenting how an integration test finds the binary
   (`CARGO_BIN_EXE_<name>`).
9. A tiny fixture TUI program inside this crate (an example or test binary)
   that draws a counter, reacts to keys and resizes, and exits on `q`; the
   harness's own tests run against it.
10. A short `README.md` in the crate with one complete example test.

## Acceptance

Against the fixture program:

- Spawn, `wait_for_text` finds the initial screen; a key press changes the
  counter on screen; `q` exits with status 0.
- `cell` reports the right colour for a truecolor cell.
- `resize` causes a redraw at the new size.
- A `wait_for_text` that cannot succeed fails after its timeout with the
  screen contents in the message.
- Dropping a live session leaves no child process.
- Two sessions in parallel tests do not interfere.
- `tone_level_db` on a 440 Hz sine is within 0.5 dB of its true level and at
  least 40 dB lower at 880 Hz.
- All of the above pass in CI on your pull request (no tmux needed there).

## End-to-end

This step is the harness itself; its fixture-program tests are its end-to-end
check. No tmux run is needed.

## Notes

- Tests must not depend on wall-clock timing beyond generous timeouts. Assert
  on text and cells that are stable, not on a whole screen that contains a
  running clock.
- Do not depend on other workspace crates except `mg-core`.

## Decisions

How to write a test is in `crates/mg-e2e/README.md`, with a complete example.
What later steps should know beyond that:

- **Finding the program.** `bin!("musicgraph")` is a macro, not a function: Cargo
  gives the path to the compiler of the integration test, so only code expanded
  there can read it. A wrong name is a compile error.
- **Waiting.** A wait looks again whenever output arrives. It fails early, with
  `Error::Ended`, when the program has closed its terminal. `Error` prints the
  screen as lines in its debug form too, so a plain `unwrap` is readable.
- **Escape.** Wait for its effect before sending another key, or the program may
  read both as Alt plus that key. This matters for random-key tests.
- **Terminal answers.** The harness answers a program that asks for the cursor
  position or the terminal type. ratatui's `Terminal::clear` asks for the
  position and fails after two seconds without an answer.
- **After the exit** the screen holds everything the program wrote, so a test can
  check that the terminal was restored (`Screen::is_alternate`,
  `is_cursor_hidden`) and that no panic text is left.
- **Cleanup** kills the program's whole process group with a signal it cannot
  ignore. A program that must save something on exit has to be quit with `q`.
  After `wait_for_exit` has returned a status, nothing more is killed.
- **A program that stops reading** makes `send_key` and `send_text` fail after
  `SessionConfig::send_timeout`, but only once the terminal's buffer is full,
  after thousands of keys. Random-key tests should also wait for the screen to
  react from time to time.
- **Two runs, one cache.** Give both sessions the same `SessionConfig::home`.
- **Working directory** is the test's own unless `SessionConfig::cwd` is set.
- **Files.** `write_wav` writes 16-bit files and refuses samples outside -1 to 1
  rather than clip them. `temp_stems` takes mono samples and writes stereo files,
  like cached stems.
- **Levels.** `tone_level_db` is peak level (a full-scale sine is 0 dB), `rms_db`
  is RMS level (the same sine is -3 dB). `correlation` panics when the lengths
  differ, so a bounce that is too short cannot pass unnoticed. A NaN or infinite
  sample makes all three NaN, so no comparison on broken audio passes.
- **Colours** are as the program set them; `Cell::reversed` tells when the
  terminal shows them swapped.
- **Lint.** Clippy rejects `unwrap` in helper functions of a test file; start the
  file with `#![allow(clippy::unwrap_used)]`.

Added to the crate's dependencies: `anyhow` (the error type of `portable-pty`),
`rustix` (killing a process group without unsafe code) and `crossterm` (the
fixture program, `mg-e2e-fixture`). All three were already in the lock file.

Checked: the 23 harness tests passed 192 times out of 192 with 32 copies running
at once. Breaking the cleanup, the cursor answer, the resize, the wait for the
last output or the deadline check each made at least one test fail.

- **Fixed: `resize_redraws_at_the_new_size` failed about once in 1500 runs**, with
  an empty screen. The fault was in the fixture program, not in the harness. It
  drew its first frame before it first asked crossterm for events, which is when
  crossterm starts to listen for resizes, so a resize in between was lost. The
  screen was empty because the cursor was in the last row, and a terminal that
  gets fewer rows scrolls up to keep it visible. Covered by
  `a_resize_right_after_the_first_frame_is_not_lost`. **Step 08:** call
  `event::poll(Duration::ZERO)` before the first draw, or read the size again for
  every frame, as ratatui's `Terminal::draw` does.
