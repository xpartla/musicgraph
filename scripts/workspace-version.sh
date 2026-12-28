#!/usr/bin/env bash
# Prints the version in [workspace.package] of the root manifest.
# Usage: scripts/workspace-version.sh [manifest]    ("-" reads standard input)
set -euo pipefail

manifest="${1:-$(dirname "$0")/../Cargo.toml}"
version="$(awk '
  /^\[/ { inside = ($0 ~ /^\[workspace\.package\]/) }
  inside && /^version[ \t]*=/ && !seen { split($0, part, "\""); print part[2]; seen = 1 }
' "$manifest")"
if [[ -z $version ]]; then
  echo "no version under [workspace.package] in $manifest" >&2
  exit 1
fi
echo "$version"
