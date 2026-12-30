# Step 18 — Cycle view and equation (milestone C)

Status: done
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

**What is on the screen**

- From top to bottom: the wave with the model behind it, the equation, the readout, and
  the bars. The readout has a row of its own, because at 100 columns it does not fit in the
  title row next to the badges. The title row names the keys `k/K` and `e` instead, for
  which the status row has no room.
- A lane with a pitch at the cursor has a window of 3, 4, 5, 6 or 8 periods, and any other
  one of 10, 20, 30, 40 or 50 ms. `+/-` steps through both at once. Two periods are not
  offered, because the harmonics are not told apart then. The status row shows the real
  length, such as `Cycle 36 ms`, and the arrow keys move by it.
- **The window starts at most about half a period away from the position**, so the ruler, the
  strips of the other lanes and the overview show the real window. The cursor is always its
  left edge, on the ruler only. Drawn at the exact position, it would jump about while the
  song plays, and the bars and the text have no time axis.
- The wave is as tall as the lane's loudest sample allows, not all lanes together. A
  quiet passage of a lane is therefore a flat wave, as in the envelopes.
- Bars and spectrum cover 60 dB, up to the lane's loudest sample. The spectrum goes from
  40 Hz to 20 kHz.
- The equation starts with the time of its window, as in `at 0:08.020  x(t) ≈ …`. In quiet
  passages, where two decimals would all be 0.00, both sides are multiplied by a power of 100:
  `100·x(t) ≈ 1.20·cos(…)`.
- While playing, the readout changes together with the equation, every 0.1 s of the song.
- `e`, `k` and `K` work at Cycle zoom only. The badge is `…` until the first sound is
  ready, `♪ equation` while it is heard, and `♪ equation …` while the next one is computed and
  the last one goes on.
- The other lanes go on while the equation is heard. To hear it alone, solo the lane.

**How it works**

- **The trigger is refined to a part of a sample**, with the phase of the fundamental in the
  window. With whole samples, steep parts of the wave changed dots from picture to picture,
  because a period of 110 Hz has 400.9 samples. The samples in between are on a cubic curve.
- **The eight strongest partials are fitted to the window** by least squares after
  `analyze_frame`. In a window of four periods the mirror image of a partial below 0 Hz shifts
  it: a sine of 440.0 Hz is found at 440.14 Hz, and the equation read 440.1. Now it reads
  440.0. The fit is dropped if it does not reduce the error. The residual in the readout is
  that of `frame_residual_db`, which the fit does not change.
- The equation is computed from a mono mix, and played as one channel on both sides.
- One thread renders. Requests that a newer one has replaced are skipped, and a result that
  comes too late is dropped. One that is running is not interrupted; it takes 0.6 to 1.0 s for
  ten minutes (step 15).
- If the sound device fails, the silent clock that takes over plays the equation too.

**Known limits**

- Where a note changes, the pitch at the cursor may not be that of the window after it. In
  Let It Die at 0:21.3 of the range the readout says 80.7 Hz, and the first term 87.4 Hz.
- In the last few hundredths of a second of the song, the window reaches beyond the end. The
  rest is empty, and the numbers describe what is there.
- A stem whose channels are opposite is silent here, because of the mono mix.

**Changed outside "Owns"**

- `app.rs`: the keys, what starts and ends the equation, the swap in `Transport`, the real
  window in the status row and for the arrow keys; tests for all of that. One snapshot changed.
- `views/mod.rs`: window lengths, number of terms, `ViewCtx::cycle` and `show_cycle`, the cursor
  at Cycle zoom.
- `lanes.rs`: one `allow(dead_code)` less.
- `e2e_14_lanes.rs` and `e2e_17_rhythm.rs`: their stems have a pitch, so the status row shows the
  length of whole periods (9, 11 and 36 ms) where it said 20 and 30 ms.

**Measured** (release build, 200×50, a new position each time, 64 terms, the longest window):
1.7 to 2.0 ms per frame without a pitch, 3.0 to 3.3 ms at 110 Hz and 7.0 to 7.4 ms at 41.2 Hz, the
lowest string of a four-string bass, where the window is 194 ms long (limit 8).

**Fixed later: too slow for low notes.** The nightly check took 10.5 ms at 41.2 Hz, because its
computer is slower. The lowest pitch that is found is 30 Hz, with a window of 267 ms, and that took
8.6 to 8.8 ms here. `a_frame_at_cycle_zoom_takes_under_8_ms` now covers it too. Now it is 3.3 ms at
30 Hz, 2.8 ms at 41.2 Hz, 1.7 ms at 110 Hz and 1.6 ms without a pitch. 840 pictures from before and
after are the same in every cell. What took the time, at 30 Hz:

- `harmonic_amplitudes` called sine and cosine for every sample and harmonic: 3.1 ms, now 0.2 ms.
- `analyze_frame` measured all 2,000 peaks of the noise to use 64 of them, and planned its
  transform for every picture: 1.7 ms, now 0.3 ms. It now measures the strongest first, and
  `Stft` keeps the plans for powers of two.
- `LineWidget` drew one line per sample: 0.8 ms, now 0.2 ms with one line per column of dots.
- The sums of the partials and the trigger: 1.6 ms, now 1.2 ms.

A new test also checks that the thread does not compute an equation that a newer one has replaced.
Peaks of exactly the same height are now sorted by frequency (`peaks.rs`). Their order depended on
how many were sorted, so fewer terms were not always the first ones of many.
`drums_have_no_fundamental` could read the screen in the middle of a redraw, and failed once. It now
waits for the status row, which is drawn last.

**Tests checked by breaking the code on purpose**: 16 changes to the trigger, the fit, the text
while playing, the cursor and the swap of the sound. Eleven made a test fail at once. Four
did only after tests were added for them: a start before the song, a fit that makes it worse,
the text while playing, and the cursor on the plot. One stays unnoticed: without a new
request number in `stop`, the equation is computed in vain, but still not heard.

**Seen in tmux** (`--no-audio`, stems from the real model, 160×45 and 100×30, bass)

- "Let It Die" from 2:00, the D#2 at 0:21: four whole periods of 78.5 Hz, 51 ms. Three captures
  within 0.4 s while playing show the same shape in the same place, a little lower each time as
  the note fades. The model covers the wave, residual −24 to −53 dB, and the bars fall from the
  first to the sixth harmonic. With K = 1 the residual rises from −26.9 to −19.5 dB, and the
  second curve becomes visible.
- Between the notes: a flat line, "no pitch", and amplitudes of 0.00002.
- "Aces High" from 0:20: four periods at 111.2 Hz, residual −31.6 dB. The second harmonic is
  the strongest. The equation fits the width at both sizes.
  While it plays, 14 captures from 6.4 to 6.8 s show the same two humps in the same place during
  each held note. Each new pick of the string, about every 0.1 s, changes the wave for a moment.
- `e` gives the badge within 1.5 s. Quitting gives status 0.

Aces High, paused at 6.7 s of the range, left 100 columns (without empty rows):

```text
▌▸Bass
▌      ⣀⣀⡀                                     ⣀⡀                                     ⢀⣀⣀
▌    ⣠⠞⠁ ⠙⢷⣄                ⣀⣀⡀              ⡴⠋⠁⠈⠳⣄                ⣠⣲⣶⣄              ⡴⠋ ⠈⠻⣆
▌   ⣰⠃     ⠹⣦             ⢀⣜⡥⠖⢿⣆            ⡼⠁    ⠈⢳⡀             ⣾⠋  ⠹⣆            ⡜     ⠈⢳⡄
▌  ⢰⠃       ⠙⣷⡀          ⢀⣾⠋   ⠹⡆          ⡸⠁       ⢻⡄           ⣼⠃    ⠹⡄          ⡼⠁       ⠻⣆
▌ ⢠⡏         ⠘⣷⡄        ⢀⡾⠁     ⢻⡄        ⢰⠃         ⠻⣆         ⣸⠃      ⢻⡀        ⢰⠃         ⠹⣦
▌ ⡾           ⠈⢟⡄      ⢀⡾⠁       ⢷       ⢀⡏           ⠹⣆       ⢠⠏       ⠈⢧       ⢀⡏           ⠙⣧⡀
▌⣸⠃            ⠈⢿⢆    ⢀⡾⠁        ⠘⣇      ⡼             ⠹⣧     ⢀⠏         ⠘⡆      ⡼             ⠘⢷⡀
▌⡏               ⠻⣧⣄⢀⣠⠞           ⠸⡄    ⢠⠃              ⠘⢷⡄  ⢠⠎           ⠹⡄    ⢰⠃              ⠈⠻⣦⣀
▌                 ⠈⠓⠛⠁             ⠹⡄  ⢀⠏                ⠈⠛⠷⠾⠋             ⠹⡄  ⢠⠏
▌                                   ⠹⣄⣠⠎                                    ⠙⢦⡤⠏
▌ at 0:06.722  x(t) ≈ 0.18·cos(2π·222.0t − 2.45) + 0.05·cos(2π·109.7t − 1.40) + 0.04·cos(2π·333.1t −
▌ K = 8 · residual −31.6 dB · window 36.0 ms (4 periods) · Δf = 27.8 Hz · f₀ = 111.2 Hz (A2)
▌        ▃▃▃▃▃▃▃
▌        ███████
▌▂▂▂▂▂▂▂ ███████
▌███████ ███████ ▇▇▇▇▇▇▇
▌███████ ███████ ███████
▌███████ ███████ ███████
▌███████ ███████ ███████ ▆▆▆▆▆▆▆
▌███████ ███████ ███████ ███████         ▁▁▁▁▁▁▁
▌███████ ███████ ███████ ███████ ▇▇▇▇▇▇▇ ███████
▌███████ ███████ ███████ ███████ ███████ ███████ ▇▇▇▇▇▇▇
▌  f₀      2f₀     3f₀     4f₀     5f₀     6f₀     7f₀     8f₀     9f₀    10f₀    11f₀    12f₀    13f₀
```
