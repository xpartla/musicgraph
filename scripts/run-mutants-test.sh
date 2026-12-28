#!/usr/bin/env bash
# Tests for run-mutants.sh against a fake cargo.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
source "$here/test-lib.sh"

dir="$(mktemp -d -t mg-test-XXXXXX)"
trap 'rm -rf "$dir"' EXIT
cat >"$dir/cargo" <<'F'
#!/usr/bin/env bash
echo "cargo $*"
mkdir -p "$MG_MUTANTS_OUT/mutants.out"
printf "$FAKE_MISSED" >"$MG_MUTANTS_OUT/mutants.out/missed.txt"
exit "$FAKE_EXIT"
F
chmod +x "$dir/cargo"
touch "$dir/diff"
run() { # fake exit code, fake survivors, arguments...
  local code="$1" missed="$2"
  shift 2
  (cd "$here/.." && PATH="$dir:$PATH" MG_MUTANTS_OUT="$dir/out" GITHUB_STEP_SUMMARY="$dir/summary" \
    FAKE_EXIT="$code" FAKE_MISSED="$missed" "$here/run-mutants.sh" "$@")
}
expect 0 "--in-diff $dir/diff" run 0 "" changed 0/4 "$dir/diff"
expect 0 "--package mg-tui" run 0 "" full 1/8
expect 0 "--shard 1/8" run 3 "" full 1/8
expect 1 "1 survivor(s)" run 2 "src/a.rs:1: replace f\n" full 1/8
expect 1 "1 survivor(s)" run 0 "src/a.rs:1: replace f\n" full 1/8
for code in 1 4 5 6 70; do expect 1 "exit code $code" run "$code" "" full 1/8; done
expect 2 "changed" run 0 "" changed 0/4 "$dir/missing"
expect 0 "Mutation testing, shard 1/8" cat "$dir/summary"
finish
