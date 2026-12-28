#!/usr/bin/env bash
# Tests for run-mutants.sh against a fake cargo.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
source "$here/test-lib.sh"

dir="$(mktemp -d -t mg-test-XXXXXX)"
trap 'rm -rf "$dir"' EXIT
# It starts a "test program" the way cargo does, which reports its memory limit.
cat >"$dir/cargo" <<'F'
#!/usr/bin/env bash
echo "cargo $*"
mkdir -p "$MG_MUTANTS_OUT/mutants.out/log"
echo "$FAKE_LOG" >"$MG_MUTANTS_OUT/mutants.out/log/src__a.rs_line_1.log"
${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER:-} bash -c 'echo "test program limit: $(ulimit -v) kB"'
echo "build limit: $(ulimit -v)"
printf "$FAKE_MISSED" >"$MG_MUTANTS_OUT/mutants.out/missed.txt"
exit "$FAKE_EXIT"
F
chmod +x "$dir/cargo"
touch "$dir/diff"
export FAKE_LOG=""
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
# Only test programs are limited. A compiler out of memory would look like a mutant
# that does not compile, which nobody is told to look at.
expect 0 "test program limit: 4194304 kB" run 0 "" full 1/8
expect 0 "test program limit: 4194304 kB" run 0 "" changed 0/4 "$dir/diff"
expect 0 "build limit: $(ulimit -v)" run 0 "" full 1/8
label="a mutant that ran out of memory is listed" FAKE_LOG="memory allocation of 9 bytes failed" \
  expect 0 "src__a.rs_line_1.log" run 0 "" full 1/8
expect 3 "" "$here/limit-memory.sh" bash -c "exit 3"
for code in 1 4 5 6 70; do expect 1 "exit code $code" run "$code" "" full 1/8; done
expect 2 "changed" run 0 "" changed 0/4 "$dir/missing"
expect 0 "Mutation testing, shard 1/8" cat "$dir/summary"
finish
