#!/bin/bash
# Keep the promoted local Presence alive independently of the desktop process.
set -u

BRAIN="$HOME/E.E.V.E.E-brain"
LOG="$BRAIN/serve-current-brain.log"
SERVER_LOG="$BRAIN/artifacts/presence/serve-presence.log"
PID_FILE="$BRAIN/artifacts/presence/server.pid"
PORT=8178

export EEVEE_MODEL_LOAD_MIN_FREE_PERCENT=30
# macOS can retain historical swap after a development build even when ample
# physical memory is available. Keep the permanent 16 GiB host at the stricter
# 4 GiB ceiling, while allowing the explicitly separate 24 GiB development
# machine to reload Presence after a bounded training run has left historical
# pages in swap. The live free-memory floor and swap-headroom floor still fail
# closed under pressure, and the local model allocator is independently capped
# below its measured evaluation envelope.
PHYSICAL_MEMORY_BYTES="$(/usr/sbin/sysctl -n hw.memsize 2>/dev/null || printf '0')"
if [ "$PHYSICAL_MEMORY_BYTES" -ge $((24 * 1024 * 1024 * 1024)) ]; then
  export EEVEE_MODEL_LOAD_MAX_SWAP_USED_BYTES=$((13 * 1024 * 1024 * 1024))
else
  export EEVEE_MODEL_LOAD_MAX_SWAP_USED_BYTES=$((4 * 1024 * 1024 * 1024))
fi
export EEVEE_MODEL_LOAD_MIN_SWAP_FREE_BYTES=$((256 * 1024 * 1024))
export EEVEE_MLX_MEMORY_LIMIT_BYTES=$((3584 * 1024 * 1024))
export EEVEE_MLX_CACHE_LIMIT_BYTES=$((128 * 1024 * 1024))

say() { printf '%s %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$1" >> "$LOG"; }

mkdir -p "$BRAIN/artifacts/presence"

while true; do
  if /usr/bin/curl --noproxy '*' -sf --connect-timeout 0.25 --max-time 1 \
      "http://127.0.0.1:$PORT/health" >/dev/null 2>&1; then
    sleep 10
    continue
  fi

  adapter="$(/bin/cat "$BRAIN/SERVING" 2>/dev/null | /usr/bin/tr -d '[:space:]')"
  if [[ ! "$adapter" =~ ^[A-Za-z0-9._-]{1,128}$ ]] || \
      [ ! -s "$BRAIN/$adapter/promotion-receipt.json" ]; then
    say "SERVING does not name an immutably promoted Presence adapter; waiting"
    sleep 30
    continue
  fi

  say "starting promoted Presence adapter $adapter on $PORT"
  "$BRAIN/venv/bin/python" "$BRAIN/scripts/serve_presence.py" \
    --adapter "$adapter" --port "$PORT" --pid-file "$PID_FILE" >> "$SERVER_LOG" 2>&1
  status=$?
  say "$adapter exited with $status; waiting before retry"
  sleep 5
done
