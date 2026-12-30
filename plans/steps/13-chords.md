# Step 13 — Chords

Status: done
Wave: 3 · Depends on: 05 · Parallel with: 11, 12, 14
Owns: `crates/mg-analysis/src/chords.rs`

## Goal

Chord labels over time for the harmony stems. A single pitch curve is the
wrong model for strummed chords; this is the right one.

## Tasks

1. Compute chroma with `mg-dsp::chroma`.
2. If a `BeatGrid` is given, average chroma between consecutive beats;
   otherwise use fixed 0.25 s blocks.
3. Match each block against 24 templates (12 major and 12 minor triads) plus
   "N" for no chord (low energy or flat chroma). Use cosine similarity.
4. Smooth with Viterbi decoding and a self-transition bias so labels do not
   flicker.
5. Merge equal neighbours into `ChordSegment`s. `confidence` is the margin
   between the best and second-best template, averaged over the segment.
6. Labels: `"C"`, `"C#"`, `"Am"`, `"N"`. Sharps only.

## Acceptance

- Synthesised triads C, G, Am, F, each 2 s (sums of harmonic tones): the
  correct label covers at least 90 % of each chord's duration.
- The same progression with a beat grid at 120 BPM: segment boundaries fall
  within one beat of the true changes.
- Silence yields a single "N" segment.
- A single sustained note yields either "N" or a chord containing that note,
  with confidence below 0.3.
- Segments are contiguous, non-overlapping and cover the whole range.

## Notes

- Seventh chords and power chords are out of scope. A power chord (root and
  fifth) will match major or minor arbitrarily; low confidence is expected.

## Decisions

**For step 17 (showing the chords)**

- The segments always reach from 0 to the end of the range, `"N"` included. Only
  an empty signal has none.
- **Confidence is small by definition.** Two triads can share two of their three
  notes, so the margin of a perfect triad is 0.33. Clean
  synthetic close triads have 0.12 on average, the two real recordings 0 to 0.08. Only silence has 1. Do not hide
  chords below a fixed limit such as 0.5; if weak ones should look weaker, scale
  by about 0.1.
- 0.00 means that another label fits as well. That is usual for power chords and
  riffs.

**How it works**

- Chroma of all notes from C0 to G9 (MIDI 12 to 127), averaged from beat to beat.
  Notes above C6 count 2 dB less for every semitone, because they are mostly
  overtones. Before the first and after the last beat, blocks of 0.25 s fill the
  rest. Beats that are not in order or outside the song do no harm.
- A block with less than 1 % of its power in those notes has "N", with a
  confidence of 0.05. Otherwise a constant offset or a rumble below 16 Hz would
  get a chord from its traces.
- "A single note has a confidence below 0.3" is taken to hold for "N" as well.
  The highest that was measured is 0.16. Only a block below -60 dB, which counts
  as silence, has more.
- "N" wins when the RMS of a block is below -60 dB, or when no triad has a
  similarity above 0.55. A flat profile has 0.5. With 0.65, which looked safer,
  most of the riffs in both recordings had no chord.
- The Viterbi decoding weighs each block by its length and takes 0.04 (seconds
  times similarity) for each change. So the smoothing is the same for any
  tempo and without beats. This is the self-transition bias of the task.
- If the smoothing keeps a label although another fits better, that block counts
  with a negative margin. The average is never shown below 0.
- The stage is now version 2, so songs with the empty result are analysed again.
- **Outside "Owns":** the `Chords` version in `stages.rs` (see the note below), and
  `mg-io` and `mg-separate` as dev-dependencies of `mg-analysis`, for the test on
  real stems.

**Known limits**

- No correction for songs tuned between two semitones.
- Neighbouring notes melt together in the semitone rows around C1 and C3 (step
  05), which lowers the confidence of close triads there. The labels of close
  triads from E1 up are right.
- A square wave below 20 Hz (MIDI 13 to 15) can get a chord without its
  fundamental, with a confidence up to 0.03. Its overtones are then all that can be
  heard. From 20 Hz to 12.5 kHz the tests cover every note.

**Fixed in review**

- Only E2 to C6 were analysed at first. A note outside left traces at the edge,
  and they were taken for the note: C#6 was `F`, low notes, a constant offset and
  hum were `C`, the power chord D2 A2 was `A`, and some close triads below E2 were
  wrong. Tests: `single_notes_of_all_heights_are_no_sure_chords`,
  `sounds_that_are_no_notes_have_no_chord`, `low_chords_are_found`, and
  `a_single_note_is_no_sure_chord`, which had left out the notes that failed.

**Observed**

- Ten minutes take 0.7 s in release.
- Real stems with the beats of step 11, "02 - Let It Die.mp3" from 2:00 to 2:30:
  10 segments, every change on a beat. "Aces High" from 0:20 to 0:50: 16 segments,
  every change on a beat. Whether these are the right chords needs a person.

  ```text
  0.00 Cm, 11.27 D#, 13.64 C, 17.51 D, 18.97 D#, 21.38 Fm, 22.34 C, 25.25 D, 26.70 D#, 29.12 C

  0.00 C#, 1.90 A, 2.84 E, 5.32 C, 8.38 G, 9.37 Am, 12.31 Cm, 13.28 Am, 15.69 Cm, 17.15 Am,
  20.01 G, 23.80 F#m, 25.67 G, 27.51 D, 28.42 E, 28.89 F#m
  ```

- tmux, 160×45, `--no-audio`, both ranges with their cached stems: beats and
  chords were found on opening, without separating again. The program showed its
  lanes as before and ended with `exit=0`. Nothing on screen shows chords yet.

- Note from step 09: raise the `version` of the `Chords` stage in
  `crates/mg-project/src/stages.rs` in the same pull request. Otherwise songs
  that were analysed with the stub keep its empty result.

**Fixed later: slow tests**

- Mutation testing in CI ran out of its 28 minutes for pull requests that change
  `mg-analysis`: every mutant runs all tests of the crate, and those took more than
  half a minute. Most of that was unoptimised code in `mg-dsp` (the transforms) and
  `mg-core` (the test signals). Both crates are now optimised in debug builds, too,
  in the root `Cargo.toml`. `mg-analysis` itself is not, so its mutants build as fast
  as before.
- No test, signal or limit was changed. `detect` gives the same result to the last bit
  for the 448 single notes and 88 triads that were compared. 16 deliberate errors in
  chords, beats and drums, the narrow range of notes from above among them, make the
  same tests fail as before.
- Debug builds on the development machine, in seconds. Single tests ran alone:

  | | Before | After |
  |---|---|---|
  | all tests of `mg-analysis`, 4 threads | 31 to 48 | 2.8 to 3.1 |
  | the same, CPU time | 107 to 153 | 10 to 11 |
  | `a_tone_that_already_sounds_at_the_start_has_no_events` (drums) | 16.3 | 1.0 |
  | `single_notes_of_all_heights_are_no_sure_chords` | 15.6 | 1.2 |
  | `beats_are_in_order_and_inside` (beats) | 10.8 | 0.5 |
  | `low_chords_are_found` | 7.7 | 0.7 |
  | `without_a_beat_the_grid_is_empty` (beats) | 7.3 | 0.4 |
  | `every_triad_has_its_label` | 4.5 | 0.3 |
  | all tests of `mg-dsp` | 5.4 | 0.5 |
  | building `mg-dsp` after a change | 0.9 to 1.1 | 1.6 to 2.3 |

- Two of the 16 errors are noticed neither before nor after: a range that ends one
  note lower, at MIDI 126, and `detect` without its call of `damp`.
