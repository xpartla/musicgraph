# Step 15 — Sinusoidal model and resynthesis

Status: todo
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

## Decisions

(fill in)
