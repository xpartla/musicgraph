#!/usr/bin/env bash
# Mutation testing. Runs in CI only: it builds extra copies of the project.
#
#   scripts/run-mutants.sh changed <k/n> <diff file>   mutants on the changed lines
#   scripts/run-mutants.sh full <k/n>                  every mutant in the library crates
#
# k/n is the share of the mutants this job tests. Fails when a mutant survives.
# A mutant that makes the tests hang or run out of memory (see limit-memory.sh)
# counts as noticed, and is listed.
set -euo pipefail

mode="${1:-}"
shard="${2:-}"
packages=(mg-core mg-dsp mg-analysis mg-io mg-playback mg-project)
args=()
case "$mode" in
  changed)
    [[ -f ${3:-} ]] || { echo "usage: $0 changed <k/n> <diff file>" >&2; exit 2; }
    args+=(--in-diff "$3")
    scope="lines changed by the pull request" ;;
  full)
    packages+=(mg-tui)
    scope="everything" ;;
  *)
    sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//' >&2
    exit 2 ;;
esac

here="$(cd "$(dirname "$0")" && pwd)"
"$here/check-mutant-exclusions.sh"
stubs="$("$here/stub-files.sh")"
for package in "${packages[@]}"; do args+=(--package "$package"); done
for file in $stubs; do args+=(--exclude "$file"); done

out="${MG_MUTANTS_OUT:-target/mutants}"
rm -rf "$out"
mkdir -p "$out"
status=0
# Limits the test programs only. A compiler that ran out of memory would look like
# a mutant that does not compile, which is not a failure.
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="$here/limit-memory.sh" \
  cargo mutants --config mutants.toml --output "$out" --shard "$shard" \
  --sharding round-robin --jobs 2 "${args[@]}" || status=$?

results="$out/mutants.out"
count() { if [[ -f $results/$1.txt ]]; then grep -c . "$results/$1.txt" || true; else echo 0; fi; }
missed="$(count missed)"
{
  echo "### Mutation testing, shard $shard"
  echo
  echo "Tested $scope in: ${packages[*]}. Stub files are left out."
  echo
  echo "| Caught | Survived | Hung | Did not compile |"
  echo "|---|---|---|---|"
  echo "| $(count caught) | $missed | $(count timeout) | $(count unviable) |"
  for list in missed timeout; do
    if [[ -s $results/$list.txt ]]; then
      printf '\n%s:\n\n```text\n%s\n```\n' "$list" "$(cat "$results/$list.txt")"
    fi
  done
  # These are among the caught ones. The log is named after the mutant's place.
  exhausted="$(grep -rlE "memory allocation of [0-9]+ bytes failed" "$results/log" 2>/dev/null | sed "s|.*/||" | sort || true)"
  [[ -z $exhausted ]] || printf "\nran out of memory:\n\n\`\`\`text\n%s\n\`\`\`\n" "$exhausted"
} | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"

# 0: all caught. 3: some hung, none survived. Anything else is a failure,
# including an exit code of 0 that contradicts the list of survivors.
if ((missed > 0)) || ((status != 0 && status != 3)); then
  echo "Mutation testing failed (exit code $status, $missed survivor(s))." >&2
  exit 1
fi
