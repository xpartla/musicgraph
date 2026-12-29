# Step 13 — Chords

Status: todo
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

(fill in)

- Note from step 09: raise the `version` of the `Chords` stage in
  `crates/mg-project/src/stages.rs` in the same pull request. Otherwise songs
  that were analysed with the stub keep its empty result.
