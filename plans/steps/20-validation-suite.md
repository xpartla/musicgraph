# Step 20 — Validation suite

Status: todo
Wave: 5 · Depends on: 09–18 (fixture work can start after 09) · Parallel with: 19
Owns: `crates/mg-testkit/` (new crate), `tests/` at the workspace root, `crates/musicgraph/tests/e2e_20_tour.rs`, `plans/validation-report.md`

## Goal

Known-answer, end-to-end proof that the pipeline and the views work together,
without anyone needing to listen. Plus a short checklist for the human.

## Tasks

1. `mg-testkit::song`: a deterministic 30-second synthetic "song" built from
   `mg-core::testsignal`, at a known tempo, with:
   - a bass line (known notes),
   - a lead with a bend and a vibrato note,
   - a chord pad cycling through four known triads,
   - a kick, snare and hat pattern,
   and the ground truth as data: beat times, note times and pitches, chord
   segments, drum events. It writes stems and a mix to a temporary directory.
2. End-to-end test: run the pipeline with `import_stems` on the synthetic
   song, then assert against ground truth:
   - tempo within 1 % (or exactly half or double, reported),
   - bass and lead pitch: median error under 10 cents on voiced frames, and
     voicing agreement of at least 90 %,
   - drum F-measure at least 0.85 per class,
   - chord label correct for at least 80 % of the duration.
3. UI smoke tests with `TestBackend` and `NullBackend`: open the synthetic
   song, visit each zoom level, focus each lane, toggle mute, solo and "hear
   the equation", play for 5 simulated seconds. No panic; snapshots are stable.
4. Separation test (ignored by default; needs the model): separate the
   synthetic mix and report, per stem, the correlation with the true stem.
   This is a report, not a pass/fail gate, because the model was trained on
   real music.
5. Performance test (ignored by default): time each pipeline stage and each
   view's frame on a 10-minute synthetic file.
6. Write `plans/validation-report.md` with the measured numbers and a manual
   checklist for the human:
   - audio and cursor in sync after calibration,
   - mute and solo are click-free,
   - stems of a real track sound plausible,
   - pitch contour follows an audible bend,
   - drum dots line up with audible hits,
   - "hear the equation" converges as K rises.

## Acceptance

- `cargo test --workspace` runs the end-to-end and UI smoke tests in under 60 s.
- Every threshold in task 2 is met, or the miss is documented in the report
  with the step responsible.
- The report exists and lists real measured numbers, not placeholders.

## End-to-end

Harness test in `crates/musicgraph/tests/e2e_20_tour.rs`: one full tour of the
real binary on the synthetic song (through `--stems`). Visit every zoom level,
focus every lane, mute, solo, toggle "hear the equation", open help, play,
seek and quit. It passes if the exit status is 0, no panic text ever appears
on screen, and the readouts at three known cursor positions match the ground
truth (tempo, a bass note name, a chord label).

tmux run (session `mg-20`): the same tour by hand on each recording in the
assets folder, with real separation if the model is available. Put what you
saw, including anything that looked wrong, in `plans/validation-report.md`.

CI: confirm the whole workflow still finishes within its time limit with the
suite included, and record the duration in the report.

## Notes

- If a threshold fails, do not loosen it silently and do not patch another
  step's code. Record it in the report and in that step's file.

## Decisions

(fill in)
