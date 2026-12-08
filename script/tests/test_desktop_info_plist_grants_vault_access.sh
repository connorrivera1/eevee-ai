#!/usr/bin/env bash
#
# Her memory is a folder in his Documents.
#
# The Obsidian vault at ~/Documents/Obsidian Vault/Eevee is where goals.md,
# the journal and the project notes live, so every deputy that reads her
# standing goals touches a TCC-protected path. Without an
# NSDocumentsFolderUsageDescription in the bundle, macOS never prompts and
# never lists the app under Privacy & Security -> Files and Folders. It just
# denies — and a denied read there can park instead of returning an error.
#
# This test reads the parsed plist rather than grepping XML, and checks that
# tauri.conf.json still points at this file, because a correct plist the
# bundler never reads is the same outage with a cleaner diff.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd -P)"
PLIST="$REPO_ROOT/apps/desktop/Info.plist"
ENTITLEMENTS="$REPO_ROOT/apps/desktop/entitlements.plist"
TAURI_CONF="$REPO_ROOT/apps/desktop/tauri.conf.json"

fail() {
  echo "test_desktop_info_plist_grants_vault_access.sh: $*" >&2
  exit 1
}

[ -f "$PLIST" ] || fail "missing $PLIST"
[ -f "$ENTITLEMENTS" ] || fail "missing $ENTITLEMENTS"
[ -f "$TAURI_CONF" ] || fail "missing $TAURI_CONF"

/usr/bin/plutil -lint "$PLIST" >/dev/null || fail "Info.plist is not a valid plist"
/usr/bin/plutil -lint "$ENTITLEMENTS" >/dev/null || fail "entitlements.plist is not a valid plist"

CONFIGURED_PLIST="$(/usr/bin/plutil -extract bundle.macOS.infoPlist raw -o - "$TAURI_CONF" 2>/dev/null || true)"
if [ "$CONFIGURED_PLIST" != "Info.plist" ]; then
  fail "tauri.conf.json bundle.macOS.infoPlist is '${CONFIGURED_PLIST:-<unset>}', not 'Info.plist' — the usage descriptions would never reach the built bundle"
fi

CONFIGURED_ENTITLEMENTS="$(/usr/bin/plutil -extract bundle.macOS.entitlements raw -o - "$TAURI_CONF" 2>/dev/null || true)"
if [ "$CONFIGURED_ENTITLEMENTS" != "entitlements.plist" ]; then
  fail "tauri.conf.json bundle.macOS.entitlements is '${CONFIGURED_ENTITLEMENTS:-<unset>}', not 'entitlements.plist'"
fi

for key in \
  NSDocumentsFolderUsageDescription \
  NSDesktopFolderUsageDescription \
  NSDownloadsFolderUsageDescription; do
  value="$(/usr/bin/plutil -extract "$key" raw -o - "$PLIST" 2>/dev/null || true)"
  if [ -z "$value" ]; then
    fail "$key is missing from apps/desktop/Info.plist — macOS can deny protected-folder access without prompting; her vault lives under ~/Documents"
  fi
done

for key in \
  com.apple.security.automation.apple-events \
  com.apple.security.device.audio-input \
  com.apple.security.device.camera \
  com.apple.security.device.microphone \
  com.apple.security.personal-information.calendars \
  com.apple.security.personal-information.speech-recognition; do
  value="$(/usr/libexec/PlistBuddy -c "Print :$key" "$ENTITLEMENTS" 2>/dev/null || true)"
  [ "$value" = "true" ] || fail "$key is missing or disabled in apps/desktop/entitlements.plist"
done

DOCS="$(/usr/bin/plutil -extract NSDocumentsFolderUsageDescription raw -o - "$PLIST")"
case "$DOCS" in
  *[Vv]ault*|*[Nn]otes*|*[Dd]ocuments*) ;;
  *) fail "NSDocumentsFolderUsageDescription does not say why she needs Documents: '$DOCS'" ;;
esac

for key in \
  NSMicrophoneUsageDescription \
  NSSpeechRecognitionUsageDescription \
  NSCalendarsUsageDescription \
  NSAppleEventsUsageDescription; do
  value="$(/usr/bin/plutil -extract "$key" raw -o - "$PLIST" 2>/dev/null || true)"
  [ -n "$value" ] || fail "$key disappeared from apps/desktop/Info.plist"
done

echo "test_desktop_info_plist_grants_vault_access.sh: ok"
