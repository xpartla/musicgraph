# Step 09 — Project cache and pipeline

Status: done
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
- Stems written to the cache are 44.1 kHz stereo 32-bit float WAV and the same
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
- Cache size: about 21 MB per minute per stem. Add a `clear_cache()` helper.

## Contract changes

- The stems in the cache are 32-bit float WAV files instead of 16-bit ones (cache
  layout in PLAN.md section 4). Not additive; the user approved exactly this
  change. `mg_io::wav::write_f32` was added for it. `write_i16` stays as it was
  and still writes the file of `--record-output`.

## Decisions

**For step 14 (using this crate)**

- `Cache::from_env()?.run(&request, &mut |event| printer.show(&event))` does the
  work and returns `Outcome { dir, ran, failed }`; `load(&outcome.dir)` returns
  `ProjectData`. The crate documentation has a complete example.
- `ProjectData` does not hold the original mix, and the cache does not either: the
  layout has no place for it. The app decodes the song itself. Pass that buffer as
  `Request::mix` and it is not decoded twice.
- An analysis that fails does not make `run` fail. It is listed in
  `Outcome::failed` and tried again by the next run. Only missing stems are an
  error.
- When everything is cached, the callback is not called (except after waiting for
  another run, see "Fixed later") and the separator is not used. If creating the
  real separator is slow or downloads the model, do it inside `separate` in a small
  wrapper, or a warm start pays for it too.
- Imported stems are aligned with the whole song, so `--from/--to` cuts them as
  well. They are cut or filled with silence to the length of the mix.

**For steps 10 to 13 (the analyses)**

- The stubs' empty results are cached like real ones. A step that fills in an
  analysis must raise the `version` of its stage in
  `crates/mg-project/src/stages.rs` (one number), or songs analysed before keep
  their empty result. The same holds for any later change of a result, and for
  the separation. Their step files say so too.
- Chords depend on the beats, so they run again after them. They are given no
  beats if that file is damaged.
- A stage whose stems are missing is done without writing a file, and loads as
  `None`: no drum hits without drums, no chords without guitar and other.

**How it works**

- Key: blake3 of (blake3 of the file, start, end, model id). For imported stems,
  a hash of the stem files takes the place of the model id, so changed stems make
  another project. The range is compared as numbers: "to the end" and the exact
  length of the song are two projects.
- Stems are kept as 32-bit float. They were 16-bit files at first, which clipped
  stems louder than full scale (the drums of one whole song reach 1.33), and
  imported stems in the same way. The separation is now version 2, so songs cached
  before are separated again. Tests:
  `stems_beyond_full_scale_come_back_unchanged`,
  `imported_stems_beyond_full_scale_come_back_unchanged` and
  `stems_cached_as_16_bits_are_separated_again`. The stems of a song of 4:05 grew
  from 260 to 519 MB on disk. Loading them needs 500 MB of memory, as before.
- The manifest records the size of every file a stage wrote. That also finds
  shortened files, without reading them. Damage that keeps the size is only
  noticed by the loader.
- Stages that have to run are marked pending, and their files deleted, before the
  first one starts. Files are written under a temporary name and then renamed.
  So a run can be stopped at any point.
- Analyses read their stems from the cache, not from memory: a continued run
  gives the same bytes as one in one go, and the stems do not stay in memory.
- The four analyses run at the same time where their inputs allow it. Decoding
  and separating stay on the calling thread, because `Separator` does not promise
  to work on another. The pitch of the three stems is tracked one after the other
  to limit memory.
- A panic in a stage counts as its failure.
- A second run on the same song, also from another process, waits. It uses a lock
  on the project folder itself, so there is no extra file.
- `clear_cache()` is `Cache::clear()`. It deletes `projects/` and keeps the models.

**Observed** (release build, `FakeSeparator`, "02 - Let It Die.mp3")

- 20 s range: 0.28 s, second run a cache hit after 0.01 s, loaded in 0.05 s. One
  line for each of the six stages. The folder has the layout of PLAN.md section 4.
- Whole song (4:05) in tmux, stopped with Ctrl-C while separating:

  ```text
  decode    done
  separate   33 %
  ^C
  ```

  The manifest then had decode as done and the rest as pending, and `stems/` was
  empty. The next run did not repeat the decode stage and ran the other five in
  2.9 s. (The separation still reads the song again, since decoded audio is not
  kept.) After that, a cache hit after 0.01 s, loaded in 0.5 s, 511 MB at most.
- Two imported stems with "Aces High" (4:29): 1.7 s, then a cache hit after
  0.05 s.

**Fixed later**

- A run after an interrupted one failed once with "No such file or directory" if
  `stems/` and `analysis/` had been deleted in between: the folders were only
  created when the manifest changed. Now they are whenever a stage has to run.
  Test: `an_interrupted_run_resumes_without_its_folders`.
- A run that waited for another one left "waiting for another run on this song" on
  the screen when decoding did not have to run again. The decode stage now ends
  with "done" in that case, although it is not in `Outcome::ran`.
  Test: `a_second_run_waits_for_the_first`.
