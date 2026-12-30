# musicgraph — master plan

A terminal "microscope for songs", written entirely in Rust. This file is the
shared contract. Every implementation agent reads it before starting a step in
`plans/steps/`.

## 1. Product

Open an audio file. The app separates it into instrument stems once, caches the
result, then shows one lane per instrument, in sync with playback. Lanes can be
muted and soloed. A zoom key moves between three scales, each with its own
maths. A song opens in Phrase zoom, which scrolls with the music:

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
   timer. Section 5 says how it is smoothed between two readings of that clock.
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

Added by step 01: `SeparateError` is a non-exhaustive enum with `ModelMissing { path }`,
`Model(String)`, `InvalidInput(String)` and `Inference(String)`; `AudioBuffer::new`;
`StemId::name` and `Display`, giving the lower-case name used in cache files;
`Default` for `PitchTrack` and `BeatGrid`.

Added by step 14, for bars that show average loudness (nothing existing
changed):

```rust
// mg-dsp: RMS per column, over the same columns as `query`; `EnvelopePyramid` also keeps the energy of each block
// With several channels, the energy is the mean over all samples of all channels, never that of a mono mix.
EnvelopePyramid::query_rms(&self, t0: Seconds, t1: Seconds, columns: usize) -> Vec<f32>
EnvelopePyramid::query_rms_into(&self, t0: Seconds, t1: Seconds, columns: usize, out: &mut Vec<f32>)
// mg-tui: a solid body of this height in front of the peaks, which are then drawn fainter
EnvelopeWidget::body(self, rms: &[f32]) -> Self
```

Added by step 10:

```rust
// mg-analysis: hop 512, and a window of 2048, or 4096 when fmin is below 60 Hz
PitchConfig::for_range(fmin: f32, fmax: f32) -> PitchConfig   // const
```

Added by step 12:

```rust
// mg-analysis: `detect` with other thresholds than `DrumConfig::default()`
drums::detect_with(mono: &[f32], sr: u32, cfg: &DrumConfig) -> Vec<DrumEvent>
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

Added by step 15 (nothing existing changed):

```rust
sinusoid::frame_residual_db(window: &[f32], sr: u32, k: usize) -> f32
sinusoid::harmonic_amplitudes(window: &[f32], sr: u32, f0: f32, n: usize) -> Vec<f32>
```

Cache layout:

```text
~/.cache/musicgraph/
  models/htdemucs_6s.onnx
  runtime/onnxruntime-<version>/   the ONNX Runtime library and its licence texts (added by step 06)
  projects/<key>/                  key = blake3(file bytes, range, model id)
    manifest.json                  source path, range, model, per-stage version and status
    stems/{vocals,drums,bass,guitar,piano,other}.wav     44.1 kHz stereo 32-bit float
    analysis/pitch.<stem>.json  beats.json  drums.json  chords.json
```

Each pipeline stage has a version number. A stage reruns when its recorded
version differs or its output is missing.

Changed after step 09, approved by the user: the stems were 16-bit files, which
clipped a stem louder than full scale. Samples outside -1 to 1 are now kept.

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
  back over channels. A tile covers a fixed stretch of the song, not the current
  window, so that scrolling reuses it.
- Displayed time = frames played ÷ sample rate − device latency − user offset.
  A sound device updates it only once per block (2048 frames, 46 ms), so
  step 14 smooths what is shown in between: it runs on evenly, is pulled gently
  towards the audio clock, never runs backwards while playing and is never more
  than one block away from the clock.
- When no lane is muted or replaced, the engine plays the original mix rather
  than the sum of stems.

## 6. UI

Keys: `space` play/pause · `←/→` seek (step scales with zoom) · `↑/↓` focus
lane · `m` mute · `s` solo · `h` show hidden lanes · `1/2/3` Song/Phrase/Cycle · `+/-` window size ·
`e` hear the equation · `k/K` fewer/more terms · `[`/`]` audio-video offset ·
`?` help · `q` quit.

How each zoom level follows playback:

- Song: the whole range as a still picture; the cursor moves over it.
- Phrase: the sound scrolls from right to left past a cursor that stays in
  place, one third of the way from the left edge. The window is 6 s at first;
  `+/-` step through 2, 3, 4, 6, 10, 15 and 20 s.
- Cycle: the plot redraws in place.

A song opens in Phrase zoom, because Song zoom moves only one column every
second or two and cannot show single beats.

Rules for scrolling:

- It has no special cases. The window always reaches from a third of its length
  before the position to two thirds after it, also at the start and the end of
  the song and when the song is shorter than the window. Columns outside the
  song stay empty, without the line that stands for silence.
- The picture moves by whole columns, and all lanes, rulers and overlays move
  together. What a column shows depends only on the sound in it, so nothing
  changes shape while it moves.
- A seek redraws the picture at the new position at once. A new window length
  stretches it about the cursor.
- Pausing stops the picture at once without a sound device. With one, sound that
  was already sent is still heard, so the picture runs on for the device latency
  (about 110 ms on WSLg, 3 columns at 160×45; sometimes more) and then stands
  still.

Above the lanes, at every zoom level, a one-row strip shows the loudness of the
whole song with the current position and the visible window.

Envelope bars show average loudness (RMS) as a solid body, with the peaks
fainter behind it.

CLI: `musicgraph <file> [--from 7:42] [--to 7:52] [--stems <dir>] [--no-audio]
[--record-output <wav>]`.

`--no-audio` uses the silent backend driven by wall-clock time. With it,
`--record-output` writes everything the engine rendered to a WAV file on exit
(a "bounce"), so tests and agents can check what would have been heard.

## 7. Rules for implementation agents

1. Work on one step, on a branch named `feature/NN-slug` created from
   `develop` (in its own git worktree when other agents are active). Push that
   branch and open a pull request into `develop`. When the merge gate in
   section 13 is satisfied, merge it yourself with `scripts/merge-pr.sh`.
   Never push directly to `develop` or `main`, never force-push, and never
   merge anything into `main`; only the human does that.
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
   `cargo test --workspace` are clean; the step's "End-to-end" section and its
   row in the section 12 table are done; public items have doc comments; the
   pull request passed the merge gate, is merged into `develop`, and the CI
   run on `develop` after the merge is green.
7. Never commit audio files or model files. `assets/` and model caches are
   git-ignored.
8. Do not pin crate versions from memory. Add with `cargo add` and read the
   crate's current docs.
9. No `unwrap` or `expect` on I/O, device or model paths. The terminal must be
   restored on panic.
10. No AI attribution anywhere on GitHub. Commit messages, pull request titles
    and bodies, review comments, issues, release notes, branch names and code
    comments must not name an AI tool or model, and must not carry
    `Co-Authored-By` trailers, "Generated with" footers or similar. Write
    them as the repository owner would. This overrides any default of the
    tool you are running in.
11. Disk is a shared resource. Build output is several gigabytes per checkout
    and is never cleaned automatically. Follow the "Disk space" section of
    `CLAUDE.md`: one checkout per agent, no shared target folder, coverage and
    mutation testing in CI only, `cargo clean` after your merge, and
    `scripts/disk.sh` before you report.

## 8. Steps, waves and parallelism

Steps in the same wave can run at the same time, one agent each. A step can
start as soon as its own dependencies are merged; waves are only a convenient
grouping.

| Wave | Step | Depends on | Notes |
|---|---|---|---|
| 0 | 01 workspace and core contracts | none | serial; merged by the human |
| 0 | 23 quality gates and release automation | 01 | serial; numbered late; merged by the human; everything after it merges through its gate |
| 1 | 02 decode and resample | 01, 23 | |
| 1 | 03 playback engine | 01, 23 | |
| 1 | 04 DSP basics | 01, 23 | |
| 1 | 06 ONNX separation | 01, 23 | highest risk; start first |
| 1 | 07 TUI widgets | 01, 23 | |
| 1 | 22 end-to-end harness | 01, 23 | numbered late; needed by 08 |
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

Peak parallelism is six agents in wave 1 and five in wave 2. Steps 01, 23, 08
and 14 are the choke points and should each have a single owner. The critical
path is 01 → 23 → 02/03/04/07/22 → 08 → 14 → 16/17/18 → 19. Separation (06) is deliberately off
the critical path: until it lands, everything is developed against `--stems`.

Why parallel work is safe: each step owns a crate or a single module file;
step 01 pre-creates every crate, module file and stub signature, so later steps
never edit the same `Cargo.toml`, `lib.rs` or `mod.rs`.

Milestones:

- A (after 08): `musicgraph song.flac` plays with a moving cursor over an envelope.
- B (after 14): stems in stacked lanes that scroll with the music, with mute and solo.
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
| Memory: six stereo stems of a 9-minute song as `f32` is about 1.2 GB | acceptable for the prototype; later hold stems as 16-bit, scaled so that peaks above 1.0 are not clipped |
| Model licence wording differs between sources | fine for personal use; do not redistribute weights |

## 10. Out of scope for the prototype

Lead/rhythm guitar separation, polyphonic note transcription, per-drum audio
stems, toms and crash classification, live separation during playback, lyrics,
exporting video, terminal image protocols, Windows-native and macOS testing.

## 11. Things only the human can do

1. System packages (done):
   `sudo apt install build-essential pkg-config libasound2-dev libasound2-plugins`
2. Repository, GitHub remote, `main` and `develop` (done). Keep `gh`
   authenticated, because agents push branches, open and merge pull requests
   into `develop`, and read CI results.
3. If step 03 finds that ALSA needs routing to PulseAudio, create `~/.asoundrc`
   with `pcm.!default pulse` and `ctl.!default pulse`.
4. Test recordings in `assets/` (done; git-ignored). A multitrack with real
   stems would be a useful addition for `--stems`.
5. Merge the pull requests of steps 01 and 23 into `develop` (the gate does
   not exist yet for those two). After that, agents merge into `develop`
   themselves.
6. At each milestone: review the `Release vX.Y.Z` pull request into `main`,
   do the listening and visual checks it lists, and merge it. This is the
   only regular review the human does.
7. Decide when an agent stops and asks (section 13, "When an agent must stop").

## 12. Testing layers

Agents merge into `develop` without a human, so the checks have to carry the
weight. No set of tests proves there are no bugs. The aim is that a wrong
change must get past several independent kinds of check, and that whatever
only a person can judge is collected for the milestone review.

Every step is checked at each layer that applies to it. The step file's
"Acceptance" list covers layers 1–2 and its "End-to-end" section covers layers
3–4. The table further down lists the extra tests each step owes at layers 1,
3 and 6. Layers 5, 7 and 8 apply to every pull request.

| # | Layer | What it proves | Tool | Where it runs |
|---|---|---|---|---|
| 1 | Known-answer and property tests | the maths is right, for chosen inputs and for random ones | `cargo test` with `mg-core::testsignal`; `proptest` | CI |
| 2 | In-process UI and audio tests | views and mixer behave, without a terminal or device | ratatui `TestBackend` snapshots; silent audio backend | CI |
| 3 | Harness tests | the real binary works in a real pseudo-terminal: keys in, screen out, bounced audio out; it survives random input | `mg-e2e` (step 22), one file per step: `crates/musicgraph/tests/e2e_NN_<slug>.rs` | CI |
| 4 | Agent's own run | the agent has actually looked at the running program, including with a real recording | tmux, as described in `CLAUDE.md` | agent's machine |
| 5 | Continuous integration | a clean machine builds, lints and passes; branch rules hold; snapshots are committed | GitHub Actions `checks`, `branch-policy`, `snapshots`, `package` | CI |
| 6 | Real-recording invariants | on real music the output is sane: finite, in range, deterministic, self-consistent | `#[ignore]` tests named `real_*`, run by `scripts/test-real.sh` | agent's machine |
| 7 | Test-quality checks | the tests would notice if the code were wrong | coverage threshold; mutation testing on changed lines | CI `coverage`, `mutants` |
| 8 | Independent review | a second agent that did not write the code could not break it | fresh reviewer agent, protocol in `CLAUDE.md` | before merge |
| 9 | Milestone verification | everything together, slow suites included, before a release is proposed | `scripts/verify-milestone.sh` | agent's machine |
| 10 | Human review | it sounds right and looks right on the real device and terminal | the release pull request's checklist | at each milestone |

Rules for layer 3:

- Generate inputs in the test (short synthetic WAVs or stem folders). Never
  read from `assets/`; it does not exist in CI.
- Use the harness's isolated cache and config directories.
- From step 14 on, open songs with `--stems`. A plain song needs the separation
  model, which CI does not have.
- Wait for text or a condition; do not sleep. Assert on stable text and cells,
  not on whole screens that contain a running clock.
- Check audio through `--no-audio --record-output` and the harness's audio
  assertions.
- Each step adds its own test file and does not edit another step's, unless
  its "Owns" names it.

Rules for layer 5:

- `ci.yml` is created by step 01 and completed by step 23; other steps should
  not need to edit it. It runs on every pull request into `develop` or `main`
  and on every push to those two branches.
- It also runs on pull requests into, and pushes to, `release/*` branches.
- It enforces the branch rules of section 13: which source branches may open
  a pull request into `develop`, a release branch or `main`, and that a pull
  request into `main` raises the version.
- A single job named `gate` passes only when every other job passed. Branch
  protection requires `gate` on `develop` and `main`.
- Tests that need the model, the network, a sound device or a real recording
  are `#[ignore]`. Step 06 adds a separate workflow for the model tests.
- CI has no sound device and no GPU.

Layer 4 is not a formality. If the screen looks wrong in tmux, the step is not
done, even when every test passes; add a layer 2 or 3 test that would have
caught it.

Rules for layer 6 (real recordings):

- These tests cannot know the right answer, so they assert what must be true
  of any music: no NaN or infinity; values inside their configured range;
  times sorted and inside the file; the same input twice gives identical
  output; processing a range in one piece or in chunks gives the same result.
- They read recordings through `mg_core::testing::real_recordings()` and are
  skipped in CI, where there are none. `scripts/test-real.sh` fails if it
  finds no recordings, so it cannot pass by testing nothing.
- An agent must run `scripts/test-real.sh` before merging any step that has a
  layer 6 entry in the table below.

Rules for layer 7 (test quality):

- Coverage below the threshold fails the pull request. Do not add tests that
  execute code without asserting anything to raise the number; the reviewer
  looks for exactly that.
- A surviving mutant means a line could be wrong without any test noticing.
  Kill it with a test. Excluding it needs a written reason in the exclusions
  file.

Rules for every layer:

- Every bug found, by anyone, first becomes a failing test at the lowest
  layer that can show it, and only then is fixed.
- Never weaken a threshold, delete an assertion, or mark a test `#[ignore]`
  to get a pull request through. If a threshold is wrong, that is a question
  for the human.
- No test may depend on timing beyond a generous timeout, on the network, or
  on the order tests run in.

Extra tests each step owes, beyond its own acceptance list:

| Step | Property tests (layer 1) | Harness (layer 3) | Real recordings (layer 6) |
|---|---|---|---|
| 02 decode | arbitrary bytes never panic the decoder; resampled length matches the rate ratio | — | each recording decodes; duration plausible; not silent; no NaN; two decodes identical |
| 03 playback | any sequence of play, pause, seek, mute, solo keeps the position inside the file and the output finite; mixing is linear; the audio callback does not allocate (assert it) | — | — |
| 04 DSP basics | inverse STFT undoes STFT for random signals; energy is preserved (Parseval); envelope queries equal brute force | — | envelope of each recording is finite and non-flat |
| 05 musical DSP | chroma frames are normalised; onset envelope is non-negative | — | no NaN; onset envelope has peaks |
| 06 separation | — | — | stems are finite and aligned; their sum is close to the mix (report the level of the difference); two runs identical |
| 07 widgets | any `Rect`, including empty, and any data, including NaN, never panics; text never exceeds its width | — | — |
| 08 app shell | random key sequences never panic `App::update` | random keys for 20 s: no crash, no panic text, `q` still exits 0; runs at 100×30 and 200×60 | — |
| 09 pipeline | arbitrary bytes as manifest or analysis file never panic the loader | — | full pipeline on a 20 s range twice gives byte-identical analysis files |
| 10 pitch | output length matches the hop; f0 is zero or inside the configured range; confidence in 0..1 | — | same as left on real stems; chunked equals unchunked |
| 11 beats | beats strictly increasing and inside the file | — | tempo between 60 and 200; two overlapping ranges agree within 2 % or a factor of two |
| 12 drums | events sorted and inside the file; strength and confidence in 0..1 | — | event rate between 0.5 and 25 per second on the drums stem |
| 13 chords | segments contiguous, non-overlapping, covering the range | — | same as left on real stems |
| 14 lanes UI | random key sequences never panic with 0 to 6 lanes; for any position, window length and width the cursor keeps its column, and one column further on the lanes show the same, moved by one column; RMS queries equal brute force and never exceed the peaks; for any series of clock readings the smoothed position never runs backwards while playing and stays within one block of the clock | random keys for 20 s with stems loaded; both terminal sizes | open each recording through the full pipeline without error; from its middle, the Phrase view changes at least 10 times in a second of playback |
| 15 equation | residual never increases with K, exactly for one window and within 0.5 % of the signal's energy for the rebuilt sound (approved by the user on 2026-12-30); output length equals input; no NaN for any input including silence | — | residual at K = 64 is better than at K = 1 on every stem |
| 16, 17, 18 views | render never panics for any cursor, window or missing analysis; at Phrase zoom, one column further on the plot is the same, moved by one column, apart from fixed labels | random keys for 20 s in that zoom level; both terminal sizes | view renders at ten random positions of each recording |
| 19 polish | arbitrary config file contents never panic | random keys with help and progress screens involved | — |
| 22 harness | — | its own fixture tests | — |

## 13. Branches, environments and releases

### Environments

| Branch | Environment | Contents | How changes arrive |
|---|---|---|---|
| `main` | production | tested, verified increments only; every commit on it is a release | pull request from a `release/*` branch, merged by the human with a merge commit |
| `release/vX.Y.Z` | release candidate | `develop` frozen at a verified milestone; afterwards only fixes for that release | cut from `develop` by an agent; then `bugfix/*` pull requests through the merge gate |
| `develop` | staging | finished steps and fixes, integrated and checked together; never frozen | pull requests from `feature/*` and `bugfix/*`, and fixes merged back from a release branch, merged by agents once the merge gate passes |
| `feature/NN-slug` | work in progress | one plan step | branched from `develop` by an agent |
| `bugfix/slug` | work in progress | one fix with a regression test | branched from `develop`, or from a release branch for a fix to that release |

```text
feature/NN-slug ─┐
                 ├─ pull request ─► develop ──cut──► release/vX.Y.Z ─ "Release vX.Y.Z" pull request ─► main ─► tag vX.Y.Z + GitHub Release
bugfix/slug ─────┘                     ▲                  │
                                       └── release fixes merged back ──┘
```

- A step is "done" for dependency purposes when it is merged into `develop`.
- Agents merge their own pull requests into `develop` once the merge gate
  below passes. Nobody but the human merges into `main`.
- The release branch exists so that `develop` never waits for the human. Once
  it is cut, the next milestone's steps carry on at full speed.
- Only one release is pending at a time. If the next milestone completes
  while a release pull request is still open, no second release branch is
  cut; the agent says so and the release follows once the first is merged.
- Allowed pull requests, enforced by CI: into `develop` from `feature/*`,
  `bugfix/*` or `release/*`; into `release/*` from `bugfix/*`; into `main`
  from `release/*`. Everything else fails `branch-policy`.
- Version bumps for a release use a branch named `feature/release-vX.Y.Z`.
- Every push to `develop` produces a staging build: the packaged binary is
  attached to that CI run as an artifact named `musicgraph-staging`.

### Pull requests

- Into `develop`: title `Step NN: <title>` with label `enhancement`, or
  `Fix: <what was wrong>` with label `bug`. Titles become the release notes.
- Into `main`: title `Release vX.Y.Z`, from `release/vX.Y.Z` only.
- Into a release branch: `Fix: <what was wrong>` with label `bug`.
- From a release branch back into `develop`: `Merge release vX.Y.Z fixes back`.
- Merge methods: squash for `feature/*` and `bugfix/*` pull requests; a merge
  commit for anything whose source is a release branch (into `main` or back
  into `develop`). Squashing those would make the branches diverge.
- No pull request, commit, comment or release note carries any AI attribution
  (rule 10 in section 7).

### The merge gate into `develop`

The same gate applies to a fix going into a release branch.

An agent merges its own pull request, with `scripts/merge-pr.sh`, only when
all of these hold. The script checks the ones a script can check.

1. Every acceptance item passes, and the step's "End-to-end" section and its
   row in the section 12 table are done.
2. The `gate` check is green on the latest commit.
3. The branch contains the current tip of `develop` (merge `develop` into the
   branch; never rebase or force-push). If that brought in changes, the checks
   ran again and are green. Fixes merged back from a release branch are
   exempt: that branch must not take in `develop`.
4. An independent review passed after the latest commit: a fresh agent that
   did not write the code, following the protocol in `CLAUDE.md`, posted
   `Independent review: pass` on the pull request.
5. Nothing in "When an agent must stop" applies.

After merging, the agent waits for the CI run on `develop`. If it is red, that
agent fixes it at once through a `bugfix/*` branch and the same gate; `develop`
must not stay red, and nothing else should be merged on top of a red `develop`.

### When an agent must stop and ask the human

- An acceptance item or a threshold cannot be met.
- A shared contract (section 4) needs a change that is not purely additive.
- The reviewer and the author cannot agree.
- A system package, credential or repository setting is needed.
- Steps 01 and 23, whose pull requests the human merges.
- Anything that would touch `main`, a tag or a release.

### Checks that need a person

Step files mark some checks "For the milestone review". They do not block
merging into `develop`. The agent copies them into its pull request under a
heading with that name, and the agent preparing a release gathers them all
into the release pull request's checklist.

### Releases

Versioning is semantic, and stays below 1.0 for the prototype. The version is
set once, in `[workspace.package]` in the root `Cargo.toml`, and inherited by
every crate. It starts at `0.0.0`, which is never released.

| Version | Milestone | Steps that must be on `develop` |
|---|---|---|
| v0.1.0 | A: a file plays with a moving cursor | 01–04, 07, 08, 22, 23 |
| v0.2.0 | B: stems in scrolling lanes with mute and solo | plus 05, 06, 09, 14 |
| v0.3.0 | C: three zoom levels, "hear the equation" | plus 10–13, 15–18 |
| v0.4.0 | D: polished prototype with validation report | plus 19, 20 |
| v0.5.0 | stretch: guitar pan split | plus 21 |
| v0.x.Z | fixes only | any `bugfix/*` merged since the last release |

How a release happens:

1. The agent that merges the last step of a milestone notices, from
   `plans/status.sh`, that the milestone is complete and that no release pull
   request is open for it. That agent prepares the release.
2. It runs `scripts/verify-milestone.sh` on `develop`. Any failure becomes a
   `bugfix/*` branch first; the release waits.
3. A version pull request (`feature/release-vX.Y.Z`) raises the workspace
   version on `develop`, through the normal merge gate.
4. The agent cuts `release/vX.Y.Z` from that verified commit of `develop` and
   pushes it. From this moment `develop` is free to move on.
5. A pull request from `release/vX.Y.Z` into `main`, titled `Release vX.Y.Z`,
   lists what is included, the verification table, and the checklist of
   things only a person can judge. CI checks that it comes from a release
   branch, that the version is higher than on `main`, and that the tag does
   not exist. The agent then tells the human it is ready. This is the
   notification.
6. The human does the checklist, on the build attached to the release pull
   request's CI run, whenever they get to it. Problems go back as `Fix: …`
   requests. Each fix is made on a `bugfix/*` branch cut from the release
   branch, merged into the release branch through the gate, and merged back
   into `develop` straight away, so no fix lives only on the release branch.
7. The human merges it. The release workflow then runs on `main`: full checks,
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
