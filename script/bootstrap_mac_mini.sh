#!/usr/bin/env bash
set -euo pipefail

REPOSITORY="connorrivera1/eevee"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MANIFEST="$ROOT_DIR/modeling/presence/production.json"
BRAIN_DIR="$HOME/E.E.V.E.E-brain"
RUNTIME_SOURCE="$ROOT_DIR/modeling/presence/runtime"
REQUIREMENTS="$ROOT_DIR/modeling/presence/requirements.lock"
LAUNCH_AGENT="$HOME/Library/LaunchAgents/com.eevee.brain.server.plist"
SERVICE="gui/$(id -u)/com.eevee.brain.server"

fail() {
  printf 'ERROR: %s\n' "$*" >&2
  exit 1
}

command -v python3 >/dev/null || fail "python3 is required"
[[ "$(uname -s)" == "Darwin" ]] || fail "Mac mini bootstrap only supports macOS"
[[ "$(uname -m)" == "arm64" ]] || fail "Apple Silicon is required"
[[ -f "$MANIFEST" ]] || fail "missing production manifest: $MANIFEST"
[[ -d "$RUNTIME_SOURCE" ]] || fail "missing Presence runtime source"
/usr/bin/xcode-select -p >/dev/null 2>&1 || fail "install Xcode Command Line Tools first: xcode-select --install"

for command_name in brew git gh cargo npm uv; do
  command -v "$command_name" >/dev/null || fail "missing $command_name; install it before continuing"
done

remote_url="$(git -C "$ROOT_DIR" remote get-url origin)"
case "$remote_url" in
  "https://github.com/$REPOSITORY.git"|"git@github.com:$REPOSITORY.git") ;;
  *) fail "origin must be $REPOSITORY, observed $remote_url" ;;
esac
[[ -z "$(git -C "$ROOT_DIR" status --porcelain)" ]] || fail "bootstrap requires a clean checkout"
gh auth status >/dev/null 2>&1 || fail "authenticate gh for the private repository first"

manifest_value() {
  python3 - "$MANIFEST" "$1" <<'PY'
import json
import sys

value = json.load(open(sys.argv[1]))
for component in sys.argv[2].split("."):
    value = value[component]
print(value)
PY
}

adapter_name="$(manifest_value adapter.name)"
release_tag="$(manifest_value adapter.release_tag)"
release_asset="$(manifest_value adapter.release_asset)"
archive_sha="$(manifest_value adapter.archive_sha256)"
weights_sha="$(manifest_value adapter.weights_sha256)"
config_sha="$(manifest_value adapter.config_sha256)"
candidate_sha="$(manifest_value adapter.candidate_receipt_sha256)"
promotion_sha="$(manifest_value adapter.promotion_receipt_sha256)"
foundation_repo="$(manifest_value foundation.repository)"
foundation_revision="$(manifest_value foundation.revision)"
foundation_model_sha="$(manifest_value foundation.model_sha256)"

for digest in "$archive_sha" "$weights_sha" "$config_sha" "$candidate_sha" "$promotion_sha" "$foundation_model_sha"; do
  [[ "$digest" =~ ^[0-9a-f]{64}$ ]] || fail "production manifest contains an invalid digest"
done
[[ "$adapter_name" =~ ^[A-Za-z0-9._-]{1,128}$ ]] || fail "invalid adapter name"

mkdir -p "$BRAIN_DIR/scripts" "$BRAIN_DIR/artifacts/presence" "$HOME/Library/LaunchAgents"
python_bin="$(brew --prefix python@3.14 2>/dev/null)/bin/python3.14"
[[ -x "$python_bin" ]] || fail "Homebrew python@3.14 is required"

if [[ ! -x "$BRAIN_DIR/venv/bin/python" ]]; then
  "$python_bin" -m venv "$BRAIN_DIR/venv"
fi
"$BRAIN_DIR/venv/bin/python" -m pip install --disable-pip-version-check -r "$REQUIREMENTS"

runtime_stage="$(mktemp -d "${TMPDIR:-/tmp}/eevee-presence-runtime.XXXXXX")"
artifact_stage="$(mktemp -d "${TMPDIR:-/tmp}/eevee-presence-artifact.XXXXXX")"
cleanup() {
  rm -rf "$runtime_stage" "$artifact_stage"
}
trap cleanup EXIT

cp -R "$RUNTIME_SOURCE/." "$runtime_stage/"
find "$runtime_stage" -type d -name __pycache__ -prune -exec rm -rf {} +
cp -R "$runtime_stage/." "$BRAIN_DIR/scripts/"
chmod 0755 "$BRAIN_DIR/scripts/serve_current_brain.sh" "$BRAIN_DIR/scripts/serve_presence.py"

gh release download "$release_tag" --repo "$REPOSITORY" --pattern "$release_asset" --dir "$artifact_stage"
archive="$artifact_stage/$release_asset"
observed_archive_sha="$(shasum -a 256 "$archive" | awk '{print $1}')"
[[ "$observed_archive_sha" == "$archive_sha" ]] || fail "Presence archive digest mismatch"
tar -xzf "$archive" -C "$artifact_stage"
candidate="$artifact_stage/$adapter_name"
[[ -d "$candidate" ]] || fail "Presence archive did not contain $adapter_name"

verify_file() {
  local file="$1"
  local expected="$2"
  local observed
  [[ -f "$file" ]] || fail "missing required artifact file: $file"
  observed="$(shasum -a 256 "$file" | awk '{print $1}')"
  [[ "$observed" == "$expected" ]] || fail "artifact digest mismatch: $file"
}

verify_file "$candidate/adapters.safetensors" "$weights_sha"
verify_file "$candidate/adapter_config.json" "$config_sha"
verify_file "$candidate/candidate-receipt.json" "$candidate_sha"
verify_file "$candidate/promotion-receipt.json" "$promotion_sha"

if [[ -e "$BRAIN_DIR/$adapter_name" ]]; then
  backup="$BRAIN_DIR/$adapter_name.backup.$(date -u '+%Y%m%dT%H%M%SZ')"
  mv "$BRAIN_DIR/$adapter_name" "$backup"
  printf 'Preserved previous adapter at %s\n' "$backup"
fi
mv "$candidate" "$BRAIN_DIR/$adapter_name"
printf '%s\n' "$adapter_name" > "$BRAIN_DIR/SERVING"

"$BRAIN_DIR/venv/bin/python" - "$foundation_repo" "$foundation_revision" "$foundation_model_sha" <<'PY'
import hashlib
import sys
from pathlib import Path
from huggingface_hub import snapshot_download

repository, revision, expected = sys.argv[1:]
snapshot = Path(snapshot_download(repo_id=repository, revision=revision))
model = snapshot / "model.safetensors"
observed = hashlib.sha256(model.read_bytes()).hexdigest()
if observed != expected:
    raise SystemExit(f"foundation model digest mismatch: {observed}")
print(f"Verified foundation snapshot: {repository}@{revision}")
PY

cat > "$LAUNCH_AGENT" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.eevee.brain.server</string>
  <key>ProgramArguments</key>
  <array><string>/bin/bash</string><string>$BRAIN_DIR/scripts/serve_current_brain.sh</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>$BRAIN_DIR/serve-current-brain.launchd.log</string>
  <key>StandardErrorPath</key><string>$BRAIN_DIR/serve-current-brain.launchd.log</string>
</dict>
</plist>
PLIST
plutil -lint "$LAUNCH_AGENT" >/dev/null
launchctl bootout "$SERVICE" >/dev/null 2>&1 || true
launchctl bootstrap "gui/$(id -u)" "$LAUNCH_AGENT"
launchctl kickstart "$SERVICE"

for _ in {1..90}; do
  if health="$(curl --noproxy '*' -fsS --connect-timeout 1 --max-time 2 http://127.0.0.1:8178/health 2>/dev/null)"; then
    python3 - "$MANIFEST" "$health" <<'PY'
import json
import sys

manifest = json.load(open(sys.argv[1]))
health = json.loads(sys.argv[2])
assert health["status"] == "ok"
assert health["adapter"] == manifest["adapter"]["name"]
assert health["foundation_model"] == manifest["foundation"]["repository"]
assert health["foundation_revision"] == manifest["foundation"]["revision"]
assert health["adapter_weights_sha256"] == manifest["adapter"]["weights_sha256"]
PY
    printf 'Presence is verified on 127.0.0.1:8178.\n'
    break
  fi
  sleep 2
done
curl --noproxy '*' -fsS --connect-timeout 1 --max-time 2 http://127.0.0.1:8178/health >/dev/null \
  || fail "Presence did not become healthy"

if ! security find-certificate -c "Eevee Dev" "$HOME/Library/Keychains/login.keychain-db" >/dev/null 2>&1; then
  fail "Presence is installed, but app signing needs one owner-approved step: bash script/create-signing-identity.sh"
fi

bash "$ROOT_DIR/script/build_and_run.sh"
printf 'Mac mini bootstrap complete.\n'
