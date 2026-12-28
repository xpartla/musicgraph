# Step 01 — Workspace and core contracts

Status: todo
Wave: 0 · Depends on: none · Parallel with: nothing (everything waits on this)
Owns: repository root, `.github/` (`workflows/ci.yml`, `workflows/release.yml`, `release.yml`), `scripts/`, every crate's `Cargo.toml` and `lib.rs`, all of `crates/mg-core/`

## Goal

Create the repository skeleton and freeze the shared contracts so that every
later step can work in its own files without touching anyone else's.

## Tasks

1. The repository already exists, with a GitHub remote and the branches `main`
   and `develop`, holding `CLAUDE.md`, `plans/` and `.gitignore`. Do not run
   `git init` and do not rewrite those files; extend `.gitignore` only if
   something is missing. Work on the branch
   `feature/01-workspace-and-core-contracts`, created from `develop`, and open
   a pull request into `develop` like every other step.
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
   - Triggers: pull requests into `develop` or `main`; pushes to `develop` and
     `main`; manual dispatch.
   - Runner: Ubuntu 22.04, to match the development machine.
   - Job `checks`: check out; install `libasound2-dev` and `pkg-config`;
     stable Rust with rustfmt and clippy; a cargo build cache; then
     `cargo fmt --all --check`,
     `cargo clippy --workspace --all-targets -- -D warnings`,
     `cargo test --workspace`.
   - Job `package`: release build, then `scripts/package-release.sh`, so
     packaging is exercised on every pull request. On pushes to `develop`,
     upload the result as a workflow artifact named `musicgraph-staging`.
   - Job `branch-policy` (pull requests only): into `develop` the source
     branch must match `feature/*` or `bugfix/*`; into `main` it must be
     `develop`. Fail with a message that states the rule.
   - Job `release-check` (pull requests into `main` only): the workspace
     version is higher than the version on `main`, is not `0.0.0`, and no tag
     `v<version>` exists.
   - Cancel superseded runs on the same branch; time limit 30 minutes.
   - Look up the current versions of the actions you use; do not write them
     from memory.
   - Ignored tests are not run here (model, network, sound device, real
     recordings).
9. Releases, following PLAN.md section 13.
   - Workspace version in `[workspace.package]`, inherited by every crate,
     starting at `0.0.0`.
   - `scripts/package-release.sh`: builds the archive
     `musicgraph-v<version>-x86_64-unknown-linux-gnu.tar.gz` (binary, README,
     licence file if present) and a SHA-256 file. It reads the version from
     the workspace manifest. Until the binary does something useful (step 08)
     it still packages whatever `musicgraph` builds to.
   - `.github/workflows/release.yml`: runs on pushes to `main`. If the tag
     `v<version>` already exists or the version is `0.0.0`, it does nothing.
     Otherwise: full checks, release build, package script, create the tag,
     create the GitHub Release with generated notes, attach the archive and
     checksum. It needs permission to write repository contents and nothing
     more.
   - `.github/release.yml`: group generated notes into "New" (label
     `enhancement`), "Fixes" (label `bug`) and "Other".

## Acceptance

- `cargo build --workspace` and `cargo test --workspace` pass on a clean clone.
- The CI workflow runs on your pull request into `develop` and every job is
  green, including `package` and `branch-policy`; record the run link in
  "Decisions".
- `scripts/package-release.sh` run locally produces the archive and a
  checksum that verifies.
- The branch-policy and release-check logic lives in a script that can be run
  locally, with tests for: `feature/x` into `develop` passes, `step/x` into
  `develop` fails, `develop` into `main` passes, `feature/x` into `main`
  fails, an unchanged version into `main` fails.
- The release workflow cannot run before a merge to `main`. State that
  plainly in "Decisions"; do not claim it was tested end to end.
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
