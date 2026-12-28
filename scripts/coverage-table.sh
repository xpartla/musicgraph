#!/usr/bin/env bash
# Prints line coverage per crate as a Markdown table and fails when a crate is
# below its threshold.
#
# Only shipped code counts. Test modules inside src/ are left out, because they
# are always covered and would hide untested code. Stub files are left out too
# (see stub-files.sh).
# Usage: scripts/coverage-table.sh <lcov file>
set -euo pipefail

if (($# != 1)) || [[ ! -s $1 ]]; then
  echo "usage: $0 <lcov file>   (the file must exist and not be empty)" >&2
  exit 2
fi
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "${MG_ROOT:-$here/..}" && pwd)"
stubs="$(MG_ROOT="$root" "$here/stub-files.sh")"

declare -A threshold=(
  [mg-core]=85 [mg-io]=85 [mg-dsp]=85 [mg-analysis]=85 [mg-playback]=85
  [mg-project]=85 [mg-tui]=85 [musicgraph]=70
)

# Prints "<crate> <lines> <covered lines>" for every measured crate.
measured="$(awk -v root="$root/crates/" -v stubs="$stubs" '
  BEGIN { n = split(stubs, list, "\n"); for (i = 1; i <= n; i++) stub[list[i]] = 1 }

  # Marks the lines of top-level items under #[cfg(test)].
  function mark_tests(file,   line, nr, state) {
    split("", test)
    nr = 0; state = 0
    while ((getline line < file) > 0) {
      nr++
      if (state == 0 && line ~ /^#\[cfg\(test\)\]/) state = 1
      else if (state == 1 && line !~ /^#\[/) state = (line ~ /[;}]$/) ? 3 : 2
      else if (state == 2 && line ~ /^}/) state = 3
      if (state) test[nr] = 1
      if (state == 3) state = 0
    }
    close(file)
  }

  /^SF:/ {
    file = substr($0, 4)
    counted = 0
    if (index(file, root) != 1) next
    path = substr(file, length(root) + 1)
    if (path !~ /^[^\/]+\/src\// || path ~ /\/tests(\.rs$|\/)/ || ("crates/" path) in stub) next
    crate = path; sub(/\/.*/, "", crate)
    counted = 1
    mark_tests(file)
  }
  /^DA:/ && counted {
    split(substr($0, 4), part, ",")
    if (part[1] in test) next
    lines[crate]++
    if (part[2] > 0) covered[crate]++
  }
  END { for (c in lines) print c, lines[c], covered[c] + 0 }
' "$1")"

echo "### Line coverage"
echo
echo "| Crate | Lines | Covered | Required | Result |"
echo "|---|---|---|---|---|"
failed=0
for dir in "$root"/crates/*/; do
  crate="$(basename "$dir")"
  required="${threshold[$crate]:-}"
  read -r _ lines covered <<<"$(grep "^$crate " <<<"$measured" || echo "- 0 0")"
  if ((lines == 0)); then
    share="-"
    # Functions outside stub files that were never measured point to a crate
    # that was not built for coverage, not to an empty one.
    if grep -rlE --include='*.rs' '^\s*(pub(\([a-z]+\))? )?(const )?fn ' "$dir/src" |
      sed "s|^$root/||; s|//|/|g" | grep -vxF -- "${stubs:-none}" | grep -q .; then
      result="FAIL: has code, but nothing was measured"
      [[ -n $required ]] && failed=1
    else
      result="skipped: no code yet"
    fi
  else
    share="$(awk -v a="$covered" -v b="$lines" 'BEGIN { printf "%.1f %%", 100 * a / b }')"
    if [[ -z $required ]]; then
      result="reported only"
    elif ((covered * 100 >= required * lines)); then
      result="pass"
    else
      result="FAIL"
      failed=1
    fi
  fi
  echo "| $crate | $lines | $share | ${required:+$required %} | $result |"
done
if [[ -n $stubs ]]; then
  echo
  echo "Stub files left out: $(wc -l <<<"$stubs")."
fi
exit "$failed"
