#!/bin/bash
# The iMessage leg's repo-side contract: the LaunchAgent template renders the
# way build_and_run.sh will render it, and the pipeline script's boundaries —
# the recipient pin's missing-handle refusal and the quiet-hours queue — hold
# without ever touching Messages.app or the real HOME.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd -P)"
TEMPLATE="$REPO_ROOT/script/com.eevee.imessage.plist"
PIPELINE="$REPO_ROOT/script/eevee-imessage-pipeline.py"

fail() {
  echo "test_eevee_imessage_launchagent.sh: $*" >&2
  exit 1
}

TEST_ROOT="$(/usr/bin/mktemp -d "/tmp/eevee-imessage-tests.XXXXXX")"
cleanup() {
  /bin/rm -rf "$TEST_ROOT"
}
trap cleanup EXIT

# --- The template, as shipped and as rendered -------------------------------

/usr/bin/plutil -lint "$TEMPLATE" >/dev/null

TEST_HOME="$TEST_ROOT/home with spaces & punctuation"
RENDERED="$TEST_ROOT/rendered.plist"
# The exact substitution install_imessage_launchagent performs — python
# rather than sed, so this test home's deliberate '&' arrives verbatim.
/usr/bin/python3 - "$TEMPLATE" "$REPO_ROOT" "$TEST_HOME" >"$RENDERED" <<'PY'
import sys
from xml.sax.saxutils import escape

template, repo, home = sys.argv[1:]
with open(template, encoding="utf-8") as handle:
    body = handle.read()
# XML-escaped: the plist is XML, and a home directory containing '&' must
# arrive as a character in the string value, not as a broken entity.
sys.stdout.write(
    body.replace("__EEVEE_REPO__", escape(repo)).replace(
        "__EEVEE_HOME__", escape(home)
    )
)
PY
/usr/bin/plutil -lint "$RENDERED" >/dev/null

/usr/bin/python3 - "$RENDERED" "$REPO_ROOT" "$TEST_HOME" <<'PY'
import plistlib
import sys

path, repo, home = sys.argv[1:]
with open(path, "rb") as handle:
    payload = plistlib.load(handle)
assert payload["Label"] == "com.eevee.imessage"
assert payload["ProgramArguments"] == [
    "/usr/bin/python3",
    f"{repo}/script/eevee-imessage-pipeline.py",
    "recv-loop",
]
assert payload["RunAtLoad"] is True
assert payload["KeepAlive"] is True
log = f"{home}/Library/Application Support/com.eevee.desktop/imessage-recv-loop.log"
assert payload["StandardOutPath"] == log
assert payload["StandardErrorPath"] == log
PY

# --- The pipeline's boundaries, exercised in-process ------------------------

HOME="$TEST_HOME" /usr/bin/python3 - "$PIPELINE" <<'PY'
import importlib.util
import json
import pathlib
import sys

spec = importlib.util.spec_from_file_location("pipeline", sys.argv[1])
pipeline = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pipeline)

# The module derives every path from HOME at import, so this run is confined
# to the test home; nothing here can read his Messages or reach his phone.
assert str(pipeline.OWNER_HANDLE_FILE).startswith(str(pathlib.Path.home()))

# A missing handle file refuses with a sentence, not a traceback: it is the
# recv-loop log's answer to "why is she silent", and the recipient pin's
# fail-closed half.
try:
    pipeline.owner_handle()
except SystemExit as refusal:
    assert "owner handle file is missing" in str(refusal)
else:
    raise AssertionError("a missing owner handle must refuse to send")

# Quiet hours are a clock rule, checked at both edges.
import datetime
assert pipeline.quiet_hours(datetime.datetime(2026, 8, 5, 3, 0)) is True
assert pipeline.quiet_hours(datetime.datetime(2026, 8, 5, 7, 59)) is True
assert pipeline.quiet_hours(datetime.datetime(2026, 8, 5, 8, 0)) is False
assert pipeline.quiet_hours(datetime.datetime(2026, 8, 5, 23, 59)) is False

# During quiet hours a text queues — osascript is never invoked, the
# disposition says "queued", and the words land whole in the outbox.
pipeline.quiet_hours = lambda now=None: True
pipeline.QUEUE_FILE.parent.mkdir(parents=True, exist_ok=True)
disposition = pipeline.send_text("a finding that can keep until morning")
assert disposition == "queued", disposition
queued = [
    json.loads(line)
    for line in pipeline.QUEUE_FILE.read_text().splitlines()
]
assert queued[-1]["text"] == "a finding that can keep until morning"

# Urgent bypasses the clock and goes straight for the send path — which, with
# no handle file in this home, is the refusal above rather than a quiet queue.
try:
    pipeline.send_text("someone's safety depends on this", urgent=True)
except SystemExit as refusal:
    assert "owner handle file is missing" in str(refusal)
else:
    raise AssertionError("urgent must attempt the send path, not the queue")
PY

echo "test_eevee_imessage_launchagent.sh: ok"
