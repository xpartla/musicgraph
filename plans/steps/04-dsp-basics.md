# Step 04 — DSP basics

Status: done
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

- **Frames are not padded.** Frame `i` of `stft` covers `i·hop .. i·hop + n_fft`,
  and samples after the last whole frame are dropped. A signal shorter than
  `n_fft` has no frames. To cover a whole signal evenly (step 15 needs this),
  pad it with `n_fft` zeros at both ends and cut them off after `istft`; a test
  does exactly that. `istft` fades the first and last few samples, where the
  window is almost zero, so that edited spectra do not blow up there.
- **`stft` keeps every spectrum in memory**: 423 MB for ten minutes at 4096/1024.
  Whole-song analyses should call `Stft::forward` frame by frame instead.
- **Peak frequencies need more than a parabola.** A parabola on the log magnitude
  of a Hann window puts 440.2 Hz about 0.1 Hz off, and the limit is 0.05 Hz.
  After the parabola, `peaks.rs` looks for the offset that would have produced it,
  using the known shape of the window. Amplitude and phase use the same offset.
- **Zero-padding.** `Stft::zero_padded(window_len, n_fft)` with
  `spectral_peaks_into(.., n_fft, window_len, ..)` is what step 15 needs for its
  padded frames; the four-argument `spectral_peaks` assumes no padding, and would
  report wrong amplitudes and phases. With padding, the window's side lobes
  (−31 dB and lower) appear as peaks of their own. Without padding they do not.
- **Phase** is that of a cosine: `A·cos(2πft + φ)`, `t = 0` at the window start.
- **Envelope columns are widened to whole 256-sample blocks**, because the pyramid
  does not keep the samples. "Equals brute force" is tested over those columns;
  when the edges fall on blocks the result is exact. An edge within 1e-6 blocks
  of a block edge counts as lying on it. The test first used a wider tolerance than
  the code and failed now and then; both now use the same constant, and the input
  that showed it is a fixed case. Columns outside the signal
  are `(0.0, 0.0)`, so the number of columns is always the one asked for.
- **Audio with several channels** goes into `EnvelopePyramid::from_interleaved`, which
  keeps the lowest and highest sample of any channel. A mono mix would lose sound
  that is opposite in two channels. It was added by a bug fix after this step.
- **`rms_db` of silence is minus infinity**, not a floor value.
- **`find_trigger`** takes the period as `f32` frames (sample rate ÷ f0). It takes
  off the filter's delay, so the result is where the fundamental itself crosses
  zero. Crossings in the first half period and in about
  the last half period of the signal are not found; the next or the previous one
  is returned instead.
- **Step 18: follow the wave from the previous trigger.** Almost exactly halfway
  between two crossings, rounding decides which is nearer, so calls at fixed steps
  of one period can jump by a period now and then. Asking for one period after the
  previous result does not.
- **Allocation.** `Stft::forward`, `spectral_peaks_into`, `query_into`, the filters
  and `find_trigger` do not allocate once their buffers have grown.
- **Outside "Owns":** `mg-dsp` has `symphonia` as a dev-dependency. The recordings
  are MP3 files and the decoder of step 02 was being written at the same time.
  Once that is merged, the test's `decode` helper can call `mg-io` instead.
- **Measured in release:** pyramid for ten minutes 17 ms (limit 200 ms), 400-column
  query 0.05 ms, 25 800 transforms of 4096 (ten minutes at hop 1024) 0.17 s,
  64 peaks from noise 0.04 ms, one trigger at 41 Hz 0.04 ms.
- **Real recordings:** both pass (finite, not flat, equal to brute force). Over 200
  columns the height runs from 0.001 to 2.105 for "Let It Die" (245 s, −12.5 dB)
  and from 0.490 to 1.997 for "Aces High" (270 s, −12.8 dB).
- No tmux run: this step has no "End-to-end" section and nothing on screen.
