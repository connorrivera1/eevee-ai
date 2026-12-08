#!/usr/bin/env bash
# reload_binary_launchagents' contract.
#
# The failure this guards against is silent by construction: launchd caches a
# code requirement for the binary a service spawns, installing a new build
# invalidates it, and every later spawn dies with EX_CONFIG while the app
# itself opens perfectly well. So the only evidence that the reload happened
# is the launchctl calls, and this test makes those the thing it inspects —
# via $LAUNCHCTL, which build_and_run.sh resolves to /bin/launchctl for real.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd -P)"
BUILDER="$REPO_ROOT/script/build_and_run.sh"

fail() {
  echo "test_reload_binary_launchagents.sh: $*" >&2
  exit 1
}

TEST_ROOT="$(/usr/bin/mktemp -d "${TMPDIR:-/tmp}/eevee-reload-agents.XXXXXX")"
TEST_ROOT="$(cd "$TEST_ROOT" && pwd -P)"
cleanup() {
  /bin/rm -rf "$TEST_ROOT"
}
trap cleanup EXIT

/bin/bash -n "$BUILDER"

RECORDER="$TEST_ROOT/launchctl-stub"
/usr/bin/printf '%s\n' \
  '#!/usr/bin/env bash' \
  'set -euo pipefail' \
  '/usr/bin/printf "%s\n" "$*" >>"$EEVEE_LAUNCHCTL_LOG"' \
  'if [[ "$1" == "print-disabled" ]]; then /usr/bin/printf "%s" "${EEVEE_LAUNCHCTL_DISABLED_OUTPUT:-}"; exit 0; fi' \
  'if [[ "${EEVEE_LAUNCHCTL_FAIL:-}" == "$1" ]]; then exit 9; fi' \
  >"$RECORDER"
/bin/chmod 700 "$RECORDER"

# A plist naming the given program as ProgramArguments[0]. Label is omitted
# entirely when the caller passes an empty one, which is the malformed-but-
# valid-XML case the function has to refuse rather than skip.
write_plist() {
  local path="$1" label="$2" program="$3"
  /usr/bin/python3 - "$path" "$label" "$program" <<'PY'
import plistlib
import sys

path, label, program = sys.argv[1:]
payload = {"ProgramArguments": [program, "--scheduler-tick"], "RunAtLoad": True}
if label:
    payload["Label"] = label
with open(path, "wb") as handle:
    plistlib.dump(payload, handle)
PY
}

# Sources the builder as a library and runs the function against a fake HOME.
# A subshell per case: each one sets HOME and APP_BINARY, and none of them may
# leak into the next.
run_case() {
  local home="$1" binary="$2" log="$3" failing="${4:-}" disabled_output="${5:-}"
  (
    export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
    export EEVEE_LAUNCHCTL_LOG="$log"
    export EEVEE_LAUNCHCTL_FAIL="$failing"
    export EEVEE_LAUNCHCTL_DISABLED_OUTPUT="$disabled_output"
    export LAUNCHCTL="$RECORDER"
    set -- --verify
    # shellcheck source=/dev/null
    source "$BUILDER"
    HOME="$home"
    APP_BINARY="$binary"
    reload_binary_launchagents
  )
}

UID_NOW="$(/usr/bin/id -u)"

# --- Case 1: the real shape. One agent runs the binary, two do not. ---------

HOME_ONE="$TEST_ROOT/home-one"
AGENTS_ONE="$HOME_ONE/Library/LaunchAgents"
BINARY_ONE="/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop"
/bin/mkdir -p "$AGENTS_ONE"
write_plist "$AGENTS_ONE/com.eevee.scheduler.plist" "com.eevee.scheduler" "$BINARY_ONE"
write_plist "$AGENTS_ONE/com.eevee.imessage.plist" "com.eevee.imessage" "/usr/bin/python3"
write_plist "$AGENTS_ONE/com.other.thing.plist" "com.other.thing" "$BINARY_ONE"
LOG_ONE="$TEST_ROOT/one.log"
: >"$LOG_ONE"

OUTPUT_ONE="$(run_case "$HOME_ONE" "$BINARY_ONE" "$LOG_ONE")" \
  || fail "the ordinary case returned non-zero"

/usr/bin/python3 - "$LOG_ONE" "$UID_NOW" "$AGENTS_ONE" <<'PY'
import sys

log_path, uid, agents = sys.argv[1:]
with open(log_path, encoding="utf-8") as handle:
    actual = [line.rstrip("\n") for line in handle]
expected = [
    f"print-disabled gui/{uid}",
    f"bootout gui/{uid}/com.eevee.scheduler",
    f"bootstrap gui/{uid} {agents}/com.eevee.scheduler.plist",
    f"kickstart gui/{uid}/com.eevee.scheduler",
]
assert actual == expected, (actual, expected)
PY

case "$OUTPUT_ONE" in
  *"Reloaded LaunchAgent against the new binary: com.eevee.scheduler"*) ;;
  *) fail "the reload was not reported: $OUTPUT_ONE" ;;
esac
case "$OUTPUT_ONE" in
  *com.eevee.imessage*) fail "an agent that does not run the binary was reloaded" ;;
esac
case "$OUTPUT_ONE" in
  *com.other.thing*) fail "a non-Eevee agent was reloaded" ;;
esac

# --- Case 2: nothing runs the binary. Silence is success, not a failure. ----

HOME_TWO="$TEST_ROOT/home-two"
AGENTS_TWO="$HOME_TWO/Library/LaunchAgents"
/bin/mkdir -p "$AGENTS_TWO"
write_plist "$AGENTS_TWO/com.eevee.imessage.plist" "com.eevee.imessage" "/usr/bin/python3"
LOG_TWO="$TEST_ROOT/two.log"
: >"$LOG_TWO"

OUTPUT_TWO="$(run_case "$HOME_TWO" "$BINARY_ONE" "$LOG_TWO")" \
  || fail "a home with no matching agent returned non-zero"
[[ ! -s "$LOG_TWO" ]] || fail "launchctl ran for an agent that does not use the binary"
case "$OUTPUT_TWO" in
  *"none needed reloading"*) ;;
  *) fail "the empty case did not say so: $OUTPUT_TWO" ;;
esac

# --- Case 3: an empty LaunchAgents directory, and no directory at all. ------

HOME_THREE="$TEST_ROOT/home-three"
/bin/mkdir -p "$HOME_THREE/Library/LaunchAgents"
LOG_THREE="$TEST_ROOT/three.log"
: >"$LOG_THREE"
run_case "$HOME_THREE" "$BINARY_ONE" "$LOG_THREE" >/dev/null \
  || fail "an empty LaunchAgents directory returned non-zero"
[[ ! -s "$LOG_THREE" ]] || fail "launchctl ran with no plists present"

HOME_FOUR="$TEST_ROOT/home-four"
/bin/mkdir -p "$HOME_FOUR"
LOG_FOUR="$TEST_ROOT/four.log"
: >"$LOG_FOUR"
OUTPUT_FOUR="$(run_case "$HOME_FOUR" "$BINARY_ONE" "$LOG_FOUR")" \
  || fail "a home with no LaunchAgents directory returned non-zero"
[[ ! -s "$LOG_FOUR" ]] || fail "launchctl ran with no LaunchAgents directory"
case "$OUTPUT_FOUR" in
  *"No LaunchAgents directory"*) ;;
  *) fail "the absent-directory case did not say so: $OUTPUT_FOUR" ;;
esac

# --- Case 4: junk in the directory is stepped over, not fatal. --------------

HOME_FIVE="$TEST_ROOT/home-five"
AGENTS_FIVE="$HOME_FIVE/Library/LaunchAgents"
/bin/mkdir -p "$AGENTS_FIVE"
/usr/bin/printf 'not a plist at all\n' >"$AGENTS_FIVE/com.eevee.broken.plist"
write_plist "$TEST_ROOT/elsewhere.plist" "com.eevee.linked" "$BINARY_ONE"
/bin/ln -s "$TEST_ROOT/elsewhere.plist" "$AGENTS_FIVE/com.eevee.linked.plist"
write_plist "$AGENTS_FIVE/com.eevee.scheduler.plist" "com.eevee.scheduler" "$BINARY_ONE"
LOG_FIVE="$TEST_ROOT/five.log"
: >"$LOG_FIVE"

run_case "$HOME_FIVE" "$BINARY_ONE" "$LOG_FIVE" >/dev/null 2>&1 \
  || fail "a malformed or symlinked neighbour stopped the reload"

/usr/bin/python3 - "$LOG_FIVE" "$UID_NOW" "$AGENTS_FIVE" <<'PY'
import sys

log_path, uid, agents = sys.argv[1:]
with open(log_path, encoding="utf-8") as handle:
    actual = [line.rstrip("\n") for line in handle]
expected = [
    f"print-disabled gui/{uid}",
    f"bootout gui/{uid}/com.eevee.scheduler",
    f"bootstrap gui/{uid} {agents}/com.eevee.scheduler.plist",
    f"kickstart gui/{uid}/com.eevee.scheduler",
]
assert actual == expected, (actual, expected)
PY

# --- Case 5: a matching agent with no Label is refused, not skipped. --------
#
# Skipping would leave exactly the dead heartbeat this function exists to
# prevent, and say nothing about it.

HOME_SIX="$TEST_ROOT/home-six"
AGENTS_SIX="$HOME_SIX/Library/LaunchAgents"
/bin/mkdir -p "$AGENTS_SIX"
write_plist "$AGENTS_SIX/com.eevee.nameless.plist" "" "$BINARY_ONE"
LOG_SIX="$TEST_ROOT/six.log"
: >"$LOG_SIX"

if run_case "$HOME_SIX" "$BINARY_ONE" "$LOG_SIX" >/dev/null 2>&1; then
  fail "a matching agent with no Label was accepted"
fi
[[ ! -s "$LOG_SIX" ]] || fail "launchctl ran for an agent with no Label"

# --- Case 6: a failing bootstrap or kickstart fails the build. --------------

HOME_SEVEN="$TEST_ROOT/home-seven"
AGENTS_SEVEN="$HOME_SEVEN/Library/LaunchAgents"
/bin/mkdir -p "$AGENTS_SEVEN"
write_plist "$AGENTS_SEVEN/com.eevee.scheduler.plist" "com.eevee.scheduler" "$BINARY_ONE"

for failing_verb in bootstrap kickstart; do
  log="$TEST_ROOT/seven-$failing_verb.log"
  : >"$log"
  if run_case "$HOME_SEVEN" "$BINARY_ONE" "$log" "$failing_verb" >/dev/null 2>&1; then
    fail "a failing $failing_verb did not fail the reload"
  fi
done

# A failing bootout is tolerated: the service is often already gone after the
# code requirement stopped matching, and that is the normal path here.
LOG_EIGHT="$TEST_ROOT/eight.log"
: >"$LOG_EIGHT"
run_case "$HOME_SEVEN" "$BINARY_ONE" "$LOG_EIGHT" "bootout" >/dev/null 2>&1 \
  || fail "a failing bootout stopped the reload"

# --- Case 7: an exact launchctl disable is an owner decision. ---------------

HOME_NINE="$TEST_ROOT/home-nine"
AGENTS_NINE="$HOME_NINE/Library/LaunchAgents"
/bin/mkdir -p "$AGENTS_NINE"
write_plist "$AGENTS_NINE/com.eevee.scheduler.plist" "com.eevee.scheduler" "$BINARY_ONE"
DISABLED_EXACT=$'disabled services = {\n    "com.eevee.scheduler.extra" => true\n    "com.eevee.scheduler" => true\n}\n'
LOG_NINE="$TEST_ROOT/nine.log"
: >"$LOG_NINE"

OUTPUT_NINE="$(run_case "$HOME_NINE" "$BINARY_ONE" "$LOG_NINE" "" "$DISABLED_EXACT")" \
  || fail "an explicitly disabled scheduler failed the deployment reload"

/usr/bin/python3 - "$LOG_NINE" "$UID_NOW" <<'PY'
import sys

log_path, uid = sys.argv[1:]
with open(log_path, encoding="utf-8") as handle:
    actual = [line.rstrip("\n") for line in handle]
assert actual == [f"print-disabled gui/{uid}"], actual
PY
case "$OUTPUT_NINE" in
  *"Preserved explicitly disabled LaunchAgent: com.eevee.scheduler"*) ;;
  *) fail "the exact scheduler disable was not reported: $OUTPUT_NINE" ;;
esac
case "$OUTPUT_NINE" in
  *"Reloaded LaunchAgent"*) fail "the explicitly disabled scheduler was reloaded" ;;
esac

# A merely similar disabled label must not suppress the exact scheduler.
DISABLED_NEAR=$'disabled services = {\n    "com.eevee.scheduler.extra" => true\n}\n'
LOG_TEN="$TEST_ROOT/ten.log"
: >"$LOG_TEN"
run_case "$HOME_NINE" "$BINARY_ONE" "$LOG_TEN" "" "$DISABLED_NEAR" >/dev/null \
  || fail "a near-match disabled label stopped the exact scheduler reload"

/usr/bin/python3 - "$LOG_TEN" "$UID_NOW" "$AGENTS_NINE" <<'PY'
import sys

log_path, uid, agents = sys.argv[1:]
with open(log_path, encoding="utf-8") as handle:
    actual = [line.rstrip("\n") for line in handle]
expected = [
    f"print-disabled gui/{uid}",
    f"bootout gui/{uid}/com.eevee.scheduler",
    f"bootstrap gui/{uid} {agents}/com.eevee.scheduler.plist",
    f"kickstart gui/{uid}/com.eevee.scheduler",
]
assert actual == expected, (actual, expected)
PY

echo "Eevee binary LaunchAgent reload tests passed"
