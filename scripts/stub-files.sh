#!/usr/bin/env bash
# Lists source files that are still stubs, one per line, relative to the root.
#
# A file is a stub while it contains the words "Not implemented yet". Coverage
# and mutation testing leave stubs out, because there is no behaviour to test.
# The step that implements the file removes the words. A file that has both the
# words and a test module was implemented without removing them, which would
# hide it from both checks, so that is an error.
# Usage: scripts/stub-files.sh
set -euo pipefail

cd "${MG_ROOT:-$(dirname "$0")/..}"
failed=0
while IFS= read -r file; do
  if grep -q '#\[cfg(test)\]' "$file"; then
    echo "$file has tests but still says 'Not implemented yet'; remove those words." >&2
    failed=1
  fi
  echo "$file"
done < <(grep -rl --include='*.rs' 'Not implemented yet' crates/*/src | sort)
exit "$failed"
