#!/usr/bin/env bash
# Disk report for the project: build folders of every checkout, caches, and
# leftovers in the temporary directory. Exits 1 when a budget is exceeded, so
# an agent that runs it cannot miss the warning.
# Usage: scripts/disk.sh
set -euo pipefail

PER_TARGET_GB="${MG_PER_TARGET_GB:-6}"    # budget for one checkout's target/
TOTAL_GB="${MG_TOTAL_GB:-30}"             # budget for everything listed here

root="$(cd "$(dirname "$0")/.." && pwd)"

# Other agents delete files while this runs. du then fails, printing the size of
# what is left, or nothing if the folder itself is gone. That is not an error.
kb() { local size; size="$(du -sk "$1" 2>/dev/null | cut -f1)" || true; echo "${size:-0}"; }
human() { awk -v k="$1" 'BEGIN { if (k >= 1048576) printf "%.1f GB", k/1048576; else printf "%.0f MB", k/1024 }'; }

total=0
over=0
row() { # label, path, [per-target budget applies: yes|no]
  local size; size="$(kb "$2")"
  total=$((total + size))
  local flag=""
  if [[ ${3:-no} == yes && $size -gt $((PER_TARGET_GB * 1048576)) ]]; then
    flag="  OVER ${PER_TARGET_GB} GB: run 'cargo clean' there"
    over=1
  fi
  printf '  %-10s %-58s%s\n' "$(human "$size")" "$1" "$flag"
}

echo "Build folders (one per checkout):"
while read -r path _; do
  [[ -d $path ]] || continue
  row "$path/target" "$path/target" yes
done < <(git -C "$root" worktree list --porcelain 2>/dev/null | sed -n 's/^worktree //p')

echo
echo "Caches:"
row "~/.cargo (downloaded crates)" "$HOME/.cargo"
row "~/.rustup (toolchains)" "$HOME/.rustup"
row "~/.cache/musicgraph (models, analysed songs)" "${XDG_CACHE_HOME:-$HOME/.cache}/musicgraph"

echo
echo "Temporary leftovers:"
tmp="${TMPDIR:-/tmp}"
found=0
while IFS= read -r -d '' d; do
  found=1
  row "$d" "$d"
done < <(find "$tmp" -maxdepth 1 \( -name 'musicgraph*' -o -name 'mg-*' -o -name 'cargo-mutants-*' -o -name 'cargo-llvm-cov*' \) -print0 2>/dev/null)
((found)) || echo "  none"

echo
echo "Total: $(human "$total")   (budget ${TOTAL_GB} GB)"
if ((total > TOTAL_GB * 1048576)); then
  echo "OVER the total budget. Remove finished worktrees with 'scripts/worktree.sh prune',"
  echo "run 'cargo clean' in checkouts you are not using, and delete temporary leftovers you own."
  over=1
fi
echo "Free on this disk: $(df -h --output=avail "$root" | tail -1 | tr -d ' ')"
exit "$over"
