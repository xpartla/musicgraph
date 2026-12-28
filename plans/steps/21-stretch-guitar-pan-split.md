# Step 21 — Stretch: guitar pan split

Status: todo (optional)
Wave: stretch · Depends on: 14, 06 · Parallel with: anything after 14
Owns: `crates/mg-analysis/src/pansplit.rs` (new), a small hook in `crates/mg-project/` for one extra stage, `crates/musicgraph/tests/e2e_21_pansplit.rs`

## Goal

When two guitars are mixed to opposite sides, split the guitar stem into
"Guitar L" and "Guitar R" lanes using stereo position alone. This is the only
lead/rhythm separation attempted, and it is opportunistic: when the guitars
are not panned apart, do nothing.

## Tasks

1. For the stereo guitar stem, compute STFTs of left and right. Per
   time-frequency bin, pan index = (|R| − |L|) ÷ (|R| + |L|), in −1..1.
2. Build an energy-weighted histogram of pan index over the whole stem.
   Decide "splittable" only if it is clearly bimodal: two peaks at least 0.4
   apart, each holding at least 20 % of the energy.
3. If splittable, build two soft masks around the peaks, apply them to both
   channels, and inverse-STFT to two stereo stems. Otherwise return `None`.
4. Add an optional pipeline stage that writes `guitar_l.wav` and
   `guitar_r.wav` and runs pitch tracking on each. Extend `StemId` with
   `GuitarL` and `GuitarR` (a contract change; follow PLAN.md section 7).
5. The UI shows the two lanes in place of the single guitar lane when present;
   a key toggles back to the combined lane.

## Acceptance

- Two different harmonic tones panned hard left and right: each output
  contains its own tone at least 20 dB above the other.
- The same two tones both centred: returns `None`.
- A mono-compatible sum: the two outputs add back to the input within −40 dB.
- Pipeline and UI behave exactly as before when the stage returns `None`.

## End-to-end

Harness tests in `crates/musicgraph/tests/e2e_21_pansplit.rs`:

- A guitar stem made of two tones panned hard left and right: lanes titled
  "Guitar L" and "Guitar R" appear; the toggle key returns to a single
  "Guitar" lane.
- Bounce check: solo "Guitar L" and the bounce contains the left tone with the
  right tone at least 20 dB lower.
- A guitar stem with both tones centred: a single "Guitar" lane.

tmux run (session `mg-21`): a 30-second range of each recording in the assets
folder with real separation. Report whether the split triggered and what the
pan histogram looked like.

## Notes

- Bleed and reverb are spread across the stereo field, so real results will be
  rougher than the synthetic test. Label the lanes "L" and "R", not "lead" and
  "rhythm"; which is which is for the listener to decide.

## Decisions

(fill in)
