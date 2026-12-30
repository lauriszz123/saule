#!/usr/bin/env bash
# Run every `.sau` fixture through the debug build.
#
#   tests/run/<area>/*.sau      must run and exit 0
#   tests/errors/<area>/*.sau   must fail — each one exists to pin a specific
#                               diagnostic
#
# What each one prints is compared with its recording in `tests/expected/`,
# at the same path: the values of a `run` fixture, the whole diagnostic of an
# `errors` one. So a change that prints the wrong value and still exits 0
# fails, and so does an error that turned into a different one. A fixture
# with no recording fails, and so does a recording with no fixture.
#
# `--bless` writes the recordings instead of comparing, for a change that is
# meant to alter them. Read the diff it leaves: that is the review. A fixture
# on the wrong side of the exit status is never recorded.
#
# Exits non-zero if any fixture fails, so CI can gate on it. `SAULE_BIN`
# overrides the binary (e.g. to test a release build).
#
# `--list` prints the corpus instead of running it: every fixture grouped by
# area, with the first sentence of its own leading comment as the description.
# That makes the scope of the suite readable without opening 277 files, and it
# reads the fixtures themselves rather than a table that would go stale.
# `--list <area>` narrows to one area (`generics`, `errors/classes`, …).
SAULE_BIN="${SAULE_BIN:-}"

# Default to whichever of the two names exists: Windows builds `saule.exe`.
if [ -z "$SAULE_BIN" ]; then
  if [ -x ./target/debug/saule ]; then
    SAULE_BIN=./target/debug/saule
  else
    SAULE_BIN=./target/debug/saule.exe
  fi
fi

# ── `--list` ────────────────────────────────────────────────────────────────
# Reads each fixture's leading `--` comment block and prints its first
# sentence. A fixture with no comment is listed with a `?`, which is a gap
# worth seeing rather than hiding.
fixture_summary() {
  awk '
    # Stop at the first line that is not a `--` comment: the description is
    # the block at the top of the file, not every comment in it.
    !/^--/ { exit }
    {
      line = $0
      sub(/^--+[ \t]*/, "", line)
      if (line == "") { if (text != "") exit; else next }
      text = (text == "" ? line : text " " line)
      # One sentence is enough for a listing, and the first one is the one
      # fixtures are written to lead with.
      if (text ~ /\. /) { sub(/\. .*/, ".", text); exit }
      if (text ~ /\.$/) { exit }
    }
    END {
      gsub(/[ \t]+/, " ", text)
      # Cut on a word boundary, so a truncated line still reads.
      if (length(text) > 72) {
        text = substr(text, 1, 69)
        sub(/[ \t][^ \t]*$/, "", text)
        text = text " ..."
      }
      print (text == "" ? "?" : text)
    }
  ' "$1"
}

list_corpus() {
  local want="${1:-}" area last=""
  for f in tests/run/*/*.sau tests/errors/*/*.sau; do
    area="$(dirname "${f#tests/}")"
    # `--list generics` matches both trees; `--list errors/classes` one.
    if [ -n "$want" ] && [ "${area#*/}" != "$want" ] && [ "$area" != "$want" ]; then
      continue
    fi
    if [ "$area" != "$last" ]; then
      [ -n "$last" ] && echo
      printf '%s (%s)\n' "$area" "$(ls "tests/$area"/*.sau | wc -l | tr -d ' ')"
      last="$area"
    fi
    printf '  %-38s %s\n' "$(basename "$f" .sau)" "$(fixture_summary "$f")"
  done
  [ -n "$last" ] || { echo "no such area: $want" >&2; return 1; }
}

if [ "${1:-}" = "--list" ]; then
  list_corpus "${2:-}"
  exit $?
fi

bless=
case "${1:-}" in
  "") ;;
  --bless) bless=1 ;;
  *) echo "usage: $0 [--bless | --list [area]]" >&2; exit 2 ;;
esac

if [ ! -x "$SAULE_BIN" ]; then
  echo "error: $SAULE_BIN not found — run 'cargo build -p saule-cli' first" >&2
  exit 1
fi

failures=0
total=0

# Fixtures that cannot run on this platform at all, each with a reason.
# Counted at the end for the same reason as the exemptions above.
case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*) on_windows=1 ;;
  *) on_windows= ;;
esac
platform_skip() {
  [ -n "$on_windows" ] || return 1
  case "$1" in
    # Spawns `sh`, `cat` and `printf` and reads `/dev/zero` — a Unix
    # userland. `crates/saule-cli/tests/spawn.rs` pins the same behaviour
    # on every platform, Windows included, with `saule` as the child.
    tests/run/stdlib/spawn.sau) return 0 ;;
    # Runs `sh` and `stty` behind the pseudo-terminal — the same Unix
    # userland. `Pty` itself runs on Windows (ConPTY): `stdlib::pty`'s
    # Windows tests pin it there with `cmd.exe`.
    tests/run/stdlib/pty.sau) return 0 ;;
    *) return 1 ;;
  esac
}
skipped=0
blessed=0

# The recordings have no colour in them, and lines wrapped at the width used
# where there is no terminal.
export NO_COLOR=1
unset COLUMNS FORCE_COLOR CLICOLOR_FORCE

actual="$(mktemp)"
trap 'rm -f "$actual"' EXIT

recording_of() {
  local rel="${1#tests/}"
  printf 'tests/expected/%s.out' "${rel%.sau}"
}

# Rewrite the parts of `$actual` that differ between machines, for the fixture
# `$1`. Only what is known to: anything else that differs is a failure.
normalize_output() {
  # A stack trace names files with the platform's separator.
  sed '/^  at .*\.sau:[0-9]*)/ s|\\|/|g' "$actual" >"$actual.tmp"
  mv "$actual.tmp" "$actual"
  case "$1" in
    tests/errors/exceptions/stack_overflow_reentrant.sau)
      # It recurses until the native stack is used up, and how deep that is
      # depends on the machine. Each level adds one `comparator failed: ` to
      # the message, so put the wrapped message on one line and keep one.
      # Where the stack is deep enough, the limit on levels is met first and
      # is what the message gives as the reason.
      awk '
        function flush() {
          if (message == "") return
          gsub(/(comparator failed: )+/, "comparator failed: (repeated) ", message)
          sub(/stack overflow: (nested calls ran out of stack|evaluation nested more than [0-9]+ levels deep)$/, "stack overflow: (either limit)", message)
          print message
          message = ""
        }
        index($0, "  × ") == 1 { message = $0; next }
        message != "" && index($0, "  │ ") == 1 {
          sub(/^  │ /, ""); message = message " " $0; next
        }
        { flush(); sub(/^  \.\.\. and [0-9]+ more$/, "  ... and N more"); print }
        END { flush() }
      ' "$actual" >"$actual.tmp"
      mv "$actual.tmp" "$actual"
      ;;
  esac
}

# Compare what the fixture `$1` printed, in `$actual`, with its recording, or
# record it under `--bless`.
check_output() {
  local expected
  normalize_output "$1"
  expected="$(recording_of "$1")"
  # A checkout on Windows may have given the recording CRLF line ends.
  if [ -f "$expected" ] && diff --strip-trailing-cr "$expected" "$actual" >/dev/null; then
    printf 'OK   %s\n' "$1"
    return
  fi
  if [ -n "$bless" ]; then
    mkdir -p "$(dirname "$expected")"
    cp "$actual" "$expected"
    printf 'BLESS %s\n' "$1"
    blessed=$((blessed + 1))
    return
  fi
  failures=$((failures + 1))
  if [ ! -f "$expected" ]; then
    printf 'FAIL %s (no recording: run `./run_tests.sh --bless` and read what it wrote)\n' "$1"
    return
  fi
  printf 'FAIL %s (output is not the recorded one: - recorded, + printed)\n' "$1"
  diff -u --strip-trailing-cr "$expected" "$actual" | tail -n +3 | head -40 | sed 's/^/     /'
}

echo '== run tests =='
for f in tests/run/*/*.sau; do
  if platform_skip "$f"; then
    printf 'SKIP %s (not on this platform)\n' "$f"
    skipped=$((skipped + 1))
    continue
  fi
  total=$((total + 1))
  if ! "$SAULE_BIN" run "$f" >"$actual" 2>&1 </dev/null; then
    printf 'FAIL %s\n' "$f"
    head -5 "$actual" | sed 's/^/     /'
    failures=$((failures + 1))
    continue
  fi
  check_output "$f"
done

echo
echo '== error tests (expected to fail) =='
for f in tests/errors/*/*.sau; do
  total=$((total + 1))
  if "$SAULE_BIN" run "$f" >"$actual" 2>&1 </dev/null; then
    printf 'FAIL %s (did not error)\n' "$f"
    failures=$((failures + 1))
    continue
  fi
  check_output "$f"
done

# A recording whose fixture was renamed or deleted checks nothing.
for expected in tests/expected/run/*/*.out tests/expected/errors/*/*.out; do
  f="tests/${expected#tests/expected/}"
  [ -f "${f%.out}.sau" ] && continue
  if [ -n "$bless" ]; then
    rm "$expected"
    printf 'BLESS %s (removed: it has no fixture)\n' "$expected"
    blessed=$((blessed + 1))
  else
    printf 'FAIL %s (a recording with no fixture)\n' "$expected"
    total=$((total + 1))
    failures=$((failures + 1))
  fi
done

echo
if [ -n "$bless" ]; then
  echo "$blessed recording(s) changed — read them with \`git diff tests/expected\`"
fi
if [ "$skipped" -gt 0 ]; then
  echo "note: $skipped fixture(s) skipped on this platform — see platform_skip()"
fi
if [ "$failures" -eq 0 ]; then
  echo "all $total fixtures did as recorded"
  exit 0
fi
echo "$failures of $total fixtures failed" >&2
exit 1
