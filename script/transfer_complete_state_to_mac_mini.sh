#!/usr/bin/env bash
set -euo pipefail

# Transfer Connor's complete private EEVEE continuity state directly from the
# MacBook to the Mac mini. Source code travels through GitHub; mutable/private
# state travels over SSH and is never committed to Git.

SOURCE_HOME="${EEVEE_SOURCE_HOME:-$HOME}"
MODE="transfer"
TARGET=""

usage() {
  cat <<'EOF'
Usage:
  bash script/transfer_complete_state_to_mac_mini.sh [--plan] user@host

Examples:
  bash script/transfer_complete_state_to_mac_mini.sh --plan connorrivera@Connors-Mac-mini.local
  bash script/transfer_complete_state_to_mac_mini.sh connorrivera@Connors-Mac-mini.local

The complete private transfer includes:
  - the entire Obsidian vault, including .obsidian configuration;
  - EEVEE runtime databases, goals, thoughts, projects, UI and worker state;
  - the full E.E.V.E.E-brain training/model workspace;
  - Codex sessions, memories, attachments, goals and configuration;
  - ChatGPT conversation/project cache;
  - EEVEE scheduler and legacy operational state.

It deliberately does not transfer ~/.codex/auth.json, the Codex installation
ID, macOS Keychain data, or stale lock/socket/PID files. Sign in on the Mac
mini and recreate machine-scoped credentials there.
EOF
}

fail() {
  printf 'ERROR: %s\n' "$*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --plan)
      MODE="plan"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    --*)
      fail "unknown option: $1"
      ;;
    *)
      [[ -z "$TARGET" ]] || fail "only one destination is allowed"
      TARGET="$1"
      shift
      ;;
  esac
done

[[ -n "$TARGET" ]] || { usage >&2; exit 2; }
[[ "$TARGET" =~ ^[A-Za-z0-9._-]+@[A-Za-z0-9._-]+$ ]] \
  || fail "destination must look like user@host"

required_sources=(
  "Documents/Obsidian Vault"
  "Library/Application Support/com.eevee.desktop"
  "E.E.V.E.E-brain"
  ".codex"
)

optional_sources=(
  "Library/Application Support/com.openai.chat"
  "Library/Application Support/Eevee"
)

printf 'Complete EEVEE continuity inventory from %s:\n' "$SOURCE_HOME"
total_kib=0
for relative in "${required_sources[@]}"; do
  source_path="$SOURCE_HOME/$relative"
  [[ -d "$source_path" ]] || fail "required state is missing: $source_path"
  size_kib="$(du -sk "$source_path" | awk '{print $1}')"
  file_count="$(find "$source_path" -type f | wc -l | tr -d ' ')"
  total_kib=$((total_kib + size_kib))
  printf '  required  %10s KiB  %8s files  %s\n' "$size_kib" "$file_count" "$relative"
done

for relative in "${optional_sources[@]}"; do
  source_path="$SOURCE_HOME/$relative"
  if [[ -d "$source_path" ]]; then
    size_kib="$(du -sk "$source_path" | awk '{print $1}')"
    file_count="$(find "$source_path" -type f | wc -l | tr -d ' ')"
    total_kib=$((total_kib + size_kib))
    printf '  optional  %10s KiB  %8s files  %s\n' "$size_kib" "$file_count" "$relative"
  else
    printf '  absent                              %s\n' "$relative"
  fi
done
printf '  total     %10s KiB\n' "$total_kib"
printf '  excluded  Codex auth/installation identity, Keychain credentials, and stale process files\n'

if [[ "$MODE" == "plan" ]]; then
  printf 'Plan only; no files were transferred.\n'
  exit 0
fi

for command_name in ssh rsync; do
  command -v "$command_name" >/dev/null || fail "$command_name is required"
done

running_apps=()
for process_name in Codex ChatGPT E.E.V.E.E eevee-desktop; do
  if pgrep -x "$process_name" >/dev/null 2>&1; then
    running_apps+=("$process_name")
  fi
done
if [[ ${#running_apps[@]} -gt 0 ]]; then
  fail "quit these apps before transfer so their databases are consistent: ${running_apps[*]}"
fi

running_services="$(launchctl list 2>/dev/null | awk '$1 != "-" && $3 ~ /^com\.eevee\./ {print $3}' | sort | tr '\n' ' ')"
if [[ -n "$running_services" ]]; then
  fail "stop active EEVEE/training LaunchAgents before transfer: $running_services"
fi

ssh -o ConnectTimeout=10 "$TARGET" /usr/bin/true \
  || fail "cannot reach $TARGET; enable Remote Login on the Mac mini first"

remote_home="$(ssh "$TARGET" '/usr/bin/printf %s "$HOME"')"
[[ "$remote_home" == /Users/* ]] || fail "unexpected remote home: $remote_home"

remote_running_apps=()
for process_name in Codex ChatGPT E.E.V.E.E eevee-desktop; do
  if ssh "$TARGET" /usr/bin/pgrep -x "$process_name" >/dev/null 2>&1; then
    remote_running_apps+=("$process_name")
  fi
done
if [[ ${#remote_running_apps[@]} -gt 0 ]]; then
  fail "quit these apps on the Mac mini before transfer: ${remote_running_apps[*]}"
fi

remote_running_services="$(ssh "$TARGET" "/bin/launchctl list 2>/dev/null | /usr/bin/awk '\$1 != \"-\" && \$3 ~ /^com\\.eevee\\./ {print \$3}' | /usr/bin/sort | /usr/bin/tr '\\n' ' '")"
if [[ -n "$remote_running_services" ]]; then
  fail "stop active EEVEE LaunchAgents on the Mac mini before transfer: $remote_running_services"
fi

available_kib="$(ssh "$TARGET" /bin/df -Pk "$remote_home" | /usr/bin/tail -1 | /usr/bin/awk '{print $4}')"
[[ "$available_kib" =~ ^[0-9]+$ ]] || fail "could not determine free space on the Mac mini"
required_kib=$((total_kib + total_kib / 10 + 1048576))
(( available_kib >= required_kib )) \
  || fail "Mac mini needs at least $required_kib KiB free; observed $available_kib KiB"

remote_quote() {
  printf '%q' "$1"
}

transfer_started_at="$(date -u '+%Y%m%dT%H%M%SZ')"
backup_root="$remote_home/.eevee-migration/backups/$transfer_started_at"
ssh "$TARGET" "/bin/mkdir -p $(remote_quote "$backup_root")"

transfer_tree() {
  local relative="$1"
  local source_path="$SOURCE_HOME/$relative"
  local destination_path="$remote_home/$relative"
  local destination_parent
  local remote_parent
  local remote_destination
  local remote_backup

  [[ -d "$source_path" ]] || return 0
  destination_parent="$(dirname "$destination_path")"
  remote_parent="$(remote_quote "$destination_parent")"
  remote_destination="$(remote_quote "$destination_path")"
  remote_backup="$(remote_quote "$backup_root/$relative")"

  ssh "$TARGET" "/bin/mkdir -p $remote_parent"
  printf '\nTransferring %s\n' "$relative"

  if [[ "$relative" == ".codex" ]]; then
    rsync -aE --partial --progress --backup --backup-dir="$remote_backup" \
      --exclude '/auth.json' --exclude '/installation_id' \
      "$source_path/" "$TARGET:$remote_destination/"
    verification="$(rsync -aEn --exclude '/auth.json' --exclude '/installation_id' "$source_path/" "$TARGET:$remote_destination/" | sed '/^$/d')"
  elif [[ "$relative" == "Library/Application Support/com.eevee.desktop" ]]; then
    rsync -aE --partial --progress --backup --backup-dir="$remote_backup" \
      --exclude '*.lock' --exclude '*.sock' --exclude '*.pid' \
      "$source_path/" "$TARGET:$remote_destination/"
    verification="$(rsync -aEn --exclude '*.lock' --exclude '*.sock' --exclude '*.pid' "$source_path/" "$TARGET:$remote_destination/" | sed '/^$/d')"
  else
    rsync -aE --partial --progress --backup --backup-dir="$remote_backup" \
      "$source_path/" "$TARGET:$remote_destination/"
    verification="$(rsync -aEn "$source_path/" "$TARGET:$remote_destination/" | sed '/^$/d')"
  fi

  [[ -z "$verification" ]] || fail "verification found uncopied changes in $relative"
  printf 'Verified %s\n' "$relative"
}

for relative in "${required_sources[@]}"; do
  transfer_tree "$relative"
done
for relative in "${optional_sources[@]}"; do
  transfer_tree "$relative"
done

ssh "$TARGET" "/bin/mkdir -p $(remote_quote "$remote_home/.eevee-migration")"
completed_at="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
receipt="$(printf 'completed_at=%s\nsource_host=%s\ntarget_host=%s\ntransferred_kib=%s\nbackup_root=%s\nauth_transferred=false\ninstallation_id_transferred=false\n' \
  "$completed_at" "$(hostname)" "$TARGET" "$total_kib" "$backup_root")"
printf '%s' "$receipt" | ssh "$TARGET" "/usr/bin/tee $(remote_quote "$remote_home/.eevee-migration/latest-complete-state-transfer.txt") >/dev/null"

printf '\nComplete private EEVEE state transfer verified.\n'
printf 'Receipt: %s/.eevee-migration/latest-complete-state-transfer.txt\n' "$remote_home"
printf 'Any replaced destination files were preserved under %s\n' "$backup_root"
printf 'Sign in to ChatGPT/Codex and recreate Keychain-backed credentials on the Mac mini.\n'
