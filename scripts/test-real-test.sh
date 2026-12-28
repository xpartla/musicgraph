#!/usr/bin/env bash
# Tests for the refusals of test-real.sh; they happen before anything is built.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
source "$here/test-lib.sh"

dir="$(mktemp -d -t mg-test-XXXXXX)"
trap 'rm -rf "$dir"' EXIT
with() { MUSICGRAPH_ASSETS="$1" "$here/test-real.sh"; }
expect 1 "no folder" with "$dir/missing"
expect 1 "no recordings" with "$dir"
touch "$dir/notes.txt"
mkdir "$dir/folder.wav"
expect 1 "no recordings" with "$dir"
finish
