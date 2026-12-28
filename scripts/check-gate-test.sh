#!/usr/bin/env bash
# Tests for check-gate.sh.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
source "$here/test-lib.sh"
gate="$here/check-gate.sh"

expect 0 "gate: open" "$gate" '{"a":{"result":"success"},"b":{"result":"success"}}'
expect 1 "b: failure" "$gate" '{"a":{"result":"success"},"b":{"result":"failure"}}'
expect 1 "b: cancelled" "$gate" '{"a":{"result":"success"},"b":{"result":"cancelled"}}' b
expect 1 "b: failure" "$gate" '{"a":{"result":"success"},"b":{"result":"failure"}}' b
expect 1 "b: skipped" "$gate" '{"a":{"result":"success"},"b":{"result":"skipped"}}'
expect 1 "b: skipped" "$gate" '{"a":{"result":"success"},"b":{"result":"skipped"}}' a
expect 0 "gate: open" "$gate" '{"a":{"result":"success"},"b":{"result":"skipped"}}' c b
expect 1 "no jobs" "$gate" '{}'
expect 2 "usage:" "$gate"
finish
