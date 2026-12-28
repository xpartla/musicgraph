#!/usr/bin/env bash
# Fails when text carries AI attribution (plans/PLAN.md section 7, rule 10).
# This is the only place that holds the list of patterns.
#
#   scripts/check-attribution.sh text <label>      checks standard input
#   scripts/check-attribution.sh commits <range>   checks every commit message,
#                                                  author and committer in a range
#
# People are allowed: a co-author trailer is rejected only when the name is
# that of a tool or the address belongs to one.
set -euo pipefail

tools='claude|chatgpt|gpt-[0-9]|openai|codex|copilot|gemini|cursor|aider|devin|windsurf|jules|anthropic'
# "Claude" is also a first name, so a bare tool name must be followed by the
# address, the end of the line, or a word that only a product has.
# "Cursor" is a word this project uses all the time, so prose needs more than that.
prose="${tools/|cursor|/|cursor (ai|agent|composer)|}"
product='([ -]+(ai|agent|agents|assistant|bot|cli|code|copilot|swe|opus|sonnet|haiku|fable|instant|pro|flash|[0-9][0-9.]*)\b[^<]*)?(\[bot\])?'
patterns=(
  "^[[:space:]>*-]*[a-z-]+-by:[[:space:]]*(github )?($tools)$product[[:space:]]*(<|\$)"
  '^[[:space:]>*-]*[a-z-]+-by:.*@([a-z0-9-]+\.)*(anthropic|openai|cursor|aider|devin|cognition)\.(com|ai|chat)\b'
  '^[[:space:]>*-]*[a-z-]+-by:.*[+<](copilot|devin-ai-integration|google-labs-jules|gemini-code-assist)(\[bot\])?@'
  "\b(generated|written|created|made|authored|assisted) (with|by|using) (the )?(help of )?\[?(github )?($prose)\b"
  'https?://([a-z0-9-]+\.)*(claude\.ai|claude\.com|chatgpt\.com|cursor\.com|devin\.ai|aider\.chat)\b'
  'https?://([a-z0-9-]+\.)*(anthropic|openai)\.com\b'
  'https?://github\.com/(features/copilot|apps/copilot)'
  '^[[:space:]]*(claude|codex|cursor|copilot)-session(-id)?:'
)

check() { # label; text on standard input
  local text pattern hit
  text="$(tr -d '\r')"
  for pattern in "${patterns[@]}"; do
    if hit="$(grep -iE -m1 -- "$pattern" <<<"$text")"; then
      echo "attribution: $1 carries AI attribution: $hit" >&2
      return 1
    fi
  done
}

case "${1:-}" in
  text)
    [[ $# == 2 ]] || { echo "usage: $0 text <label>" >&2; exit 2; }
    check "$2" ;;
  commits)
    [[ $# == 2 ]] || { echo "usage: $0 commits <range>" >&2; exit 2; }
    commits="$(git rev-list "$2")"
    failed=0
    for commit in $commits; do
      git show -s --format='Authored-by: %an <%ae>%nCommitted-by: %cn <%ce>%n%B' "$commit" |
        check "commit ${commit:0:10}" || failed=1
    done
    ((failed == 0)) || exit 1
    echo "attribution: $(wc -w <<<"$commits") commit(s) checked, none carries AI attribution." ;;
  *)
    echo "usage: $0 text <label> | commits <range>" >&2
    exit 2 ;;
esac
