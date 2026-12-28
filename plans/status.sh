#!/usr/bin/env bash
# Progress report for the implementation plan.
# Reads the Status and "Depends on" lines of every step file, so the step files
# stay the single source of truth. Also looks at unmerged step/* branches.
# Usage: plans/status.sh
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
steps="$root/plans/steps"

declare -A status deps title file
order=()

for path in "$steps"/[0-9][0-9]-*.md; do
  f="$(basename "$path")"
  n="${f%%-*}"
  order+=("$n")
  file[$n]="$f"
  title[$n]="$(sed -n '1s/^# Step [0-9]* — //p' "$path")"
  status[$n]="$(sed -n 's/^Status: *//p' "$path" | head -1)"

  d="$(sed -n 's/^Wave:.*Depends on: *\([^·]*\).*/\1/p' "$path" | head -1)"
  d="${d%%(*}"          # drop a trailing note in brackets
  d="${d//–/-}"         # en dash to hyphen
  list=""
  for tok in ${d//,/ }; do
    if [[ $tok =~ ^([0-9]+)-([0-9]+)$ ]]; then
      for ((i = 10#${BASH_REMATCH[1]}; i <= 10#${BASH_REMATCH[2]}; i++)); do
        list+=" $(printf '%02d' "$i")"
      done
    elif [[ $tok =~ ^[0-9]+$ ]]; then
      list+=" $tok"
    fi
  done
  deps[$n]="$list"
done

in_git=false
if git -C "$root" rev-parse --git-dir >/dev/null 2>&1; then in_git=true; fi

# Status of a step on its own unmerged branch, if such a branch exists.
branch_status() {
  local n="$1" b
  $in_git || return 0
  b="$(git -C "$root" branch --list "step/$n-*" --format='%(refname:short)' | head -1)"
  [[ -n $b ]] || return 0
  local s
  s="$(git -C "$root" show "$b:plans/steps/${file[$n]}" 2>/dev/null | sed -n 's/^Status: *//p' | head -1)"
  echo "$b: ${s:-unknown}"
}

done_count=0
ready=()
printf '%-4s %-16s %-44s %s\n' "STEP" "STATUS" "TITLE" "NOTE"
for n in "${order[@]}"; do
  s="${status[$n]}"
  note=""
  if [[ $s == done* ]]; then
    done_count=$((done_count + 1))
  else
    waiting=""
    for d in ${deps[$n]}; do
      [[ ${status[$d]:-} == done* ]] || waiting+=" $d"
    done
    bs="$(branch_status "$n")"
    if [[ -n $bs ]]; then
      note="branch $bs"
    elif [[ $s == todo* && -z $waiting ]]; then
      note="READY"
      ready+=("$n")
    elif [[ -n $waiting ]]; then
      note="waits on:$waiting"
    fi
  fi
  printf '%-4s %-16s %-44s %s\n' "$n" "$s" "${title[$n]}" "$note"
done

echo
echo "Done: $done_count of ${#order[@]} steps."
if ((${#ready[@]})); then
  echo "Ready to start now (can run in parallel): ${ready[*]}"
else
  echo "Nothing is ready to start; see the notes above."
fi

if $in_git; then
  echo
  echo "Most recent commits on main:"
  git -C "$root" log -5 --date=short --format='  %ad  %s' main 2>/dev/null || echo "  (no commits yet)"
  wt="$(git -C "$root" worktree list 2>/dev/null | tail -n +2)"
  if [[ -n $wt ]]; then
    echo
    echo "Active worktrees:"
    echo "$wt" | sed 's/^/  /'
  fi
else
  echo
  echo "Not a git repository yet (the human creates it before step 01 starts)."
fi
