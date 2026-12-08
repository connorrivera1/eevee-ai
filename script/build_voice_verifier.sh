#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SOURCE_DIR="$ROOT_DIR/tools/voice-verifier"
BUILD_DIR="$SOURCE_DIR/.build"
VENV_DIR="$BUILD_DIR/venv"
MODEL_DIR="$BUILD_DIR/models"
MODEL_NAME="wespeaker_en_voxceleb_resnet34_LM.onnx"
MODEL_PATH="$MODEL_DIR/$MODEL_NAME"
MODEL_URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/$MODEL_NAME"
MODEL_SHA256="e9848563da86f263117134dfd7ad63c92355b37de492b55e325400c9d9c39012"
STAGING_DIR="$ROOT_DIR/apps/desktop/resources/voice-verifier"
UV_BIN="$(command -v uv || true)"

if [[ -z "$UV_BIN" ]]; then
  echo "uv is required to build the bundled voice verifier" >&2
  exit 1
fi

mkdir -p "$BUILD_DIR" "$MODEL_DIR" "$STAGING_DIR"
if [[ ! -f "$MODEL_PATH" ]] || \
   [[ "$(/usr/bin/shasum -a 256 "$MODEL_PATH" | /usr/bin/awk '{print $1}')" != "$MODEL_SHA256" ]]; then
  temporary_model="$MODEL_PATH.download"
  /bin/rm -f "$temporary_model"
  /usr/bin/curl --fail --location --silent --show-error "$MODEL_URL" --output "$temporary_model"
  observed_sha="$(/usr/bin/shasum -a 256 "$temporary_model" | /usr/bin/awk '{print $1}')"
  if [[ "$observed_sha" != "$MODEL_SHA256" ]]; then
    /bin/rm -f "$temporary_model"
    echo "voice-verifier model digest mismatch" >&2
    exit 1
  fi
  /bin/mv "$temporary_model" "$MODEL_PATH"
fi

if [[ ! -x "$VENV_DIR/bin/python" ]]; then
  "$UV_BIN" venv --python 3.12 "$VENV_DIR"
fi
"$UV_BIN" pip install --python "$VENV_DIR/bin/python" --requirement "$SOURCE_DIR/requirements.txt"

/bin/rm -rf "$BUILD_DIR/pyinstaller"
"$VENV_DIR/bin/pyinstaller" \
  --noconfirm \
  --clean \
  --onefile \
  --name eevee-voice-verifier \
  --hidden-import sherpa_onnx \
  --collect-binaries sherpa_onnx \
  --collect-submodules sherpa_onnx \
  --distpath "$STAGING_DIR" \
  --workpath "$BUILD_DIR/pyinstaller" \
  --specpath "$BUILD_DIR" \
  "$SOURCE_DIR/verify_server.py"

/bin/cp -f "$MODEL_PATH" "$STAGING_DIR/$MODEL_NAME"
/bin/cp -f "$SOURCE_DIR/THIRD_PARTY_NOTICES.txt" "$STAGING_DIR/THIRD_PARTY_NOTICES.txt"
/bin/chmod 0755 "$STAGING_DIR/eevee-voice-verifier"
/bin/chmod 0644 "$STAGING_DIR/$MODEL_NAME" "$STAGING_DIR/THIRD_PARTY_NOTICES.txt"

test -x "$STAGING_DIR/eevee-voice-verifier"
test "$(/usr/bin/shasum -a 256 "$STAGING_DIR/$MODEL_NAME" | /usr/bin/awk '{print $1}')" = "$MODEL_SHA256"
/usr/bin/python3 "$ROOT_DIR/script/test_voice_verifier_bundle.py" \
  "$STAGING_DIR/eevee-voice-verifier" \
  "$STAGING_DIR/$MODEL_NAME"
