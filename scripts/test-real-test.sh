#!/usr/bin/env bash
# Tests for test-real.sh: its refusals, which happen before anything is built,
# and which tests it selects, with a fake cargo.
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

# Selects from the ignored tests in FAKE_TESTS the way the Rust test runner does:
# filters and skips match any part of a name.
mkdir "$dir/bin" "$dir/songs"
touch "$dir/songs/a.wav"
cat >"$dir/bin/cargo" <<'F'
#!/usr/bin/env bash
while (($#)) && [[ $1 != -- ]]; do shift; done
shift
filters=() skips=()
while (($#)); do
  case "$1" in
    --skip) skips+=("$2"); shift ;;
    --ignored) ;;
    *) filters+=("$1") ;;
  esac
  shift
done
selected=()
for test in $FAKE_TESTS; do
  wanted=0
  for filter in "${filters[@]}"; do [[ $test == *"$filter"* ]] && wanted=1; done
  for skip in "${skips[@]}"; do [[ $test == *"$skip"* ]] && wanted=0; done
  ((wanted)) && selected+=("$test")
done
echo "running ${#selected[@]} tests"
echo "selected: ${selected[*]}."
F
chmod +x "$dir/bin/cargo"
select_from() { PATH="$dir/bin:$PATH" FAKE_TESTS="$1" with "$dir/songs"; }

others="needs_device_the_clock_runs_at_real_time needs_model_real_stems fast_enough"
label="only the recording tests are selected"
expect 0 "selected: real_a tests::real_b." select_from "real_a $others tests::real_b"
label="the recording tests are counted"
expect 0 "2 real-recording test(s) passed." select_from "real_a $others tests::real_b"
label="other tests do not count as recording tests"
expect 1 "no real_* tests were run" select_from "$others"
finish
