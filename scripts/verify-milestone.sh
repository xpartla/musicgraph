#!/usr/bin/env bash
# The check before a release is proposed. Run it on an up-to-date develop.
# Runs everything even after a failure, prints one table, and exits non-zero
# when anything failed.
# Usage: scripts/verify-milestone.sh <A|B|C|D>
set -euo pipefail

milestone="${1:-}"
[[ $milestone =~ ^[ABCD]$ && $# == 1 ]] || { echo "usage: $0 <A|B|C|D>" >&2; exit 2; }
cd "$(dirname "$0")/.."

git fetch --quiet origin develop
head="$(git rev-parse HEAD)"
[[ $head == "$(git rev-parse FETCH_HEAD)" ]] || { echo "check out the tip of origin/develop first" >&2; exit 1; }
[[ -z $(git status --porcelain) ]] || { echo "commit or discard local changes first" >&2; exit 1; }

table=()
failed=0
record() { table+=("| $1 | $2 | $3 |"); [[ $2 != FAIL ]] || failed=1; }
check() { # name, command...
  local name="$1" start=$SECONDS result=pass
  shift
  printf '\n== %s\n' "$name"
  "$@" || result=FAIL
  record "$name" "$result" "$((SECONDS - start)) s"
}

steps_done() { plans/status.sh | grep -E "^ +$milestone +v[0-9.]+ .* COMPLETE$"; }

# The full mutation run happens in CI. Start it now; it works while this
# machine does the rest.
nightly_run() {
  local since run
  since="$(date -u -d '1 minute ago' +%Y-%m-%dT%H:%M:%SZ)"
  gh workflow run nightly.yml --ref develop >&2 || return 1
  for _ in $(seq 1 24); do
    sleep 5
    run="$(gh run list --workflow nightly.yml --event workflow_dispatch --branch develop --limit 20 \
      --json databaseId,createdAt,headSha |
      jq -r --arg since "$since" --arg sha "$head" \
        'map(select(.createdAt >= $since and .headSha == $sha)) | max_by(.createdAt).databaseId // empty')"
    if [[ -n $run ]]; then echo "$run"; return; fi
  done
  echo "the nightly run did not appear" >&2
  return 1
}
nightly="$(nightly_run)" || nightly=""

check "Steps of milestone $milestone are done" steps_done
check "Formatting, lints, tests" make check
check "Real recordings" scripts/test-real.sh
model="${XDG_CACHE_HOME:-$HOME/.cache}/musicgraph/models"
if compgen -G "$model/*.onnx" >/dev/null; then
  check "Model tests" cargo test --release -p mg-separate -- --ignored
else
  record "Model tests" SKIPPED "no model in $model"
fi
check "Performance and slow tests" scripts/test-ignored.sh
if [[ -n $nightly ]]; then
  check "Nightly in CI, run $nightly (all mutants, audit)" gh run watch "$nightly" --exit-status
else
  record "Nightly in CI (all mutants, audit)" FAIL "could not be started"
fi
check "Disk budget" scripts/disk.sh

printf '\nVerification of milestone %s at %s\n\n| Check | Result | Time or note |\n|---|---|---|\n' "$milestone" "${head:0:10}"
printf '%s\n' "${table[@]}"
exit "$failed"
