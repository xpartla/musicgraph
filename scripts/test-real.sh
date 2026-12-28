#!/usr/bin/env bash
# Runs every test that reads real recordings (named real_*, marked #[ignore]).
# Fails when there are no recordings or no such tests, so it cannot pass by
# testing nothing.
# The filter matches any part of a name, so the tests that need something else
# (see test-ignored.sh) are left out by name.
# Usage: [MUSICGRAPH_ASSETS=<folder>] scripts/test-real.sh
# The default folder is assets/ in the main checkout, because worktrees have none.
set -euo pipefail

cd "$(dirname "$0")/.."
assets="${MUSICGRAPH_ASSETS:-$(git worktree list --porcelain | sed -n '1s/^worktree //p')/assets}"
[[ -d $assets ]] || { echo "no folder of recordings at $assets" >&2; exit 1; }
assets="$(cd "$assets" && pwd)"
count="$(find "$assets" -maxdepth 1 -type f -regextype posix-extended \
  -iregex '.*\.(aac|flac|m4a|mp3|oga|ogg|wav)' -printf x | wc -c)"
((count > 0)) || { echo "no recordings in $assets" >&2; exit 1; }
echo "Testing with $count recording(s) from $assets"

log="$(mktemp -t mg-real-XXXXXX)"
trap 'rm -f "$log"' EXIT
MUSICGRAPH_ASSETS="$assets" cargo test --workspace --release -- \
  --ignored real_ --skip needs_model_ --skip needs_device_ 2>&1 | tee "$log"
ran="$(awk '/^running [0-9]+ tests?$/ { n += $2 } END { print n + 0 }' "$log")"
((ran > 0)) || { echo "no real_* tests were run" >&2; exit 1; }
echo "$ran real-recording test(s) passed."
