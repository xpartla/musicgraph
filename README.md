# musicgraph

A terminal "microscope for songs", written in Rust. Open an audio file and see
one lane per instrument, in sync with playback, at three scales: the whole
song, a phrase, and a single cycle of the wave.

The project is at an early stage. The workspace and shared types exist; the
program does not play or show anything yet.

## Build

You need a stable Rust toolchain and, on Ubuntu 22.04, these packages:

```bash
sudo apt install build-essential pkg-config libasound2-dev libasound2-plugins
```

Then:

```bash
cargo build --workspace
make check        # formatting, lints and tests
```

Tests that need a sound device, the separation model or real recordings are
ignored by default. To run the ones that use recordings, point
`MUSICGRAPH_ASSETS` at a folder of audio files:

```bash
MUSICGRAPH_ASSETS="$PWD/assets" cargo test --workspace -- --ignored real_
```

## Plans

`plans/PLAN.md` describes the product, the architecture and the release model.
Each step has its own file in `plans/steps/`. Run `plans/status.sh` to see what
is done and what comes next.
