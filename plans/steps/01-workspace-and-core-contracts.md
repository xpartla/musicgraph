# Step 01 — Workspace and core contracts

Status: todo
Wave: 0 · Depends on: none · Parallel with: nothing (everything waits on this)
Owns: repository root, `.github/workflows/ci.yml`, every crate's `Cargo.toml` and `lib.rs`, all of `crates/mg-core/`

## Goal

Create the repository skeleton and freeze the shared contracts so that every
later step can work in its own files without touching anyone else's.

## Tasks

1. The repository already exists, with a GitHub remote and an initial commit on
   `main` holding `CLAUDE.md`, `plans/` and `.gitignore`. Do not run `git init`
   and do not rewrite those files; extend `.gitignore` only if something is
   missing. Work on the branch `step/01-workspace-and-core-contracts` like
   every other step.
2. Cargo workspace with every crate from PLAN.md section 3 except `mg-testkit`
   (step 20 creates that one). Shared lint and
   edition settings in the workspace manifest.
3. `mg-core`: implement every type and trait in PLAN.md section 4, with `serde`
   derives, doc comments and the `AudioBuffer` helpers. Add music helpers:
   `hz_to_midi`, `midi_to_hz`, `midi_to_name`, `cents_between`.
4. `mg-core::testsignal`: deterministic generators used by all tests:
   sine, harmonic tone (with optional vibrato and glide), linear chirp, white
   noise (seeded), click track at a given BPM, and three drum-like sounds
   (kick: decaying low sine sweep; snare: noise burst plus 200 Hz tone;
   hat: short high-passed noise). Each returns mono `Vec<f32>` at 44.1 kHz.
5. Pre-create every module file that later steps fill in, with the stub
   signatures from PLAN.md section 4 returning empty results:
   - `mg-analysis`: `pitch.rs`, `beat.rs`, `drums.rs`, `chords.rs`, `sinusoid.rs`
   - `mg-dsp`: `stft.rs`, `peaks.rs`, `envelope.rs`, `filters.rs`, `semitone.rs`, `chroma.rs`, `onset.rs`
   - `mg-io`: `decode.rs`, `resample.rs`, `wav.rs`
   - `mg-playback`: `backend.rs`, `engine.rs`
   - `mg-tui`: one file per widget named in step 07
   - `musicgraph`: `main.rs`, `app.rs`, `views/{mod,song,phrase_pitched,phrase_drums,cycle,overlays}.rs`,
     an empty `tests/` directory, and `mg-e2e` declared as a dev-dependency
   - `mg-e2e`: `lib.rs` only (step 22 fills it in)
   Declare each crate's expected dependencies now, so later steps rarely edit a
   `Cargo.toml`.
6. A `justfile` or `Makefile` with `check` (fmt, clippy, test).
7. Short root `README.md`: what the project is, how to build, pointer to `plans/`.
8. Continuous integration: `.github/workflows/ci.yml`, written so later steps
   do not need to edit it.
   - Triggers: every push to any branch, plus manual dispatch.
   - Runner: Ubuntu 22.04, to match the development machine.
   - Steps: check out; install `libasound2-dev` and `pkg-config`; stable Rust
     with rustfmt and clippy; a cargo build cache; then
     `cargo fmt --all --check`,
     `cargo clippy --workspace --all-targets -- -D warnings`,
     `cargo test --workspace`.
   - Cancel superseded runs on the same branch; time limit 30 minutes.
   - Look up the current versions of the actions you use; do not write them
     from memory.
   - Ignored tests are not run here (model, network, sound device, real
     recordings).

## Acceptance

- `cargo build --workspace` and `cargo test --workspace` pass on a clean clone.
- The CI workflow runs on the pushed branch and is green; record the run link
  in "Decisions".
- `plans/status.sh` still runs and reports correctly.
- `cargo clippy --workspace -- -D warnings` is clean.
- Round-trip `serde_json` test for every analysis type.
- Test-signal tests: a 440 Hz sine has the expected zero-crossing count; the
  click track has clicks at exactly 60/BPM spacing; seeded noise is reproducible.
- `hz_to_midi(440.0) == 69.0`; `midi_to_name(40) == "E2"`.

## Notes

- Do not implement real functionality in other crates; stubs only.
- If a crate cannot build yet because of system libraries (for example ALSA
  headers for `cpal`), put that dependency behind a default-on feature and say
  so in "Decisions" below.

## Decisions

(fill in)
