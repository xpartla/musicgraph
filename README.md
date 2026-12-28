# musicgraph

A terminal "microscope for songs", written in Rust. The goal: open an audio
file and see one lane per instrument, in sync with playback, at three scales:
the whole song, a phrase, and a single cycle of the wave.

The project is at an early stage. Version 0.1.0 plays a song and shows the
loudness of the whole mix over time in one lane, with a cursor that follows
playback. Separate instruments and the two closer views are still to come.

## Use

```bash
musicgraph song.flac
musicgraph song.mp3 --from 2:00 --to 2:20
```

It reads FLAC, MP3, WAV, Ogg Vorbis and AAC, and starts paused. The terminal
must have at least 100 columns and 30 rows.

| Key | Action |
|---|---|
| `space` | play or pause |
| `←` `→` | back or forward 5 seconds |
| `q` | quit |

Without a sound device it says so and runs in silence. `--no-audio` asks for
that directly, and `--record-output out.wav` then saves what would have been
heard. `musicgraph --help` lists all options.

## Build

You need a stable Rust toolchain and, on Ubuntu 22.04, these packages:

```bash
sudo apt install build-essential pkg-config libasound2-dev libasound2-plugins
```

Then:

```bash
cargo build --release -p musicgraph   # the program is target/release/musicgraph
make check                            # formatting, lints and tests
```

Tests that need a sound device, the separation model or real recordings are
ignored by default. `scripts/test-real.sh` runs the ones that use recordings.
Point `MUSICGRAPH_ASSETS` at a folder of audio files:

```bash
MUSICGRAPH_ASSETS="$PWD/assets" scripts/test-real.sh
```

## Plans

`plans/PLAN.md` describes the product, the architecture and the release model.
Each step has its own file in `plans/steps/`. Run `plans/status.sh` to see what
is done and what comes next.
