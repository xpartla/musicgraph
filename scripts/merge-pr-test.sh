#!/usr/bin/env bash
# Tests for merge-pr.sh against a fake gh that serves files and logs merges.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
source "$here/test-lib.sh"

dir="$(mktemp -d -t mg-test-XXXXXX)"
trap 'rm -rf "$dir"' EXIT
mkdir "$dir/bin"
cat >"$dir/bin/gh" <<'F'
#!/usr/bin/env bash
cd "$FAKE"
case "$*" in
  "repo view"*) echo o/r ;;
  "pr view 7 "*mergeCommit*) echo merged-sha ;;
  "pr view 7 "*) cat pr.json ;;
  "pr merge"*) printf '%s\n' "$*" >>merges ;;
  *runs\?head_sha=head-sha*) cat runs.json ;;
  *runs\?head_sha=merged-sha*) cat push-runs.json ;;
  *runs/*/jobs*) cat "jobs-$(sed 's|.*/runs/\([0-9]*\)/.*|\1|' <<<"$*").json" ;;
  *compare/*) cat compare.json ;;
  *"--method POST"*git/refs*) echo "$*" >>restored ;;
  *git/ref/heads/*) [[ ! -e branch-gone ]] ;;
  "run watch"*) exit "$(cat watch-exit)" ;;
  *) echo "unexpected: gh $*" >&2; exit 99 ;;
esac
F
chmod +x "$dir/bin/gh"

# A pull request that may be merged. Each test then breaks one thing.
reset() { # source, target
  rm -rf "$dir/fake" && mkdir "$dir/fake" && cd "$dir/fake"
  jq -n --arg head "$1" --arg base "$2" '{state: "OPEN", mergeable: "MERGEABLE", isDraft: false, isCrossRepository: false,
    title: "Step 99: A title", body: "What it does.", headRefName: $head, baseRefName: $base, headRefOid: "head-sha",
    comments: [{authorAssociation: "OWNER", createdAt: "2026-01-01T12:00:00Z", body: "Independent review: pass\n\nRan it."}]}' >pr.json
  echo '{"workflow_runs":[{"id":10,"status":"completed","created_at":"2026-01-01T11:00:00Z","pull_requests":[{"number":7}]}]}' >runs.json
  echo '{"jobs":[{"name":"checks","conclusion":"success"},{"name":"gate","conclusion":"success"}]}' >jobs-10.json
  echo '{"behind_by":0}' >compare.json
  echo '{"workflow_runs":[{"id":20}]}' >push-runs.json
  echo 0 >watch-exit
}
edit() { jq "$2" "$1" >tmp && mv tmp "$1"; }
merge() { FAKE="$dir/fake" PATH="$dir/bin:$PATH" MG_POLL_SECONDS=0 "$here/merge-pr.sh" 7; }
refused() { # label, text
  label="refused: $1" expect 1 "$2" merge
  label="  and nothing was merged" expect 1 "" test -e merges
}
# How it merges.
merged() { # label, expected gh arguments
  label="$1" expect 0 "CI on" merge
  label="  $2" expect 0 "$2" cat merges
}

reset feature/99-x develop
merged "feature into develop" "--match-head-commit head-sha --squash --delete-branch --subject Step 99: A title --body What it does."
reset bugfix/x develop
merged "bugfix into develop" "--squash --delete-branch"
reset bugfix/x release/v0.1.0
merged "bugfix into release" "--squash --delete-branch"
reset release/v0.1.0 develop
edit pr.json '.comments = []'
merged "release back into develop, without a review" "--match-head-commit head-sha --merge --subject"
label="  the release branch is not deleted" expect 1 "" grep -e delete-branch -e squash merges
label="  nor restored needlessly" expect 1 "" test -e restored
reset release/v0.1.0 develop
touch branch-gone
label="release branch deleted by the repository setting" expect 0 "has been restored" merge
label="  restored at the same commit" expect 0 "ref=refs/heads/release/v0.1.0 -f sha=head-sha" cat restored

# Refusals.
for source in release/v0.1.0 develop feature/x bugfix/x; do
  reset "$source" main
  refused "$source into main" "only the owner merges into main"
done
reset step/x develop
refused "branch kind" "not allowed"
reset feature/x release/v0.1.0
refused "feature into release" "not allowed"
reset feature/x develop; edit pr.json '.state = "MERGED"'
refused "already merged" "not open"
reset feature/x develop; edit pr.json '.isDraft = true'
refused "draft" "draft"
reset feature/x develop; edit pr.json '.isCrossRepository = true'
refused "fork" "fork"
reset feature/x develop; edit pr.json '.body = "x\r\n\r\nCo-Authored-By: Claude <noreply@anthropic.com>\r\n"'
refused "attribution in the body" "attribution"
reset feature/x develop; edit runs.json '.workflow_runs = []'
refused "no CI run" "has not run"
reset feature/x develop; edit runs.json '.workflow_runs[0].pull_requests[0].number = 8'
refused "CI run of another pull request" "has not run"
reset feature/x develop
edit runs.json '.workflow_runs = [{id:11,status:"in_progress",created_at:"2026-01-01T11:30:00Z",pull_requests:[{number:7}]}] + .workflow_runs'
refused "a newer run is still going" "still running"
reset feature/x develop; edit jobs-10.json '.jobs[1].conclusion = "failure"'
refused "red gate" "it is: failure"
reset feature/x develop; edit jobs-10.json '.jobs = .jobs[:1]'
refused "no gate job" "it is: missing"
reset feature/x develop; edit compare.json '.behind_by = 2'
refused "behind its target" "lacks 2 commit(s)"
reset release/v0.1.0 develop; edit compare.json '.behind_by = 2'
merged "merge-back while develop moved on" "--merge --admin --subject"
reset release/v0.1.0 develop
merged "merge-back while develop has not moved" "--merge --subject"
label="  without the bypass" expect 1 "" grep -e --admin merges
reset bugfix/x release/v0.1.0; edit compare.json '.behind_by = 2'
refused "fix behind its release branch" "lacks 2 commit(s)"
reset release/v0.1.0 develop; edit compare.json '.behind_by = 2'; edit jobs-10.json '.jobs[1].conclusion = "failure"'
refused "merge-back with a red gate, develop moved on" "it is: failure"
reset release/v0.1.0 develop; edit compare.json '.behind_by = 2'; edit pr.json '.mergeable = "CONFLICTING"'
refused "merge-back with conflicts" "does not merge cleanly"
reset feature/x develop; edit pr.json '.comments = []'
refused "no review" "no independent review"
reset feature/x develop; edit pr.json '.comments[0].createdAt = "2026-01-01T10:59:59Z"'
refused "review before the latest commit" "older than the latest commit"
reset feature/x develop; edit pr.json '.comments[0].authorAssociation = "NONE"'
refused "review by a stranger" "no independent review"
reset feature/x develop; edit pr.json '.comments[0].body = "Not yet an Independent review: pass"'
refused "the words inside another comment" "no independent review"
reset feature/x develop
edit pr.json '.comments += [{authorAssociation:"OWNER",createdAt:"2026-01-01T13:00:00Z",body:"Independent review: changes needed"}]'
refused "a later review found problems" "did not pass"

# After the merge.
reset feature/x develop; echo 1 >watch-exit
label="red CI after the merge is reported" expect 3 "is RED" merge
reset feature/x develop; echo '{"workflow_runs":[]}' >push-runs.json
label="missing CI after the merge is reported" expect 3 "no CI run appeared" merge

unset label
expect 2 "usage:" "$here/merge-pr.sh"
expect 2 "usage:" "$here/merge-pr.sh" abc
finish
