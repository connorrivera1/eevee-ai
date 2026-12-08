#!/bin/bash
# Install Eevee's local TTS (Phase 10, speaking half).
#
# Sets up ~/Library/Application Support/com.eevee.desktop/tts/ with a
# python 3.12 venv, kokoro-onnx, the model files, and a copy of the resident
# server + control script. Idempotent: re-running repairs whatever is missing.
set -euo pipefail

TTS_DIR="$HOME/Library/Application Support/com.eevee.desktop/tts"
REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RELEASE="https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0"

mkdir -p "$TTS_DIR"

if [ ! -x "$TTS_DIR/venv/bin/python" ]; then
  echo "creating venv (python 3.12)..."
  uv venv --python 3.12 "$TTS_DIR/venv"
fi
uv pip install --python "$TTS_DIR/venv/bin/python" --quiet kokoro-onnx soundfile

# 310MB + 27MB; only fetched when absent so a reinstall costs nothing.
[ -s "$TTS_DIR/kokoro-v1.0.onnx" ] || curl -sL -o "$TTS_DIR/kokoro-v1.0.onnx" "$RELEASE/kokoro-v1.0.onnx"
[ -s "$TTS_DIR/voices-v1.0.bin" ] || curl -sL -o "$TTS_DIR/voices-v1.0.bin" "$RELEASE/voices-v1.0.bin"

cp "$REPO_DIR/script/eevee-tts-server.py" "$TTS_DIR/server.py"
cp "$REPO_DIR/script/tts-serverctl" "$TTS_DIR/tts-serverctl"
chmod +x "$TTS_DIR/tts-serverctl"

echo "installed. start with:"
echo "  \"$TTS_DIR/tts-serverctl\" start"
