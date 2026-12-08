#!/bin/bash
set -euo pipefail

LABEL="com.eevee.autonomy"
ACTION="${1:-uninstall}"

usage() {
  /bin/cat <<'EOF'
usage: uninstall_eevee_autonomy.sh [uninstall|status|print]

Actions:
  uninstall  Boot out the service and move its plist to a recoverable backup.
  status     Report whether the service and its plist are present.
  print      Print launchd's current service record without changing it.

Uninstall leaves Eevee's autonomy state and logs intact.
EOF
}

die() {
  echo "uninstall_eevee_autonomy.sh: $*" >&2
  exit 1
}

if [[ "$ACTION" == "-h" || "$ACTION" == "--help" || "$ACTION" == "help" ]]; then
  usage
  exit 0
fi

[[ $# -le 1 ]] || die "unexpected argument: $2"

case "$ACTION" in
  uninstall|status|print)
    ;;
  *)
    die "unknown action: $ACTION"
    ;;
esac

USER_HOME="${HOME:-}"
[[ "$USER_HOME" == /* ]] || die "HOME must be an absolute path"

LAUNCH_AGENTS_DIR="$USER_HOME/Library/LaunchAgents"
PLIST_PATH="$LAUNCH_AGENTS_DIR/$LABEL.plist"
# See install_eevee_autonomy.sh: this must be the app's directory.
STATE_DIR="$USER_HOME/Library/Application Support/com.eevee.desktop/rankforge-autonomy"
BACKUP_DIR="$STATE_DIR/launchagent-backups"

USER_ID="$(/usr/bin/id -u)"
DOMAIN_TARGET="gui/$USER_ID"
SERVICE_TARGET="$DOMAIN_TARGET/$LABEL"

is_loaded() {
  /bin/launchctl print "$SERVICE_TARGET" >/dev/null 2>&1
}

print_status() {
  local exit_status=0

  if is_loaded; then
    echo "loaded: $SERVICE_TARGET"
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

validate_existing_plist() {
  local existing_label

  [[ ! -L "$PLIST_PATH" ]] || die "refusing plist symlink: $PLIST_PATH"
  [[ -f "$PLIST_PATH" ]] || die "expected a regular plist: $PLIST_PATH"
  /usr/bin/plutil -lint "$PLIST_PATH" >/dev/null \
    || die "existing plist is malformed; refusing to remove it: $PLIST_PATH"
  existing_label="$(/usr/bin/plutil -extract Label raw -o - "$PLIST_PATH" 2>/dev/null || true)"
  [[ "$existing_label" == "$LABEL" ]] \
    || die "existing plist has label '$existing_label'; refusing to remove it"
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

if [[ "$ACTION" == "status" ]]; then
  print_status
  exit $?
fi

if [[ "$ACTION" == "print" ]]; then
  /bin/launchctl print "$SERVICE_TARGET"
  exit $?
fi

PLIST_EXISTS=0
WAS_LOADED=0

if [[ -e "$PLIST_PATH" || -L "$PLIST_PATH" ]]; then
  validate_existing_plist
  PLIST_EXISTS=1
fi

if is_loaded; then
  WAS_LOADED=1
fi

if [[ "$PLIST_EXISTS" -eq 0 && "$WAS_LOADED" -eq 0 ]]; then
  echo "already uninstalled: $SERVICE_TARGET"
  exit 0
fi

BACKUP_PATH=""
if [[ "$PLIST_EXISTS" -eq 1 ]]; then
  ensure_directory "$STATE_DIR" 700
  ensure_directory "$BACKUP_DIR" 700
  TIMESTAMP="$(/bin/date -u '+%Y%m%dT%H%M%SZ')"
  BACKUP_PATH="$BACKUP_DIR/$LABEL.plist.$TIMESTAMP.$$.uninstalled"
fi

if [[ "$WAS_LOADED" -eq 1 ]]; then
  /bin/launchctl bootout "$SERVICE_TARGET"
  wait_until_unloaded \
    || die "service remained loaded after bootout: $SERVICE_TARGET"
fi

if [[ "$PLIST_EXISTS" -eq 1 ]]; then
  if ! /bin/mv "$PLIST_PATH" "$BACKUP_PATH"; then
    if [[ "$WAS_LOADED" -eq 1 && -f "$PLIST_PATH" && ! -L "$PLIST_PATH" ]]; then
      /bin/launchctl bootstrap "$DOMAIN_TARGET" "$PLIST_PATH" || true
    fi
    die "could not move plist to its recovery backup"
  fi
  /bin/chmod 600 "$BACKUP_PATH"
fi

echo "uninstalled: $SERVICE_TARGET"
if [[ -n "$BACKUP_PATH" ]]; then
  echo "recoverable plist backup: $BACKUP_PATH"
fi
echo "autonomy state and logs were retained"
