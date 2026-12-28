# Shared by the *-test.sh files; source it, do not run it.
# shellcheck shell=bash
failures=0

# expect <exit code> <text the output must contain> <command...>
expect() {
  local want="$1" text="$2" got=0 output
  shift 2
  output="$("$@" 2>&1)" || got=$?
  if [[ $got == "$want" && $output == *"$text"* ]]; then
    echo "ok    ${label:-$*}"
  else
    echo "FAIL  ${label:-$*}: exit $got (wanted $want, with '$text'), output: $output"
    failures=$((failures + 1))
  fi
}

finish() {
  if ((failures)); then
    echo "$failures test(s) failed."
    exit 1
  fi
  echo "All tests in $(basename "$0") passed."
}
