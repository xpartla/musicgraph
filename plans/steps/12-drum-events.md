# Step 12 — Drum events

Status: done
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

**For step 17**

- Drums hit together give one event each, with exactly the same time. Events of one kind
  are at least 30 ms apart.
- `strength` is the height of the onset envelope in the band of the drum, divided by the
  highest of the whole stem. The envelope is logarithmic, and a hi-hat stays low: in the
  two recordings kicks have 0.3 to 1.0, snares about 0.7, hi-hats 0.05 to 0.25. To
  compare hits of one lane, scale by the highest strength of that kind.
- `confidence` runs from 0 (as likely as not) to 1. Anything less likely than not is not
  reported at all. A snare rarely gets more than 0.8. `Other` is not to be trusted.
- `DrumConfig` holds all limits; `detect_with` takes one, `detect` uses the default.

**How it works**

- Onsets in three bands and in all frequencies give the moments. Peaks within 30 ms are
  one hit, at the time of the onset in all frequencies, because the low band peaks up to
  12 ms late on a real kick.
- The spectrum before, during and after each moment decides about every kind on its own.
  A kind is as good as its worst condition; the best alternative is "not this drum", so
  the confidence is the margin between the two: 2 · score − 1.
- The limits were set by looking at every hit of the drum stems of 30 s of "Let It Die"
  (from 2:00) and "Aces High" (from 0:20), made by the separation model.
- **The fall of a kick is the lowest level within 0.2 s**, not the level at one moment:
  the bass drum of "Aces High" comes back after 0.1 s.
- **Flatness alone does not find a snare.** The click of a real kick is as flat
  (0.4 to 0.7) as a snare (0.4 to 0.65). What tells them apart is how much of the whole hit is
  noise. Flatness stays as a condition against tones that bleed into the stem.

**Fixed in review: notes that already sound at the first sample**

- A range usually starts inside a note, and the step up from silence was taken for a hit
  (a hi-hat with confidence 1). The first millisecond now fades in, and a hit in the first
  15 ms must be louder than what goes on after it, because nothing before it is known.
- The same tests showed false kicks in the middle of steady bass notes with overtones
  below 55 Hz: the window holds hardly a period of them, so their level goes up and down.
  The level below 120 Hz before a hit is now the highest of three spectra. This costs six
  of the 97 kicks in "Aces High", all with a confidence below 0.3.
- Notes that go on to the end of the range no longer count as fading there.
- Tests: `a_tone_that_already_sounds_at_the_start_has_no_events`,
  `hits_on_the_first_sample_are_found`, `a_hiss_that_already_sounds_at_the_start_has_no_hat`,
  `a_deep_tone_does_not_seem_to_rise`, `the_end_of_the_signal_is_no_fading`.

**Known limits**

- A hi-hat together with a snare is reported only when the top (above 10 kHz) is stronger
  than white noise would be. On real snares it cannot be told from the snare, so
  a steady eighth-note hi-hat has holes on the backbeat.
- A snare under a much louder kick (10 dB, as when the two test sounds are added) is
  taken for the click of the kick, and a **hi-hat is reported in its place**, with full
  confidence.
- Limits are relative to the loud hits of the whole stem. The rock pattern played 12 dB
  below the rest of a stem loses a quarter of its hi-hats, 15 dB below also its kicks and
  snares, and at 18 dB below nothing is found.
- Fast kicks that ring long are lost, because the level before a hit still holds the kick
  before it. Of eight test kicks 100 ms apart (sixteenths at 150 BPM) one is found and
  the others are reported as `Other`; from 105 ms apart all are found. Shorter kicks are
  found every 80 ms, and "Aces High" has kicks 97 to 125 ms apart.
- Steady noise gives false kicks, a few per second, with confidence up to 0.9. A stem
  that holds only hiss above `min_peak` may show the same.
- When a range starts while a cymbal or drum still rings, the ringing often counts as one
  hit at time 0. It fades like a soft hit, and what was before cannot be known. Cutting
  the two 30 s stems at places away from any hit gave one in 54 of 147 and 21 of 70 cases.
- A loud sound that breaks off within one sample makes a click, which can be reported.
  A bass note cut off by the end of the range rarely does so, in its last milliseconds.
- A bass note at 31 or 32 Hz with a weak fundamental can give a kick at time 0, with
  confidence 0.1.
- Snares and toms played as a fast fill are mixed up.

**Contract changes**

- Added `drums::detect_with(mono, sr, &DrumConfig)`, also in PLAN.md section 4.

**Outside "Owns":** `mg-analysis` has `mg-io` and `mg-separate` as dev-dependencies, for the
test with real drum stems. The `Drums` stage has version 2 (see the note below).

**Measured:** ten minutes of audio in 1.5 to 1.9 s in release (limit 5 s).

**Real recordings:** `scripts/test-real.sh` passes, with the drum stems of 1:00 to 1:20 of both.
Hits in the 30 s that the limits were set with, run through the pipeline:

| Recording | per second | kicks | snares | hi-hats | others |
|---|---|---|---|---|---|
| Let It Die, from 2:00 | 3.2 | 34 | 0 | 61 | 0 |
| Aces High, from 0:20 | 6.7 | 91 | 62 | 43 | 6 |

In "Aces High" the hits repeat bar after bar as kick, snare, kick, hi-hat. In "Let It Die" a
bright sound with hardly anything below 300 Hz falls on every second beat, later on every
beat; it is reported as a hi-hat. Whether it is one only a listener can say.

No tmux run: this step has no "End-to-end" section, and nothing on the screen shows the
hits before step 17.

- Note from step 09: raise the `version` of the `Drums` stage in
  `crates/mg-project/src/stages.rs` in the same pull request. Otherwise songs
  that were analysed with the stub keep its empty result.
