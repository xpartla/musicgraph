#!/usr/bin/env bash
# Decides the 'gate' job: every job must have succeeded. A skipped job counts
# as a failure unless it is named as optional for this event.
# Usage: scripts/check-gate.sh <needs context as JSON> [optional job names...]
set -euo pipefail

if (($# < 1)); then
  echo "usage: $0 <needs as JSON> [optional job names...]" >&2
  exit 2
fi
needs="$1"
shift

jq -r 'to_entries[] | "\(.value.result)\t\(.key)"' <<<"$needs"
bad="$(jq -r '
  if length == 0 then "no jobs were given" else
    to_entries[]
    | select(.value.result != "success")
    | select((.value.result == "skipped" and (.key | IN($ARGS.positional[]))) | not)
    | "\(.key): \(.value.result)"
  end' --args "$@" <<<"$needs")"
if [[ -n $bad ]]; then
  echo "gate: closed" >&2
  echo "$bad" >&2
  exit 1
fi
echo "gate: open"
