#!/usr/bin/env bash
# Tests for check-merged-back.sh and report-nightly.sh.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
source "$here/test-lib.sh"

dir="$(mktemp -d -t mg-test-XXXXXX)"
trap 'rm -rf "$dir"' EXIT
cd "$dir"
git init --quiet
commit() { git -c user.name=T -c user.email=t@example.com -c commit.gpgsign=false commit --quiet --allow-empty -m "$1"; }
remote() { git update-ref "refs/remotes/origin/$1" "$2"; }
commit base
remote develop HEAD
expect 0 "" "$here/check-merged-back.sh"
remote release/v0.1.0 HEAD
commit "develop moves on"
remote develop HEAD
expect 0 "ok    release/v0.1.0" "$here/check-merged-back.sh"
git checkout --quiet HEAD~1
commit "a fix only here"
remote release/v0.1.0 HEAD
expect 1 "a fix only here" "$here/check-merged-back.sh"

mkdir bin
cat >bin/gh <<'F'
#!/usr/bin/env bash
if [[ "$1 $2" == "issue list" ]]; then echo "$FAKE_ISSUES"; else echo "gh $*"; fi
F
chmod +x bin/gh
report() { PATH="$dir/bin:$PATH" FAKE_ISSUES="$1" "$here/report-nightly.sh" https://run '{"audit":{"result":"failure"}}'; }
expect 0 "issue create --title Nightly failed" report '[{"number":4,"title":"Nightly failed again"}]'
expect 0 "issue comment 7" report '[{"number":7,"title":"Nightly failed"}]'
expect 0 "| audit | failure |" report '[]'
finish
