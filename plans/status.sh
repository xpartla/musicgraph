#!/usr/bin/env bash
# Progress report for the implementation plan.
# Reads the Status and "Depends on" lines of every step file, so the step files
# stay the single source of truth. A step counts as done once it is merged into
# develop, so run this from an up-to-date develop (or a branch made from it).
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

# Status of a step on its own unmerged feature branch (local or on origin).
branch_status() {
  local n="$1" b s
  $in_git || return 0
  b="$(git -C "$root" for-each-ref --format='%(refname:short)' \
        "refs/heads/feature/$n-*" "refs/remotes/origin/feature/$n-*" | head -1)"
  [[ -n $b ]] || return 0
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
echo "Done: $done_count of ${#order[@]} steps (as seen from the checked-out branch)."
if ((${#ready[@]})); then
  echo "Ready to start now (can run in parallel): ${ready[*]}"
else
  echo "Nothing is ready to start; see the notes above."
fi

# Progress per milestone (cumulative step lists, see PLAN.md section 13).
echo
echo "Milestones:"
milestone() {
  local name="$1"; shift
  local total=0 ok=0 missing=""
  for n in "$@"; do
    total=$((total + 1))
    if [[ ${status[$n]:-} == done* ]]; then ok=$((ok + 1)); else missing+=" $n"; fi
  done
  if ((ok == total)); then
    printf '  %-28s %2d/%-2d  COMPLETE\n' "$name" "$ok" "$total"
  else
    printf '  %-28s %2d/%-2d  missing:%s\n' "$name" "$ok" "$total" "$missing"
  fi
}
A=(01 23 02 03 04 07 22 08)
B=("${A[@]}" 05 06 09 14)
C=("${B[@]}" 10 11 12 13 15 16 17 18)
D=("${C[@]}" 19 20)
milestone "A  v0.1.0  plays a file" "${A[@]}"
milestone "B  v0.2.0  stems" "${B[@]}"
milestone "C  v0.3.0  zoom + equation" "${C[@]}"
milestone "D  v0.4.0  polished" "${D[@]}"

$in_git || { echo; echo "Not a git repository."; exit 0; }

has_ref() { git -C "$root" rev-parse --verify --quiet "$1" >/dev/null; }

# Prefer the remote view of a branch when it exists.
pick() { if has_ref "origin/$1"; then echo "origin/$1"; elif has_ref "$1"; then echo "$1"; fi; }

echo
echo "Checked-out branch: $(git -C "$root" branch --show-current)"

develop="$(pick develop)"
main="$(pick main)"

if [[ -n $develop ]]; then
  echo
  echo "Staging ($develop), most recent commits:"
  git -C "$root" log -5 --date=short --format='  %ad  %s' "$develop"
else
  echo
  echo "No develop branch yet. Create it from main before the first agent starts."
fi

if [[ -n $develop && -n $main ]]; then
  ahead="$(git -C "$root" rev-list --count "$main..$develop")"
  echo
  echo "Unreleased: $develop is $ahead commit(s) ahead of $main."
fi

echo
latest="$(git -C "$root" describe --tags --abbrev=0 ${main:+"$main"} 2>/dev/null || true)"
echo "Latest release: ${latest:-none yet}"

if command -v gh >/dev/null 2>&1; then
  prs="$(cd "$root" && timeout 15 gh pr list --state open --limit 30 \
          --json number,title,headRefName,baseRefName \
          --template '{{range .}}  #{{.number}}  {{.headRefName}} -> {{.baseRefName}}  {{.title}}{{"\n"}}{{end}}' 2>/dev/null || true)"
  echo
  if [[ -n $prs ]]; then
    echo "Open pull requests:"
    echo "$prs"
  else
    echo "Open pull requests: none (or GitHub could not be reached)."
  fi
fi

wt="$(git -C "$root" worktree list 2>/dev/null | tail -n +2)"
if [[ -n $wt ]]; then
  echo
  echo "Active worktrees:"
  echo "$wt" | sed 's/^/  /'
fi
