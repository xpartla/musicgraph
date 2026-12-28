# Step 18 — Cycle view and equation (milestone C)

Status: todo
Wave: 4 · Depends on: 14, 15, 10 · Parallel with: 16, 17
Owns: `crates/musicgraph/src/views/cycle.rs`, `crates/musicgraph/src/resynth.rs`, `crates/musicgraph/tests/e2e_18_cycle.rs`

## Goal

At Cycle zoom, show the wave itself, its harmonics and the live equation, and
let the user hear the equation. "Timbre is a Fourier series."

## Tasks

1. Scope: the focused lane's waveform over the analysis window, as a
   `LineWidget`. Keep it visually still: when the lane has a confident f0 at
   the cursor, set the window to a whole number of periods (default four) and
   start it at `mg-dsp::filters::find_trigger`. Otherwise use a fixed window
   (default 20 ms) with no trigger.
2. Overlay the K-term model on the scope as a second, dimmer curve, evaluated
   from the partials returned by `sinusoid::analyze_frame`.
3. Harmonic bars: `BarsWidget` of `harmonic_amplitudes` for the first 16
   harmonics when f0 is known (labelled `f₀, 2f₀, …`, heights in dB);
   otherwise a plain magnitude spectrum on a log-frequency axis.
4. Equation line from `format_equation`, updated at about 10 Hz so it is
   readable while playing; it updates every frame when paused.
5. Readout: `K = 8 · residual −23.4 dB · window 36.4 ms (4 periods) ·
   Δf = 27.5 Hz · f₀ = 110.0 Hz (A2)`. Δf is the sample rate divided by the
   window length in samples. `+/-` changes the window and the readout shows
   the trade between time and frequency resolution.
6. `k` and `K` change the term count (1–64, steps 1, 2, 4, 8, 16, 32, 64).
7. Hear the equation (`e`): in `resynth.rs`, run `sinusoid::resynthesize` for
   the focused stem on a worker thread, then `engine.replace_audio`. Changing
   K reruns it; a newer request cancels an older one. `e` again, changing
   focus, or leaving Cycle zoom restores the original audio. Show
   `♪ equation` in the lane badge while active, and `…` while rendering.
8. Paused behaviour: all of the above works with playback paused, and `←/→`
   steps by one window.

## Acceptance

- Snapshot test: a 110 Hz harmonic tone shows four periods; rendering at two
  cursor positions one period apart gives identical scope output.
- The equation line for a 440 Hz sine shows one term with 440.0 and the
  residual readout is below −60 dB.
- Increasing K never makes the displayed residual worse on the harmonic tone.
- Pressing `e` leads to `engine.replace_audio` being called with a buffer of
  the stem's length (assert with `NullBackend`); pressing it again restores.
- Rapid K changes leave exactly one final buffer installed, matching the last K.
- With no f0 (drums lane), the view shows the fixed window and spectrum, and
  does not panic.
- Frame time under 8 ms on 200×50 in release.
- For the milestone review (does not block merging): with K = 1 a bass note sounds like a pure tone;
  raising K makes it converge to the stem.

## End-to-end

Harness tests in `crates/musicgraph/tests/e2e_18_cycle.rs`, with generated
stems passed through `--stems`, at Cycle zoom:

- A 110 Hz harmonic tone, paused: the readout shows a fundamental within
  0.5 Hz of 110 and the note `A2`; the equation line starts with `x(t) ≈` and
  its first term has a frequency near 110.
- `K` raises the term count shown; the residual shown does not get worse.
- `+` lengthens the window and the Δf readout gets smaller.
- `e` shows the equation badge. Bounce check with K = 1 on the harmonic tone:
  110 Hz is present and the 220 Hz component is at least 30 dB lower than in
  a bounce of the original.
- `e` again restores the original: a new bounce contains 220 Hz at its
  original level.
- The drums lane renders in Cycle zoom with no fundamental.

tmux run (session `mg-18`): a 30-second range of each recording in the assets
folder, bass lane, Cycle zoom. Pause on a sustained note and capture. Check
that whole periods are shown, the model curve follows the wave, the harmonic
bars decay plausibly, and the equation fits the width. Then capture three
times during playback and confirm the wave keeps a similar shape rather than
jumping around.

## Notes

- Mono resynthesis is fine; duplicate to both channels.
- The equation describes one window at the cursor. The label must say so:
  prefix the line with the window's start time.

## Decisions

(fill in)
