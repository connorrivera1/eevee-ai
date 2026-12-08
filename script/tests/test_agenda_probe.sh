#!/usr/bin/env bash
# The agenda probe must never turn a refused read into a free fortnight.
#
# `script/agenda.swift --self-test` drives the decision half with fixtures, so
# this runs on a machine with no calendar grant and no calendar. The live read
# is deliberately not exercised here: it needs Connor's TCC grant and his real
# events, and a test that silently skips when those are missing is the same
# false green the probe itself was written to stop.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROBE="$ROOT_DIR/script/agenda.swift"

if ! command -v swift >/dev/null 2>&1; then
  echo "swift not on PATH — the agenda probe cannot be checked here" >&2
  exit 1
fi

test -f "$PROBE" || {
  echo "missing $PROBE" >&2
  exit 1
}

status=0

fail() {
  echo "test_agenda_probe: $1" >&2
  status=1
}

# Captured rather than run bare: under `set -e` a failing self-test would kill
# this script at the assignment and report the failure with no output at all,
# which tells whoever ran it nothing about which clause broke.
probe_status=0
OUTPUT="$(swift "$PROBE" --self-test 2>&1)" || probe_status=$?
echo "$OUTPUT"
if [ "$probe_status" -ne 0 ]; then
  fail "self-test exited $probe_status"
fi

# The self-test reports its own tally; an empty or truncated run must not pass
# for having printed nothing bad.
echo "$OUTPUT" | grep -qE '^[0-9]+/[0-9]+ checks — agenda contract holds$' \
  || fail "self-test did not report a clean tally"

if echo "$OUTPUT" | grep -q '^FAIL'; then
  fail "self-test reported a failing check"
fi

ran="$(echo "$OUTPUT" | grep -c '^ok   ' || true)"
if [ "$ran" -lt 20 ]; then
  fail "only $ran checks ran; the contract has more clauses than that"
fi

# Named clauses, so deleting one is a test failure rather than a smaller number.
for clause in \
  "calendar_access_denied: prints no WINDOW_COUNT" \
  "calendar_access_not_granted: prints no WINDOW_COUNT" \
  "calendar_access_write_only: prints no WINDOW_COUNT" \
  "empty control is reported UNPROVEN" \
  "control without recurrence is SUSPECT" \
  "recurring occurrence is listed" \
  "recurring occurrence is labelled"; do
  echo "$OUTPUT" | grep -qF "ok   $clause" || fail "clause not checked: $clause"
done

# Bad input is refused rather than quietly defaulted to a fortnight.
if swift "$PROBE" --days 0 >/dev/null 2>&1; then
  fail "--days 0 was accepted"
fi
if swift "$PROBE" --nonsense >/dev/null 2>&1; then
  fail "an unknown argument was accepted"
fi

if [ "$status" -eq 0 ]; then
  echo "test_agenda_probe: ok"
fi
exit "$status"
