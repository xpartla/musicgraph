# Step 06 — ONNX stem separation

Status: done
Wave: 1 · Depends on: 01, 23 · Parallel with: 02, 03, 04, 07, 22
Owns: `crates/mg-separate/`, `.github/workflows/model-tests.yml`, the runtime-library part of `scripts/package-release.sh`

## Goal

Implement `Separator` for the 6-stem Demucs model, running through ONNX Runtime
from Rust. No Python anywhere. This is the highest-risk step; start it first.

## Tasks

1. Spike, time-boxed. Evaluate, in this order, and record the choice:
   - the Rust implementation in https://github.com/HRSadeghi/demucs-onnx
     (claims to cover `htdemucs_6s`)
   - https://github.com/Valkyra-Labs/charon-audio (4-stem only per its README)
   - https://crates.io/crates/stem-splitter-core
   - own implementation over `ort`
   Criteria: supports the 6-stem model, builds on Ubuntu 22.04, permissive
   licence, small dependency surface. Reusing a crate is preferred; vendoring
   ideas from one is fine with attribution.
2. Model handling: default model `htdemucs_6s` from
   https://huggingface.co/StemSplitio/htdemucs-6s-onnx . Download on first use
   to `~/.cache/musicgraph/models/`, verify a pinned SHA-256, resume or retry on
   failure. `--model <path>` style override in the API. A 4-stem `htdemucs`
   export is the configured fallback.
3. Inference following Demucs's own procedure: normalise by the mix's mean and
   standard deviation, split into segments of the model's length (about 7.8 s)
   with 25 % overlap, cross-fade with a triangular window, pad the edges, undo
   the normalisation. Check whether the chosen export has the STFT inside the
   graph or expects it outside.
4. Map output channels to `StemId` from the model's metadata (expected order:
   drums, bass, other, vocals, guitar, piano — verify, do not assume).
5. Progress callback once per segment. Thread count defaults to physical cores.
6. Optional `cuda` cargo feature, off by default.
7. Example: `cargo run -p mg-separate --release --example separate -- in.wav outdir/`
   (may depend on `hound` directly to stay independent of step 02).

## Acceptance

- Builds and runs on Ubuntu 22.04 on CPU with no Python installed.
- Synthetic sanity test (ignored by default because it downloads the model):
  mix a 55 Hz harmonic bass line with periodic noise bursts. The bass stem
  correlates more with the bass line than with the bursts; the drums stem the
  reverse.
- Output stems have the same length and sample alignment as the input.
- Same input twice gives the same output.
- Missing model with no network gives a clear error naming the expected path.
- The example prints the real-time factor; record it in "Decisions".
- For the milestone review (does not block merging): stems from a real track sound plausible.

## End-to-end

- Run the `separate` example on a 30-second range of each recording in the
  assets folder. Confirm six stems are written, they have the right length,
  and none is silent or clipped (print peak and RMS per stem). Record the
  real-time factor and the per-stem levels in "Decisions".
- CI: the default workflow must build this crate, so ONNX Runtime has to link
  on a clean Ubuntu 22.04 runner with no manual setup. Model tests stay
  `#[ignore]`.
- Add `.github/workflows/model-tests.yml`: runs on manual dispatch and on pull
  requests that change `crates/mg-separate/` or the workflow file itself. It
  restores the model from a cache keyed by its hash (downloading it on a
  miss) and runs `cargo test -p mg-separate -- --ignored`. It will therefore
  run on your own pull request; confirm it is green. (A new workflow cannot be
  dispatched by hand until it exists on the default branch.)
- Release packaging: if the binary needs the ONNX Runtime library at run time
  (dynamic loading), extend `scripts/package-release.sh` so the archive ships
  it next to the binary, and make the program look there first. Confirm the
  `package` job's archive runs on a machine without your build tree.
- No tmux run: this step has no interactive program.

## Notes

- Known hazard: prebuilt ONNX Runtime static libraries can fail to link on
  Ubuntu 22.04 with unresolved `__isoc23_*` symbols, because they were built
  against a newer glibc. If that happens, use `ort`'s dynamic-loading mode with
  the official ONNX Runtime release library and document where it is fetched.
- CUDA under WSL2 needs the user's CUDA and cuDNN install; do not make it a
  requirement.
- The 6-stem model's piano stem is weak, and its other stems score slightly
  lower than the 4-stem model. That trade is accepted for a guitar lane.

## Decisions

**What was chosen**

- **Own implementation over `ort`.** The candidates were read, not built:

  | Candidate | Why not |
  |---|---|
  | HRSadeghi/demucs-onnx (Rust, MIT) | covers `htdemucs_6s`, but only with its own split graph, which has to be exported with Python; not on crates.io; links the static library that fails on Ubuntu 22.04 |
  | charon-audio 0.1.2 | its README rules out `htdemucs_6s` |
  | stem-splitter-core 1.3.0 | 6 stems are still on its to-do list; the largest set of dependencies |

- **Model:** `htdemucs_6s.onnx` from StemSplitio/htdemucs-6s-onnx, 258 MB, at a
  fixed revision, SHA-256
  `48f8e84945579f8ab340e083339e9221e03785dbe733a52c388200b6d3ca779a`.
  Waveform in, waveforms out: the STFT is inside the graph, so `realfft` is no
  longer a dependency.
- **Fallback:** `HTDEMUCS` (4 stems) can be selected with
  `OnnxSeparator::model`. It is never used silently, because lanes and cache
  keys would change. It has not been run.
- **Output order** is drums, bass, other, vocals, guitar, piano. The model file
  carries no names. The order is that of the checkpoint it was exported from.
  The synthetic test confirms bass and drums; the recordings fit the rest, but
  telling vocals from guitar for certain takes a listener.
- **Procedure** as in Demucs, without its random shifts. The mean of the mix is
  added to every stem, also as in Demucs. If the two channels cancel each other
  out, the level comes from the single samples, not from their average.

**ONNX Runtime**

- Loaded at run time, version **1.28.1**, with `ort` lowered to `api-28`. It is
  the last official Linux build without telemetry. From 1.29 on the library
  contains an uploader that sends usage events to Microsoft; `ort` can only turn
  off part of it, the rest needs an environment variable set before the program
  starts. Read `Privacy.md` in the archive before raising the version.
- Looked for next to the program, then at `ORT_DYLIB_PATH`, then in
  `~/.cache/musicgraph/runtime/`, where it is downloaded from Microsoft's GitHub
  release (9 MB) and checked. The release archive ships it with its licence
  texts and grows by about 9 MB.
- The `cuda` feature compiles. It has not been run: it needs a GPU build of the
  library, given by `ORT_DYLIB_PATH`.

**Memory and speed** (i5-12500H, 8 threads, other builds running)

- With the default settings one segment took the process to **6.2 GB** and a
  second one to **8.2 GB**. The optimiser computes 4 GB of constants in advance,
  and the memory arena keeps what each run used. Both are now off, and so is the
  memory pattern. That costs about a quarter in speed.

  | Input | Real-time factor | Peak memory of the process |
  |---|---|---|
  | Let It Die, 1:00 to 1:30 | 1.13 | 1.52 GB |
  | Aces High, 1:00 to 1:30 | 1.18 | 1.44 GB |
  | Let It Die, all 245 s | 0.79 | 1.99 GB |

  Loading takes about 10 s, which weighs more on short ranges. The peak is about
  1.4 GB plus the stems themselves, 2.1 MB per second of audio.
- The model is freed before `separate` returns, and a second separation in the
  same process waits for the first.

**Levels** (peak, RMS). Six stems each time, all as long as the input:

| Stem | Let It Die 1:00 to 1:30 | Aces High 1:00 to 1:30 | Let It Die, whole |
|---|---|---|---|
| mix | 0.477, -23.2 dB | 1.018, -11.6 dB | 1.110, -12.0 dB |
| drums | 0.288, -36.8 dB | 0.912, -19.5 dB | 1.327, -18.9 dB |
| bass | 0.001, -90.5 dB | 0.326, -20.7 dB | 0.654, -18.7 dB |
| other | 0.001, -90.2 dB | 0.043, -61.4 dB | 0.174, -43.3 dB |
| vocals | 0.306, -29.8 dB | 0.774, -18.0 dB | 1.000, -20.7 dB |
| guitar | 0.308, -25.2 dB | 0.585, -18.5 dB | 0.972, -18.0 dB |
| piano | 0.001, -86.9 dB | 0.070, -63.4 dB | 0.010, -69.7 dB |
| mix minus all stems | 0.051, -48.1 dB | 0.224, -33.2 dB | 0.276, -36.2 dB |

- Nothing is exactly silent, but in the first range bass, other and piano are at
  about -90 dB, inaudible. The bass is there in the song as a whole; piano stays
  below -60 dB everywhere.
- In the real-recording test (10 s from 1:00) the mix minus all stems lies
  22.7 dB and 22.2 dB below the mix. The test asks for 12 dB. Two runs are
  identical and nothing is shifted.
- In both 30-second ranges no stem reaches 1.0. **Over a whole song one can**: the
  drums reach 1.33, in a mix that itself reaches 1.11. A 16-bit file clips such
  peaks, which matters to step 09.

**For steps 09 and 14**

- `OnnxSeparator::new()?` implements `Separator`; `model_id()` is meant for the
  cache key. Call `prepare` first to show the progress of the download, about
  270 MB; `separate` downloads too, but without saying so.
- Input must be 44.1 kHz with one or two channels. The stems are always stereo.

### Contract changes

Additive: the folder `runtime/` in the cache layout, also in PLAN.md section 4.
