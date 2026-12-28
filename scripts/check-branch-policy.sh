#!/usr/bin/env bash
# Checks that a pull request's source branch may be merged into its target.
# The rules are in plans/PLAN.md, section 13.
# Usage: scripts/check-branch-policy.sh <source branch> <target branch>
set -euo pipefail

if (($# != 2)); then
  echo "usage: $0 <source branch> <target branch>" >&2
  exit 2
fi
source_branch="$1"
target_branch="$2"

case "$target_branch" in
  develop)
    allowed="feature/*, bugfix/* or release/*"
    pattern='^(feature|bugfix|release)/.+$' ;;
  release/?*)
    allowed="bugfix/*"
    pattern='^bugfix/.+$' ;;
  main)
    allowed="release/*"
    pattern='^release/.+$' ;;
  *)
    echo "branch policy: pull requests may only target develop, release/* or main, not '$target_branch'." >&2
    exit 1 ;;
esac

if [[ $source_branch =~ $pattern ]]; then
  echo "branch policy: '$source_branch' into '$target_branch' is allowed."
else
  echo "branch policy: a pull request into '$target_branch' must come from $allowed, not '$source_branch'." >&2
  exit 1
fi
