#!/usr/bin/env bash
# Create and remove per-agent worktrees in one place, so their build folders
# are removed with them and never pile up.
#
#   scripts/worktree.sh new <branch> [--from <ref>]   create ../musicgraph-wt/<name> on a new branch
#   scripts/worktree.sh done <branch>                 delete its build folder and remove the worktree
#   scripts/worktree.sh prune                         'done' for every worktree whose pull request is merged
#   scripts/worktree.sh list                          worktrees with the size of their build folders
#
# <branch> must start with feature/ or bugfix/. New branches start from
# origin/develop unless --from says otherwise (for example a release branch).
set -euo pipefail

root="$(git -C "$(dirname "$0")/.." worktree list --porcelain | sed -n '1s/^worktree //p')"
base="$(dirname "$root")/musicgraph-wt"

die() { echo "error: $*" >&2; exit 1; }
dir_for() { echo "$base/${1//\//-}"; }

check_branch() {
  [[ $1 == feature/* || $1 == bugfix/* ]] || die "branch must start with feature/ or bugfix/ (got '$1')"
}

cmd_new() {
  local branch="${1:-}" from="origin/develop"
  [[ -n $branch ]] || die "usage: worktree.sh new <branch> [--from <ref>]"
  check_branch "$branch"
  if [[ ${2:-} == --from ]]; then from="${3:-}"; [[ -n $from ]] || die "--from needs a ref"; fi
  local dir; dir="$(dir_for "$branch")"
  [[ ! -e $dir ]] || die "$dir already exists"
  git -C "$root" fetch --quiet origin
  mkdir -p "$base"
  git -C "$root" worktree add "$dir" -b "$branch" "$from"
  echo
  echo "Created $dir on $branch (from $from)."
  echo "Start an agent there:  cd '$dir' && claude"
}

cmd_done() {
  local branch="${1:-}"
  [[ -n $branch ]] || die "usage: worktree.sh done <branch>"
  local dir; dir="$(dir_for "$branch")"
  [[ -d $dir ]] || die "no worktree at $dir"
  if [[ -n "$(git -C "$dir" status --porcelain)" ]]; then
    die "$dir has uncommitted changes; commit or discard them first"
  fi
  rm -rf "$dir/target"
  git -C "$root" worktree remove "$dir"
  # Squash merges leave the local branch looking unmerged, so only delete it
  # when git agrees it is safe; otherwise leave it and say so.
  if git -C "$root" branch -d "$branch" >/dev/null 2>&1; then
    echo "Removed $dir and local branch $branch."
  else
    echo "Removed $dir. Local branch $branch kept (delete with: git branch -D $branch)."
  fi
}

cmd_prune() {
  command -v gh >/dev/null || die "gh is needed to see which pull requests are merged"
  local any=0
  while read -r dir; do
    [[ $dir == "$base"/* ]] || continue
    local branch; branch="$(git -C "$dir" branch --show-current)"
    [[ -n $branch ]] || continue
    local merged
    merged="$(cd "$root" && gh pr list --head "$branch" --state merged --json number --jq 'length' 2>/dev/null || echo 0)"
    if [[ $merged -gt 0 ]]; then
      any=1
      cmd_done "$branch" || echo "skipped $branch"
    fi
  done < <(git -C "$root" worktree list --porcelain | sed -n 's/^worktree //p')
  ((any)) || echo "Nothing to prune: no worktree has a merged pull request."
  git -C "$root" worktree prune
}

cmd_list() {
  while read -r dir; do
    local size="-"
    [[ -d $dir/target ]] && size="$(du -sh "$dir/target" 2>/dev/null | cut -f1)"
    printf '%-8s %-28s %s\n' "$size" "$(git -C "$dir" branch --show-current 2>/dev/null)" "$dir"
  done < <(git -C "$root" worktree list --porcelain | sed -n 's/^worktree //p')
}

case "${1:-}" in
  new) shift; cmd_new "$@" ;;
  done) shift; cmd_done "$@" ;;
  prune) cmd_prune ;;
  list) cmd_list ;;
  *) sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 1 ;;
esac
