#!/usr/bin/env bash
# Tests for check-branch-policy.sh.
# Usage: scripts/check-branch-policy-test.sh
set -euo pipefail

script="$(dirname "$0")/check-branch-policy.sh"
failures=0

# expect <exit code> <text the output must contain> <arguments...>
expect() {
  local want="$1" text="$2" got=0 output
  shift 2
  output="$("$script" "$@" 2>&1)" || got=$?
  if [[ $got == "$want" && $output == *"$text"* ]]; then
    echo "ok    $*"
  else
    echo "FAIL  $*: exit $got (wanted $want), output: $output"
    failures=$((failures + 1))
  fi
}

expect 0 "is allowed" feature/x develop
expect 0 "is allowed" bugfix/x develop
expect 0 "is allowed" release/v0.1.0 develop
expect 1 "must come from feature/*, bugfix/* or release/*" step/x develop
expect 1 "must come from" main develop
expect 1 "must come from" feature/ develop
expect 1 "must come from" my-feature/x develop

expect 0 "is allowed" bugfix/x release/v0.1.0
expect 1 "must come from bugfix/*" feature/x release/v0.1.0
expect 1 "must come from bugfix/*" release/v0.2.0 release/v0.1.0

expect 0 "is allowed" release/v0.1.0 main
expect 1 "must come from release/*" develop main
expect 1 "must come from release/*" feature/x main
expect 1 "must come from release/*" bugfix/x main

expect 1 "may only target" feature/x feature/y
expect 2 "usage:" feature/x

if ((failures)); then
  echo "$failures test(s) failed."
  exit 1
fi
echo "All branch policy tests passed."
