# Step 01 — Workspace and core contracts

Status: todo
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
   - Triggers: pull requests into `develop` or `main`; pushes to `develop` and
     `main`; manual dispatch.
   - Runner: Ubuntu 22.04, to match the development machine.
   - Job `checks`: check out; install `libasound2-dev` and `pkg-config`;
     stable Rust with rustfmt and clippy; a cargo build cache; then
     `cargo fmt --all --check`,
     `cargo clippy --workspace --all-targets -- -D warnings`,
     `cargo test --workspace`.
   - Job `branch-policy` (pull requests only), calling
     `scripts/check-branch-policy.sh`: into `develop` the source branch must
     match `feature/*` or `bugfix/*`; into `main` it must be `develop`. Fail
     with a message that states the rule.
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
- `scripts/check-branch-policy.sh` has tests for: `feature/x` into `develop`
  passes, `bugfix/x` into `develop` passes, `step/x` into `develop` fails,
  `develop` into `main` passes, `feature/x` into `main` fails.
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

(fill in)
