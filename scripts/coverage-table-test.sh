#!/usr/bin/env bash
# Tests for coverage-table.sh, stub-files.sh and check-mutant-exclusions.sh, on
# a small made-up project.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
source "$here/test-lib.sh"

root="$(mktemp -d -t mg-test-XXXXXX)"
trap 'rm -rf "$root"' EXIT
export MG_ROOT="$root"
mkdir -p "$root"/crates/{mg-core,mg-dsp,mg-e2e,musicgraph}/src
echo '//! Nothing here.' | tee "$root/crates/mg-dsp/src/lib.rs" >"$root/crates/mg-e2e/src/lib.rs"
printf '/// Not implemented yet.\nfn main() {\n}\n' >"$root/crates/musicgraph/src/main.rs"
core="$root/crates/mg-core/src/lib.rs"
{ echo 'pub fn f() {'; for _ in $(seq 18); do echo '    x();'; done; echo '}'
  printf '\n#[cfg(test)]\nmod tests {\n    fn t() {\n    }\n}\n'; } >"$core"

# lcov <covered of the 20 shipped lines>; the five test lines are always covered.
lcov() {
  echo "SF:$core"
  for n in $(seq 1 20); do echo "DA:$n,$((n <= $1 ? 3 : 0))"; done
  for n in $(seq 22 26); do echo "DA:$n,1"; done
  printf 'end_of_record\nSF:%s\nDA:2,0\nend_of_record\n' "$root/crates/musicgraph/src/main.rs"
}
table() { lcov "$1" >"$root/lcov.info"; "$here/coverage-table.sh" "$root/lcov.info"; }

expect 0 "| mg-core | 20 | 85.0 % | 85 % | pass |" table 17
# 21 of 25 lines with the tests counted would be 84 %; without them it is 80 %.
expect 1 "| mg-core | 20 | 80.0 % | 85 % | FAIL |" table 16
expect 0 "| mg-dsp | 0 | - | 85 % | skipped: no code yet |" table 20
expect 0 "| musicgraph | 0 | - | 70 % | skipped: no code yet |" table 20
echo 'pub fn g() {}' >>"$root/crates/mg-dsp/src/lib.rs"
expect 1 "nothing was measured" table 20
echo '//! Nothing here.' >"$root/crates/mg-dsp/src/lib.rs"
printf 'fn main() {\n}\n' >"$root/crates/musicgraph/src/main.rs"
expect 1 "| musicgraph | 1 | 0.0 % | 70 % | FAIL |" table 20
expect 2 "usage:" "$here/coverage-table.sh" "$root/missing"

expect 0 "" "$here/stub-files.sh"
sed -i '1i // Not implemented yet' "$core"
expect 1 "remove those words" "$here/stub-files.sh"
expect 1 "remove those words" table 20

exclusions() { printf 'exclude_re = [\n%s\n]\n' "$1" >"$root/mutants.toml"; "$here/check-mutant-exclusions.sh" "$root"; }
expect 0 "" exclusions "    'replace f', # same result either way"
expect 1 "mutants.toml:2" exclusions "    'replace f',"
expect 1 "mutants.toml:2" exclusions "    'replace f', #"
expect 1 "mutants.toml:2" exclusions 'exclude_globs = ["*"] # everything'
echo '#[mutants::skip]' >>"$core"
expect 1 "not with attributes" exclusions ""
finish
