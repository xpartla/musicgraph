# Step 12 — Drum events

Status: todo
Wave: 3 · Depends on: 05 · Parallel with: 11, 13, 14
Owns: `crates/mg-analysis/src/drums.rs`

## Goal

Kick, snare and hi-hat events from the drum stem, using onsets and band
energy. No neural model and no per-drum audio.

## Tasks

1. Three band-limited onset envelopes from `mg-dsp::onset`: low (below
   150 Hz), mid (150–2500 Hz), high (above 6 kHz). Detecting per band lets
   simultaneous hits (kick with hat) both be reported.
2. Pick peaks in each band. Classify:
   - Kick: low-band onset with a decaying low-frequency tail.
   - Hi-hat: high-band onset with little low or mid energy at that moment.
   - Snare: mid-band onset with broadband noise (high-band energy present,
     spectral flatness above a threshold).
   - Other: an onset in the full-band envelope that fits none of the above
     (toms, crashes). Reported but not trusted.
3. `strength` from the onset peak height, normalised to the stem's strongest
   hit. `confidence` from how clearly the hit fits its class (margin between
   the best and second-best class score).
4. Merge duplicates: events of the same kind within 30 ms become one.
5. Thresholds live in a `DrumConfig` with documented defaults.

## Acceptance

Using the three drum test sounds from `mg-core::testsignal`:

- A two-bar rock pattern at 120 BPM (kick 1 and 3, snare 2 and 4, hats on
  eighths): F-measure at least 0.9 for each class, 30 ms tolerance.
- Kick and hat at the same instant are both reported.
- The same pattern with −30 dB of added noise still reaches 0.8 per class.
- Silence returns no events. A sustained bass tone returns no events.
- 10 minutes of audio in under 5 s in release.

## Notes

- Real drum stems contain bleed from bass and guitars. Thresholds are relative
  to the stem's own level, not absolute.
- Deviation from the beat grid is computed at display time (step 17), not here.

## Decisions

(fill in)

- Note from step 09: raise the `version` of the `Drums` stage in
  `crates/mg-project/src/stages.rs` in the same pull request. Otherwise songs
  that were analysed with the stub keep its empty result.
