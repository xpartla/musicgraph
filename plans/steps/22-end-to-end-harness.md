# Step 22 — End-to-end harness

Status: todo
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

(fill in)
