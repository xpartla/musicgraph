# musicgraph

A terminal "microscope for songs", written in Rust. The goal: open an audio
file and see one lane per instrument, in sync with playback, at three scales:
the whole song, a phrase, and a single cycle of the wave.

The project is at an early stage. Version 0.2.0 separates a song into
instruments and shows the loudness of each in its own lane, in a view that
scrolls with the music. Lanes can be muted and soloed. Pitch, beats, drum hits,
chords and the formula of a sound are still to come.

## Use

```bash
musicgraph song.flac
musicgraph song.mp3 --from 2:00 --to 2:20
musicgraph song.flac --stems folder/
```

It reads FLAC, MP3, WAV, Ogg Vorbis and AAC, and starts paused. The terminal
must have at least 100 columns and 30 rows.

| Key | Action |
|---|---|
| `space` | play or pause |
| `←` `→` | back or forward: 5 seconds for the whole song, otherwise by half a window (phrase) or one window (cycle) |
| `↑` `↓` | choose a lane |
| `m` `s` | mute or solo the chosen lane |
| `h` | show or hide the lanes that are much quieter than the song |
| `1` `2` `3` | whole song, phrase (2 to 20 seconds), cycle (10 to 50 milliseconds) |
| `+` `-` | longer or shorter window |
| `q` | quit |

A song opens as a phrase of 6 seconds. The strip above the lanes shows the
loudness of the whole song, the part in view and the position. In the bars, the
solid body is the average loudness and the fainter part behind it the peaks.
"Not implemented yet" at the top of a lane means that its bars stand in for a
view that is still to come.

Without a sound device, or if the device stops responding, it says so and runs
in silence. `--no-audio` asks for
that directly, and `--record-output out.wav` then saves what would have been
heard. `musicgraph --help` lists all options.

### The first time a song is opened

The song is separated into vocals, guitar, bass, drums, other and piano, on the
processor of your computer. The terminal shows the progress. The result is kept,
so the next time the song opens in about a second.

| | |
|---|---|
| Download, once | about 270 MB: the separation model and, unless it lies next to the program, the library that runs it |
| Time | about as long as the song lasts, plus the download (measured on an Intel i5-12500H) |
| Memory | about 1.6 GB while a song of 4 minutes is separated, then about 0.7 GB; more for longer songs |
| Disk space | about 130 MB for each minute of a song |

`--from` and `--to` separate only that part, which is quicker. Each part is kept
separately.

Everything is stored in `~/.cache/musicgraph/`. Deleting its folder `projects/`
frees the space of all separated songs; they are separated again when needed.

With `--stems folder/` nothing is downloaded or separated. The lanes come from
the files in the folder, named `vocals`, `drums`, `bass`, `guitar`, `piano` or
`other`, in any format the program reads. They must start together with the song.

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
