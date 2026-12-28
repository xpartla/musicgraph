# Step 01 — Workspace and core contracts

Status: done
Wave: 0 · Depends on: none · Parallel with: nothing (everything waits on this)
Owns: repository root, `.github/workflows/ci.yml`, `scripts/check-branch-policy.sh`, every crate's `Cargo.toml` and `lib.rs`, all of `crates/mg-core/`

## Goal

Create the repository skeleton, freeze the shared contracts, and put the basic
CI gate in place, so that every later step can work in its own files and be
checked automatically. Step 23 follows immediately and adds the stricter
quality gates and the release tooling.

## Tasks

1. The repository already exists, with a GitHub remote and the branches `main`
   and `develop`, holding `CLAUDE.md`, `plans/` and `.gitignore`. Do not run
   `git init` and do not rewrite those files; extend `.gitignore` only if
   something is missing. Work on the branch
   `feature/01-workspace-and-core-contracts`, created from `develop`, and open
   a pull request into `develop` like every other step.
2. Cargo workspace with every crate from PLAN.md section 3 except `mg-testkit`
   (step 20 creates that one). Shared lint and edition settings in the
   workspace manifest. Workspace version in `[workspace.package]`, inherited
   by every crate, starting at `0.0.0`. `#![forbid(unsafe_code)]` in every
   crate; a later step that truly needs `unsafe` relaxes it for one module and
   says why.
   Build profiles chosen to keep `target/` small, since it is never cleaned
   automatically and every checkout has its own: line-tables-only debug
   information for workspace crates, none for dependencies, in the `dev` and
   `test` profiles; no debug information and stripped symbols in `release`.
   Measure `target/` after a full debug build plus test build plus release
   build and record the size in "Decisions"; it must be under the 6 GB
   per-checkout budget that `scripts/disk.sh` enforces.
3. `mg-core`: implement every type and trait in PLAN.md section 4, with `serde`
   derives, doc comments and the `AudioBuffer` helpers. Add music helpers:
   `hz_to_midi`, `midi_to_hz`, `midi_to_name`, `cents_between`.
4. `mg-core::testsignal`: deterministic generators used by all tests:
   sine, harmonic tone (with optional vibrato and glide), linear chirp, white
   noise (seeded), click track at a given BPM, and three drum-like sounds
   (kick: decaying low sine sweep; snare: noise burst plus 200 Hz tone;
   hat: short high-passed noise). Each returns mono `Vec<f32>` at 44.1 kHz.
5. `mg-core::testing::real_recordings() -> Vec<PathBuf>`: the audio files in
   the directory named by `MUSICGRAPH_ASSETS`, or an empty list when the
   variable is unset or the directory is missing. Real-recording tests in
   every crate use it (PLAN.md section 12, layer 6).
6. Pre-create every module file that later steps fill in, with the stub
   signatures from PLAN.md section 4 returning empty results:
   - `mg-analysis`: `pitch.rs`, `beat.rs`, `drums.rs`, `chords.rs`, `sinusoid.rs`
   - `mg-dsp`: `stft.rs`, `peaks.rs`, `envelope.rs`, `filters.rs`, `semitone.rs`, `chroma.rs`, `onset.rs`
   - `mg-io`: `decode.rs`, `resample.rs`, `wav.rs`
   - `mg-playback`: `backend.rs`, `engine.rs`
   - `mg-tui`: one file per widget named in step 07
   - `musicgraph`: `main.rs`, `app.rs`, `views/{mod,song,phrase_pitched,phrase_drums,cycle,overlays}.rs`,
     an empty `tests/` directory, and `mg-e2e` declared as a dev-dependency
   - `mg-e2e`: `lib.rs` only (step 22 fills it in)
   Declare each crate's expected dependencies now, including `proptest` and
   the snapshot-testing crate as dev-dependencies, so later steps rarely edit
   a `Cargo.toml`.
7. A `justfile` or `Makefile` with `check` (fmt, clippy, test).
8. Short root `README.md`: what the project is, how to build, pointer to `plans/`.
9. Basic continuous integration: `.github/workflows/ci.yml`.
   - Triggers: pull requests into `develop`, `release/**` or `main`; pushes to
     those branches; manual dispatch.
   - Runner: Ubuntu 22.04, to match the development machine.
   - Job `checks`: check out; install `libasound2-dev` and `pkg-config`;
     stable Rust with rustfmt and clippy; a cargo build cache; then
     `cargo fmt --all --check`,
     `cargo clippy --workspace --all-targets -- -D warnings`,
     `cargo test --workspace`.
   - Job `branch-policy` (pull requests only), calling
     `scripts/check-branch-policy.sh`: into `develop` the source branch must
     match `feature/*`, `bugfix/*` or `release/*`; into `release/*` it must
     match `bugfix/*`; into `main` it must match `release/*`. Fail with a
     message that states the rule.
   - `scripts/disk.sh` and `scripts/worktree.sh` already exist. Do not rewrite
     them; adjust `disk.sh` only if your measured sizes show the budgets are
     wrong, and say so.
   - Cancel superseded runs on the same branch; time limit 30 minutes.
   - Look up the current versions of the actions you use; do not write them
     from memory.
   - Ignored tests are not run here (model, network, sound device, real
     recordings).

## Acceptance

- `cargo build --workspace` and `cargo test --workspace` pass on a clean clone.
- `cargo clippy --workspace --all-targets -- -D warnings` is clean.
- The CI workflow runs on your pull request into `develop` and both jobs are
  green; record the run link in "Decisions".
- `scripts/check-branch-policy.sh` has tests for: `feature/x`, `bugfix/x` and
  `release/v0.1.0` into `develop` pass; `step/x` into `develop` fails;
  `bugfix/x` into `release/v0.1.0` passes; `feature/x` into `release/v0.1.0`
  fails; `release/v0.1.0` into `main` passes; `develop` into `main` fails;
  `feature/x` into `main` fails.
- `scripts/disk.sh` exits 0 after a full build of the workspace.
- No commit, pull request text or code comment in this step carries any AI
  attribution (PLAN.md section 7, rule 10).
- Round-trip `serde_json` test for every analysis type.
- Property test: `midi_to_hz` and `hz_to_midi` are inverses over the audible
  range; `AudioBuffer::slice` never returns more frames than requested.
- Test-signal tests: a 440 Hz sine has the expected zero-crossing count; the
  click track has clicks at exactly 60/BPM spacing; seeded noise is reproducible.
- `hz_to_midi(440.0) == 69.0`; `midi_to_name(40) == "E2"`.
- `real_recordings()` returns an empty list when the variable is unset, and
  the two recordings when it points at the assets folder.
- `plans/status.sh` still runs and reports correctly.

## Notes

- Do not implement real functionality in other crates; stubs only.
- If a crate cannot build yet because of system libraries (for example ALSA
  headers for `cpal`), put that dependency behind a default-on feature and say
  so in "Decisions" below.
- This step and step 23 are merged before the full gate exists, so they are
  the two exceptions to automatic merging: open the pull request, get checks
  green, and ask the user to merge.

## Decisions

- **Contract details PLAN.md left open.** `SeparateError` is
  `#[non_exhaustive]` with `ModelMissing { path }`, `Model`, `InvalidInput` and
  `Inference`. `PitchConfig` lives in `mg_analysis::pitch`, has the four fields
  of step 10 and no default; callers choose the range per stem.
- **Music helpers** work on `f32`. `hz_to_midi` and `cents_between` return NaN
  for a frequency that is not positive, so unvoiced frames become gaps in
  `LineWidget`. `midi_to_name` takes an `i32`; round first.
- **`AudioBuffer::slice`** rounds both ends to the nearest frame, so adjacent
  slices join exactly.
- **JSON.** `serde_json` has its `float_roundtrip` feature on; without it a
  parsed `f64` can differ in the last bit. NaN and infinity become `null` in
  JSON and do not load back, so analyses must not produce them.
- **ONNX Runtime linking: the known hazard is real.** The prebuilt static
  library that `ort` 2.0.0-rc.15 downloads does not link on Ubuntu 22.04
  (undefined `__isoc23_strtoll` and others). The error only appears once `ort`
  is called, so stubs would have hidden it. `mg-separate` therefore declares
  `ort` with `load-dynamic` and without `download-binaries`. A small probe
  linked and reported a missing library as an ordinary error. Loading a real
  library is untested. Step 06 has to supply `libonnxruntime.so` matching
  `api-31` (ONNX Runtime 1.31), or lower that feature.
- **`cpal`** builds with the ALSA headers present, so no optional feature was
  needed. Its `pulseaudio` feature is on, giving step 03 a native PulseAudio
  host to try first. No device has been opened yet.
- **Extra module files.** `musicgraph` also has `cli`, `terminal`, `lanes`,
  `resynth`, `config` and `help`, because steps 08, 14, 18 and 19 own those
  files but not all of them own `main.rs`. `mg-tui` also has `axis`, `theme`
  and `marker`. `mg-analysis::pansplit` is left to step 21, which will need one
  line in `lib.rs`.
- **Lints.** `missing_docs`, `clippy::unwrap_used` and `clippy::expect_used` are
  on for the workspace, so CI rejects them. `clippy.toml` allows unwrapping
  inside tests. Helper functions in a `tests/*.rs` file are not covered by that
  exception; put `#![allow(clippy::unwrap_used)]` at the top of such a file.
- **Testing `real_recordings()`.** Changing the environment inside a process is
  `unsafe`, so the test runs itself again as a child process with the variable
  set or removed. With the assets folder it returns the two recordings.
- **Disk.** `target/` is 1.3 GB after debug, clippy, test and release builds;
  the budgets in `scripts/disk.sh` stay as they are.
- **Checks.** `make check` runs the same commands as the CI job `checks`,
  including the branch policy tests.
- **CI run:** https://github.com/xpartla/musicgraph/actions/runs/52274222536 (`checks`
  1m49s, `branch-policy` 6s, both green)

- **Found by step 23: weak tests in `testsignal.rs`.** The first full mutation
  run left 28 mutants alive, in `chirp`, `HarmonicTone`, `white_noise`,
  `click_track`, `kick` and `snare`. For example, the exact noise sequence and
  the shape of the kick can change unnoticed. Needs a `bugfix/` branch.
  List: https://github.com/xpartla/musicgraph/actions/runs/52278057311
- **Fixed: those tests now notice.** The signals were right and have not
  changed; only the tests were too loose. Single samples of the click, kick, snare
  and hat are compared with values worked out separately, `white_noise` with the
  published SplitMix64 sequence, and the chirp, one-harmonic tone, zero-length
  glide and a harmonic exactly at half the sample rate have tests of their own
  in `testsignal.rs`. Changing what a signal sounds like now fails a test.

### Contract changes

Additive only, also noted in PLAN.md section 4: the variants of
`SeparateError`, `AudioBuffer::new`, `StemId::name`, `Display` for `StemId`, and
`Default` for `PitchTrack` and `BeatGrid` (an empty grid with four beats to the
bar).
