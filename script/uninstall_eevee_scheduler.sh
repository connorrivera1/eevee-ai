#!/bin/bash
set -euo pipefail

LABEL="com.eevee.scheduler"
ACTION="${1:-uninstall}"

die() {
  echo "uninstall_eevee_scheduler.sh: $*" >&2
  exit 1
}

case "$ACTION" in
  uninstall|status|print)
    ;;
  -h|--help|help)
    echo "usage: uninstall_eevee_scheduler.sh [uninstall|status|print]"
    exit 0
    ;;
  *)
    die "unknown action: $ACTION"
    ;;
esac
[[ $# -le 1 ]] || die "unexpected argument: $2"

USER_HOME="${HOME:-}"
[[ "$USER_HOME" == /* ]] || die "HOME must be an absolute path"
LAUNCH_AGENTS_DIR="$USER_HOME/Library/LaunchAgents"
PLIST_PATH="$LAUNCH_AGENTS_DIR/$LABEL.plist"
STATE_DIR="$USER_HOME/Library/Application Support/Eevee/scheduler"
BACKUP_DIR="$STATE_DIR/launchagent-backups"
USER_ID="$(/usr/bin/id -u)"
DOMAIN_TARGET="gui/$USER_ID"
SERVICE_TARGET="$DOMAIN_TARGET/$LABEL"

is_loaded() {
  /bin/launchctl print "$SERVICE_TARGET" >/dev/null 2>&1
}

wait_until_unloaded() {
  local attempt
  for attempt in {1..40}; do
    is_loaded || return 0
    /bin/sleep 0.1
  done
  return 1
}

validate_existing_plist() {
  [[ ! -L "$PLIST_PATH" ]] || die "refusing plist symlink: $PLIST_PATH"
  [[ -f "$PLIST_PATH" ]] || die "expected a regular plist: $PLIST_PATH"
  /usr/bin/plutil -lint "$PLIST_PATH" >/dev/null \
    || die "existing plist is malformed: $PLIST_PATH"
  local existing_label
  existing_label="$(/usr/bin/plutil -extract Label raw -o - "$PLIST_PATH" 2>/dev/null || true)"
  [[ "$existing_label" == "$LABEL" ]] \
    || die "existing plist has label '$existing_label'; refusing to remove it"
}

if [[ "$ACTION" == "status" ]]; then
  status=0
  is_loaded && echo "loaded: $SERVICE_TARGET" || {
    echo "not loaded: $SERVICE_TARGET"
    status=3
  }
  [[ -f "$PLIST_PATH" && ! -L "$PLIST_PATH" ]] \
    && echo "plist present: $PLIST_PATH" \
    || echo "plist absent or unsafe: $PLIST_PATH"
  exit "$status"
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
is_loaded && WAS_LOADED=1
if [[ "$PLIST_EXISTS" -eq 0 && "$WAS_LOADED" -eq 0 ]]; then
  echo "already uninstalled: $SERVICE_TARGET"
  exit 0
fi

BACKUP_PATH=""
if [[ "$PLIST_EXISTS" -eq 1 ]]; then
  [[ ! -L "$STATE_DIR" && ! -L "$BACKUP_DIR" ]] || die "refusing scheduler state symlink"
  /bin/mkdir -p "$BACKUP_DIR"
  /bin/chmod 700 "$STATE_DIR" "$BACKUP_DIR"
  timestamp="$(/bin/date -u '+%Y%m%dT%H%M%SZ')"
  BACKUP_PATH="$BACKUP_DIR/$LABEL.plist.$timestamp.$$.uninstalled"
fi
if [[ "$WAS_LOADED" -eq 1 ]]; then
  /bin/launchctl bootout "$SERVICE_TARGET"
  wait_until_unloaded || die "service remained loaded after bootout"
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
[[ -z "$BACKUP_PATH" ]] || echo "recoverable plist backup: $BACKUP_PATH"
echo "scheduler state and logs were retained"
