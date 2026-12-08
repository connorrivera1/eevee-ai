#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd -P)"
INSTALLER="$REPO_ROOT/script/install_eevee_scheduler.sh"
UNINSTALLER="$REPO_ROOT/script/uninstall_eevee_scheduler.sh"

fail() {
  echo "test_eevee_scheduler_launchagent.sh: $*" >&2
  exit 1
}

/bin/bash -n "$INSTALLER"
/bin/bash -n "$UNINSTALLER"

TEST_ROOT="$(/usr/bin/mktemp -d "/tmp/eevee-scheduler-tests.XXXXXX")"
cleanup() {
  /bin/rm -rf "$TEST_ROOT"
}
trap cleanup EXIT

TEST_HOME="$TEST_ROOT/home with spaces & punctuation"
TEST_BINARY="$TEST_ROOT/Eevee test binary"
CANDIDATE="$TEST_ROOT/proposed.plist"
TEST_INTERVAL=75

touch "$TEST_BINARY"
/bin/chmod 700 "$TEST_BINARY"
HOME="$TEST_HOME" "$INSTALLER" print-plist \
  --interval "$TEST_INTERVAL" \
  --binary "$TEST_BINARY" >"$CANDIDATE"
/usr/bin/plutil -lint "$CANDIDATE" >/dev/null

/usr/bin/python3 - \
  "$CANDIDATE" "$TEST_HOME" "$TEST_BINARY" "$TEST_INTERVAL" <<'PY'
import plistlib
import sys

path, home, binary, interval = sys.argv[1:]
with open(path, "rb") as handle:
    payload = plistlib.load(handle)
assert payload["Label"] == "com.eevee.scheduler"
assert payload["ProgramArguments"] == [binary, "--scheduler-tick"]
assert payload["RunAtLoad"] is True
assert payload["StartInterval"] == int(interval)
assert payload["ProcessType"] == "Background"
assert payload["AssociatedBundleIdentifiers"] == ["com.eevee.desktop"]
assert payload["StandardOutPath"] == (
    f"{home}/Library/Logs/Eevee/scheduler.out.log"
)
assert payload["StandardErrorPath"] == (
    f"{home}/Library/Logs/Eevee/scheduler.err.log"
)
assert payload["EnvironmentVariables"]["EEVEE_HEADLESS_ROUTE_CACHE_ONLY"] == "1"
assert "KeepAlive" not in payload
PY

DEFAULT_CANDIDATE="$TEST_ROOT/default.plist"
HOME="$TEST_HOME" "$INSTALLER" print-plist >"$DEFAULT_CANDIDATE"
/usr/bin/python3 - "$DEFAULT_CANDIDATE" "$TEST_HOME" <<'PY'
import plistlib
import sys

path, home = sys.argv[1:]
with open(path, "rb") as handle:
    payload = plistlib.load(handle)
expected = f"{home}/Library/Application Support/com.eevee.desktop/bin/eevee-scheduler"
assert payload["ProgramArguments"] == [expected, "--scheduler-tick"]
PY

HOME="$TEST_HOME" "$INSTALLER" print-plist \
  --interval 29 --binary "$TEST_BINARY" >/dev/null 2>&1 \
  && fail "installer accepted an interval below the safety floor"
HOME="$TEST_HOME" "$INSTALLER" print-plist \
  --interval invalid --binary "$TEST_BINARY" >/dev/null 2>&1 \
  && fail "installer accepted a non-numeric interval"
HOME="$TEST_HOME" "$INSTALLER" unknown-action >/dev/null 2>&1 \
  && fail "installer accepted an unknown action"
HOME="$TEST_HOME" "$INSTALLER" build-install --binary "$TEST_BINARY" >/dev/null 2>&1 \
  && fail "build-install accepted an alternate binary destination"

/usr/bin/grep -q -- '--bin eevee-scheduler' "$INSTALLER" \
  || fail "build-install does not build the dedicated scheduler target"

for command_name in bootstrap bootout enable kickstart print; do
  /usr/bin/grep -q "launchctl $command_name" "$INSTALLER" \
    || fail "installer is missing launchctl $command_name"
done
for command_name in bootstrap bootout print; do
  /usr/bin/grep -q "launchctl $command_name" "$UNINSTALLER" \
    || fail "uninstaller is missing launchctl $command_name"
done

[[ ! -e "$TEST_HOME/Library/LaunchAgents" ]] \
  || fail "print-plist unexpectedly created LaunchAgents"
[[ ! -e "$TEST_HOME/Library/Application Support/Eevee" ]] \
  || fail "print-plist unexpectedly created scheduler state"
[[ ! -e "$TEST_HOME/Library/Logs/Eevee" ]] \
  || fail "print-plist unexpectedly created scheduler logs"

echo "Eevee scheduler LaunchAgent script tests passed"
