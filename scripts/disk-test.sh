#!/usr/bin/env bash
# Tests for disk.sh on a small project of its own, with a du that can lose a
# race against another process deleting files.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
source "$here/test-lib.sh"

dir="$(mktemp -d -t mg-test-XXXXXX)"
trap 'rm -rf "$dir"' EXIT
mkdir -p "$dir/bin" "$dir/home" "$dir/tmp" "$dir/project/scripts" "$dir/project/target"
cp "$here/disk.sh" "$dir/project/scripts/"
git -C "$dir/project" init -q
head -c 2000000 /dev/zero >"$dir/project/target/build"
cat >"$dir/bin/du" <<'F'
#!/usr/bin/env bash
path="${*: -1}"
if [[ $path == *-vanishes ]]; then rm -rf "$path"; fi
PATH="${PATH#*:}" du "$@" || exit
# The real du also reports what it measured, then fails, when a file inside goes.
if [[ $path == *-loses-a-file ]]; then exit 1; fi
F
chmod +x "$dir/bin/du"
disk() { # variables for disk.sh
  env PATH="$dir/bin:$PATH" HOME="$dir/home" XDG_CACHE_HOME="$dir/home/.cache" TMPDIR="$dir/tmp" "$@" "$dir/project/scripts/disk.sh"
}

label="nothing left over" expect 0 "none" disk
label="over the budget for one checkout" expect 1 "OVER 0 GB" disk MG_PER_TARGET_GB=0
label="over the total budget" expect 1 "Total: 2 MB   (budget 0 GB)" disk MG_TOTAL_GB=0

mkdir "$dir/tmp/mg-vanishes"
label="a folder deleted before it is measured" expect 0 "Total: 2 MB" disk
label="  it was deleted" expect 1 "" test -e "$dir/tmp/mg-vanishes"

mkdir "$dir/tmp/mg-loses-a-file"
head -c 3000000 /dev/zero >"$dir/tmp/mg-loses-a-file/rest"
label="a file deleted while its folder is measured" expect 0 "Total: 5 MB" disk
label="  what is left still counts towards the budget" expect 1 "Total: 5 MB   (budget 0 GB)" disk MG_TOTAL_GB=0
finish
