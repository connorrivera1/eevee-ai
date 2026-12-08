#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
REPORTER="$ROOT_DIR/script/project_health_report.py"
TEST_ROOT="$(/usr/bin/mktemp -d "${TMPDIR:-/tmp}/eevee-project-health-tests.XXXXXX")"
REPORT="$TEST_ROOT/latest.json"

cleanup() {
  /bin/rm -rf "$TEST_ROOT"
}
trap cleanup EXIT

report() {
  /usr/bin/python3 "$REPORTER" --output "$REPORT" "$@"
}

report init
report validate
report start --stage ui_typecheck --summary $'Running UI\n typecheck.'
report pass --stage ui_typecheck --summary "UI typecheck passed."
report start --stage ui_lint --summary "Running UI lint."
report fail --stage ui_lint --summary "$(printf 'x%.0s' {1..300})"

/usr/bin/python3 - "$REPORT" <<'PY'
import json
import re
import sys

path = sys.argv[1]
with open(path, encoding="utf-8") as handle:
    report = json.load(handle)

expected_top = {
    "schema_version",
    "status",
    "started_at",
    "updated_at",
    "completed_at",
    "failed_stage",
    "stages",
}
expected_stages = [
    "ui_typecheck",
    "ui_lint",
    "ui_tests",
    "rust_tests",
    "bundle_build",
    "code_signature",
    "install",
    "launch",
]
expected_stage_fields = {
    "status",
    "started_at",
    "updated_at",
    "completed_at",
    "summary",
}
timestamp = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")

assert set(report) == expected_top
assert report["schema_version"] == 1
assert report["status"] == "failed"
assert report["failed_stage"] == "ui_lint"
assert timestamp.match(report["started_at"])
assert timestamp.match(report["updated_at"])
assert timestamp.match(report["completed_at"])
assert list(report["stages"]) == expected_stages
assert report["stages"]["ui_typecheck"]["status"] == "passed"
assert report["stages"]["ui_typecheck"]["summary"] == "UI typecheck passed."
assert report["stages"]["ui_lint"]["status"] == "failed"
assert len(report["stages"]["ui_lint"]["summary"]) == 240
assert report["stages"]["ui_tests"] == {
    "status": "pending",
    "started_at": None,
    "updated_at": None,
    "completed_at": None,
    "summary": None,
}
assert all(set(stage) == expected_stage_fields for stage in report["stages"].values())
PY

if report complete >/dev/null 2>&1; then
  echo "terminal failure report unexpectedly became passed" >&2
  exit 1
fi

report init
for stage in \
  ui_typecheck \
  ui_lint \
  ui_tests \
  rust_tests \
  bundle_build \
  code_signature \
  install \
  launch
do
  report start --stage "$stage" --summary "Running $stage."
  report pass --stage "$stage" --summary "$stage passed."
done
report complete
report validate

/usr/bin/python3 - "$REPORT" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as handle:
    report = json.load(handle)
assert report["status"] == "passed"
assert report["failed_stage"] is None
assert report["completed_at"] is not None
assert all(stage["status"] == "passed" for stage in report["stages"].values())
PY

if report pass --stage launch --summary "Replay." >/dev/null 2>&1; then
  echo "terminal report unexpectedly accepted a replayed stage transition" >&2
  exit 1
fi

/usr/bin/python3 - "$ROOT_DIR/script/build_and_run.sh" <<'PY'
import re
import sys

text = open(sys.argv[1], encoding="utf-8").read()
stages = [
    "ui_typecheck",
    "ui_lint",
    "ui_tests",
    "rust_tests",
    "bundle_build",
    "code_signature",
    "install",
    "launch",
]
positions = []
for stage in stages:
    match = re.search(
        r"(?m)^[ \t]*run_health_stage \\\n[ \t]+"
        + re.escape(stage)
        + r" \\\n",
        text,
    )
    assert match is not None, stage
    positions.append(match.start())
assert positions == sorted(positions)
assert text.index('case "$MODE" in') < text.index("health_report init")
assert text.index("health_report init") < positions[0]
assert positions[-1] < text.index("health_report complete")
terminal_transitions = list(
    re.finditer(
        r"(?m)^[ \t]*health_report complete \|\| return \$\?\n"
        r"[ \t]+HEALTH_TERMINAL=1\n"
        r"[ \t]+RUN_COMPLETED=1$",
        text,
    )
)
assert terminal_transitions
assert len(terminal_transitions) == len(
    re.findall(r"(?m)^[ \t]*health_report complete \|\| return \$\?$", text)
)
assert 'if [[ "$INSTALL_STARTED" -eq 1 && "$RUN_COMPLETED" -ne 1 ]]' in text
assert text.index('/bin/mv "$INSTALLED_BUNDLE" "$BACKUP_BUNDLE"') < text.index("INSTALL_STARTED=1")
assert 'HEALTH_REPORT="$ROOT_DIR/artifacts/project-health/latest.json"' in text
PY

echo "Eevee project-health report tests passed"
