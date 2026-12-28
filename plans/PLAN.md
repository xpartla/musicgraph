# musicgraph — master plan

A terminal "microscope for songs", written entirely in Rust. This file is the
shared contract. Every implementation agent reads it before starting a step in
`plans/steps/`.

## 1. Product

Open an audio file. The app separates it into instrument stems once, caches the
result, then shows one lane per instrument, in sync with playback. Lanes can be
muted and soloed. A zoom key moves between three scales, each with its own
maths:

| Zoom | Window | What is shown | The maths |
|---|---|---|---|
| Song | whole range | envelopes, bar lines, drum hits, chord labels | rhythm is arithmetic: tₙ = t₀ + 60n/BPM, hit deviation in ms |
| Phrase | 2–20 s | pitch-aligned spectrogram, pitch contour in cents, drum grid | pitch is logarithms: n = 69 + 12·log₂(f/440); vibrato f₀ + Δf·sin(2πrt) |
| Cycle | 10–50 ms | standing wave, harmonic bars, live K-term equation | timbre is a Fourier series |

In Cycle zoom the user can press a key to hear the K-term equation instead of
the stem, change K, and read the residual in dB.

## 2. Fixed decisions

1. All Rust. No Python at build time or run time. The neural separation model
   runs through ONNX Runtime (a native library) via the `ort` crate.
2. Only slow, whole-song work is precomputed and cached: stems, pitch tracks,
   beat grid, drum events, chords. All other DSP (spectra, envelopes, scope,
   equation, resynthesis) is computed live inside the app.
3. The cursor is driven by the audio clock (frames actually played), never by a
   timer.
4. One guitar lane. No lead/rhythm separation. The guitar lane shows a melody
   line over a chord view. Stereo-pan split is a stretch step.
5. Pitch is shown as a continuous contour with confidence, not as transcribed
   notes. Unvoiced or low-confidence frames are drawn as gaps.
6. Drums are event lanes (kick, snare, hi-hat) from onsets plus band energy.
   No per-drum audio separation.
7. Equations are one line of Unicode text. No LaTeX, no terminal image protocols.
8. The analysis window is user-controlled; the UI shows the resulting time and
   frequency resolution.
9. Pre-separated stems can be loaded directly (`--stems <dir>`), bypassing the
   model. This is both a feature and the ground-truth test path.
10. Target: Linux under WSL2 (Ubuntu 22.04), a truecolor terminal, minimum size
    100×30. Other platforms are not blocked but not tested.

## 3. Architecture

```text
 audio file ──► mg-io (decode, resample) ──► mg-project (cache, pipeline)
                                                 │
                 ┌───────────────┬───────────────┼────────────────┐
                 ▼               ▼               ▼                ▼
           mg-separate      mg-analysis     mg-analysis      mg-analysis
           (ONNX stems)     pitch           beat, drums      chords
                 └───────────────┴───────┬───────┴────────────────┘
                                         ▼
                          cache dir: stems/*.wav + analysis/*.json
                                         ▼
 musicgraph (app) ──► mg-playback (mixer, clock) ──► audio device
        │
        └──► mg-dsp (live spectra, envelopes) ──► mg-tui (widgets) ──► terminal
```

Cargo workspace, one crate per concern so agents do not collide:

| Crate | Responsibility | Main dependencies (verify current versions with `cargo add`) |
|---|---|---|
| `mg-core` | shared types, traits, test-signal generators; no heavy deps | `serde`, `thiserror` |
| `mg-io` | decode, resample to 44.1 kHz, WAV read/write | `symphonia`, `rubato`, `hound` |
| `mg-playback` | output device, mixer, mute/solo, transport, clock | `cpal`, `arc-swap` |
| `mg-dsp` | STFT/iSTFT, peaks, envelope pyramid, semitone spectrogram, chroma, onset envelope, filters | `realfft` |
| `mg-separate` | ONNX stem separation, model download | `ort`, `sha2`, an HTTP client |
| `mg-analysis` | pitch, beat, drums, chords, sinusoidal model | `mg-dsp` |
| `mg-project` | cache key, manifest, staged pipeline, progress, loader | `blake3`, `serde_json` |
| `mg-tui` | stateless ratatui widgets | `ratatui`, `crossterm` |
| `musicgraph` | binary: CLI, app state, event loop, views | `clap`, all of the above |
| `mg-testkit` | synthetic song with ground truth, end-to-end tests (created by step 20) | `mg-core` |
| `mg-e2e` | test harness: runs the real binary in a pseudo-terminal, reads the screen, checks bounced audio | `portable-pty`, `vt100`, `hound` |

## 4. Data contracts

Defined in `mg-core` by step 01. Treat these as frozen; see section 7 for how to
change them.

```rust
pub const SAMPLE_RATE: u32 = 44_100;   // everything after decode is 44.1 kHz
pub type Seconds = f64;                // always relative to the start of the loaded range

pub struct AudioBuffer { pub sample_rate: u32, pub channels: u16, pub samples: Vec<f32> } // interleaved
// helpers: frames(), duration(), to_mono(), channel(i), slice(t0, t1)

pub enum StemId { Mix, Vocals, Drums, Bass, Guitar, Piano, Other }

pub struct PitchFrame { pub f0_hz: f32, pub confidence: f32 }  // f0_hz == 0.0 means unvoiced
pub struct PitchTrack { pub hop_s: f64, pub frames: Vec<PitchFrame> }
pub struct VibratoEstimate { pub t: Seconds, pub rate_hz: f32, pub depth_cents: f32 }

pub struct BeatGrid { pub bpm: f32, pub beats: Vec<Seconds>, pub downbeats: Vec<u32>, pub beats_per_bar: u8 }

pub enum DrumKind { Kick, Snare, HiHat, Other }
pub struct DrumEvent { pub t: Seconds, pub kind: DrumKind, pub strength: f32, pub confidence: f32 }

pub struct ChordSegment { pub start: Seconds, pub end: Seconds, pub label: String, pub confidence: f32 } // "E", "Am", "N"

pub struct Partial { pub freq_hz: f32, pub amp: f32, pub phase: f32 }  // amp is linear peak amplitude

pub trait Separator {
    fn separate(&self, mix: &AudioBuffer, progress: &mut dyn FnMut(f32))
        -> Result<Vec<(StemId, AudioBuffer)>, SeparateError>;
}
```

Analysis entry points in `mg-analysis`. Step 01 creates them as stubs that
return empty results, so the pipeline runs end to end from the first day and
each analysis step only fills in a body:

```rust
pitch::track(mono: &[f32], sr: u32, cfg: &PitchConfig) -> PitchTrack
pitch::vibrato(track: &PitchTrack) -> Vec<VibratoEstimate>
beat::track(mono: &[f32], sr: u32) -> BeatGrid
drums::detect(mono: &[f32], sr: u32) -> Vec<DrumEvent>
chords::detect(mono: &[f32], sr: u32, beats: Option<&BeatGrid>) -> Vec<ChordSegment>
sinusoid::analyze_frame(window: &[f32], sr: u32, k: usize) -> Vec<Partial>
sinusoid::resynthesize(mono: &[f32], sr: u32, k: usize) -> Vec<f32>
sinusoid::residual_db(original: &[f32], model: &[f32]) -> f32
sinusoid::format_equation(partials: &[Partial], max_width: usize) -> String
```

Cache layout:

```text
~/.cache/musicgraph/
  models/htdemucs_6s.onnx
  projects/<key>/                  key = blake3(file bytes, range, model id)
    manifest.json                  source path, range, model, per-stage version and status
    stems/{vocals,drums,bass,guitar,piano,other}.wav     44.1 kHz stereo 16-bit
    analysis/pitch.<stem>.json  beats.json  drums.json  chords.json
```

Each pipeline stage has a version number. A stage reruns when its recorded
version differs or its output is missing.

Lane kinds:

| Stem | Song zoom | Phrase zoom | Cycle zoom |
|---|---|---|---|
| Vocals, Bass | envelope | semitone spectrogram + pitch contour | scope, harmonics, equation |
| Guitar | envelope + chord labels | same as above, with chord strip | scope, harmonics, equation |
| Drums | envelope + hit dots | kick/snare/hat grid with ms deviation | scope, spectrum, equation |
| Other, Piano | envelope | semitone spectrogram | scope, harmonics, equation |

Lanes whose level is far below the mix are hidden by default.

## 5. Runtime model

- Main thread: UI loop at about 30 fps. Polls input, reads the audio clock,
  renders.
- Audio callback thread: mixes stems. No locks, no allocation. Transport, gains,
  mute and solo are atomics. Stem audio is immutable and shared. A track's
  buffer can be swapped atomically (used by "hear the equation").
- Worker threads: background DSP (spectrogram tiles, resynthesis). Results come
  back over channels.
- Displayed time = frames played ÷ sample rate − device latency − user offset.
- When no lane is muted or replaced, the engine plays the original mix rather
  than the sum of stems.

## 6. UI

Keys: `space` play/pause · `←/→` seek (step scales with zoom) · `↑/↓` focus
lane · `m` mute · `s` solo · `h` show hidden lanes · `1/2/3` Song/Phrase/Cycle · `+/-` window size ·
`e` hear the equation · `k/K` fewer/more terms · `[`/`]` audio-video offset ·
`?` help · `q` quit.

In Song and Phrase zoom the plot is static and the cursor moves; the page flips
when the cursor reaches the edge. In Cycle zoom the plot redraws in place.

CLI: `musicgraph <file> [--from 7:42] [--to 7:52] [--stems <dir>] [--no-audio]
[--record-output <wav>]`.

`--no-audio` uses the silent backend driven by wall-clock time. With it,
`--record-output` writes everything the engine rendered to a WAV file on exit
(a "bounce"), so tests and agents can check what would have been heard.

## 7. Rules for implementation agents

1. Work on one step, on a branch named `feature/NN-slug` created from
   `develop` (in its own git worktree when other agents are active). Push that
   branch and open a pull request into `develop`. Never commit to, merge into
   or push `develop` or `main`, and never force-push; the human merges. The
   full branch model is in section 13.
2. Edit only the paths listed under "Owns" in your step. If you need something
   outside them, prefer a wrapper in your own code.
3. Contract changes: if a type or signature in section 4 must change, make the
   smallest additive change, and record it under a "Contract changes" heading
   in your step file and in section 4 of this file, in the same commit.
4. Set `Status:` at the top of your step file to `in progress`, then `done`.
   Record any decision a later agent needs under "Decisions" in that file.
5. You cannot hear, and you can only see a terminal by reading it. Test at
   every layer in section 12 that applies to your step.
6. Definition of done: the acceptance list passes; `cargo fmt --all --check`,
   `cargo clippy --workspace --all-targets -- -D warnings` and
   `cargo test --workspace` are clean; the step's "End-to-end" section is
   done; a pull request into `develop` is open with every check green; public
   items have doc comments.
7. Never commit audio files or model files. `assets/` and model caches are
   git-ignored.
8. Do not pin crate versions from memory. Add with `cargo add` and read the
   crate's current docs.
9. No `unwrap` or `expect` on I/O, device or model paths. The terminal must be
   restored on panic.

## 8. Steps, waves and parallelism

Steps in the same wave can run at the same time, one agent each. A step can
start as soon as its own dependencies are merged; waves are only a convenient
grouping.

| Wave | Step | Depends on | Notes |
|---|---|---|---|
| 0 | 01 workspace and core contracts | none | serial; unlocks everything |
| 1 | 02 decode and resample | 01 | |
| 1 | 03 playback engine | 01 | |
| 1 | 04 DSP basics | 01 | |
| 1 | 06 ONNX separation | 01 | highest risk; start first |
| 1 | 07 TUI widgets | 01 | |
| 1 | 22 end-to-end harness | 01 | numbered late; needed by 08 |
| 2 | 05 musical DSP features | 04 | |
| 2 | 08 app shell, single lane | 02, 03, 04, 07, 22 | integration point; milestone A |
| 2 | 09 project cache and pipeline | 02 | uses a fake separator until 06 lands |
| 2 | 10 pitch tracking | 04 | |
| 2 | 15 sinusoidal model and resynthesis | 04 | pure maths; step 18 wires it to the engine |
| 3 | 11 beat grid | 05 | |
| 3 | 12 drum events | 05 | |
| 3 | 13 chords | 05 | |
| 3 | 14 multi-lane stems UI | 08, 09 | integration point; milestone B |
| 4 | 16 phrase view, pitched lanes | 14, 10, 05 | |
| 4 | 17 song view, rhythm and chords | 14, 11, 12, 13 | |
| 4 | 18 cycle view and equation | 14, 15, 10 | milestone C |
| 5 | 19 polish, settings, offset | 16, 17, 18 | |
| 5 | 20 validation suite | 09–18 | fixture work can start after 09 |
| stretch | 21 guitar pan split | 14, 06 | optional |

Peak parallelism is six agents in wave 1 and five in wave 2. Steps 01, 08 and
14 are the choke points and should each have a single owner. The critical path
is 01 → 02/03/04/07/22 → 08 → 14 → 16/17/18 → 19. Separation (06) is deliberately off
the critical path: until it lands, everything is developed against `--stems`.

Why parallel work is safe: each step owns a crate or a single module file;
step 01 pre-creates every crate, module file and stub signature, so later steps
never edit the same `Cargo.toml`, `lib.rs` or `mod.rs`.

Milestones:

- A (after 08): `musicgraph song.flac` plays with a moving cursor over an envelope.
- B (after 14): stems in stacked lanes with mute and solo.
- C (after 16–18): all three zoom levels; "hear the equation" works.
- D (after 19–20): polished prototype with a validation report.

## 9. Risks and fallbacks

| Risk | Fallback |
|---|---|
| ONNX Runtime prebuilt binaries fail to link on Ubuntu 22.04 (older glibc) | use `ort`'s dynamic-loading mode with the official ONNX Runtime release library |
| 6-stem model unavailable or poor | 4-stem `htdemucs` export; the guitar lane becomes "Other" |
| CPU separation is slow on long files | it is cached; `--from/--to` limits the range; optional `cuda` feature |
| WSLg audio latency is unknown to the app | manual offset keys, persisted in config |
| No ALSA route to the WSLg PulseAudio server | check whether `cpal` offers a native PulseAudio host; otherwise ALSA-to-Pulse plugin (see section 11) |
| Memory: six stereo stems of a 9-minute song as `f32` is about 1.2 GB | acceptable for the prototype; later hold stems as 16-bit |
| Model licence wording differs between sources | fine for personal use; do not redistribute weights |

## 10. Out of scope for the prototype

Lead/rhythm guitar separation, polyphonic note transcription, per-drum audio
stems, toms and crash classification, live separation during playback, lyrics,
exporting video, terminal image protocols, Windows-native and macOS testing.

## 11. Things only the human can do

1. System packages (done):
   `sudo apt install build-essential pkg-config libasound2-dev libasound2-plugins`
2. Repository, GitHub remote and initial commit (done). Create the `develop`
   branch from `main` before the first agent starts. Keep `gh` authenticated,
   because agents push branches, open pull requests and read CI results.
3. If step 03 finds that ALSA needs routing to PulseAudio, create `~/.asoundrc`
   with `pcm.!default pulse` and `ctl.!default pulse`.
4. Test recordings in `assets/` (done; git-ignored). A multitrack with real
   stems would be a useful addition for `--stems`.
5. Review and merge each pull request into `develop`; merge the release pull
   request from `develop` into `main` (section 13).
6. Listening and visual checks at each milestone; agents cannot do these.

## 12. Testing layers

Every step is checked at each layer that applies to it. The step file says
which: its "Acceptance" list covers layers 1–2, and its "End-to-end" section
covers layers 3–4. Layer 5 applies to every step.

| # | Layer | What it proves | Tool | Runs in CI |
|---|---|---|---|---|
| 1 | Known-answer tests | the maths is right | `cargo test` with `mg-core::testsignal` | yes |
| 2 | In-process UI and audio tests | views and mixer behave, without a terminal or device | ratatui `TestBackend` snapshots; silent audio backend | yes |
| 3 | Harness tests | the real binary works in a real pseudo-terminal: keys in, screen out, bounced audio out | `mg-e2e` (step 22), one file per step: `crates/musicgraph/tests/e2e_NN_<slug>.rs` | yes |
| 4 | Agent's own run | the agent has actually looked at the running program, including with a real recording | tmux, as described in `CLAUDE.md` | no |
| 5 | Continuous integration | the branch builds, lints and passes on a clean machine, and follows the branch rules | GitHub Actions, `.github/workflows/ci.yml` | — |

Rules for layer 3:

- Generate inputs in the test (short synthetic WAVs or stem folders). Never
  read from `assets/`; it does not exist in CI.
- Use the harness's isolated cache and config directories.
- Wait for text or a condition; do not sleep. Assert on stable text and cells,
  not on whole screens that contain a running clock.
- Check audio through `--no-audio --record-output` and the harness's audio
  assertions.
- Each step adds its own test file and does not edit another step's.

Rules for layer 5:

- `ci.yml` is created by step 01 and should not need editing by other steps.
  It runs on every pull request into `develop` or `main` and on every push to
  those two branches: system packages, format, lint, `cargo test --workspace`,
  and a release build that is packaged the same way a release is.
- It also enforces the branch rules of section 13: a pull request into
  `develop` must come from `feature/*` or `bugfix/*`; a pull request into
  `main` must come from `develop` and must raise the version.
- Tests that need the model, the network, a sound device or a real recording
  are `#[ignore]`. Step 06 adds a separate workflow for the model tests.
- CI has no sound device and no GPU.

Layer 4 is not a formality. If the screen looks wrong in tmux, the step is not
done, even when every test passes; add a layer 2 or 3 test that would have
caught it.

## 13. Branches, environments and releases

### Environments

| Branch | Environment | Contents | How changes arrive |
|---|---|---|---|
| `main` | production | tested, verified increments only; every commit on it is a release | pull request from `develop`, merged by the human with a merge commit |
| `develop` | staging | finished steps and fixes, integrated and checked together | pull requests from `feature/*` and `bugfix/*`, merged by the human |
| `feature/NN-slug` | work in progress | one plan step | branched from `develop` by an agent |
| `bugfix/slug` | work in progress | one fix with a regression test | branched from `develop` by an agent |

```text
feature/NN-slug ─┐
                 ├─ pull request ─► develop ─ "Release vX.Y.Z" pull request ─► main ─► tag vX.Y.Z + GitHub Release
bugfix/slug ─────┘
```

- A step is "done" for dependency purposes when it is merged into `develop`.
- Agents open pull requests and never merge them.
- Version bumps for a release use a branch named `feature/release-vX.Y.Z`.
- Every push to `develop` produces a staging build: the packaged binary is
  attached to that CI run as an artifact named `musicgraph-staging`.

### Pull requests

- Into `develop`: title `Step NN: <title>` with label `enhancement`, or
  `Fix: <what was wrong>` with label `bug`. Titles become the release notes.
- Into `main`: title `Release vX.Y.Z`, from `develop` only.
- Recommended merge methods: squash for pull requests into `develop`; a merge
  commit for the release pull request into `main`. Squashing a release would
  make `main` and `develop` diverge.

### Releases

Versioning is semantic, and stays below 1.0 for the prototype. The version is
set once, in `[workspace.package]` in the root `Cargo.toml`, and inherited by
every crate. It starts at `0.0.0`, which is never released.

| Version | Milestone | Steps that must be on `develop` |
|---|---|---|
| v0.1.0 | A: a file plays with a moving cursor | 01–04, 07, 08, 22 |
| v0.2.0 | B: stems in lanes with mute and solo | plus 05, 06, 09, 14 |
| v0.3.0 | C: three zoom levels, "hear the equation" | plus 10–13, 15–18 |
| v0.4.0 | D: polished prototype with validation report | plus 19, 20 |
| v0.5.0 | stretch: guitar pan split | plus 21 |
| v0.x.Z | fixes only | any `bugfix/*` merged since the last release |

How a release happens:

1. `develop` is verified: CI green, the milestone's steps done, the human's
   listening and visual checks passed on the staging build.
2. A version pull request (`feature/release-vX.Y.Z`) raises the workspace
   version on `develop`.
3. A pull request from `develop` into `main`, titled `Release vX.Y.Z`, lists
   what is included and the evidence. CI checks that it comes from `develop`,
   that the version is higher than on `main`, and that the tag does not exist.
4. The human merges it. The release workflow then runs on `main`: full checks,
   release build, packaging, tag `vX.Y.Z`, and a GitHub Release with notes
   generated from the merged pull request titles, grouped into "New" and
   "Fixes".

Release contents: `musicgraph-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz` holding
the binary, the README, the licence file if one exists, and any runtime
library the binary needs to load (step 06 decides whether ONNX Runtime is
linked in or shipped alongside), plus a SHA-256 file. The separation model is
never bundled; the program downloads it on first use.

Nobody creates tags or releases by hand. If a release is broken, fix it with a
`bugfix/*` branch and release the next patch version.

## 14. References

- 6-stem ONNX export: https://huggingface.co/StemSplitio/htdemucs-6s-onnx
- Demucs on ONNX Runtime, includes a Rust implementation: https://github.com/HRSadeghi/demucs-onnx
- Rust 4-stem pipeline: https://github.com/Valkyra-Labs/charon-audio
- Rust stem splitter: https://crates.io/crates/stem-splitter-core
- pYIN crates: https://docs.rs/crate/pyin/latest , https://docs.rs/pyin-rs
- Per-frame pitch estimators: https://docs.rs/pitch-detection
- `ort` (ONNX Runtime bindings): https://docs.rs/crate/ort
- Ratatui: https://ratatui.rs/
