#!/usr/bin/env bash
# Merges a pull request when the merge gate in CLAUDE.md allows it. This is the
# only way pull requests are merged into develop or a release branch.
#
#   scripts/merge-pr.sh <number>
#
#   feature/*, bugfix/* into develop    squash, source branch deleted
#   bugfix/* into release/*             squash, source branch deleted
#   release/* into develop              merge commit, source branch kept
#                                       (allowed when develop has moved on)
#   anything into main                  always refused
#
# Afterwards it waits for the CI run on the target branch.
# Exit codes: 0 merged and CI green; 1 refused, nothing merged; 2 wrong usage;
# 3 merged, but CI on the target branch is not green.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
poll="${MG_POLL_SECONDS:-5}"

[[ ${1:-} =~ ^[0-9]+$ && $# == 1 ]] || { echo "usage: $0 <pull request number>" >&2; exit 2; }
number="$1"

refuse() { echo "refused: $*" >&2; exit 1; }

repo="$(gh repo view --json nameWithOwner --jq .nameWithOwner)"
pr="$(gh pr view "$number" --repo "$repo" --json \
  state,mergeable,isDraft,isCrossRepository,title,body,headRefName,baseRefName,headRefOid,comments)"
field() { jq -r ".$1" <<<"$pr"; }
head="$(field headRefName)"
base="$(field baseRefName)"
sha="$(field headRefOid)"
title="$(field title)"
body="$(field body | tr -d '\r')"

# What kind of pull request it is.
[[ $base != main ]] || refuse "only the owner merges into main."
[[ $(field state) == OPEN ]] || refuse "the pull request is not open."
[[ $(field isDraft) == false ]] || refuse "the pull request is a draft."
[[ $(field isCrossRepository) == false ]] || refuse "the pull request comes from a fork."
"$here/check-branch-policy.sh" "$head" "$base" || refuse "this kind of pull request is not allowed."
merge_back=false
[[ $head != release/* ]] || merge_back=true

# The title and body become the commit message, and may have changed since CI ran.
{ "$here/check-attribution.sh" text "the title" <<<"$title" &&
  "$here/check-attribution.sh" text "the body" <<<"$body"; } || refuse "remove the attribution first."

# The gate, on the newest CI run of this pull request for the latest commit.
# Runs are matched by pull request because a release branch can have two open
# at once, for the same commit.
runs="$(gh api "repos/$repo/actions/workflows/ci.yml/runs?head_sha=$sha&event=pull_request&per_page=100" |
  jq --argjson n "$number" '[.workflow_runs[] | select(any(.pull_requests[]; .number == $n))] | sort_by(.id)')"
[[ $(jq length <<<"$runs") -gt 0 ]] || refuse "CI has not run on the latest commit ($sha)."
[[ $(jq -r '.[-1].status' <<<"$runs") == completed ]] || refuse "CI is still running on the latest commit."
gate="$(gh api "repos/$repo/actions/runs/$(jq -r '.[-1].id' <<<"$runs")/jobs?per_page=100" |
  jq -r '[.jobs[] | select(.name == "gate")] | last | .conclusion // "missing"')"
[[ $gate == success ]] || refuse "the gate check is not green on the latest commit (it is: $gate)."

# Up to date with the target.
bypass=()
behind="$(gh api "repos/$repo/compare/$base...$sha" | jq -r .behind_by)"
if [[ $behind != 0 ]]; then
  $merge_back || refuse "the branch lacks $behind commit(s) of $base. Run: git fetch origin && git merge origin/$base, then push."
  # A release branch must not take in develop, so a merge-back can be behind. The
  # owner allows bypassing the up-to-date rule for this case only. The bypass
  # skips every rule on GitHub, but the gate was checked above.
  [[ $(field mergeable) == MERGEABLE ]] ||
    refuse "$head does not merge cleanly into $base (GitHub says: $(field mergeable); if UNKNOWN, try again)."
  bypass=(--admin)
fi

# The review. Commit dates are set by the author's machine, so the time that
# counts is when CI first saw the commit. Anyone can comment on a public
# repository, so only comments by people with access count.
if ! $merge_back; then
  pushed="$(jq -r 'map(.created_at) | min' <<<"$runs")"
  verdict="$(jq -r --arg pushed "$pushed" '
    [.comments[]
      | select(.authorAssociation | IN("OWNER", "MEMBER", "COLLABORATOR"))
      | select(.body | test("^\\s*Independent review:"))]
    | sort_by(.createdAt) | last
    | if . == null then "there is no independent review."
      elif (.body | test("^\\s*Independent review: pass\\b") | not) then "the latest independent review did not pass."
      elif .createdAt <= $pushed then "the independent review is older than the latest commit."
      else "pass" end' <<<"$pr")"
  [[ $verdict == pass ]] || refuse "$verdict"
fi

# --repo keeps gh away from the local checkout, which may be a worktree.
if $merge_back; then
  gh pr merge "$number" --repo "$repo" --match-head-commit "$sha" --merge "${bypass[@]}" \
    --subject "$title" --body "$body"
  # The repository deletes merged branches automatically; this one must stay.
  if ! gh api "repos/$repo/git/ref/heads/$head" >/dev/null 2>&1; then
    gh api --method POST "repos/$repo/git/refs" -f "ref=refs/heads/$head" -f "sha=$sha" >/dev/null
    echo "warning: $head was deleted by the merge and has been restored at the same commit." \
      "Check that its pull request into main is still open." >&2
  fi
else
  gh pr merge "$number" --repo "$repo" --match-head-commit "$sha" --squash --delete-branch \
    --subject "$title" --body "$body"
fi
echo "Merged #$number into $base."

# CI on the target branch.
merged="$(gh pr view "$number" --repo "$repo" --json mergeCommit --jq .mergeCommit.oid)"
run=""
for _ in $(seq 1 24); do
  run="$(gh api "repos/$repo/actions/workflows/ci.yml/runs?head_sha=$merged&event=push" |
    jq -r '.workflow_runs[0].id // empty')"
  [[ -z $run ]] || break
  sleep "$poll"
done
if [[ -z $run ]]; then
  echo "merged, but no CI run appeared for $merged on $base. Look into it now." >&2
  exit 3
fi
if gh run watch "$run" --repo "$repo" --exit-status >/dev/null; then
  echo "CI on $base is green: https://github.com/$repo/actions/runs/$run"
else
  echo "merged, but CI on $base is RED: https://github.com/$repo/actions/runs/$run" >&2
  echo "Fixing it comes before anything else (CLAUDE.md, 'The merge gate into develop')." >&2
  exit 3
fi
