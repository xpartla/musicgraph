#!/usr/bin/env bash
# Opens the issue 'Nightly failed', or comments on it when it is already open.
# Usage: scripts/report-nightly.sh <run url> <needs context as JSON>
set -euo pipefail

title="Nightly failed"
body="$(printf 'Run: %s\n\n' "$1"
  jq -r '"| Job | Result |", "|---|---|", (to_entries[] | "| \(.key) | \(.value.result) |")' <<<"$2")"
number="$(gh issue list --state open --limit 200 --json number,title |
  jq -r --arg title "$title" 'map(select(.title == $title)) | min_by(.number).number // empty')"
if [[ -n $number ]]; then
  gh issue comment "$number" --body "$body"
else
  gh issue create --title "$title" --label bug --body "$body"
fi
