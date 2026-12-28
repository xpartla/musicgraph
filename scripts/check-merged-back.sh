#!/usr/bin/env bash
# Checks that every open release branch is fully contained in develop, so that
# no fix lives only on a release branch.
# Usage: scripts/check-merged-back.sh    (needs the remote branches fetched)
set -euo pipefail

failed=0
while read -r ref; do
  [[ -n $ref ]] || continue
  if git merge-base --is-ancestor "$ref" refs/remotes/origin/develop; then
    echo "ok    ${ref#refs/remotes/origin/} is contained in develop"
  else
    echo "FAIL  ${ref#refs/remotes/origin/} has commits that develop lacks:"
    git log --oneline "refs/remotes/origin/develop..$ref"
    failed=1
  fi
done < <(git for-each-ref --format='%(refname)' refs/remotes/origin/release/)
exit "$failed"
