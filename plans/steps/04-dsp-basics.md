# Step 04 — DSP basics

Status: todo
Wave: 1 · Depends on: 01, 23 · Parallel with: 02, 03, 06, 07, 22
Owns: `crates/mg-dsp/src/{stft,peaks,envelope,filters}.rs`

## Goal

The signal-processing primitives every view and analysis builds on.

## Tasks

1. `stft.rs`: Hann window; a reusable `Stft` planner over `realfft`;
   `forward(frame) -> &[Complex<f32>]`; whole-signal `stft(signal, n_fft, hop)`;
   `istft` with overlap-add and correct window normalisation.
2. `peaks.rs`: `spectral_peaks(spectrum, sr, n_fft, max) -> Vec<Partial>`.
   Local maxima of magnitude, refined by parabolic interpolation on log
   magnitude. Amplitude corrected for the window so a sine of amplitude A
   reports A. Phase referenced to the start of the window.
3. `envelope.rs`: `EnvelopePyramid` — min/max per block at several resolutions
   (base block 256 samples, each level 4× coarser).
   `query(t0, t1, columns) -> Vec<(f32, f32)>` picks the right level.
   Also `rms_db(samples)`.
4. `filters.rs`: biquad low-pass, high-pass and band-pass; `find_trigger(
   samples, around_frame, period_frames) -> usize` returning the nearest
   rising zero crossing of the low-passed signal, for a stable scope display.
5. Benchmarks as ignored tests.

## Acceptance

- `istft(stft(x))` reproduces `x` within 1e-5 away from the edges.
- A 440.2 Hz sine with `n_fft = 4096` is estimated within 0.05 Hz and within
  1 % of its amplitude.
- Two sines at 440 and 660 Hz yield exactly two peaks above −40 dB.
- Pyramid `query` equals a brute-force min/max over the same columns.
- Building the pyramid for a 10-minute mono buffer takes under 200 ms in release.
- `find_trigger` on a 110 Hz harmonic tone returns positions exactly one period
  apart for consecutive calls one period apart (within one sample).
- Empty or too-short input returns empty results, never panics.

## Notes

- Keep these allocation-free on the hot path: callers pass scratch buffers or
  hold a planner. The UI calls them every frame.

## Decisions

(fill in)
