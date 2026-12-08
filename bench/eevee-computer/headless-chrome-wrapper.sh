#!/bin/sh
set -eu

# EEVEE-COMPUTER-BENCH owns this process. The wrapper exists so the production
# controller can be exercised against a real Chromium process without opening a
# visible window or attaching to Connor's ordinary Chrome profile.
: "${EEVEE_REAL_CHROME_EXECUTABLE:=/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}"
: "${EEVEE_BROWSER_PID_FILE:?EEVEE_BROWSER_PID_FILE is required}"

umask 077
pid_partial="${EEVEE_BROWSER_PID_FILE}.partial.$$"
printf '%s\n' "$$" > "${pid_partial}"
mv "${pid_partial}" "${EEVEE_BROWSER_PID_FILE}"

exec "${EEVEE_REAL_CHROME_EXECUTABLE}" \
  --headless=new \
  --disable-background-networking \
  --disable-component-update \
  --disable-default-apps \
  --disable-domain-reliability \
  --disable-features=MediaRouter,OptimizationHints,Translate \
  --disable-sync \
  --metrics-recording-only \
  --no-pings \
  --remote-allow-origins='*' \
  --host-resolver-rules='MAP * ~NOTFOUND, EXCLUDE 127.0.0.1' \
  "$@"
