#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd -P)"
INSTALLER="$REPO_ROOT/script/install_eevee_autonomy.sh"
UNINSTALLER="$REPO_ROOT/script/uninstall_eevee_autonomy.sh"

fail() {
  echo "test_eevee_autonomy_launchagent.sh: $*" >&2
  exit 1
}

[[ -f "$INSTALLER" ]] || fail "installer is missing"
[[ -f "$UNINSTALLER" ]] || fail "uninstaller is missing"

/bin/bash -n "$INSTALLER"
/bin/bash -n "$UNINSTALLER"

TEST_ROOT="$(/usr/bin/mktemp -d "/tmp/eevee-autonomy-tests.XXXXXX")"
cleanup() {
  /bin/rm -rf "$TEST_ROOT"
}
trap cleanup EXIT

TEST_HOME="$TEST_ROOT/home with spaces & punctuation"
CANDIDATE="$TEST_ROOT/proposed.plist"
TEST_INTERVAL=420

HOME="$TEST_HOME" "$INSTALLER" print-plist --interval "$TEST_INTERVAL" >"$CANDIDATE"
/usr/bin/plutil -lint "$CANDIDATE" >/dev/null

/usr/bin/python3 - \
  "$CANDIDATE" \
  "$REPO_ROOT" \
  "$TEST_HOME" \
  "$TEST_INTERVAL" <<'PY'
import plistlib
import sys

plist_path, repo_root, home, interval = sys.argv[1:]
with open(plist_path, "rb") as handle:
    payload = plistlib.load(handle)

expected_state = f"{home}/Library/Application Support/com.eevee.desktop/rankforge-autonomy"
expected_args = [
    payload["ProgramArguments"][0],
    f"{repo_root}/apps/rankforge/rankforge.py",
    "autonomy",
    "run-due",
    "--state-dir",
    expected_state,
]

assert payload["Label"] == "com.eevee.autonomy"
assert payload["ProgramArguments"] == expected_args
assert payload["WorkingDirectory"] == repo_root
assert payload["RunAtLoad"] is True
assert payload["StartInterval"] == int(interval)
assert payload["ProcessType"] == "Background"
assert payload["AssociatedBundleIdentifiers"] == ["com.eevee.desktop"]
assert payload["ThrottleInterval"] == 30
assert payload["Umask"] == 0o077
assert payload["StandardOutPath"] == (
    f"{home}/Library/Logs/Eevee/autonomy.out.log"
)
assert payload["StandardErrorPath"] == (
    f"{home}/Library/Logs/Eevee/autonomy.err.log"
)
assert payload["EnvironmentVariables"]["PYTHONUNBUFFERED"] == "1"
assert "KeepAlive" not in payload
PY

if HOME="$TEST_HOME" "$INSTALLER" print-plist --interval 59 >/dev/null 2>&1; then
  fail "installer accepted an interval below the safety floor"
fi

if HOME="$TEST_HOME" "$INSTALLER" print-plist --interval invalid >/dev/null 2>&1; then
  fail "installer accepted a non-numeric interval"
fi

if HOME="$TEST_HOME" "$INSTALLER" unknown-action >/dev/null 2>&1; then
  fail "installer accepted an unknown action"
fi

if HOME="$TEST_HOME" "$INSTALLER" install --python /usr/bin/false \
  >/dev/null 2>&1; then
  fail "installer passed a failed RankForge command preflight"
fi

for command_name in bootstrap bootout kickstart print; do
  /usr/bin/grep -q "launchctl $command_name" "$INSTALLER" \
    || fail "installer is missing launchctl $command_name"
done

for command_name in bootstrap bootout print; do
  /usr/bin/grep -q "launchctl $command_name" "$UNINSTALLER" \
    || fail "uninstaller is missing launchctl $command_name"
done

[[ ! -e "$TEST_HOME/Library/LaunchAgents" ]] \
  || fail "print-plist unexpectedly created the LaunchAgents directory"
[[ ! -e "$TEST_HOME/Library/Application Support/Eevee" ]] \
  || fail "print-plist unexpectedly created Eevee autonomy state"
[[ ! -e "$TEST_HOME/Library/Logs/Eevee" ]] \
  || fail "print-plist unexpectedly created Eevee log files"

echo "Eevee autonomy LaunchAgent script tests passed"
