#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPT="$ROOT_DIR/script/transfer_complete_state_to_mac_mini.sh"
TEST_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/eevee-state-transfer-test.XXXXXX")"
trap 'rm -rf "$TEST_ROOT"' EXIT

mkdir -p \
  "$TEST_ROOT/Documents/Obsidian Vault/.obsidian" \
  "$TEST_ROOT/Documents/Obsidian Vault/Eevee/projects" \
  "$TEST_ROOT/Library/Application Support/com.eevee.desktop" \
  "$TEST_ROOT/Library/Application Support/com.openai.chat" \
  "$TEST_ROOT/Library/Application Support/Eevee/scheduler" \
  "$TEST_ROOT/E.E.V.E.E-brain" \
  "$TEST_ROOT/.codex/sessions" \
  "$TEST_ROOT/.codex/memories"

printf 'vault\n' > "$TEST_ROOT/Documents/Obsidian Vault/Eevee/projects/meridian.md"
printf 'runtime\n' > "$TEST_ROOT/Library/Application Support/com.eevee.desktop/runtime.sqlite3"
printf 'chat\n' > "$TEST_ROOT/Library/Application Support/com.openai.chat/conversations.data"
printf 'scheduler\n' > "$TEST_ROOT/Library/Application Support/Eevee/scheduler/state.json"
printf 'adapter\n' > "$TEST_ROOT/E.E.V.E.E-brain/SERVING"
printf 'session\n' > "$TEST_ROOT/.codex/sessions/current.jsonl"
printf 'memory\n' > "$TEST_ROOT/.codex/memories/MEMORY.md"
printf 'secret\n' > "$TEST_ROOT/.codex/auth.json"

output="$(EEVEE_SOURCE_HOME="$TEST_ROOT" bash "$SCRIPT" --plan connorrivera@Connors-Mac-mini.local)"

for expected in \
  "Documents/Obsidian Vault" \
  "Library/Application Support/com.eevee.desktop" \
  "E.E.V.E.E-brain" \
  ".codex" \
  "Library/Application Support/com.openai.chat" \
  "Library/Application Support/Eevee" \
  "excluded  Codex auth/installation identity" \
  "Plan only; no files were transferred."; do
  [[ "$output" == *"$expected"* ]] || {
    printf 'missing plan entry: %s\n%s\n' "$expected" "$output" >&2
    exit 1
  }
done

if EEVEE_SOURCE_HOME="$TEST_ROOT" bash "$SCRIPT" --plan invalid-target >/dev/null 2>&1; then
  echo "invalid destination unexpectedly passed" >&2
  exit 1
fi

rm -rf "$TEST_ROOT/Documents/Obsidian Vault"
if EEVEE_SOURCE_HOME="$TEST_ROOT" bash "$SCRIPT" --plan connorrivera@Connors-Mac-mini.local >/dev/null 2>&1; then
  echo "missing vault unexpectedly passed" >&2
  exit 1
fi

mkdir -p "$TEST_ROOT/Documents/Obsidian Vault"
FAKE_BIN="$ROOT_DIR/script/tests/fixtures/state-transfer/fake-bin"

transfer_output="$(
  PATH="$FAKE_BIN:$PATH" \
  FAKE_REMOTE_HOME="/Users/fake" \
  EEVEE_SOURCE_HOME="$TEST_ROOT" \
  bash "$SCRIPT" connorrivera@Connors-Mac-mini.local
)"

[[ "$transfer_output" == *"Complete private EEVEE state transfer verified."* ]] || {
  printf 'fake transfer did not reach verification:\n%s\n' "$transfer_output" >&2
  exit 1
}

grep -F -- "--exclude '/auth.json' --exclude '/installation_id'" "$SCRIPT" >/dev/null
grep -F -- "--exclude '*.lock' --exclude '*.sock' --exclude '*.pid'" "$SCRIPT" >/dev/null
grep -F -- '--backup-dir="$remote_backup"' "$SCRIPT" >/dev/null

echo "complete state transfer contract passed"
