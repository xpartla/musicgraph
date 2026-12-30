# Step 15 — Sinusoidal model and resynthesis

Status: done
Wave: 2 · Depends on: 04 · Parallel with: 05, 08, 09, 10
Owns: `crates/mg-analysis/src/sinusoid.rs`

## Goal

The maths behind "the equation": estimate the K strongest sinusoids in a
window, print them as one line, rebuild audio from only those K terms, and
measure what is left over. Step 18 wires this into the UI and the engine.

## Tasks

1. `analyze_frame(window, sr, k) -> Vec<Partial>`: Hann window, zero-pad to at
   least twice the length, take the K largest spectral peaks using
   `mg-dsp::peaks`. Sorted by amplitude, strongest first. Phase is referenced
   to the start of the window, so the printed equation is valid with t = 0 at
   the window start.
2. `resynthesize(mono, sr, k) -> Vec<f32>`: STFT (4096, hop 1024); in each
   frame keep only the main lobes (±2 bins for Hann) of the K largest peaks,
   zero everything else, inverse STFT with overlap-add. Output has the same
   length and alignment as the input. As K grows this converges to the input.
3. `residual_db(original, model) -> f32`: 10·log₁₀(Σ(x − x̂)² ÷ Σx²), so more
   negative is better. Returns 0 dB for silent input.
4. `frame_residual_db(window, sr, k) -> f32`: the same measure for a single
   window, computed from bin energies, cheap enough to call every UI frame.
5. `format_equation(partials, max_width) -> String`, for example
   `x(t) ≈ 0.31·cos(2π·440.2t + 0.40) + 0.12·cos(2π·880.4t + 1.10) … +6 more`.
   Rules: amplitudes to 2 decimals, frequencies to 1, phases to 2 in radians;
   terms are dropped from the end to fit `max_width` display columns, and the
   count of dropped terms is shown.
6. `harmonic_amplitudes(window, sr, f0, n) -> Vec<f32>`: amplitude at each
   multiple of a known fundamental, for the harmonic bars.
7. `resynthesize` must handle 10 minutes of mono audio in under 2 s in release
   (it reruns whenever the user changes K).

## Acceptance

- A 440 Hz sine of amplitude 0.5: one partial at 440.0 ± 0.1 Hz, amplitude
  0.5 ± 0.01.
- Evaluating the printed equation's terms numerically over the window
  reproduces a two-sine test signal with error below −40 dB (this checks
  the phase convention).
- `resynthesize` with K = 1 on a pure sine leaves a residual below −60 dB.
- On a harmonic tone with ten harmonics, the residual is non-increasing as K
  goes 1, 2, 4, 8, 16, and below −40 dB at K = 16.
- On seeded white noise at K = 8 the residual is worse than −3 dB (the model
  honestly fails on noise).
- `format_equation` never exceeds `max_width`; with zero partials it returns
  `x(t) ≈ 0`.
- `harmonic_amplitudes` on a tone with known harmonic levels is within 1 dB.

## Notes

- This is masked STFT resynthesis, not partial tracking. It is simple, works
  on any signal including drums, and has an exact, explainable residual.
- For time-varying frequency the correct phase is the integral of frequency;
  within one short window, constant frequency is the stated approximation.

## Contract changes

Additive only, also in `plans/PLAN.md` section 4: `sinusoid::frame_residual_db`
and `sinusoid::harmonic_amplitudes`, the functions of tasks 4 and 6.

## Decisions

- **A main lobe is every bin within 2.0 bins of the refined peak frequency**, not
  the loudest bin and two on each side. That second reading takes in one side
  lobe on one side only, and a sine between two bins then stays at −52 dB.
- **A pure sine at K = 1:** 440 Hz, the signal of the acceptance list, leaves
  −61.9 dB. Over 60 frequencies from 440 to 462 Hz the worst is −59.1 dB. The
  review tried 750 frequencies from 30 Hz to 22 kHz: about 40 % are above −60 dB,
  the worst from 60 Hz up is −59.1 dB, and below that it reaches −51.9 dB (30 Hz).
  That is the limit of 4096/1024 frames with ±2 bins; wider lobes make it worse.
  Approved by the user on 2026-12-30: the −60 dB limit applies to the 440 Hz test
  tone only.
- **More terms can cost a trace.** Each frame gets closer with every term, and so
  `frame_residual_db` never grows with K; the test is exact. In `resynthesize` the
  frames overlap, and what one leaves out can cancel what its neighbour leaves
  out. The largest rise known is 0.19 % of the signal's energy, in a mix of low
  tones 590 samples long. The signals of the property test rose by up to 0.094 %
  in 60 000 cases of the review. Approved by the user on 2026-12-30: the error of
  the rebuilt sound may rise by up to 0.5 % of the signal's energy when terms are
  added. The property test allows that much and no more. (It allowed 0.01 % at
  first, which three of the 60 000 cases exceeded; one is now a fixed test.) On the
  ten harmonics there is no rise.
- **All peaks give the input back.** Between peaks lie bins that belong to none, so
  a frame with fewer than K peaks is kept whole. Noise needs
  between 512 and 900 peaks.
- **Ends of the signal.** `resynthesize` pads both ends. If up to 32 partials
  describe the outermost 1024 samples to better than −20 dB, the padding continues
  them; otherwise it is silent. Without this a tone that is cut off at the ends
  of the range could not be one sinusoid there.
- **Side lobes are not partials.** Zero-padding makes them show up as peaks.
  `analyze_frame` drops a peak that is no higher than the side lobes of the
  stronger ones at that place, and anything 100 dB below the strongest. A pure sine
  is therefore one term for any K.
- **Sound near 0 Hz has no peak, only side lobes.** An offset, or a tone with less
  than about one period in the window, used to give up to eight invented partials.
  Now the height of the spectrum near 0 Hz also sets a limit, 4.5 times that of a
  peak 1.5 bins up, measured over tones of 0 to 2 periods in all phases. Tests:
  `sound_near_zero_hertz_invents_no_partials`. The price: next to a strong offset
  or low tone, weak partials a few bins up are left out as well.
- **Samples that are not finite count as zero** in `resynthesize` and
  `harmonic_amplitudes`, and louder ones than 1e30 are limited, so that no sum
  becomes infinite. The review found NaN in `harmonic_amplitudes`. Tests:
  `samples_that_are_not_finite_count_as_zero`, `extreme_levels_stay_finite`.
- **Speed:** ten minutes of noise take 0.6 s at K = 1 and 1.0 s at K = 64, on up to
  four threads (2.4 s at K = 64 on one, over the limit). Spectra are held for 6 s
  of sound per thread. The three per-picture functions together take 2.7 ms for
  4095 samples and K = 64.
- **For step 18:**
  - K must stay at 64 or less. At K = 256 ten minutes take 2.1 to 2.2 s, over the
    limit of 2 s.
  - `analyze_frame` needs two periods in the window. With the fixed 20 ms window a
    tone below about 100 Hz is left out or has the wrong frequency.
  - `frame_residual_db` counts side lobes as missing. With a whole number of
    periods, a pure sine gives −78 dB (440 Hz, 401 samples). With the fixed 20 ms
    window it gives −34 dB.
  - `format_equation` has two decimals, as specified, so in a quiet stem terms
    can read `0.00`.
  - Phases use the minus sign `−` (U+2212). A line that does not fit even without
    terms is cut and ends in `…`.
  - The offset of a signal (0 Hz) is never a term, and neither are its side lobes.
- **Real stems.** The real-recordings test uses the dev-dependencies `mg-io` and
  `mg-separate`, which `mg-analysis` already has from other steps. It
  separates ten seconds of each recording, so it loads the model.
- **Real recordings**, seconds 60 to 70, residual in dB at K = 1, 8, 64:

  | Stem | Let It Die | Aces High |
  |---|---|---|
  | drums | −0.2, −0.9, −3.7 | −3.6, −6.5, −9.4 |
  | bass | −1.6, −3.7, −6.5 | −5.9, −19.8, −20.9 |
  | other | −5.6, −10.0, −11.8 | −0.3, −0.8, −1.3 |
  | vocals | −2.8, −6.3, −10.7 | −3.1, −9.1, −13.4 |
  | guitar | −5.2, −15.2, −22.4 | −1.1, −3.7, −13.3 |
  | piano | −2.1, −4.8, −7.5 | −1.1, −2.2, −3.4 |

- No tmux run: this step has no "End-to-end" section and nothing on screen.
