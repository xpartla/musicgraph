# Step 09 — Project cache and pipeline

Status: todo
Wave: 2 · Depends on: 02 · Parallel with: 05, 08, 10, 15
Owns: `crates/mg-project/`

## Goal

Run the slow work once, cache it, show progress, and load it back. Also load
pre-separated stems, which bypasses the model and gives a ground-truth path.

## Tasks

1. Cache key: blake3 of the file bytes, plus range and model id. Layout as in
   PLAN.md section 4. Respect `XDG_CACHE_HOME`.
2. `manifest.json`: source path, range, model id, and for each stage its
   version and status (`pending`, `done`, `failed` with message).
3. Staged pipeline with a `Stage` trait (name, version, inputs, run). Stages:
   decode → separate → pitch (vocals, bass, guitar) → beats → drums → chords.
   A stage reruns if its version changed, its output is missing, or an
   upstream stage reran. Independent stages may run on separate threads.
4. Separation goes through `&dyn Separator`. Ship a `FakeSeparator` (returns
   band-filtered copies of the mix) for tests and for use until step 06 is
   merged. Wiring the real one is a one-line change in the app.
5. Stem import: `import_stems(dir)` matches files named `vocals`, `drums`,
   `bass`, `guitar`, `piano`, `other` (any supported extension), resamples
   them, and marks the separate stage done. Missing stems are simply absent.
6. Analysis stages call the `mg-analysis` entry points and write JSON. They
   work today because step 01 created stubs that return empty results.
   Pitch config per stem: bass 30–400 Hz, vocals 70–1100 Hz, guitar 70–1400 Hz.
   Beats run on the drums stem if present, else the mix. Chords run on the sum
   of guitar and other.
7. Progress: `ProgressEvent { stage, fraction, message }` through a callback.
   Provide a plain stderr renderer (one updating line per stage).
8. Loader: `load(project_dir) -> ProjectData` with stems as `Arc<AudioBuffer>`
   and every analysis result as an `Option`. Missing or unreadable analysis
   files load as `None`, never as an error.
9. Example: `cargo run -p mg-project --example analyze -- <file> [--stems dir]`.

## Acceptance

- Second run on the same input is a cache hit and finishes in under 1 s.
- A different range or model id produces a different key.
- A stage that fails is recorded; the next run resumes from that stage.
- Bumping a stage version reruns that stage and its dependants only.
- `import_stems` with three of six stems present loads those three.
- A corrupt `manifest.json` triggers a rebuild, not a crash.
- Stems written to the cache are 44.1 kHz stereo 16-bit WAV and the same
  length as the source range.
- Full pipeline on a 10 s test signal with `FakeSeparator` completes and
  `load` returns a populated `ProjectData`.

## End-to-end

- Run the `analyze` example on a 20-second range of a recording from the
  assets folder (with `FakeSeparator`, or the real one if step 06 is merged),
  using a temporary `XDG_CACHE_HOME`. Confirm progress lines appear for every
  stage, the cache directory has the layout from PLAN.md section 4, and a
  second run is a cache hit. Record the timings in "Decisions".
- Interrupt a run with Ctrl-C during a stage, run again, and confirm it
  resumes rather than starting over.
- No tmux run and no harness test file: this step has no interactive program.
  All tests must use a temporary cache directory so they pass in CI.

## Notes

- Do not touch the `musicgraph` binary; step 14 wires this crate into the app.
- Cache size: about 10 MB per minute per stem. Add a `clear_cache()` helper.

## Decisions

(fill in)
