# mg-e2e

Runs a real program in a pseudo-terminal, sends it keys, reads its screen and
checks the audio it wrote. Tests written with it run under `cargo test`, on any
machine and in CI; no tmux or sound device is needed.

## A complete test

This is `tests/readme_example.rs`. In `crates/musicgraph/tests/` the program is
`bin!("musicgraph")` and the arguments are something like
`["--no-audio", path]`.

```rust
//! The example shown in the README; keep the two the same.

use std::time::Duration;

use mg_e2e::{Key, Session, SessionConfig, bin};

const TIMEOUT: Duration = Duration::from_secs(20);

#[test]
fn space_counts_up_and_q_quits() {
    let config = SessionConfig {
        cols: 100,
        rows: 30,
        ..SessionConfig::default()
    };
    let no_args: [&str; 0] = [];
    let mut app = Session::spawn(bin!("mg-e2e-fixture"), no_args, config).unwrap();
    app.wait_for_text("count: 0", TIMEOUT).unwrap();

    app.send_key(Key::Space).unwrap();
    app.wait_for_text("count: 1", TIMEOUT).unwrap();

    app.send_text("q").unwrap();
    assert!(app.wait_for_exit(TIMEOUT).unwrap().success());
}
```

## Checking audio

```rust
let dir = tempfile::tempdir().unwrap();
let (song, bounce) = (dir.path().join("song.wav"), dir.path().join("bounce.wav"));
write_wav(&song, &sine(440.0, 0.5, 2.0), 1).unwrap(); // mg_core::testsignal

// ... run with --no-audio --record-output <bounce>, play, quit, wait_for_exit ...

let left = read_wav(&bounce).unwrap().channel(0);
assert!((tone_level_db(&left, 44_100, 440.0) - -6.0).abs() < 0.5);
```

`tone_level_db` gives peak level (a full-scale sine is 0 dB), `rms_db` gives RMS
level (the same sine is -3 dB). Audio that holds a NaN or infinite sample gives
NaN, so every comparison on it fails. `temp_stems` makes a folder for `--stems`.

## Good to know

- Wait for the first screen before sending keys. Until the program has set up
  its terminal, keys can be lost.
- A program notices resizes only once it listens for them, and crossterm starts
  listening at the first `event::poll` or `event::read`. A program that draws its
  first screen before that can miss a resize that follows at once, and a real
  user's too. Call `event::poll(Duration::ZERO)` before the first draw.
- Never sleep. `wait_for_text` and `wait_until` look again whenever the screen
  changes. When they fail, the message holds the whole screen.
- A redraw can arrive in pieces. If two things must be true together, test both
  in one `wait_until`, or wait for whatever the program draws last.
- After `Key::Escape`, wait for its effect before the next key; otherwise the
  program may read both as Alt plus that key.
- Every session has its own empty cache and config directories. To test a warm
  cache or saved settings, give two sessions the same `SessionConfig::home`.
- `send_key` and `send_text` fail, with the screen, when the program has stopped
  reading its input. The terminal first stores a few thousand keys for it, so a
  random-key test should also check now and then that the screen still reacts.
- Dropping a session kills the program, also when the test panics.
- `cell` and `row_text` panic outside the screen; positions are `(row, col)`
  from zero.
- Clippy accepts `unwrap` inside `#[test]` functions but not in helper functions
  of a test file. Start such a file with `#![allow(clippy::unwrap_used)]`.
