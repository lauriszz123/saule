#!/usr/bin/env bash
#
# Runs every project under `examples/` and checks its **exit status**.
#
# The projects themselves are the tests: `examples/calculator`,
# `examples/bank`, `examples/todo` — ordinary multi-module Saule programs that
# can be read and run by hand. Each reads what is typed at a prompt, so it is
# run from its own folder with its `demo.txt` as the typing: a session that
# goes through what the program does. A project without one is run with no
# input.
#
# Only whether a project ran is checked here; the recorded outputs this
# script used to compare against were removed deliberately. What a demo
# prints is pinned next to it, in `demo.out`, and `examples/run-demos.sh`
# compares that: run it after a change that is meant to alter output.
#
# `run_tests.sh` covers `tests/run/` and `tests/errors/`: small, single-file,
# side-effect-free fixtures. This runs the *example projects* instead — multi-module programs
# with imports, file IO and real dependencies. That difference is the point.
# Most of the silent bugs this project has found came from running code
# shaped like a program rather than like a fixture:
#
#   * a `match` guard that ran an arm whose pattern did not match — no
#     fixture pairs a literal pattern with a guard;
#   * a cross-module `self.super()` that recursed forever — no fixture has
#     two modules;
#   * an enum variant's `.value` reading `nil`.
#
# One project is *expected* to fail — see `expected_exit` below.
#
# Usage:
#   SAULE_BIN=./target/debug/saule.exe bash run_examples.sh
#
# Exit status is non-zero when any project exits other than it should.

set -u
# Default to whichever of the two names exists, the way `run_tests.sh` does,
# rather than hard-coding `.exe`.
if [ -z "${SAULE_BIN:-}" ]; then
  if [ -x ./target/debug/saule ]; then
    SAULE_BIN=./target/debug/saule
  else
    SAULE_BIN=./target/debug/saule.exe
  fi
fi
if [ ! -x "$SAULE_BIN" ]; then
  echo "error: $SAULE_BIN not found — run 'cargo build -p saule-cli' first" >&2
  exit 1
fi
# Each project runs from its own folder, so the path has to hold from there.
case "$SAULE_BIN" in
  /*) ;;
  *) SAULE_BIN="$(cd "$(dirname "$SAULE_BIN")" && pwd)/$(basename "$SAULE_BIN")" ;;
esac
TIMEOUT="${SAULE_EXAMPLE_TIMEOUT:-20}"

# GNU `timeout` is not on a stock macOS, and without a shim every project
# here fails identically. Prefer coreutils when it is installed, and
# otherwise run the command under a watchdog.
#
# The watchdog's output goes to /dev/null deliberately: these calls run
# inside `$(...)`, and a background process holding the capture pipe open
# would make every project wait the full timeout before the substitution
# returned.
if command -v timeout >/dev/null 2>&1; then
  run_limited() { timeout "$@"; }
elif command -v gtimeout >/dev/null 2>&1; then
  run_limited() { gtimeout "$@"; }
else
  run_limited() {
    local secs=$1
    shift
    "$@" &
    local pid=$!
    ( sleep "$secs"; kill -9 "$pid" 2>/dev/null ) >/dev/null 2>&1 &
    local watcher=$!
    wait "$pid" 2>/dev/null
    local rc=$?
    kill "$watcher" 2>/dev/null
    wait "$watcher" 2>/dev/null
    return $rc
  }
fi

# Projects this harness cannot run, each with a reason. Counted and printed
# at the end, because an exclusion nobody can see is just a test that stopped
# running.
# What `saule run` is expected to answer for each project. Everything runs
# cleanly except `json`, which is a library: it has no entry point, so `run`
# refuses it, and that refusal is the behaviour being pinned.
expected_exit() {
  case "$1" in
    json) echo 1 ;;
    *) echo 0 ;;
  esac
}

skip_reason() {
  case "$1" in
    # A game in a window: it loops until the window is closed, so it has no
    # run that ends, and it needs the Shine package installed.
    */roguelike) echo "interactive: opens a window and loops until closed" ;;
    *) return 1 ;;
  esac
}

# Some examples write files (`todo` saves its list beside itself). Each run
# must start from the same state or it does something different for a reason
# that has nothing to do with the program — so the project is restored after
# it runs.
snapshot() {
  local d="$1"
  rm -rf "$SNAP"
  cp -r "$d" "$SNAP" 2>/dev/null || true
}
restore() {
  local d="$1"
  rm -rf "$d"
  cp -r "$SNAP" "$d" 2>/dev/null || true
}

SNAP="$(mktemp -d)/snap"
total=0
failures=0
skipped=0

echo "== examples/ =="
while IFS= read -r cfg; do
  d=$(dirname "$cfg")
  name=$(basename "$d")
  total=$((total + 1))

  if reason=$(skip_reason "$d"); then
    printf 'SKIP %-24s %s\n' "$name" "$reason"
    skipped=$((skipped + 1))
    continue
  fi

  # What a person would type, when the project has a session written down.
  typed=/dev/null
  if [ -f "$d/demo.txt" ]; then
    typed="$PWD/$d/demo.txt"
  fi

  snapshot "$d"
  out=$(cd "$d" && run_limited "$TIMEOUT" "$SAULE_BIN" run . 2>&1 <"$typed")
  rc=$?
  restore "$d"

  want=$(expected_exit "$name")
  if [ "$rc" != "$want" ]; then
    printf 'FAIL %-24s exited %s, expected %s\n' "$name" "$rc" "$want"
    printf '%s\n' "$out" | head -8 | sed 's/^/     /'
    failures=$((failures + 1))
    continue
  fi
  printf 'OK   %s\n' "$name"
done < <(find examples -name saule.config | sort)

rm -rf "$(dirname "$SNAP")"

echo
# No projects at all means the search above broke, not that every example
# passed — on Windows, a `find` that resolved to `find.exe` reported exactly
# that as success.
if [ "$total" -eq 0 ]; then
  echo "error: found no projects under examples/ — is \`find\` the Unix one?" >&2
  exit 1
fi
ran=$((total - skipped))
if [ "$skipped" -gt 0 ]; then
  echo "note: $skipped project(s) skipped — see skip_reason()"
fi
if [ "$failures" -eq 0 ]; then
  echo "all $ran projects exited as expected"
  exit 0
fi
echo "$failures of $ran projects exited unexpectedly"
exit 1
