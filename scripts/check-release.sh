#!/usr/bin/env bash
# Checks that a pull request into main is a valid release: it comes from
# release/v<version>, and that version is new and higher than the one on main.
# Usage: scripts/check-release.sh <source branch> <ref of main>
# Needs the tags and the ref of main in the local repository.
set -euo pipefail

if (($# != 2)); then
  echo "usage: $0 <source branch> <ref of main>" >&2
  exit 2
fi
source_branch="$1"
main_ref="$2"
here="$(cd "$(dirname "$0")" && pwd)"

fail() { echo "release check: $*" >&2; exit 1; }

version="$("$here/workspace-version.sh" Cargo.toml)"
git rev-parse --verify --quiet "$main_ref^{commit}" >/dev/null || fail "cannot find '$main_ref'."
if git cat-file -e "$main_ref:Cargo.toml" 2>/dev/null; then
  main_version="$(git show "$main_ref:Cargo.toml" | "$here/workspace-version.sh" -)"
else
  main_version="0.0.0" # nothing has been released yet
fi

number='(0|[1-9][0-9]*)'
[[ $version =~ ^$number\.$number\.$number$ ]] || fail "'$version' is not of the form X.Y.Z."
[[ $version != 0.0.0 ]] || fail "version 0.0.0 is never released; raise the workspace version."
[[ $source_branch == "release/v$version" ]] ||
  fail "the workspace version is $version, so the source branch must be 'release/v$version', not '$source_branch'."
highest="$(printf '%s\n%s\n' "$main_version" "$version" | sort -V | tail -1)"
[[ $version != "$main_version" && $highest == "$version" ]] ||
  fail "version $version is not higher than $main_version, the version on main."
! git rev-parse --verify --quiet "refs/tags/v$version" >/dev/null || fail "tag v$version already exists."

echo "release check: v$version is a valid release after $main_version."
