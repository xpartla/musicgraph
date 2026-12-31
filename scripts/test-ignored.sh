#!/usr/bin/env bash
# Runs the ignored tests that need nothing special: performance tests and slow
# suites. The others are told apart by name:
#   real_*           needs recordings       (scripts/test-real.sh)
#   needs_model_*    needs the model        (as does every ignored test in mg-separate)
#   needs_device_*   needs a sound device   (run by hand)
# Prints the measured times too.
# Usage: scripts/test-ignored.sh
set -euo pipefail

cd "$(dirname "$0")/.."
cargo test --workspace --exclude mg-separate --release -- \
  --ignored --show-output --skip real_ --skip needs_model_ --skip needs_device_
