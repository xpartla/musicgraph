#!/usr/bin/env bash
# Builds the release archive and its SHA-256 file.
# Usage: scripts/package-release.sh [output folder]    (default: target/dist)
set -euo pipefail

cd "$(dirname "$0")/.."
out="${1:-target/dist}"
target="x86_64-unknown-linux-gnu"
name="musicgraph-v$(scripts/workspace-version.sh)-$target"

host="$(rustc -vV | sed -n 's/^host: //p')"
[[ $host == "$target" ]] || { echo "this script packages $target, but the host is $host" >&2; exit 1; }
cargo build --release --locked --package musicgraph

mkdir -p "$out"
stage="$(mktemp -d -t mg-package-XXXXXX)"
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/$name"
install -m 755 target/release/musicgraph "$stage/$name/"
install -m 644 README.md "$stage/$name/"
for licence in LICENSE* LICENCE* COPYING*; do
  if [[ -f $licence ]]; then install -m 644 "$licence" "$stage/$name/"; fi
done
# ONNX Runtime is loaded from the program's own folder, together with its licence
# texts. mg-separate knows the version and the checksum.
cargo run --release --locked --quiet --package mg-separate --example install_runtime -- "$stage/$name"

tar -C "$stage" --sort=name --owner=0 --group=0 --numeric-owner -czf "$out/$name.tar.gz" "$name"
(cd "$out" && sha256sum "$name.tar.gz" >"$name.tar.gz.sha256" && sha256sum --check "$name.tar.gz.sha256")
echo "$out/$name.tar.gz"
