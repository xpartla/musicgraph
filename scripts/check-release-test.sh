#!/usr/bin/env bash
# Tests for check-release.sh and workspace-version.sh, in a throwaway repository.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
source "$here/test-lib.sh"

repo="$(mktemp -d -t mg-test-XXXXXX)"
trap 'rm -rf "$repo"' EXIT
cd "$repo"
git init --quiet
commit() { git add -A && git -c user.name=T -c user.email=t@example.com -c commit.gpgsign=false commit --quiet --allow-empty -m x; }
manifest() { printf '[package]\nversion = "9.9.9"\n\n[workspace.package]\nversion = "%s"\n\n[other]\nversion = "8.8.8"\n' "$1" >Cargo.toml; }
check() { label="$1: $4 after $3, from $2" ; manifest "$4"; expect "$5" "$6" "$here/check-release.sh" "$2" "$3"; }

commit
git tag -m x empty-main
manifest 0.9.0 && commit && git branch main-0.9.0
manifest 0.1.0 && commit && git branch main-0.1.0
git tag -m x v0.3.0

check "first release" release/v0.1.0 empty-main 0.1.0 0 "valid release"
check "higher" release/v0.2.0 main-0.1.0 0.2.0 0 "valid release"
check "compared as numbers" release/v0.10.0 main-0.9.0 0.10.0 0 "valid release"
check "unchanged" release/v0.1.0 main-0.1.0 0.1.0 1 "not higher"
check "lower" release/v0.8.0 main-0.9.0 0.8.0 1 "not higher"
check "zero" release/v0.0.0 empty-main 0.0.0 1 "never released"
check "existing tag" release/v0.3.0 main-0.1.0 0.3.0 1 "already exists"
check "branch of another version" release/v0.2.0 main-0.1.0 0.4.0 1 "must be 'release/v0.4.0'"
check "not a release branch" develop main-0.1.0 0.4.0 1 "must be 'release/v0.4.0'"
check "not a plain version" release/v0.4.0-rc1 main-0.1.0 0.4.0-rc1 1 "not of the form"
check "missing main" release/v0.4.0 nowhere 0.4.0 1 "cannot find"
unset label
expect 2 "usage:" "$here/check-release.sh" release/v0.1.0
echo '[package]' >Cargo.toml
expect 1 "no version" "$here/workspace-version.sh" Cargo.toml
finish
