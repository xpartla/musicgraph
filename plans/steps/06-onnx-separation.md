# Step 06 — ONNX stem separation

Status: todo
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

(fill in: chosen implementation, model file and hash, linking mode, real-time factor)
