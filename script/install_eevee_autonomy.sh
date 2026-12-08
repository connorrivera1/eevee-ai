#!/bin/bash
set -euo pipefail

LABEL="com.eevee.autonomy"
DEFAULT_INTERVAL_SECONDS=300
MIN_INTERVAL_SECONDS=60
MAX_INTERVAL_SECONDS=86400

ACTION="install"
INTERVAL_SECONDS="$DEFAULT_INTERVAL_SECONDS"
REQUESTED_PYTHON=""

usage() {
  /bin/cat <<'EOF'
usage: install_eevee_autonomy.sh [install|status|print|print-plist] [options]

Actions:
  install      Validate, back up, install, bootstrap, and kick-start the agent.
  status       Report whether the service and its plist are present.
  print        Print launchd's current service record without changing it.
  print-plist  Print the proposal without writing Eevee-managed files.

Options:
  --interval SECONDS  Due-check interval (60-86400; default: 300).
  --python PATH       Absolute Python 3 executable to place in ProgramArguments.
  -h, --help          Show this help.

The LaunchAgent is user-scoped. It runs RankForge independently of the Eevee
GUI and writes logs under ~/Library/Logs/Eevee.
EOF
}

die() {
  echo "install_eevee_autonomy.sh: $*" >&2
  exit 1
}

if [[ $# -gt 0 && "${1#--}" == "$1" ]]; then
  ACTION="$1"
  shift
fi

while [[ $# -gt 0 ]]; do
  case "$1" in
    --interval)
      [[ $# -ge 2 ]] || die "--interval requires a value"
      INTERVAL_SECONDS="$2"
      shift 2
      ;;
    --python)
      [[ $# -ge 2 ]] || die "--python requires a value"
      REQUESTED_PYTHON="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "unknown option: $1"
      ;;
  esac
done

case "$ACTION" in
  install|status|print|print-plist)
    ;;
  help)
    usage
    exit 0
    ;;
  *)
    die "unknown action: $ACTION"
    ;;
esac

if [[ ! "$INTERVAL_SECONDS" =~ ^[0-9]{1,8}$ ]]; then
  die "--interval must be an integer from $MIN_INTERVAL_SECONDS to $MAX_INTERVAL_SECONDS"
fi
INTERVAL_SECONDS=$((10#$INTERVAL_SECONDS))
if (( INTERVAL_SECONDS < MIN_INTERVAL_SECONDS )) \
  || (( INTERVAL_SECONDS > MAX_INTERVAL_SECONDS )); then
  die "--interval must be an integer from $MIN_INTERVAL_SECONDS to $MAX_INTERVAL_SECONDS"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd -P)"
RANKFORGE_CLI="$REPO_ROOT/apps/rankforge/rankforge.py"

USER_HOME="${HOME:-}"
[[ "$USER_HOME" == /* ]] || die "HOME must be an absolute path"

LAUNCH_AGENTS_DIR="$USER_HOME/Library/LaunchAgents"
PLIST_PATH="$LAUNCH_AGENTS_DIR/$LABEL.plist"
# The state directory is NOT "Eevee/autonomy".
#
# It is the one the desktop app reads. `apps/desktop/src/lib.rs` opens
# `com.eevee.desktop/rankforge-autonomy/autonomy.json` at two call sites to
# answer "what is going out next", `apps/rankforge/daily.sh` defaults to the
# same path, and so does `rf/cli.py`. This installer pointed somewhere else,
# so the LaunchAgent it installs kept its own separate plan and config.
#
# On 2026-08-05 that produced two live schedules at once: three slots in one
# directory, eight in the other, both enabled. The owner had fixed his topic
# roster five times and watched it "revert" — he was editing whichever
# directory that session found, while the other kept running. Eevee told him
# "Fanum, 4:38" while a session told him "Jynxzi, 4:08"; both were reading
# their own file and both were right about it.
#
# `script/tests/test_state_dir_is_single.sh` pins this path to the app's and
# fails the build if the two ever separate again.
STATE_DIR="$USER_HOME/Library/Application Support/com.eevee.desktop/rankforge-autonomy"
BACKUP_DIR="$STATE_DIR/launchagent-backups"
LOG_DIR="$USER_HOME/Library/Logs/Eevee"
STDOUT_LOG="$LOG_DIR/autonomy.out.log"
STDERR_LOG="$LOG_DIR/autonomy.err.log"

USER_ID="$(/usr/bin/id -u)"
DOMAIN_TARGET="gui/$USER_ID"
SERVICE_TARGET="$DOMAIN_TARGET/$LABEL"

PYTHON_PATH=""
CANDIDATE_PATH=""
TARGET_TEMP=""

cleanup() {
  local status=$?
  if [[ -n "$CANDIDATE_PATH" && -e "$CANDIDATE_PATH" ]]; then
    /bin/rm -f "$CANDIDATE_PATH" || true
  fi
  if [[ -n "$TARGET_TEMP" && -e "$TARGET_TEMP" ]]; then
    /bin/rm -f "$TARGET_TEMP" || true
  fi
  exit "$status"
}
trap cleanup EXIT

resolve_python() {
  local discovered
  local discovered_dir

  if [[ -n "$REQUESTED_PYTHON" ]]; then
    [[ "$REQUESTED_PYTHON" == /* ]] || die "--python must be an absolute path"
    PYTHON_PATH="$REQUESTED_PYTHON"
  else
    discovered="$(command -v python3 || true)"
    [[ -n "$discovered" ]] || die "python3 was not found"
    [[ "$discovered" == /* ]] || die "python3 did not resolve to an absolute path"
    discovered_dir="$(cd "$(dirname "$discovered")" && pwd -P)"
    PYTHON_PATH="$discovered_dir/$(basename "$discovered")"
  fi

  [[ -x "$PYTHON_PATH" ]] || die "Python executable is unavailable: $PYTHON_PATH"
}

is_loaded() {
  /bin/launchctl print "$SERVICE_TARGET" >/dev/null 2>&1
}

print_status() {
  local exit_status=0
  local service_record

  if is_loaded; then
    echo "loaded: $SERVICE_TARGET"
    service_record="$(/bin/launchctl print "$SERVICE_TARGET" 2>/dev/null || true)"
    echo "$service_record" \
      | /usr/bin/awk '/^[[:space:]]*(state|runs|last exit code) = / {
          sub(/^[[:space:]]*/, "");
          print "launchd " $0
        }'
  else
    echo "not loaded: $SERVICE_TARGET"
    exit_status=3
  fi

  if [[ -f "$PLIST_PATH" && ! -L "$PLIST_PATH" ]]; then
    echo "plist present: $PLIST_PATH"
  elif [[ -L "$PLIST_PATH" ]]; then
    echo "unsafe plist symlink present: $PLIST_PATH" >&2
    exit_status=1
  else
    echo "plist absent: $PLIST_PATH"
  fi

  return "$exit_status"
}

emit_plist() {
  "$PYTHON_PATH" - \
    "$LABEL" \
    "$PYTHON_PATH" \
    "$RANKFORGE_CLI" \
    "$STATE_DIR" \
    "$REPO_ROOT" \
    "$STDOUT_LOG" \
    "$STDERR_LOG" \
    "$INTERVAL_SECONDS" <<'PY'
import plistlib
import sys

(
    label,
    python_path,
    rankforge_cli,
    state_dir,
    repo_root,
    stdout_log,
    stderr_log,
    interval_seconds,
) = sys.argv[1:]

payload = {
    "Label": label,
    "ProgramArguments": [
        python_path,
        rankforge_cli,
        "autonomy",
        "run-due",
        "--state-dir",
        state_dir,
    ],
    "WorkingDirectory": repo_root,
    "RunAtLoad": True,
    "StartInterval": int(interval_seconds),
    "ProcessType": "Background",
    "AssociatedBundleIdentifiers": ["com.eevee.desktop"],
    "ThrottleInterval": 30,
    "Umask": 0o077,
    "StandardOutPath": stdout_log,
    "StandardErrorPath": stderr_log,
    "EnvironmentVariables": {
        "PATH": "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        "PYTHONUNBUFFERED": "1",
    },
}

plistlib.dump(payload, sys.stdout.buffer, fmt=plistlib.FMT_XML, sort_keys=False)
PY
}

validate_candidate() {
  local candidate="$1"

  /usr/bin/plutil -lint "$candidate" >/dev/null
  "$PYTHON_PATH" - \
    "$candidate" \
    "$LABEL" \
    "$PYTHON_PATH" \
    "$RANKFORGE_CLI" \
    "$STATE_DIR" \
    "$REPO_ROOT" \
    "$STDOUT_LOG" \
    "$STDERR_LOG" \
    "$INTERVAL_SECONDS" <<'PY'
import plistlib
import sys

(
    plist_path,
    expected_label,
    expected_python,
    expected_cli,
    expected_state_dir,
    expected_repo_root,
    expected_stdout,
    expected_stderr,
    expected_interval,
) = sys.argv[1:]

with open(plist_path, "rb") as handle:
    payload = plistlib.load(handle)

expected_arguments = [
    expected_python,
    expected_cli,
    "autonomy",
    "run-due",
    "--state-dir",
    expected_state_dir,
]

checks = {
    "Label": payload.get("Label") == expected_label,
    "ProgramArguments": payload.get("ProgramArguments") == expected_arguments,
    "WorkingDirectory": payload.get("WorkingDirectory") == expected_repo_root,
    "RunAtLoad": payload.get("RunAtLoad") is True,
    "StartInterval": payload.get("StartInterval") == int(expected_interval),
    "StandardOutPath": payload.get("StandardOutPath") == expected_stdout,
    "StandardErrorPath": payload.get("StandardErrorPath") == expected_stderr,
    "AssociatedBundleIdentifiers": payload.get("AssociatedBundleIdentifiers")
    == ["com.eevee.desktop"],
    "KeepAlive omitted": "KeepAlive" not in payload,
}

failed = [name for name, passed in checks.items() if not passed]
if failed:
    raise SystemExit("invalid LaunchAgent fields: " + ", ".join(failed))
PY
}

validate_existing_plist() {
  local existing_label

  [[ ! -L "$PLIST_PATH" ]] || die "refusing to replace plist symlink: $PLIST_PATH"
  [[ -f "$PLIST_PATH" ]] || die "expected a regular plist: $PLIST_PATH"
  /usr/bin/plutil -lint "$PLIST_PATH" >/dev/null \
    || die "existing plist is malformed; refusing to replace it: $PLIST_PATH"
  existing_label="$(/usr/bin/plutil -extract Label raw -o - "$PLIST_PATH" 2>/dev/null || true)"
  [[ "$existing_label" == "$LABEL" ]] \
    || die "existing plist has label '$existing_label'; refusing to replace it"
}

ensure_directory() {
  local path="$1"
  local mode="$2"

  [[ ! -L "$path" ]] || die "refusing directory symlink: $path"
  if [[ -e "$path" ]]; then
    [[ -d "$path" ]] || die "expected a directory: $path"
    return
  fi

  /bin/mkdir -p "$path"
  /bin/chmod "$mode" "$path"
}

wait_until_unloaded() {
  local attempt
  for attempt in {1..40}; do
    if ! is_loaded; then
      return 0
    fi
    /bin/sleep 0.1
  done
  return 1
}

bootout_loaded_service() {
  /bin/launchctl bootout "$SERVICE_TARGET"
  wait_until_unloaded \
    || die "service remained loaded after bootout: $SERVICE_TARGET"
}

if [[ "$ACTION" == "status" ]]; then
  status_result=0
  print_status || status_result=$?
  if [[ -f "$STATE_DIR/config.json" && ! -L "$STATE_DIR/config.json" ]]; then
    resolve_python
    echo "worker readiness:"
    if ! "$PYTHON_PATH" "$RANKFORGE_CLI" autonomy status \
      --state-dir "$STATE_DIR"; then
      status_result=1
    fi
  else
    echo "worker config absent: $STATE_DIR/config.json"
  fi
  exit "$status_result"
fi

if [[ "$ACTION" == "print" ]]; then
  /bin/launchctl print "$SERVICE_TARGET"
  exit $?
fi

resolve_python

if [[ "$ACTION" == "print-plist" ]]; then
  emit_plist
  exit 0
fi

[[ -f "$RANKFORGE_CLI" && ! -L "$RANKFORGE_CLI" ]] \
  || die "RankForge CLI is unavailable or symlinked: $RANKFORGE_CLI"

if ! "$PYTHON_PATH" "$RANKFORGE_CLI" autonomy run-due --help >/dev/null 2>&1; then
  die "RankForge does not expose the required 'autonomy run-due' command"
fi

CANDIDATE_PATH="$(/usr/bin/mktemp "/tmp/eevee-autonomy.plist.XXXXXX")"
emit_plist >"$CANDIDATE_PATH"
/bin/chmod 600 "$CANDIDATE_PATH"
validate_candidate "$CANDIDATE_PATH"

OLD_EXISTED=0
OLD_WAS_LOADED=0
CONTENT_CHANGED=1
REPLACED=0
BACKUP_PATH=""
FAILED_PATH=""

if [[ -e "$PLIST_PATH" || -L "$PLIST_PATH" ]]; then
  validate_existing_plist
  OLD_EXISTED=1
  if /usr/bin/cmp -s "$CANDIDATE_PATH" "$PLIST_PATH"; then
    CONTENT_CHANGED=0
  fi
fi

if is_loaded; then
  OLD_WAS_LOADED=1
  [[ "$OLD_EXISTED" -eq 1 ]] \
    || die "service is loaded without the expected plist; boot it out before installing"
fi

ensure_directory "$LAUNCH_AGENTS_DIR" 700
ensure_directory "$STATE_DIR" 700
ensure_directory "$BACKUP_DIR" 700
ensure_directory "$LOG_DIR" 700

TIMESTAMP="$(/bin/date -u '+%Y%m%dT%H%M%SZ')"

if [[ "$CONTENT_CHANGED" -eq 1 && "$OLD_EXISTED" -eq 1 ]]; then
  BACKUP_PATH="$BACKUP_DIR/$LABEL.plist.$TIMESTAMP.$$.bak"
  /bin/cp -p "$PLIST_PATH" "$BACKUP_PATH"
  /bin/chmod 600 "$BACKUP_PATH"
  /usr/bin/plutil -lint "$BACKUP_PATH" >/dev/null
fi

if [[ "$CONTENT_CHANGED" -eq 1 && "$OLD_WAS_LOADED" -eq 1 ]]; then
  bootout_loaded_service
fi

if [[ "$CONTENT_CHANGED" -eq 1 ]]; then
  TARGET_TEMP="$(/usr/bin/mktemp "$LAUNCH_AGENTS_DIR/.$LABEL.plist.XXXXXX")"
  /bin/cp "$CANDIDATE_PATH" "$TARGET_TEMP"
  /bin/chmod 600 "$TARGET_TEMP"
  validate_candidate "$TARGET_TEMP"
  /bin/mv -f "$TARGET_TEMP" "$PLIST_PATH"
  TARGET_TEMP=""
  REPLACED=1
fi

rollback_activation() {
  local recovery_failed=0
  local restore_temp=""

  if is_loaded; then
    if ! /bin/launchctl bootout "$SERVICE_TARGET"; then
      recovery_failed=1
    elif ! wait_until_unloaded; then
      recovery_failed=1
    fi
  fi

  if [[ "$REPLACED" -eq 1 ]]; then
    FAILED_PATH="$BACKUP_DIR/$LABEL.plist.$TIMESTAMP.$$.failed"
    if [[ -f "$PLIST_PATH" && ! -L "$PLIST_PATH" ]]; then
      if ! /bin/mv "$PLIST_PATH" "$FAILED_PATH"; then
        recovery_failed=1
      fi
    fi

    if [[ "$OLD_EXISTED" -eq 1 ]]; then
      restore_temp="$(/usr/bin/mktemp "$LAUNCH_AGENTS_DIR/.$LABEL.restore.XXXXXX")"
      if ! /bin/cp "$BACKUP_PATH" "$restore_temp" \
        || ! /bin/chmod 600 "$restore_temp" \
        || ! /usr/bin/plutil -lint "$restore_temp" >/dev/null \
        || ! /bin/mv -f "$restore_temp" "$PLIST_PATH"; then
        recovery_failed=1
      fi
      if [[ -e "$restore_temp" ]]; then
        /bin/rm -f "$restore_temp" || true
      fi
    fi
  fi

  if [[ "$OLD_WAS_LOADED" -eq 1 && -f "$PLIST_PATH" && ! -L "$PLIST_PATH" ]]; then
    if ! /bin/launchctl bootstrap "$DOMAIN_TARGET" "$PLIST_PATH"; then
      recovery_failed=1
    fi
  fi

  return "$recovery_failed"
}

activation_error=""
if ! is_loaded; then
  if ! /bin/launchctl bootstrap "$DOMAIN_TARGET" "$PLIST_PATH"; then
    activation_error="launchctl bootstrap failed"
  fi
fi

if [[ -z "$activation_error" ]] && ! /bin/launchctl print "$SERVICE_TARGET" >/dev/null; then
  activation_error="launchctl print could not verify the bootstrapped service"
fi

# Do not use kickstart -k here: RunAtLoad may already be processing a due slot,
# and terminating it would risk a partial render or publish transaction.
if [[ -z "$activation_error" ]] && ! /bin/launchctl kickstart "$SERVICE_TARGET"; then
  activation_error="launchctl kickstart failed"
fi

if [[ -n "$activation_error" ]]; then
  if ! rollback_activation; then
    echo "automatic rollback was incomplete; inspect $BACKUP_DIR" >&2
  fi
  die "$activation_error"
fi

echo "installed and loaded: $SERVICE_TARGET"
echo "plist: $PLIST_PATH"
echo "state: $STATE_DIR"
echo "logs: $STDOUT_LOG and $STDERR_LOG"
echo "due-check interval: $INTERVAL_SECONDS seconds"
if [[ -n "$BACKUP_PATH" ]]; then
  echo "previous plist backup: $BACKUP_PATH"
fi
