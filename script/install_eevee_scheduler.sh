#!/bin/bash
set -euo pipefail

LABEL="com.eevee.scheduler"
DEFAULT_INTERVAL_SECONDS=60
MIN_INTERVAL_SECONDS=30
MAX_INTERVAL_SECONDS=86400

ACTION="${1:-install}"
if [[ $# -gt 0 && "${1#--}" == "$1" ]]; then
  shift
fi

INTERVAL_SECONDS="$DEFAULT_INTERVAL_SECONDS"
BINARY_PATH=""
BINARY_EXPLICIT=0
ENABLE_SERVICE=0

die() {
  echo "install_eevee_scheduler.sh: $*" >&2
  exit 1
}

usage() {
  /bin/cat <<'EOF'
usage: install_eevee_scheduler.sh [build-install|install|status|print|print-plist] [options]

Options:
  --interval SECONDS  Durable due-check interval (30-86400; default: 60).
  --binary PATH       Exact scheduler-only executable (install actions only).

`build-install` builds and atomically installs the dedicated scheduler-only
binary before loading the service. The user-scoped LaunchAgent invokes one
bounded scheduler tick and exits. The runtime database remains authoritative;
launchd supplies process persistence.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --interval)
      [[ $# -ge 2 ]] || die "--interval requires a value"
      INTERVAL_SECONDS="$2"
      shift 2
      ;;
    --binary)
      [[ $# -ge 2 ]] || die "--binary requires a value"
      BINARY_PATH="$2"
      BINARY_EXPLICIT=1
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
  build-install|install|status|print|print-plist)
    ;;
  help|-h|--help)
    usage
    exit 0
    ;;
  *)
    die "unknown action: $ACTION"
    ;;
esac

[[ "$INTERVAL_SECONDS" =~ ^[0-9]{1,8}$ ]] \
  || die "--interval must be an integer from $MIN_INTERVAL_SECONDS to $MAX_INTERVAL_SECONDS"
INTERVAL_SECONDS=$((10#$INTERVAL_SECONDS))
if (( INTERVAL_SECONDS < MIN_INTERVAL_SECONDS || INTERVAL_SECONDS > MAX_INTERVAL_SECONDS )); then
  die "--interval must be an integer from $MIN_INTERVAL_SECONDS to $MAX_INTERVAL_SECONDS"
fi

USER_HOME="${HOME:-}"
[[ "$USER_HOME" == /* ]] || die "HOME must be an absolute path"

DEFAULT_BINARY="$USER_HOME/Library/Application Support/com.eevee.desktop/bin/eevee-scheduler"
[[ -n "$BINARY_PATH" ]] || BINARY_PATH="$DEFAULT_BINARY"
[[ "$BINARY_PATH" == /* ]] || die "--binary must be an absolute path"
if [[ "$ACTION" == "build-install" && "$BINARY_EXPLICIT" -eq 1 ]]; then
  die "build-install owns the dedicated destination; omit --binary"
fi

LAUNCH_AGENTS_DIR="$USER_HOME/Library/LaunchAgents"
PLIST_PATH="$LAUNCH_AGENTS_DIR/$LABEL.plist"
STATE_DIR="$USER_HOME/Library/Application Support/Eevee/scheduler"
BACKUP_DIR="$STATE_DIR/launchagent-backups"
LOG_DIR="$USER_HOME/Library/Logs/Eevee"
STDOUT_LOG="$LOG_DIR/scheduler.out.log"
STDERR_LOG="$LOG_DIR/scheduler.err.log"
USER_ID="$(/usr/bin/id -u)"
DOMAIN_TARGET="gui/$USER_ID"
SERVICE_TARGET="$DOMAIN_TARGET/$LABEL"
CANDIDATE_PATH=""
TARGET_TEMP=""
BINARY_TEMP=""
# Replacing a signed scheduler at the same path invalidates launchd's cached
# code requirement even if the generated plist is byte-for-byte unchanged.
# Keep this distinct from CONTENT_CHANGED: the plist is not the only thing a
# loaded LaunchAgent remembers.
BINARY_REPLACED=0

cleanup() {
  local status=$?
  [[ -z "$CANDIDATE_PATH" || ! -e "$CANDIDATE_PATH" ]] || /bin/rm -f "$CANDIDATE_PATH"
  [[ -z "$TARGET_TEMP" || ! -e "$TARGET_TEMP" ]] || /bin/rm -f "$TARGET_TEMP"
  [[ -z "$BINARY_TEMP" || ! -e "$BINARY_TEMP" ]] || /bin/rm -f "$BINARY_TEMP"
  exit "$status"
}
trap cleanup EXIT

is_loaded() {
  /bin/launchctl print "$SERVICE_TARGET" >/dev/null 2>&1
}

ensure_directory() {
  local path="$1"
  local mode="$2"
  [[ ! -L "$path" ]] || die "refusing directory symlink: $path"
  if [[ -e "$path" ]]; then
    [[ -d "$path" ]] || die "expected a directory: $path"
  else
    /bin/mkdir -p "$path"
    /bin/chmod "$mode" "$path"
  fi
}

emit_plist() {
  /usr/bin/python3 - \
    "$LABEL" "$BINARY_PATH" "$STDOUT_LOG" "$STDERR_LOG" "$INTERVAL_SECONDS" <<'PY'
import plistlib
import sys

label, binary, stdout_log, stderr_log, interval = sys.argv[1:]
payload = {
    "Label": label,
    "ProgramArguments": [binary, "--scheduler-tick"],
    "RunAtLoad": True,
    "StartInterval": int(interval),
    "ProcessType": "Background",
    "AssociatedBundleIdentifiers": ["com.eevee.desktop"],
    "ThrottleInterval": 10,
    "Umask": 0o077,
    "StandardOutPath": stdout_log,
    "StandardErrorPath": stderr_log,
    "EnvironmentVariables": {
        "PATH": "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        "EEVEE_HEADLESS_ROUTE_CACHE_ONLY": "1",
    },
}
plistlib.dump(payload, sys.stdout.buffer, fmt=plistlib.FMT_XML, sort_keys=False)
PY
}

validate_candidate() {
  local candidate="$1"
  /usr/bin/plutil -lint "$candidate" >/dev/null
  /usr/bin/python3 - \
    "$candidate" "$LABEL" "$BINARY_PATH" "$STDOUT_LOG" "$STDERR_LOG" "$INTERVAL_SECONDS" <<'PY'
import plistlib
import sys

path, label, binary, stdout_log, stderr_log, interval = sys.argv[1:]
with open(path, "rb") as handle:
    payload = plistlib.load(handle)
checks = {
    "Label": payload.get("Label") == label,
    "ProgramArguments": payload.get("ProgramArguments") == [binary, "--scheduler-tick"],
    "RunAtLoad": payload.get("RunAtLoad") is True,
    "StartInterval": payload.get("StartInterval") == int(interval),
    "ProcessType": payload.get("ProcessType") == "Background",
    "AssociatedBundleIdentifiers": payload.get("AssociatedBundleIdentifiers")
        == ["com.eevee.desktop"],
    "StandardOutPath": payload.get("StandardOutPath") == stdout_log,
    "StandardErrorPath": payload.get("StandardErrorPath") == stderr_log,
    "KeepAlive omitted": "KeepAlive" not in payload,
}
failed = [name for name, passed in checks.items() if not passed]
if failed:
    raise SystemExit("invalid LaunchAgent fields: " + ", ".join(failed))
PY
}

validate_existing_plist() {
  [[ ! -L "$PLIST_PATH" ]] || die "refusing to replace plist symlink: $PLIST_PATH"
  [[ -f "$PLIST_PATH" ]] || die "expected a regular plist: $PLIST_PATH"
  /usr/bin/plutil -lint "$PLIST_PATH" >/dev/null \
    || die "existing plist is malformed: $PLIST_PATH"
  local existing_label
  existing_label="$(/usr/bin/plutil -extract Label raw -o - "$PLIST_PATH" 2>/dev/null || true)"
  [[ "$existing_label" == "$LABEL" ]] \
    || die "existing plist has label '$existing_label'; refusing to replace it"
}

wait_until_unloaded() {
  local attempt
  for attempt in {1..40}; do
    is_loaded || return 0
    /bin/sleep 0.1
  done
  return 1
}

if [[ "$ACTION" == "status" ]]; then
  status=0
  if is_loaded; then
    echo "loaded: $SERVICE_TARGET"
  else
    echo "not loaded: $SERVICE_TARGET"
    status=3
  fi
  if [[ -f "$PLIST_PATH" && ! -L "$PLIST_PATH" ]]; then
    echo "plist present: $PLIST_PATH"
  else
    echo "plist absent or unsafe: $PLIST_PATH"
    [[ -L "$PLIST_PATH" ]] && status=1
  fi
  exit "$status"
fi

if [[ "$ACTION" == "print" ]]; then
  /bin/launchctl print "$SERVICE_TARGET"
  exit $?
fi

if [[ "$ACTION" == "print-plist" ]]; then
  emit_plist
  exit 0
fi

if [[ "$ACTION" == "build-install" ]]; then
  REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
  CARGO_PATH="$(command -v cargo || true)"
  [[ -n "$CARGO_PATH" && "$CARGO_PATH" == /* && -x "$CARGO_PATH" ]] \
    || die "cargo is unavailable"
  "$CARGO_PATH" build \
    --manifest-path "$REPO_ROOT/Cargo.toml" \
    -p eevee-desktop \
    --release \
    --bin eevee-scheduler

  BUILT_BINARY="$REPO_ROOT/target/release/eevee-scheduler"
  [[ -x "$BUILT_BINARY" && -f "$BUILT_BINARY" && ! -L "$BUILT_BINARY" ]] \
    || die "the dedicated scheduler binary was not built"
  BINARY_DIR="$(/usr/bin/dirname "$BINARY_PATH")"
  ensure_directory "$BINARY_DIR" 700
  [[ ! -L "$BINARY_PATH" ]] || die "refusing scheduler executable symlink: $BINARY_PATH"
  if [[ -e "$BINARY_PATH" && ! -f "$BINARY_PATH" ]]; then
    die "scheduler executable destination is not a regular file: $BINARY_PATH"
  fi
  BINARY_TEMP="$(/usr/bin/mktemp "$BINARY_DIR/.eevee-scheduler.XXXXXX")"
  /bin/cp "$BUILT_BINARY" "$BINARY_TEMP"
  /bin/chmod 700 "$BINARY_TEMP"
  "$BINARY_TEMP" --scheduler-tick --preflight >/dev/null \
    || die "the staged dedicated scheduler failed preflight"
  /bin/mv -f "$BINARY_TEMP" "$BINARY_PATH"
  BINARY_TEMP=""
  BINARY_REPLACED=1
  ACTION="install"
  ENABLE_SERVICE=1
fi

[[ -x "$BINARY_PATH" && ! -L "$BINARY_PATH" ]] \
  || die "Eevee scheduler executable is unavailable, non-executable, or symlinked: $BINARY_PATH"
"$BINARY_PATH" --scheduler-tick --preflight >/dev/null \
  || die "Eevee scheduler preflight failed"

CANDIDATE_PATH="$(/usr/bin/mktemp "/tmp/eevee-scheduler.plist.XXXXXX")"
emit_plist >"$CANDIDATE_PATH"
/bin/chmod 600 "$CANDIDATE_PATH"
validate_candidate "$CANDIDATE_PATH"

OLD_EXISTED=0
OLD_LOADED=0
CONTENT_CHANGED=1
BACKUP_PATH=""
if [[ -e "$PLIST_PATH" || -L "$PLIST_PATH" ]]; then
  validate_existing_plist
  OLD_EXISTED=1
  /usr/bin/cmp -s "$CANDIDATE_PATH" "$PLIST_PATH" && CONTENT_CHANGED=0
fi
is_loaded && OLD_LOADED=1
if [[ "$OLD_LOADED" -eq 1 && "$OLD_EXISTED" -ne 1 ]]; then
  die "service is loaded without the expected plist"
fi

ensure_directory "$LAUNCH_AGENTS_DIR" 700
ensure_directory "$STATE_DIR" 700
ensure_directory "$BACKUP_DIR" 700
ensure_directory "$LOG_DIR" 700

if [[ "$CONTENT_CHANGED" -eq 1 && "$OLD_EXISTED" -eq 1 ]]; then
  timestamp="$(/bin/date -u '+%Y%m%dT%H%M%SZ')"
  BACKUP_PATH="$BACKUP_DIR/$LABEL.plist.$timestamp.$$.bak"
  /bin/cp -p "$PLIST_PATH" "$BACKUP_PATH"
  /bin/chmod 600 "$BACKUP_PATH"
fi
if [[ ( "$CONTENT_CHANGED" -eq 1 || "$BINARY_REPLACED" -eq 1 ) && "$OLD_LOADED" -eq 1 ]]; then
  # `kickstart` alone retains the old LightWeight Code Requirement.  Reboot
  # the service whenever build-install replaced its executable so launchd
  # reads the current signed bytes before the next durable tick.
  /bin/launchctl bootout "$SERVICE_TARGET"
  wait_until_unloaded || die "service remained loaded after bootout"
fi
if [[ "$CONTENT_CHANGED" -eq 1 ]]; then
  TARGET_TEMP="$(/usr/bin/mktemp "$LAUNCH_AGENTS_DIR/.$LABEL.plist.XXXXXX")"
  /bin/cp "$CANDIDATE_PATH" "$TARGET_TEMP"
  /bin/chmod 600 "$TARGET_TEMP"
  validate_candidate "$TARGET_TEMP"
  /bin/mv -f "$TARGET_TEMP" "$PLIST_PATH"
  TARGET_TEMP=""
fi

if [[ "$ENABLE_SERVICE" -eq 1 ]]; then
  /bin/launchctl enable "$SERVICE_TARGET" \
    || die "launchctl could not enable the dedicated scheduler service"
fi
if ! is_loaded; then
  /bin/launchctl bootstrap "$DOMAIN_TARGET" "$PLIST_PATH" \
    || die "launchctl bootstrap failed"
fi
/bin/launchctl print "$SERVICE_TARGET" >/dev/null \
  || die "launchctl could not verify the scheduler service"
/bin/launchctl kickstart "$SERVICE_TARGET" \
  || die "launchctl kickstart failed"

echo "installed and loaded: $SERVICE_TARGET"
echo "plist: $PLIST_PATH"
echo "logs: $STDOUT_LOG and $STDERR_LOG"
echo "due-check interval: $INTERVAL_SECONDS seconds"
[[ -z "$BACKUP_PATH" ]] || echo "previous plist backup: $BACKUP_PATH"
