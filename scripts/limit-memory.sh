#!/usr/bin/env bash
# Runs a command that may use at most 4 GB of memory:
#
#   scripts/limit-memory.sh <command> [argument...]
#
# run-mutants.sh starts every test program through this. A mutant can make a
# loop allocate without end, and without a limit that takes down the whole
# machine. With it the allocation fails, which aborts the test program, so the
# mutant counts as caught. The tests need about 0.1 GB; the limit is on address
# space, of which each thread reserves some more.
set -euo pipefail
ulimit -v $((4 * 1024 * 1024))
exec "$@"
