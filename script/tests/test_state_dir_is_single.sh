#!/usr/bin/env bash
# There is one autonomy state directory, and every component agrees on it.
#
# On 2026-08-05 there were two. `install_eevee_autonomy.sh` created its
# LaunchAgent against `Eevee/autonomy` while the desktop app, `daily.sh` and
# `rf/cli.py` all read `com.eevee.desktop/rankforge-autonomy`. Both were
# enabled, both held a plan for the same day — three slots in one, eight in
# the other — and each ran its own schedule.
#
# The owner had corrected his topic roster five separate times and watched it
# come back. He was fixing whichever directory that session happened to open
# while the other kept publishing, and Eevee answered "what is next?" from a
# third view again. Nothing detected it: every component was individually
# correct, and only the agreement between them was broken.
#
# Comparison is on NORMALISED text — whitespace and quotes removed from both
# sides — because the path is not always one literal. `rf/cli.py` builds it
# from two adjacent string fragments and a `grep -F` for the whole path finds
# nothing there, which is exactly the false pass this file must not give.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd -P)"

/usr/bin/python3 - "$REPO_ROOT" <<'PY'
import pathlib
import re
import sys

root = pathlib.Path(sys.argv[1])

CANONICAL = "Library/Application Support/com.eevee.desktop/rankforge-autonomy"
RETIRED = "Library/Application Support/Eevee/autonomy"


def squash(text: str) -> str:
    """Drop whitespace and quotes so a split literal reads as one path."""
    return re.sub(r'[\s"\']+', "", text)


canonical = squash(CANONICAL)
retired = squash(RETIRED)

# file -> the minimum number of references it must carry. Minimums rather
# than exact counts: a new call site is fine, a vanished one is not.
REQUIRED = {
    "apps/desktop/src/lib.rs": 2,          # the two reads that answer "what is next"
    "apps/rankforge/daily.sh": 1,
    "apps/rankforge/rf/cli.py": 2,
    "script/install_eevee_autonomy.sh": 1,
    "script/uninstall_eevee_autonomy.sh": 1,
    "script/tests/test_eevee_autonomy_launchagent.sh": 1,
}

failures = []
print(f"canonical state directory: $HOME/{CANONICAL}")
for relative, minimum in sorted(REQUIRED.items()):
    path = root / relative
    if not path.is_file():
        failures.append(f"missing file: {relative}")
        continue
    found = squash(path.read_text(encoding="utf-8", errors="replace")).count(canonical)
    if found < minimum:
        failures.append(
            f"{relative}: expected at least {minimum} reference(s) to the "
            f"state directory, found {found}"
        )
    else:
        print(f"  ok  {relative} — {found} reference(s)")

# Nothing that runs may name the directory that caused the split. This file
# discusses it in prose and is excluded; documentation is not scanned.
offenders = []
for directory in ("apps", "crates", "script"):
    for path in (root / directory).rglob("*"):
        if path.name == "test_state_dir_is_single.sh":
            continue
        if path.suffix not in {".rs", ".py", ".sh", ".plist"} or not path.is_file():
            continue
        if retired in squash(path.read_text(encoding="utf-8", errors="replace")):
            offenders.append(str(path.relative_to(root)))
if offenders:
    failures.append(
        "the retired state directory is still referenced by:\n    "
        + "\n    ".join(sorted(offenders))
    )
else:
    print("  ok  no code references the retired directory")

if failures:
    for failure in failures:
        print(f"test_state_dir_is_single.sh: {failure}", file=sys.stderr)
    raise SystemExit(1)

print("Eevee autonomy state-directory tests passed")
PY
