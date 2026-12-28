#!/usr/bin/env bash
# Checks that every mutation-testing exclusion is in mutants.toml with a reason.
# Usage: scripts/check-mutant-exclusions.sh [root]
set -euo pipefail

cd "${1:-$(dirname "$0")/..}"
awk '
  /^[ \t]*(#|$)/ { next }
  /^exclude_re = \[\]?$/ || /^\]$/ { next }
  /^[ \t]+("[^"]+"|\047[^\047]+\047),[ \t]+# *[^ \t]/ { next }
  { printf "mutants.toml:%d: expected an entry like  \047pattern\047, # reason\n", NR; bad = 1 }
  END { exit bad }
' mutants.toml >&2
if grep -rnE --include='*.rs' 'mutants::(skip|exclude_re)' crates >&2; then
  echo "Exclude mutants in mutants.toml, with a reason, not with attributes." >&2
  exit 1
fi
