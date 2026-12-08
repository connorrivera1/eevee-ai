#!/usr/bin/env bash
set -euo pipefail

MODE="${1:-run}"
APP_NAME="E.E.V.E.E"
PROCESS_NAME="eevee-desktop"
BUNDLE_ID="com.eevee.desktop"
AUTONOMOUS_DEPLOY="${EEVEE_AUTONOMOUS_DEPLOY:-0}"
EXPECTED_GIT_HEAD="${EEVEE_EXPECTED_GIT_HEAD:-}"
EXPECTED_SIGNER="${EEVEE_EXPECTED_SIGNER:-}"
EXPECTED_TEAM_IDENTIFIER="${EEVEE_EXPECTED_TEAM_IDENTIFIER:-}"

# These are constants in a real invocation. Tests that source this file as a
# library replace them with recorders; the deployment path never resolves a
# command from PATH or from an environment variable.
GIT_BIN="/usr/bin/git"
CODESIGN_BIN="/usr/bin/codesign"
SHASUM_BIN="/usr/bin/shasum"
PYTHON3_BIN="/usr/bin/python3"
DATE_BIN="/bin/date"
PS_BIN="/bin/ps"

# Both the install and its rollback `rm -rf` derive their target from
# APP_NAME, so APP_NAME is validated once here rather than each site checking
# a hardcoded literal that then has to be kept in step with it. Renaming the
# product from Eevee to E.E.V.E.E is precisely the change that would have
# silently broken those literals.
case "$APP_NAME" in
  ""|*/*|.|..)
    echo "refusing unsafe APP_NAME: $APP_NAME" >&2
    exit 2
    ;;
esac

case "$MODE" in
  run|--debug|debug|--logs|logs|--telemetry|telemetry|--verify|verify)
    ;;
  *)
    echo "usage: $0 [run|--debug|--logs|--telemetry|--verify]" >&2
    exit 2
    ;;
esac

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP_DIR="$ROOT_DIR/apps/desktop"
UI_DIR="$DESKTOP_DIR/ui"
BUILT_BUNDLE="$ROOT_DIR/target/release/bundle/macos/$APP_NAME.app"
# INSTALL_ROOT is a constant in a real invocation, like the *_BIN paths above;
# the contract tests substitute a throwaway root so the install and rollback
# paths can be exercised against real directories instead of /Applications.
INSTALL_ROOT="/Applications"
INSTALLED_BUNDLE="$INSTALL_ROOT/$APP_NAME.app"
APP_BINARY="$INSTALLED_BUNDLE/Contents/MacOS/$PROCESS_NAME"
BUILT_BINARY="$BUILT_BUNDLE/Contents/MacOS/$PROCESS_NAME"
# launchctl by absolute path, as everything else here is, but through a
# variable so the shell tests can substitute a recorder. The default is the
# same literal it replaced; only a test ever sets it.
LAUNCHCTL="${LAUNCHCTL:-/bin/launchctl}"
HEALTH_REPORTER="$ROOT_DIR/script/project_health_report.py"
HEALTH_REPORT="$ROOT_DIR/artifacts/project-health/latest.json"
RANKFORGE_DIR="$ROOT_DIR/apps/rankforge"
SCRIPT_TESTS_DIR="$ROOT_DIR/script/tests"
DEPLOYMENT_RECEIPT_PATH="${EEVEE_DEPLOYMENT_RECEIPT_PATH:-$HOME/Library/Application Support/com.eevee.desktop/deployment-receipts/latest.json}"
STAGING_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/eevee-install.XXXXXX")"
STAGED_BUNDLE="$STAGING_ROOT/$APP_NAME.app"
BACKUP_BUNDLE="$STAGING_ROOT/previous-$APP_NAME.app"
# Rollback insurance for everything the install replaces besides the bundle.
# The 2026-08-06 rollback restored the app but left ~/.local/bin at the new
# version and launchd matched to the reverted-away build; a rollback that puts
# back only one of the three artifacts is a machine in a state nobody built.
AGENT_ENGINE_BACKUP_DIR="$STAGING_ROOT/previous-agent-engine"
SCHEDULER_TARGET="$HOME/Library/Application Support/com.eevee.desktop/bin/eevee-scheduler"
SCHEDULER_BACKUP="$STAGING_ROOT/previous-eevee-scheduler"
# One deploy at a time. Two invocations from two worktrees interleaving the
# /Applications swap is how the machine ends up with one build's bundle and
# the other build's launchd registration; the lock lives in the one true
# state dir so every checkout contends for the same file.
INSTALL_LOCK_PATH="$HOME/Library/Application Support/com.eevee.desktop/deploy-install.lock"
# Waiting forever behind another deploy is how a nightly run turns into a
# process nobody can account for in the morning. The wait is bounded and the
# refusal names the lock; the contract tests shorten it.
INSTALL_LOCK_WAIT_SECONDS=120
INSTALL_LOCK_HELD=0
INSTALL_STARTED=0
AGENT_ENGINE_REPLACED=0
SCHEDULER_HAD_PREVIOUS=0
SCHEDULER_REPLACED=0
BOOKKEEPING_DEGRADED=0
RUN_COMPLETED=0
CURRENT_HEALTH_STAGE=""
HEALTH_TERMINAL=0
DEPLOYMENT_ATTEMPT_STARTED=0
DEPLOYMENT_RECEIPT_TERMINAL=0
DEPLOYMENT_STARTED_AT=""
DEPLOYMENT_COMPLETED_AT=""
DEPLOYMENT_OBSERVED_HEAD=""
DEPLOYMENT_SOURCE_CLEAN=0
DEPLOYMENT_SIGNER=""
DEPLOYMENT_TEAM_IDENTIFIER=""
DEPLOYMENT_BINARY_SHA256=""
DEPLOYMENT_LAUNCH_PID=""
DEPLOYMENT_LAUNCH_EXECUTABLE=""
DEPLOYMENT_LAUNCH_VERIFIED_AT=""
DEPLOYMENT_FAILURE_DETAIL=""
DEPLOYMENT_ALREADY_VERIFIED=0

is_autonomous_deployment() {
  [[ "$AUTONOMOUS_DEPLOY" == "1" ]]
}

utc_timestamp() {
  "$DATE_BIN" -u '+%Y-%m-%dT%H:%M:%SZ'
}

bounded_single_line() {
  local value="$1"
  local label="$2"
  local maximum="$3"

  if [[ -z "$value" || "${#value}" -gt "$maximum" || \
        "$value" == *$'\n'* || "$value" == *$'\r'* ]]; then
    echo "$label must be one non-empty line of at most $maximum characters" >&2
    return 1
  fi
}

validate_autonomous_configuration() {
  case "$AUTONOMOUS_DEPLOY" in
    0)
      return 0
      ;;
    1)
      ;;
    *)
      echo "EEVEE_AUTONOMOUS_DEPLOY must be exactly 0 or 1" >&2
      return 2
      ;;
  esac

  case "$MODE" in
    run|--verify|verify)
      ;;
    *)
      echo "autonomous deployment supports only run or --verify" >&2
      return 2
      ;;
  esac

  if ! [[ "$EXPECTED_GIT_HEAD" =~ ^([0-9a-fA-F]{40}|[0-9a-fA-F]{64})$ ]]; then
    echo "EEVEE_EXPECTED_GIT_HEAD must be one full Git object ID" >&2
    return 2
  fi
  EXPECTED_GIT_HEAD="$(printf '%s' "$EXPECTED_GIT_HEAD" | /usr/bin/tr 'A-F' 'a-f')" \
    || return $?
  bounded_single_line "$EXPECTED_SIGNER" "EEVEE_EXPECTED_SIGNER" 240 || return $?
  if ! [[ "$EXPECTED_TEAM_IDENTIFIER" =~ ^[A-Z0-9]{10}$ ]]; then
    echo "EEVEE_EXPECTED_TEAM_IDENTIFIER must be a 10-character uppercase team identifier" >&2
    return 2
  fi
  bounded_single_line "$DEPLOYMENT_RECEIPT_PATH" "EEVEE_DEPLOYMENT_RECEIPT_PATH" 1024 \
    || return $?
  if [[ "$DEPLOYMENT_RECEIPT_PATH" != /* ]]; then
    echo "EEVEE_DEPLOYMENT_RECEIPT_PATH must be absolute" >&2
    return 2
  fi
}

revalidate_autonomous_source() {
  local observed
  local source_status="$STAGING_ROOT/autonomous-source-status"

  is_autonomous_deployment || return 0

  observed="$("$GIT_BIN" -C "$ROOT_DIR" rev-parse --verify 'HEAD^{commit}')" \
    || return $?
  if ! [[ "$observed" =~ ^([0-9a-f]{40}|[0-9a-f]{64})$ ]]; then
    echo "Git returned an invalid full HEAD object ID" >&2
    return 1
  fi
  DEPLOYMENT_OBSERVED_HEAD="$observed"
  if [[ "$observed" != "$EXPECTED_GIT_HEAD" ]]; then
    echo "refusing autonomous deployment: expected Git head $EXPECTED_GIT_HEAD, observed $observed" >&2
    return 1
  fi

  : >"$source_status"
  "$GIT_BIN" -C "$ROOT_DIR" status --porcelain=v1 --untracked-files=all \
    >"$source_status" || return $?
  if [[ -s "$source_status" ]]; then
    DEPLOYMENT_SOURCE_CLEAN=0
    echo "refusing autonomous deployment from a dirty source tree" >&2
    /usr/bin/head -n 20 "$source_status" >&2
    return 1
  fi
  DEPLOYMENT_SOURCE_CLEAN=1
}

write_deployment_receipt() {
  local status="$1"
  local detail="${2:-}"
  local updated_at
  local completed_at=""
  local launch_verified=0

  is_autonomous_deployment || return 0
  updated_at="$(utc_timestamp)" || return $?
  case "$status" in
    deployed)
      completed_at="$updated_at"
      launch_verified=1
      ;;
    failed)
      completed_at="$updated_at"
      ;;
    source_validated|bundle_verified|installed)
      ;;
    *)
      echo "invalid autonomous deployment receipt status: $status" >&2
      return 2
      ;;
  esac

  "$PYTHON3_BIN" - \
    "$DEPLOYMENT_RECEIPT_PATH" \
    "$status" \
    "$DEPLOYMENT_STARTED_AT" \
    "$updated_at" \
    "$completed_at" \
    "$EXPECTED_GIT_HEAD" \
    "$DEPLOYMENT_OBSERVED_HEAD" \
    "$DEPLOYMENT_SOURCE_CLEAN" \
    "$APP_BINARY" \
    "$DEPLOYMENT_BINARY_SHA256" \
    "$DEPLOYMENT_SIGNER" \
    "$DEPLOYMENT_TEAM_IDENTIFIER" \
    "$launch_verified" \
    "$DEPLOYMENT_LAUNCH_PID" \
    "$DEPLOYMENT_LAUNCH_EXECUTABLE" \
    "$DEPLOYMENT_LAUNCH_VERIFIED_AT" \
    "$detail" <<'PY'
import json
import os
import re
import stat
import sys
import tempfile

(
    target,
    status,
    started_at,
    updated_at,
    completed_at,
    expected_head,
    observed_head,
    source_clean,
    executable,
    executable_sha256,
    signer,
    team_identifier,
    launch_verified,
    launch_pid,
    launch_executable,
    launch_verified_at,
    detail,
) = sys.argv[1:]


def bounded(name, value, maximum, *, required=False):
    encoded = value.encode("utf-8")
    if (required and not value) or len(encoded) > maximum or "\n" in value or "\r" in value:
        raise SystemExit(f"invalid bounded deployment receipt field: {name}")
    return value or None


if status not in {"source_validated", "bundle_verified", "installed", "deployed", "failed"}:
    raise SystemExit("invalid deployment receipt status")
if not os.path.isabs(target) or os.path.normpath(target) != target:
    raise SystemExit("deployment receipt path must be absolute and normalized")

expected_head = bounded("expected_git_head", expected_head, 64, required=True)
observed_head = bounded("observed_git_head", observed_head, 64)
if len(expected_head) not in {40, 64}:
    raise SystemExit("deployment receipt expected head is not full length")
if observed_head is not None and len(observed_head) not in {40, 64}:
    raise SystemExit("deployment receipt observed head is not full length")
if re.fullmatch(r"[0-9a-f]+", expected_head) is None:
    raise SystemExit("deployment receipt expected head is not canonical hex")
if observed_head is not None and re.fullmatch(r"[0-9a-f]+", observed_head) is None:
    raise SystemExit("deployment receipt observed head is not canonical hex")

verified = launch_verified == "1"
pid = None
if launch_pid:
    if not launch_pid.isascii() or not launch_pid.isdigit() or int(launch_pid) <= 0:
        raise SystemExit("deployment receipt launch PID is invalid")
    pid = int(launch_pid)

payload = {
    "schema_version": 1,
    "status": status,
    "started_at": bounded("started_at", started_at, 32, required=True),
    "updated_at": bounded("updated_at", updated_at, 32, required=True),
    "completed_at": bounded("completed_at", completed_at, 32),
    "expected_git_head": expected_head,
    "observed_git_head": observed_head,
    "source_tree_clean": source_clean == "1",
    "installed_executable": bounded("installed_executable", executable, 1024, required=True),
    "installed_executable_sha256": bounded(
        "installed_executable_sha256", executable_sha256, 64
    ),
    "signature": {
        "signer": bounded("signer", signer, 240),
        "team_identifier": bounded("team_identifier", team_identifier, 32),
    },
    "launch_proof": {
        "verified": verified,
        "pid": pid,
        "executable": bounded("launch_executable", launch_executable, 1024),
        "verified_at": bounded("launch_verified_at", launch_verified_at, 32),
    },
    "detail": bounded("detail", detail, 512),
}

if status == "deployed":
    required = (
        payload["installed_executable_sha256"],
        payload["signature"]["signer"],
        payload["signature"]["team_identifier"],
        payload["launch_proof"]["pid"],
        payload["launch_proof"]["executable"],
        payload["launch_proof"]["verified_at"],
    )
    if not all(required) or not verified:
        raise SystemExit("a deployed receipt requires artifact, signer, team, and launch proof")
    if re.fullmatch(r"[0-9a-f]{64}", payload["installed_executable_sha256"]) is None:
        raise SystemExit("a deployed receipt requires a canonical SHA-256")
    if re.fullmatch(r"[A-Z0-9]{10}", payload["signature"]["team_identifier"]) is None:
        raise SystemExit("a deployed receipt requires a canonical team identifier")

encoded = (json.dumps(payload, sort_keys=True, separators=(",", ":")) + "\n").encode("utf-8")
if len(encoded) > 8192:
    raise SystemExit("deployment receipt exceeds 8192 bytes")

parent = os.path.dirname(target)


def reject_symlinked_ancestors(path):
    current = os.path.sep
    for component in path.split(os.path.sep)[1:]:
        if not component:
            continue
        current = os.path.join(current, component)
        if not os.path.lexists(current):
            break
        metadata = os.lstat(current)
        if stat.S_ISLNK(metadata.st_mode):
            raise SystemExit("deployment receipt path contains a symlinked ancestor")
        if not stat.S_ISDIR(metadata.st_mode):
            raise SystemExit("deployment receipt path contains a non-directory ancestor")


reject_symlinked_ancestors(parent)
old_umask = os.umask(0o077)
try:
    os.makedirs(parent, mode=0o700, exist_ok=True)
finally:
    os.umask(old_umask)
reject_symlinked_ancestors(parent)
parent_stat = os.lstat(parent)
if not stat.S_ISDIR(parent_stat.st_mode) or parent_stat.st_uid != os.getuid():
    raise SystemExit("deployment receipt directory is not a private owner directory")
os.chmod(parent, 0o700)

if os.path.lexists(target):
    target_stat = os.lstat(target)
    if not stat.S_ISREG(target_stat.st_mode) or target_stat.st_uid != os.getuid():
        raise SystemExit("deployment receipt target is not an owner regular file")

descriptor, temporary = tempfile.mkstemp(prefix=".latest.json.", dir=parent)
try:
    os.fchmod(descriptor, 0o600)
    with os.fdopen(descriptor, "wb", closefd=True) as handle:
        descriptor = -1
        handle.write(encoded)
        handle.flush()
        os.fsync(handle.fileno())
    os.replace(temporary, target)
    os.chmod(target, 0o600)
    directory_descriptor = os.open(parent, os.O_RDONLY)
    try:
        os.fsync(directory_descriptor)
    finally:
        os.close(directory_descriptor)
finally:
    if descriptor >= 0:
        os.close(descriptor)
    if os.path.exists(temporary):
        os.unlink(temporary)
PY
}

# This runs only after the host coordinator has acquired its deployment lock.
# It closes the gap between the host's first receipt read and lock acquisition:
# another host may have completed the exact deployment while this process was
# waiting. A no-op is allowed only after independently rechecking the receipt,
# installed bytes, stable signature, and live launch proof.
exact_deployment_receipt_already_verified() {
  local evidence="$STAGING_ROOT/existing-deployment-evidence"
  local expected_sha256
  local launch_pid
  local observed_sha256
  local process_command

  is_autonomous_deployment || return 1
  if ! "$PYTHON3_BIN" - \
    "$DEPLOYMENT_RECEIPT_PATH" \
    "$EXPECTED_GIT_HEAD" \
    "$EXPECTED_SIGNER" \
    "$EXPECTED_TEAM_IDENTIFIER" \
    "$APP_BINARY" >"$evidence" 2>/dev/null <<'PY'
import json
import os
import re
import stat
import sys

target, expected_head, expected_signer, expected_team, executable = sys.argv[1:]


def reject(message):
    raise SystemExit(message)


def bounded_line(value, maximum, *, required=True):
    if value is None:
        return not required
    return (
        isinstance(value, str)
        and (bool(value) or not required)
        and len(value.encode("utf-8")) <= maximum
        and "\n" not in value
        and "\r" not in value
    )


def require_normal_absolute(path):
    if not os.path.isabs(path) or os.path.normpath(path) != path:
        reject("deployment evidence path is not absolute and normalized")


def reject_symlinked_ancestors(path, *, final_kind):
    current = os.path.sep
    components = path.split(os.path.sep)[1:]
    for index, component in enumerate(components):
        if not component:
            continue
        current = os.path.join(current, component)
        metadata = os.lstat(current)
        if stat.S_ISLNK(metadata.st_mode):
            reject("deployment evidence path contains a symlink")
        final = index == len(components) - 1
        if not final and not stat.S_ISDIR(metadata.st_mode):
            reject("deployment evidence path contains a non-directory ancestor")
        if final and final_kind == "file" and not stat.S_ISREG(metadata.st_mode):
            reject("deployment evidence target is not a regular file")


require_normal_absolute(target)
require_normal_absolute(executable)
try:
    reject_symlinked_ancestors(os.path.dirname(target), final_kind="directory")
    parent = os.lstat(os.path.dirname(target))
    if (
        not stat.S_ISDIR(parent.st_mode)
        or parent.st_uid != os.getuid()
        or stat.S_IMODE(parent.st_mode) != 0o700
    ):
        reject("deployment receipt directory is not private")
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    descriptor = os.open(target, flags)
except (FileNotFoundError, NotADirectoryError, OSError) as error:
    reject(str(error))

try:
    before = os.fstat(descriptor)
    if (
        not stat.S_ISREG(before.st_mode)
        or before.st_uid != os.getuid()
        or stat.S_IMODE(before.st_mode) != 0o600
        or before.st_size > 8192
    ):
        reject("deployment receipt is not a private bounded regular file")
    encoded = os.read(descriptor, 8193)
    if len(encoded) > 8192 or len(encoded) != before.st_size:
        reject("deployment receipt changed or exceeded its size bound")
    after = os.fstat(descriptor)
    if (before.st_dev, before.st_ino, before.st_size) != (
        after.st_dev,
        after.st_ino,
        after.st_size,
    ):
        reject("deployment receipt changed while it was read")
finally:
    os.close(descriptor)

try:
    receipt = json.loads(encoded)
except (UnicodeDecodeError, json.JSONDecodeError) as error:
    reject(str(error))

if not isinstance(receipt, dict) or set(receipt) != {
    "schema_version",
    "status",
    "started_at",
    "updated_at",
    "completed_at",
    "expected_git_head",
    "observed_git_head",
    "source_tree_clean",
    "installed_executable",
    "installed_executable_sha256",
    "signature",
    "launch_proof",
    "detail",
}:
    reject("deployment receipt has an unexpected schema")
signature = receipt.get("signature")
launch = receipt.get("launch_proof")
if not isinstance(signature, dict) or set(signature) != {"signer", "team_identifier"}:
    reject("deployment receipt signature has an unexpected schema")
if not isinstance(launch, dict) or set(launch) != {
    "verified",
    "pid",
    "executable",
    "verified_at",
}:
    reject("deployment receipt launch proof has an unexpected schema")

timestamp = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$")
started_at = receipt.get("started_at")
updated_at = receipt.get("updated_at")
completed_at = receipt.get("completed_at")
verified_at = launch.get("verified_at")
if not all(
    bounded_line(value, 32) and timestamp.fullmatch(value)
    for value in (started_at, updated_at, completed_at, verified_at)
):
    reject("deployment receipt has invalid timestamps")
if not (started_at <= verified_at <= updated_at == completed_at):
    reject("deployment receipt timestamps are inconsistent")

digest = receipt.get("installed_executable_sha256")
pid = launch.get("pid")
detail = receipt.get("detail")
if not (
    receipt.get("schema_version") == 1
    and receipt.get("status") == "deployed"
    and receipt.get("expected_git_head") == expected_head
    and receipt.get("observed_git_head") == expected_head
    and receipt.get("source_tree_clean") is True
    and receipt.get("installed_executable") == executable
    and isinstance(digest, str)
    and re.fullmatch(r"[0-9a-f]{64}", digest)
    and signature.get("signer") == expected_signer
    and signature.get("team_identifier") == expected_team
    and re.fullmatch(r"[A-Z0-9]{10}", expected_team)
    and launch.get("verified") is True
    and isinstance(pid, int)
    and not isinstance(pid, bool)
    and pid > 0
    and launch.get("executable") == executable
    and (detail is None or bounded_line(detail, 512, required=False))
):
    reject("deployment receipt does not prove the exact expected deployment")

try:
    reject_symlinked_ancestors(executable, final_kind="file")
    executable_stat = os.lstat(executable)
except (FileNotFoundError, NotADirectoryError, OSError) as error:
    reject(str(error))
if executable_stat.st_mode & 0o111 == 0:
    reject("installed executable is not executable")

print(digest)
print(pid)
PY
  then
    return 1
  fi

  {
    IFS= read -r expected_sha256
    IFS= read -r launch_pid
  } <"$evidence" || return 1
  [[ "$expected_sha256" =~ ^[0-9a-f]{64}$ ]] || return 1
  [[ "$launch_pid" =~ ^[1-9][0-9]*$ ]] || return 1

  observed_sha256="$(file_sha256 "$APP_BINARY")" || return $?
  [[ "$observed_sha256" == "$expected_sha256" ]] || return 1
  "$CODESIGN_BIN" --verify --deep --strict "$INSTALLED_BUNDLE" || return $?
  read_signature_metadata "$INSTALLED_BUNDLE" || return $?
  process_command="$("$PS_BIN" -p "$launch_pid" -o comm=)" || return $?
  [[ "$process_command" == "$APP_BINARY" ]] || return 1

  # Recheck the mutable evidence after signature and process inspection.
  [[ "$(file_sha256 "$APP_BINARY")" == "$observed_sha256" ]] || return 1
  [[ "$("$PS_BIN" -p "$launch_pid" -o comm=)" == "$APP_BINARY" ]] || return 1
}

begin_autonomous_deployment() {
  validate_autonomous_configuration || return $?
  is_autonomous_deployment || return 0

  if exact_deployment_receipt_already_verified; then
    DEPLOYMENT_ALREADY_VERIFIED=1
    return 0
  fi

  DEPLOYMENT_STARTED_AT="$(utc_timestamp)" || return $?
  DEPLOYMENT_ATTEMPT_STARTED=1
  revalidate_autonomous_source || return $?
  write_deployment_receipt source_validated \
    "Exact source head and clean tree were verified before build."
}

health_report() {
  # --verify writes nothing: the report at $HEALTH_REPORT describes deploys,
  # and a verify never deploys, so initializing it to "running" and then
  # abandoning it would lie to whoever reads that surface next.
  case "$MODE" in
    --verify|verify)
      return 0
      ;;
  esac
  /usr/bin/python3 "$HEALTH_REPORTER" --output "$HEALTH_REPORT" "$@"
}

restore_agent_engine_binaries() {
  local name target backup status=0

  for name in eevee-claude-agent eevee-worker-mcp; do
    target="$HOME/.local/bin/$name"
    backup="$AGENT_ENGINE_BACKUP_DIR/$name"
    if [[ -f "$backup" ]]; then
      /bin/cp -p "$backup" "$target" || status=$?
    else
      # No backup means no binary existed before this run; restoring the
      # previous state means removing the one this run published.
      /bin/rm -f "$target" || status=$?
    fi
  done
  return "$status"
}

restore_scheduler_binary() {
  local scheduler_service="gui/$(id -u)/com.eevee.scheduler"

  if [[ "$SCHEDULER_HAD_PREVIOUS" -eq 1 && -f "$SCHEDULER_BACKUP" ]]; then
    /bin/cp -p "$SCHEDULER_BACKUP" "$SCHEDULER_TARGET" || return $?
  else
    # There was no scheduler before this failed first-time install.  Do not
    # leave launchd trying to invoke the just-removed candidate.
    /bin/rm -f "$SCHEDULER_TARGET" || return $?
    "$LAUNCHCTL" bootout "$scheduler_service" >/dev/null 2>&1 || true
    return 0
  fi

  # A kickstart alone keeps launchd's cached LWCR from the reverted-away
  # executable.  Re-bootstrap the service so its next tick can run the bytes
  # this rollback just restored.
  reload_scheduler_launchagent
}

# Rollback puts back EVERYTHING the install replaced, not only the bundle.
# Restoring the bundle alone left launchd's cached LWCR matched to the build
# that was just rolled away — the scheduler then spawn-failed silently for ten
# hours on 2026-08-05 — and left ~/.local/bin and the headless scheduler at
# the new version while the app reverted. Every restore failure is reported
# but does not stop the remaining restores: a partial rollback message is
# still better than a rollback that dies half done and says nothing.
roll_back_installation() {
  local restored=0

  if [[ "$INSTALLED_BUNDLE" != "$INSTALL_ROOT/$APP_NAME.app" ]]; then
    return 0
  fi
  /bin/rm -rf "$INSTALLED_BUNDLE" || true
  if [[ -d "$BACKUP_BUNDLE" ]]; then
    if /bin/mv "$BACKUP_BUNDLE" "$INSTALLED_BUNDLE"; then
      restored=1
    else
      echo "WARNING: the previous bundle could not be moved back to $INSTALLED_BUNDLE" >&2
    fi
  fi
  if [[ "$AGENT_ENGINE_REPLACED" -eq 1 ]]; then
    restore_agent_engine_binaries \
      || echo "WARNING: the previous agent engine binaries could not be restored to $HOME/.local/bin" >&2
  fi
  if [[ "$SCHEDULER_REPLACED" -eq 1 ]]; then
    restore_scheduler_binary \
      || echo "WARNING: the previous scheduler binary could not be restored to $SCHEDULER_TARGET" >&2
  fi
  if [[ "$restored" -eq 1 ]]; then
    # The reload messages below say "the new binary"; during a rollback that
    # is the restored one. The wording is pinned by its own test suite.
    reload_binary_launchagents \
      || echo "WARNING: LaunchAgents could not be re-bootstrapped against the restored bundle; run script/build_and_run.sh again or reload them by hand" >&2
    echo "DEPLOY ROLLED BACK — the previously installed build is live" >&2
  else
    echo "DEPLOY ROLLED BACK — no previous build existed, so $APP_NAME is not installed" >&2
  fi
}

cleanup() {
  local status=$?
  trap - EXIT
  if [[ "$status" -ne 0 && "$HEALTH_TERMINAL" -ne 1 && -n "$CURRENT_HEALTH_STAGE" ]]; then
    if health_report fail \
      --stage "$CURRENT_HEALTH_STAGE" \
      --summary "The stage exited unexpectedly with status $status."; then
      HEALTH_TERMINAL=1
    fi
  fi
  if is_autonomous_deployment && \
     [[ "$DEPLOYMENT_ATTEMPT_STARTED" -eq 1 && "$DEPLOYMENT_RECEIPT_TERMINAL" -ne 1 ]]; then
    if [[ -z "$DEPLOYMENT_FAILURE_DETAIL" ]]; then
      DEPLOYMENT_FAILURE_DETAIL="Autonomous deployment exited with status $status before completion."
    fi
    write_deployment_receipt failed "$DEPLOYMENT_FAILURE_DETAIL" || true
  fi
  if [[ "$INSTALL_STARTED" -eq 1 && "$RUN_COMPLETED" -ne 1 ]]; then
    roll_back_installation
  fi
  /bin/rm -rf "$STAGING_ROOT"
  exit "$status"
}
trap cleanup EXIT

run_health_stage() {
  local stage="$1"
  local running_summary="$2"
  local success_summary="$3"
  local failure_summary="$4"
  local status
  shift 4

  CURRENT_HEALTH_STAGE="$stage"
  health_report start --stage "$stage" --summary "$running_summary" || return $?
  if "$@"; then
    if [[ "$stage" == "launch" ]]; then
      # The launch verification is the deploy's point of no return. Once the
      # installed process is verifiably running, nothing that fails afterwards
      # is allowed to revert disk: on 2026-08-06 a health-report write failed
      # here and cleanup silently restored the OLD bundle while every visible
      # line still claimed success. Recording failures downgrade to warnings;
      # the deploy stands.
      RUN_COMPLETED=1
      CURRENT_HEALTH_STAGE=""
      if ! health_report pass --stage "$stage" --summary "$success_summary"; then
        BOOKKEEPING_DEGRADED=1
        echo "WARNING: the deploy stands, but the launch stage could not be recorded in the project health report" >&2
      fi
      return 0
    fi
    health_report pass --stage "$stage" --summary "$success_summary" || return $?
    CURRENT_HEALTH_STAGE=""
    return 0
  else
    status=$?
    DEPLOYMENT_FAILURE_DETAIL="$failure_summary The command exited with status $status."
    if health_report fail \
      --stage "$stage" \
      --summary "$failure_summary The command exited with status $status."; then
      HEALTH_TERMINAL=1
      CURRENT_HEALTH_STAGE=""
    fi
    return "$status"
  fi
}

# Past the launch checkpoint the deploy is a fact: the new bytes are in
# $INSTALL_ROOT and the process built from them is running. Recording that
# fact can still fail — the health report is a file, the receipt is a file,
# and both have owners and permissions — and on 2026-08-06 one such failure
# took the whole run down, which rolled a good deploy back while every visible
# line still read as success. Anything called through here is loud when it
# fails and never fails the run.
#
# Always call this from a condition: it returns the failure so the caller can
# decide what is still terminal, and a bare call would trip `set -e`.
tolerate_after_launch() {
  local what="$1"
  local status
  shift

  if "$@"; then
    return 0
  fi
  status=$?
  BOOKKEEPING_DEGRADED=1
  echo "WARNING: the deploy stands, but $what" >&2
  return "$status"
}

# The last word. Every line printed before this one is prefixed "provisional:"
# because a rollback can still take the deploy away underneath it; the only
# terminal lines this script prints are this one and the ROLLED BACK line in
# roll_back_installation.
announce_deploy_live() {
  if [[ "$BOOKKEEPING_DEGRADED" -eq 1 ]]; then
    echo "DEPLOY LIVE (BOOKKEEPING DEGRADED) — the new $APP_NAME is installed at $INSTALLED_BUNDLE and verified running; the warnings above say what could not be recorded"
  else
    echo "DEPLOY LIVE — the new $APP_NAME is installed at $INSTALLED_BUNDLE and verified running"
  fi
}

stop_running_app() {
  /usr/bin/pkill -x "$PROCESS_NAME" >/dev/null 2>&1 || true
  for _ in {1..40}; do
    if ! /usr/bin/pgrep -x "$PROCESS_NAME" >/dev/null; then
      return 0
    fi
    sleep 0.25
  done
  echo "A stale $PROCESS_NAME process would not stop; refusing to install over it" >&2
  return 1
}

verify_one_running_binary() {
  local process_ids
  local process_count
  local process_id
  local process_command

  for _ in {1..40}; do
    process_ids="$(/usr/bin/pgrep -x "$PROCESS_NAME" || true)"
    process_count="$(wc -w <<<"$process_ids" | tr -d ' ')"
    if [[ "$process_count" -eq 1 ]]; then
      process_id="$process_ids"
      process_command="$(/bin/ps -p "$process_id" -o comm=)"
      if [[ "$process_command" == "$APP_BINARY" ]]; then
        sleep 2
      [[ "$(/usr/bin/pgrep -x "$PROCESS_NAME" || true)" == "$process_id" ]] || break
      [[ "$(/bin/ps -p "$process_id" -o comm=)" == "$APP_BINARY" ]] || break
      if is_autonomous_deployment; then
        DEPLOYMENT_LAUNCH_PID="$process_id"
        DEPLOYMENT_LAUNCH_EXECUTABLE="$process_command"
        DEPLOYMENT_LAUNCH_VERIFIED_AT="$(utc_timestamp)" || return $?
      fi
      echo "provisional: $APP_NAME is running as PID $process_id from $APP_BINARY"
      return 0
      fi
    fi
    sleep 0.25
  done

  echo "$APP_NAME did not remain running as exactly one installed process" >&2
  return 1
}

ui_typecheck() {
  (
    cd "$UI_DIR" || exit $?
    # A bootstrap clone and every isolated update worktree start without
    # node_modules. Install the exact locked dependency graph before invoking
    # project-local tools such as tsc, eslint, Vite, and Vitest.
    npm ci --no-audit --no-fund
    npm run typecheck
  )
}

ui_lint() {
  (
    cd "$UI_DIR" || exit $?
    npm run lint
  )
}

ui_tests() {
  (
    cd "$UI_DIR" || exit $?
    npm test
  )
}

ui_production_build() {
  (
    cd "$UI_DIR" || exit $?
    npm run build
  )
}

ui_verification() {
  ui_tests || return $?
  ui_production_build
}

rust_format_check() {
  (
    cd "$ROOT_DIR" || exit $?
    cargo fmt --all -- --check
  )
}

rust_clippy() {
  (
    cd "$ROOT_DIR" || exit $?
    cargo clippy --workspace --all-targets --all-features -- -D warnings
  )
}

rust_tests() {
  (
    cd "$ROOT_DIR" || exit $?
    cargo test --workspace --all-features
  )
}

rankforge_tests() {
  local uv_binary

  uv_binary="$(command -v uv || true)"
  if [[ -z "$uv_binary" ]]; then
    echo "uv is required to run the isolated RankForge pytest suite" >&2
    return 1
  fi

  (
    cd "$RANKFORGE_DIR" || exit $?
    # RankForge is a local Python package rather than an installed wheel.  The
    # isolated uv environment supplies pytest, while this explicit import root
    # makes the same test command work in a clean rebuild as it does locally.
    PYTHONPATH=. "$uv_binary" run --with pytest pytest -q tests
  )
}

repository_shell_tests() {
  /bin/bash "$SCRIPT_TESTS_DIR/test_project_health_report.sh" || return $?
  /bin/bash "$SCRIPT_TESTS_DIR/test_eevee_autonomy_launchagent.sh" || return $?
  /bin/bash "$SCRIPT_TESTS_DIR/test_eevee_scheduler_launchagent.sh" || return $?
  /bin/bash "$SCRIPT_TESTS_DIR/test_eevee_imessage_launchagent.sh" || return $?
  /bin/bash "$SCRIPT_TESTS_DIR/test_reload_binary_launchagents.sh" || return $?
  /bin/bash "$SCRIPT_TESTS_DIR/test_state_dir_is_single.sh" || return $?
  /bin/bash "$SCRIPT_TESTS_DIR/test_agenda_probe.sh" || return $?
  /bin/bash "$SCRIPT_TESTS_DIR/test_desktop_info_plist_grants_vault_access.sh" || return $?
  /bin/bash "$SCRIPT_TESTS_DIR/test_eevee_claude_agent.sh" || return $?
  /bin/bash "$SCRIPT_TESTS_DIR/test_complete_state_transfer_contract.sh" || return $?
  /bin/bash "$SCRIPT_TESTS_DIR/test_build_and_run_contract.sh"
}

repository_verification() {
  rust_format_check || return $?
  rust_clippy || return $?
  rust_tests || return $?
  rankforge_tests || return $?
  repository_shell_tests
}

# The wake-word helper.
#
# Built here rather than by cargo because it is a Swift package linking ONNX
# Runtime, and it is a separate process by design — see wake_sidecar.rs.
#
# A swift-build failure used to be a WARNING that returned 0: Eevee shipped
# without ears and merely said she was not listening. The honesty lived in
# the app; the deploy log read as success, so deaf builds kept landing. Now
# the failure fails the build. EEVEE_ALLOW_STALE_WAKE=1 is the explicit
# escape hatch for a night the Swift toolchain is broken and a deploy still
# has to go out: it ships whatever the staging directory already holds,
# untouched and unpruned.
wake_sidecar_build() {
  local sidecar_dir="$ROOT_DIR/tools/wake-sidecar"
  [ -d "$sidecar_dir" ] || return 0
  if ! ( cd "$sidecar_dir" && swift build -c release ); then
    if [[ "${EEVEE_ALLOW_STALE_WAKE:-0}" == "1" ]]; then
      printf 'WARNING: the wake-word helper did not build; EEVEE_ALLOW_STALE_WAKE=1 ships the previously staged wake files unchanged\n' >&2
      return 0
    fi
    printf 'ERROR: the wake-word helper did not build; set EEVEE_ALLOW_STALE_WAKE=1 to deliberately ship the stale staging\n' >&2
    return 1
  fi

  # Staged into the bundle so the shipped app carries its own helper and
  # models rather than reaching back into a checkout. Copied before
  # `cargo tauri build` so Tauri signs them with everything else — adding
  # files to a signed .app afterwards would break the signature.
  local staging="$ROOT_DIR/apps/desktop/resources/wake"
  local staged_names=()
  mkdir -p "$staging"
  # A failed copy used to `return 0` here, which skipped the models too and
  # produced a bundle containing neither file — silently, because the staging
  # directory still exists (it is committed for its .gitkeep). Fail loudly
  # instead: a wake word that cannot ship is worth a broken build.
  # The Swift resource bundle travels WITH the binary.
  #
  # `resource_bundle_accessor` looks beside the executable first and then at
  # the absolute .build path baked in at compile time. Only the second one
  # ever existed in the shipped app, so the helper ran purely on a path inside
  # the developer's checkout — and died with a fatal error the moment that
  # checkout moved to ~/E.E.V.E.E. Her ears went with it: "mic:off", every
  # boot, SIGTRAP in the log.
  local bundle
  bundle="$(/usr/bin/find "$sidecar_dir/.build" -maxdepth 3 -name '*_LiveKitWakeWord.bundle' -type d 2>/dev/null | head -1)"
  if [ -n "$bundle" ]; then
    rm -rf "$staging/$(basename "$bundle")"
    if ! cp -R "$bundle" "$staging/"; then
      printf 'ERROR: could not stage the wake-word resource bundle\n' >&2
      return 1
    fi
    # Keep the clean-clone resource glob valid after staging. The generated
    # model files remain ignored, while this tracked sentinel survives a build.
    : >"$staging/$(basename "$bundle")/.gitkeep"
    staged_names+=("$(basename "$bundle")")
  else
    printf 'ERROR: the wake-word resource bundle was not found; the helper would die at launch\n' >&2
    return 1
  fi

  if ! cp -f "$sidecar_dir/.build/release/eevee-wake" "$staging/eevee-wake"; then
    printf 'ERROR: could not stage the wake-word helper into the bundle\n' >&2
    return 1
  fi
  staged_names+=("eevee-wake")

  # Only models that exist. A build with "hey Eevee" trained and "Eevee"
  # not must ship the one that works rather than failing or shipping neither.
  local phrase
  # Her name, and only her name.
  #
  # `hey_friday` and `friday` were staged alongside these, from back when the
  # trained models were still the old name. A model under that name has existed
  # since 2026-08-03, so the old stems were shipping a megabyte of a retired
  # identity inside a bundle called E.E.V.E.E — and while the sidecar does not
  # load them (it asks for `hey_eevee.onnx` by name), the owner opening the
  # bundle finds his assistant's old name sitting in it. He has asked more
  # times than anyone should have to.
  #
  # `WakePhrase::from_model_name` still ACCEPTS the old stems, deliberately, so
  # a bundle built before this change keeps its wake word rather than going
  # deaf. Reading them is mercy for old installs; writing them is not.
  for phrase in hey_eevee eevee; do
    local model="$ROOT_DIR/models/wake/$phrase.onnx"
    if [ -f "$model" ]; then
      cp -f "$model" "$staging/$phrase.onnx"
    fi
  done
}

bundle_build() {
  wake_sidecar_build
  "$ROOT_DIR/script/build_voice_verifier.sh"
  (
    cd "$DESKTOP_DIR" || exit $?
    cargo tauri build
  )
}

read_signature_metadata() {
  local artifact="$1"
  local metadata="$STAGING_ROOT/codesign-metadata"
  local metadata_size
  local signer
  local team_identifier

  : >"$metadata"
  "$CODESIGN_BIN" -dvvv "$artifact" >/dev/null 2>"$metadata" || return $?
  metadata_size="$(/usr/bin/wc -c <"$metadata" | /usr/bin/tr -d ' ')" || return $?
  if [[ "$metadata_size" -gt 65536 ]]; then
    echo "codesign metadata exceeded the 65536-byte safety bound" >&2
    return 1
  fi
  if /usr/bin/grep -q '^Signature=adhoc$' "$metadata"; then
    echo "autonomous deployment refuses an ad-hoc signature" >&2
    return 1
  fi

  signer="$(/usr/bin/awk -F= '/^Authority=/{sub(/^Authority=/, ""); print; exit}' "$metadata")"
  team_identifier="$(/usr/bin/awk -F= '/^TeamIdentifier=/{sub(/^TeamIdentifier=/, ""); print; exit}' "$metadata")"
  bounded_single_line "$signer" "codesign Authority" 240 || return $?
  bounded_single_line "$team_identifier" "codesign TeamIdentifier" 32 || return $?
  if [[ "$signer" != "$EXPECTED_SIGNER" ]]; then
    echo "autonomous deployment signer mismatch: expected '$EXPECTED_SIGNER', observed '$signer'" >&2
    return 1
  fi
  if [[ "$team_identifier" != "$EXPECTED_TEAM_IDENTIFIER" ]]; then
    echo "autonomous deployment team mismatch: expected '$EXPECTED_TEAM_IDENTIFIER', observed '$team_identifier'" >&2
    return 1
  fi

  DEPLOYMENT_SIGNER="$signer"
  DEPLOYMENT_TEAM_IDENTIFIER="$team_identifier"
}

file_sha256() {
  local path="$1"
  local digest

  digest="$("$SHASUM_BIN" -a 256 "$path" | /usr/bin/awk 'NR == 1 {print $1}')" \
    || return $?
  if ! [[ "$digest" =~ ^[0-9a-f]{64}$ ]]; then
    echo "could not obtain a full SHA-256 for $path" >&2
    return 1
  fi
  printf '%s\n' "$digest"
}

verify_embedded_entitlements() {
  local artifact="$1"
  local extracted="$STAGING_ROOT/embedded-entitlements.plist"
  local key
  local value

  : >"$extracted"
  "$CODESIGN_BIN" --display --entitlements "$extracted" --xml "$artifact" \
    >/dev/null 2>&1 || return $?
  /usr/bin/plutil -lint "$extracted" >/dev/null \
    || { echo "built app contains invalid embedded entitlements" >&2; return 1; }

  for key in \
    com.apple.security.automation.apple-events \
    com.apple.security.device.audio-input \
    com.apple.security.device.camera \
    com.apple.security.device.microphone \
    com.apple.security.personal-information.calendars \
    com.apple.security.personal-information.speech-recognition; do
    value="$(/usr/libexec/PlistBuddy -c "Print :$key" "$extracted" 2>/dev/null || true)"
    if [[ "$value" != "true" ]]; then
      echo "built app is missing required entitlement: $key" >&2
      return 1
    fi
  done
}

verify_built_signature() {
  test -x "$BUILT_BINARY" || return $?
  /usr/bin/ditto "$BUILT_BUNDLE" "$STAGED_BUNDLE" || return $?
  "$CODESIGN_BIN" --verify --deep --strict "$STAGED_BUNDLE" || return $?
  verify_embedded_entitlements "$STAGED_BUNDLE" || return $?
  /usr/bin/cmp "$BUILT_BINARY" "$STAGED_BUNDLE/Contents/MacOS/$PROCESS_NAME" || return $?
  if is_autonomous_deployment; then
    read_signature_metadata "$STAGED_BUNDLE" || return $?
    write_deployment_receipt bundle_verified \
      "Built bundle signature and exact executable passed verification." || return $?
  fi
}

# One deploy at a time, enforced by the kernel rather than by hoping.
#
# Two invocations from two worktrees can each pass their own verification and
# then interleave the swap: one build's bundle, the other build's ~/.local/bin,
# and launchd bootstrapped against whichever finished last. macOS ships no
# flock(1), so the lock is taken with fcntl.flock through Python on a
# descriptor this shell opens and keeps. An flock lives on the open file
# description, so the Python that takes it may exit while this shell holds it,
# and the kernel drops it the moment this shell dies — a lock file left on
# disk never wedges the next deploy the way a stale PID file would.
acquire_install_lock() {
  local lock_dir

  lock_dir="$(/usr/bin/dirname "$INSTALL_LOCK_PATH")" || return $?
  /bin/mkdir -p "$lock_dir" || return $?
  exec 9>>"$INSTALL_LOCK_PATH" || return $?
  if ! "$PYTHON3_BIN" - "$INSTALL_LOCK_WAIT_SECONDS" <<'PY'
import fcntl
import sys
import time

deadline = time.monotonic() + float(sys.argv[1])
while True:
    try:
        fcntl.flock(9, fcntl.LOCK_EX | fcntl.LOCK_NB)
        break
    except OSError:
        if time.monotonic() >= deadline:
            raise SystemExit(1)
        time.sleep(0.5)
PY
  then
    exec 9>&-
    echo "another deploy holds $INSTALL_LOCK_PATH after ${INSTALL_LOCK_WAIT_SECONDS}s; refusing to install alongside it" >&2
    return 1
  fi
  INSTALL_LOCK_HELD=1
}

# Released once the installed process is verified, so a mode that then streams
# logs forever does not keep every other deploy waiting behind it.
release_install_lock() {
  [[ "$INSTALL_LOCK_HELD" -eq 1 ]] || return 0
  INSTALL_LOCK_HELD=0
  exec 9>&-
}

install_agent_engine_binaries() {
  local source_agent="$ROOT_DIR/script/eevee-claude-agent"
  local source_worker="$ROOT_DIR/script/eevee-worker-mcp"
  local target_dir="$HOME/.local/bin"
  local name

  # Rollback insurance. The transaction below is atomic within itself, but a
  # failure LATER in the deploy has to put back what it published, and by then
  # the transaction's own backups are gone. Copies taken here outlive it.
  /bin/mkdir -p "$AGENT_ENGINE_BACKUP_DIR" || return $?
  for name in eevee-claude-agent eevee-worker-mcp; do
    if [[ -f "$target_dir/$name" ]]; then
      /bin/cp -p "$target_dir/$name" "$AGENT_ENGINE_BACKUP_DIR/$name" || return $?
    fi
  done

  # Stage both adjacent executables completely before publishing either one.
  # Each final replace is same-directory and atomic; if the second replace
  # fails, the first is rolled back before this function returns failure.
  "$PYTHON3_BIN" - "$source_agent" "$source_worker" "$target_dir" <<'PY' || return $?
import os
import shutil
import stat
import sys
import tempfile

source_agent, source_worker, target_dir = sys.argv[1:]
names = ("eevee-claude-agent", "eevee-worker-mcp")
sources = (source_agent, source_worker)
uid = os.getuid()

if not os.path.isabs(target_dir) or os.path.normpath(target_dir) != target_dir:
    raise SystemExit("agent engine install directory must be absolute and normalized")
if os.path.realpath(target_dir) != target_dir:
    raise SystemExit("agent engine install directory cannot traverse symlinks")

os.makedirs(target_dir, mode=0o700, exist_ok=True)
directory_stat = os.lstat(target_dir)
if not stat.S_ISDIR(directory_stat.st_mode) or directory_stat.st_uid != uid:
    raise SystemExit("agent engine install directory must be an owner directory")
if stat.S_IMODE(directory_stat.st_mode) & 0o022:
    raise SystemExit("agent engine install directory cannot be group- or world-writable")

staged = {}
backups = {}
had_existing = {}
published = []
directory_fd = os.open(target_dir, os.O_RDONLY | os.O_DIRECTORY)
try:
    for source, name in zip(sources, names):
        source_stat = os.lstat(source)
        if not stat.S_ISREG(source_stat.st_mode) or source_stat.st_uid != uid:
            raise SystemExit(f"agent engine source is not an owner regular file: {source}")
        source_fd = os.open(source, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0))
        temporary_fd, temporary = tempfile.mkstemp(
            prefix=f".{name}.install.", dir=target_dir
        )
        staged[name] = temporary
        try:
            os.fchmod(temporary_fd, 0o755)
            with os.fdopen(source_fd, "rb", closefd=True) as source_handle:
                source_fd = -1
                with os.fdopen(temporary_fd, "wb", closefd=True) as target_handle:
                    temporary_fd = -1
                    shutil.copyfileobj(source_handle, target_handle)
                    target_handle.flush()
                    os.fsync(target_handle.fileno())
        finally:
            if source_fd >= 0:
                os.close(source_fd)
            if temporary_fd >= 0:
                os.close(temporary_fd)

    for name in names:
        target = os.path.join(target_dir, name)
        try:
            target_stat = os.lstat(target)
        except FileNotFoundError:
            had_existing[name] = False
            continue
        if not stat.S_ISREG(target_stat.st_mode) or target_stat.st_uid != uid:
            raise SystemExit(f"agent engine target is not an owner regular file: {target}")
        had_existing[name] = True
        backup_fd, backup = tempfile.mkstemp(prefix=f".{name}.backup.", dir=target_dir)
        os.close(backup_fd)
        os.unlink(backup)
        os.link(target, backup, follow_symlinks=False)
        backups[name] = backup

    os.fsync(directory_fd)
    try:
        for name in names:
            target = os.path.join(target_dir, name)
            os.replace(staged[name], target)
            staged.pop(name, None)
            published.append(name)
        os.fsync(directory_fd)
    except BaseException:
        for name in reversed(published):
            target = os.path.join(target_dir, name)
            if had_existing.get(name):
                os.replace(backups[name], target)
                backups.pop(name, None)
            else:
                try:
                    os.unlink(target)
                except FileNotFoundError:
                    pass
        os.fsync(directory_fd)
        raise
finally:
    for temporary in staged.values():
        try:
            os.unlink(temporary)
        except FileNotFoundError:
            pass
    for backup in backups.values():
        try:
            os.unlink(backup)
        except FileNotFoundError:
            pass
    os.fsync(directory_fd)
    os.close(directory_fd)
PY
  AGENT_ENGINE_REPLACED=1
  echo "provisional: the agent engine is installed at $target_dir/eevee-claude-agent"
  echo "provisional: the worker MCP is installed at $target_dir/eevee-worker-mcp"
}

# The headless scheduler is a second executable, outside the bundle, and it is
# the one that goes stale in silence: it keeps ticking the build it was copied
# from while the app is replaced underneath it. It is refreshed here, and only
# after its own preflight accepts the new bytes — the same preflight
# install_eevee_scheduler.sh runs, because a scheduler that cannot read its own
# state must never be published over one that can.
reload_scheduler_launchagent() {
  local label="com.eevee.scheduler"
  local domain="gui/$(id -u)"
  local service="$domain/$label"
  local plist="$HOME/Library/LaunchAgents/$label.plist"
  local plist_label
  local program

  # A machine that has never elected to install the durable scheduler must be
  # allowed to rebuild the GUI.  A loaded service without its plist, however,
  # is unsafe: it cannot be re-registered against the replacement bytes.
  if [[ ! -e "$plist" ]]; then
    if "$LAUNCHCTL" print "$service" >/dev/null 2>&1; then
      echo "scheduler LaunchAgent is loaded but its plist is missing: $plist" >&2
      return 1
    fi
    echo "No scheduler LaunchAgent is installed; no scheduler reload needed"
    return 0
  fi
  if [[ -L "$plist" || ! -f "$plist" ]]; then
    echo "refusing a symlinked or non-regular scheduler LaunchAgent plist: $plist" >&2
    return 1
  fi
  if ! /usr/bin/plutil -lint "$plist" >/dev/null 2>&1; then
    echo "scheduler LaunchAgent plist is malformed: $plist" >&2
    return 1
  fi

  plist_label="$(/usr/bin/plutil -extract Label raw -o - "$plist" 2>/dev/null || true)"
  program="$(/usr/bin/plutil -extract ProgramArguments.0 raw -o - "$plist" 2>/dev/null || true)"
  if [[ "$plist_label" != "$label" ]]; then
    echo "scheduler LaunchAgent plist has unexpected label '$plist_label': $plist" >&2
    return 1
  fi
  if [[ "$program" != "$SCHEDULER_TARGET" ]]; then
    echo "scheduler LaunchAgent does not run the installed scheduler: $plist" >&2
    return 1
  fi

  # `launchctl disable` is an owner decision.  The replacement executable is
  # still safely installed, but deployment must not silently revive a paused
  # background service.
  if launchagent_is_explicitly_disabled "$label"; then
    echo "Preserved explicitly disabled scheduler LaunchAgent: $label"
    return 0
  fi

  # Re-register even when `launchctl print` still sees the job: replacing a
  # signed executable at the same path leaves launchd holding its old LWCR,
  # which makes future spawns fail with EX_CONFIG until bootstrap refreshes it.
  "$LAUNCHCTL" bootout "$service" >/dev/null 2>&1 || true
  if ! "$LAUNCHCTL" bootstrap "$domain" "$plist"; then
    echo "Could not bootstrap scheduler LaunchAgent after replacing its binary" >&2
    return 1
  fi
  if ! "$LAUNCHCTL" kickstart "$service"; then
    echo "Could not kickstart scheduler LaunchAgent after replacing its binary" >&2
    return 1
  fi
  echo "Reloaded scheduler LaunchAgent against the refreshed binary: $label"
}

refresh_scheduler_binary() {
  local source="$ROOT_DIR/target/release/eevee-scheduler"
  local target_dir
  local staged

  if [[ ! -f "$source" ]]; then
    if [[ -e "$SCHEDULER_TARGET" ]]; then
      echo "no scheduler executable was built; the installed one would keep running the replaced build" >&2
      return 1
    fi
    echo "provisional: no scheduler executable was built and none is installed; nothing to refresh"
    return 0
  fi
  if [[ -L "$SCHEDULER_TARGET" || ( -e "$SCHEDULER_TARGET" && ! -f "$SCHEDULER_TARGET" ) ]]; then
    echo "refusing a symlinked or non-regular scheduler executable: $SCHEDULER_TARGET" >&2
    return 1
  fi

  target_dir="$(/usr/bin/dirname "$SCHEDULER_TARGET")" || return $?
  /bin/mkdir -p "$target_dir" || return $?
  /bin/chmod 700 "$target_dir" || return $?
  if [[ -f "$SCHEDULER_TARGET" ]]; then
    /bin/cp -p "$SCHEDULER_TARGET" "$SCHEDULER_BACKUP" || return $?
    SCHEDULER_HAD_PREVIOUS=1
  fi

  staged="$(/usr/bin/mktemp "$target_dir/.eevee-scheduler.XXXXXX")" || return $?
  if ! /bin/cp "$source" "$staged" || ! /bin/chmod 700 "$staged"; then
    /bin/rm -f "$staged"
    echo "the built scheduler executable could not be staged next to $SCHEDULER_TARGET" >&2
    return 1
  fi
  if ! "$staged" --scheduler-tick --preflight >/dev/null; then
    /bin/rm -f "$staged"
    echo "the newly built scheduler failed its preflight; the installed one was left untouched" >&2
    return 1
  fi
  /bin/mv -f "$staged" "$SCHEDULER_TARGET" || return $?
  SCHEDULER_REPLACED=1

  reload_scheduler_launchagent || return $?
  echo "provisional: the headless scheduler is refreshed at $SCHEDULER_TARGET"
}

install_bundle() {
  # The lock is taken before anything is stopped or moved and is held through
  # launch verification: stopping the running app is already a change another
  # deploy must not walk into.
  acquire_install_lock || return $?
  stop_running_app || return $?

  if [[ "$INSTALL_ROOT" != /* || "$INSTALLED_BUNDLE" != "$INSTALL_ROOT/$APP_NAME.app" ]]; then
    echo "Refusing unexpected install target: $INSTALLED_BUNDLE" >&2
    return 1
  fi

  if [[ -e "$INSTALLED_BUNDLE" ]]; then
    /bin/mv "$INSTALLED_BUNDLE" "$BACKUP_BUNDLE" || return $?
  fi
  INSTALL_STARTED=1
  /bin/mv "$STAGED_BUNDLE" "$INSTALLED_BUNDLE" || return $?
  "$CODESIGN_BIN" --verify --deep --strict "$INSTALLED_BUNDLE" || return $?
  /usr/bin/cmp "$BUILT_BINARY" "$APP_BINARY" || return $?

  DEPLOYMENT_BINARY_SHA256="$(file_sha256 "$APP_BINARY")" || return $?
  echo "provisional: the installed binary is SHA-256 $DEPLOYMENT_BINARY_SHA256"
  if is_autonomous_deployment; then
    read_signature_metadata "$INSTALLED_BUNDLE" || return $?
    write_deployment_receipt installed \
      "Installed executable hash and stable signature passed verification." || return $?
  fi

  # Her agents are Claude subagents; the wrapper and its credentialless MCP
  # worker are one adjacent runtime unit. Publishing only the wrapper leaves
  # every isolated worker failing when it copies eevee-worker-mcp.
  install_agent_engine_binaries || return $?
  refresh_scheduler_binary || return $?

  install_imessage_launchagent || return $?
  reload_binary_launchagents || return $?
}

# The iMessage recv loop, mirroring the agent-engine install above: the
# template lives in the repo, the rendered plist lives in the owner's
# LaunchAgents, and a build that forgot this step would ship an Eevee whose
# texts go unanswered until the app is reinstalled. Rendered from the
# template so the repo path and home directory are facts of this machine
# rather than literals someone has to keep true.
install_imessage_launchagent() {
  local template="$ROOT_DIR/script/com.eevee.imessage.plist"
  local label="com.eevee.imessage"
  local target_dir="$HOME/Library/LaunchAgents"
  local target="$target_dir/$label.plist"
  local rendered

  /usr/bin/plutil -lint "$template" >/dev/null || return $?
  /bin/mkdir -p "$target_dir" || return $?
  rendered="$(/usr/bin/mktemp "${TMPDIR:-/tmp}/$label.plist.XXXXXX")" || return $?
  # Python rather than sed: a path containing '&' or '|' must land in the
  # plist verbatim, and sed gives both characters meanings of their own.
  /usr/bin/python3 - "$template" "$ROOT_DIR" "$HOME" >"$rendered" <<'PY' || return $?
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
  /usr/bin/plutil -lint "$rendered" >/dev/null || return $?
  /bin/mv "$rendered" "$target" || return $?

  # Reload so the running loop picks up the new script and binary. bootout
  # is tolerated failing (first install: nothing is loaded yet); bootstrap
  # and kickstart are not.
  "$LAUNCHCTL" bootout "gui/$(id -u)/$label" >/dev/null 2>&1 || true
  "$LAUNCHCTL" bootstrap "gui/$(id -u)" "$target" || return $?
  "$LAUNCHCTL" kickstart "gui/$(id -u)/$label" || return $?
  echo "provisional: the iMessage recv loop is installed at $target"
}

# Every LaunchAgent that spawns the app binary itself must be re-bootstrapped
# once the bundle has been replaced.
#
# launchd caches a LightWeight Code Requirement for the program a service
# runs. Installing a new build puts a newly signed binary at the same path,
# the cached requirement stops matching it, and from then on every spawn
# fails: `launchctl print` reports `job state = spawn failed`, `last exit
# code = 78: EX_CONFIG` and `properties = ... needs LWCR update`.
#
# Nothing surfaces this. The app itself launches fine because the owner opens
# it directly, so the only symptom is that her durable scheduler stops ticking
# — silently, for as long as nobody thinks to look at launchctl. On 2026-08-05
# it had been dead since 02:24 and was found by hand at 13:05, after 957 runs
# and ten hours of a heartbeat that was not there. The scheduler was the agent
# that needed this most and the only one not getting it: the iMessage reload
# above exists because its Python script changes, and that script has no code
# signature to invalidate.
#
# Discovered from the plists rather than named in a list, because an agent
# added later would inherit exactly this failure, and a hardcoded label is a
# thing someone has to remember. Anything under LaunchAgents whose first
# ProgramArguments entry is this binary is reloaded; anything else is left
# alone.
launchagent_is_explicitly_disabled() {
  local label="$1"
  local disabled_services

  disabled_services="$("$LAUNCHCTL" print-disabled "gui/$(id -u)" 2>/dev/null)" \
    || return 1
  /usr/bin/printf '%s\n' "$disabled_services" | /usr/bin/awk -v expected="$label" '
    {
      line = $0
      sub(/^[[:space:]]*"/, "", line)
      quote = index(line, "\"")
      if (quote == 0) {
        next
      }
      observed = substr(line, 1, quote - 1)
      remainder = substr(line, quote + 1)
      if (observed == expected && remainder ~ /^[[:space:]]*=>[[:space:]]*true[[:space:]]*$/) {
        found = 1
      }
    }
    END { exit found ? 0 : 1 }
  '
}

reload_binary_launchagents() {
  local agents_dir="$HOME/Library/LaunchAgents"
  local plist label program reloaded=0 preserved_disabled=0

  if [[ ! -d "$agents_dir" ]]; then
    echo "No LaunchAgents directory; nothing to reload against the new binary"
    return 0
  fi

  # nullglob so a directory with no com.eevee.* plists yields no iterations
  # rather than one iteration over the literal pattern.
  local had_nullglob=0
  shopt -q nullglob && had_nullglob=1
  shopt -s nullglob

  for plist in "$agents_dir"/com.eevee.*.plist; do
    # A symlink here would let something outside the owner's LaunchAgents
    # decide what gets bootstrapped into his session. Skip rather than fail:
    # it is not this build's business to police files it did not write.
    if [[ -L "$plist" || ! -f "$plist" ]]; then
      echo "Skipping non-regular LaunchAgent file: $plist" >&2
      continue
    fi
    if ! /usr/bin/plutil -lint "$plist" >/dev/null 2>&1; then
      echo "Skipping malformed LaunchAgent plist: $plist" >&2
      continue
    fi

    program="$(/usr/bin/plutil -extract ProgramArguments.0 raw -o - "$plist" 2>/dev/null || true)"
    [[ "$program" == "$APP_BINARY" ]] || continue

    label="$(/usr/bin/plutil -extract Label raw -o - "$plist" 2>/dev/null || true)"
    if [[ -z "$label" ]]; then
      echo "LaunchAgent runs $APP_BINARY but has no Label: $plist" >&2
      [[ "$had_nullglob" -eq 1 ]] || shopt -u nullglob
      return 1
    fi

    # `launchctl disable` is an owner decision, not a transient launch error.
    # Re-bootstrapping that exact label during deployment would silently undo
    # the disable and can revive deliberately stopped microphone activity.
    if launchagent_is_explicitly_disabled "$label"; then
      echo "Preserved explicitly disabled LaunchAgent: $label"
      preserved_disabled=$((preserved_disabled + 1))
      continue
    fi

    # bootout is tolerated failing — the service may not be loaded, and after
    # an LWCR mismatch it is often already gone. bootstrap and kickstart are
    # not: if the agent cannot be brought back, this build has left her
    # without the heartbeat it just took away.
    "$LAUNCHCTL" bootout "gui/$(id -u)/$label" >/dev/null 2>&1 || true
    if ! "$LAUNCHCTL" bootstrap "gui/$(id -u)" "$plist"; then
      echo "Could not bootstrap $label after installing the new binary" >&2
      [[ "$had_nullglob" -eq 1 ]] || shopt -u nullglob
      return 1
    fi
    if ! "$LAUNCHCTL" kickstart "gui/$(id -u)/$label"; then
      echo "Could not kickstart $label after installing the new binary" >&2
      [[ "$had_nullglob" -eq 1 ]] || shopt -u nullglob
      return 1
    fi
    echo "Reloaded LaunchAgent against the new binary: $label"
    reloaded=$((reloaded + 1))
  done

  [[ "$had_nullglob" -eq 1 ]] || shopt -u nullglob

  if [[ "$reloaded" -eq 0 && "$preserved_disabled" -eq 0 ]]; then
    echo "No LaunchAgent runs $APP_BINARY; none needed reloading"
  elif [[ "$reloaded" -eq 0 ]]; then
    echo "No enabled LaunchAgent needed reloading; preserved $preserved_disabled explicit disable(s)"
  fi
  return 0
}

open_app() {
  /usr/bin/open -n "$INSTALLED_BUNDLE"
}

launch_and_verify() {
  open_app || return $?
  verify_one_running_binary
}

debug_and_verify() {
  lldb -- "$APP_BINARY" || return $?
  verify_one_running_binary
}

finalize_autonomous_deployment() {
  local current_sha256

  is_autonomous_deployment || return 0
  revalidate_autonomous_source || return $?
  current_sha256="$(file_sha256 "$APP_BINARY")" || return $?
  if [[ "$current_sha256" != "$DEPLOYMENT_BINARY_SHA256" ]]; then
    echo "installed executable changed after installation verification" >&2
    return 1
  fi
  read_signature_metadata "$INSTALLED_BUNDLE" || return $?
  if [[ -z "$DEPLOYMENT_LAUNCH_PID" || \
        "$DEPLOYMENT_LAUNCH_EXECUTABLE" != "$APP_BINARY" || \
        -z "$DEPLOYMENT_LAUNCH_VERIFIED_AT" ]]; then
    echo "autonomous deployment has no exact installed-process launch proof" >&2
    return 1
  fi
  write_deployment_receipt deployed \
    "Exact source, installed artifact, stable signer, and running process were verified."
}

run_build_and_run() {
  begin_autonomous_deployment || return $?
  if [[ "$DEPLOYMENT_ALREADY_VERIFIED" -eq 1 ]]; then
    DEPLOYMENT_RECEIPT_TERMINAL=1
    RUN_COMPLETED=1
    echo "Exact autonomous deployment is already verified; no duplicate build or install was run."
    return 0
  fi
  health_report init || return $?

  run_health_stage \
    ui_typecheck \
    "Running the UI TypeScript check." \
    "UI typecheck passed." \
    "UI typecheck failed." \
    ui_typecheck || return $?
  run_health_stage \
    ui_lint \
    "Running the UI lint check." \
    "UI lint passed with zero warnings." \
    "UI lint failed." \
    ui_lint || return $?
  run_health_stage \
    ui_tests \
    "Running the UI unit tests and production build." \
    "UI tests and production build passed." \
    "UI tests or production build failed." \
    ui_verification || return $?
  run_health_stage \
    rust_tests \
    "Running rustfmt, strict workspace Clippy and tests, RankForge pytest, and repository shell tests." \
    "Rust, RankForge, and repository shell verification passed." \
    "Rust, RankForge, or repository shell verification failed." \
    repository_verification || return $?
  DEPLOYMENT_FAILURE_DETAIL="Source head or cleanliness changed before the bundle build."
  revalidate_autonomous_source || return $?
  DEPLOYMENT_FAILURE_DETAIL=""
  run_health_stage \
    bundle_build \
    "Building the signed macOS application bundle." \
    "macOS bundle build passed." \
    "macOS bundle build failed." \
    bundle_build || return $?
  run_health_stage \
    code_signature \
    "Verifying the built application signature and executable." \
    "Built application signature and executable passed verification." \
    "Built application signature or executable verification failed." \
    verify_built_signature || return $?

  case "$MODE" in
    --verify|verify)
      # A verify proves this tree builds a bundle that passes its own
      # signature check, and stops there. It moves nothing into $INSTALL_ROOT
      # and launches nothing, which is why it also writes no health report:
      # both surfaces describe a deploy, and no deploy happened.
      if is_autonomous_deployment; then
        # The attempt reached bundle_verified and stopped on purpose; cleanup
        # must not overwrite that receipt with a failure.
        DEPLOYMENT_RECEIPT_TERMINAL=1
      fi
      echo "VERIFIED — the tree builds and signs; nothing was installed and nothing was launched"
      return 0
      ;;
  esac

  DEPLOYMENT_FAILURE_DETAIL="Source head or cleanliness changed before installation."
  revalidate_autonomous_source || return $?
  DEPLOYMENT_FAILURE_DETAIL=""
  run_health_stage \
    install \
    "Installing and verifying the exact built application." \
    "The exact built application was installed and verified." \
    "Installation or installed-binary verification failed; cleanup will restore the previous bundle." \
    install_bundle || return $?

  case "$MODE" in
    run)
      run_health_stage \
        launch \
        "Launching and verifying the installed application process." \
        "The installed application remained running as exactly one verified process." \
        "The installed application did not remain running as one verified process." \
        launch_and_verify || return $?

      # The checkpoint is behind us: run_health_stage marked the run complete
      # the moment the launch verification returned, so nothing below can put
      # the previous build back. What is left is recording, and recording that
      # fails is a warning with the new build still live.
      DEPLOYMENT_FAILURE_DETAIL="Final autonomous deployment verification failed after the installed process was verified."
      if tolerate_after_launch \
        "the autonomous deployment receipt could not be finalized" \
        finalize_autonomous_deployment; then
        if is_autonomous_deployment; then
          DEPLOYMENT_RECEIPT_TERMINAL=1
          echo "Autonomous deployment receipt: $DEPLOYMENT_RECEIPT_PATH"
        fi
      fi
      release_install_lock
      if tolerate_after_launch \
        "the project health report could not be completed" \
        health_report complete; then
        HEALTH_TERMINAL=1
      fi
      announce_deploy_live
      ;;
    --debug|debug)
      run_health_stage \
        launch \
        "Launching the installed application under LLDB." \
        "The debugged installed application remained running as one verified process." \
        "The debug session did not leave one verified installed application process." \
        debug_and_verify || return $?
      release_install_lock
      # The interactive modes keep the strict shape below: the launch stage has
      # already marked the run complete, so a failure here cannot roll the
      # deploy back, it only ends this session with the failing status. The
      # exact three lines are pinned by test_project_health_report.sh.
      health_report complete || return $?
      HEALTH_TERMINAL=1
      RUN_COMPLETED=1
      announce_deploy_live
      ;;
    --logs|logs)
      run_health_stage \
        launch \
        "Launching and verifying the installed application before streaming logs." \
        "The installed application was verified and log streaming may begin." \
        "The installed application did not verify before log streaming." \
        launch_and_verify || return $?
      release_install_lock
      health_report complete || return $?
      HEALTH_TERMINAL=1
      RUN_COMPLETED=1
      announce_deploy_live
      /usr/bin/log stream --info --style compact --predicate "process == \"$PROCESS_NAME\""
      ;;
    --telemetry|telemetry)
      run_health_stage \
        launch \
        "Launching and verifying the installed application before streaming telemetry." \
        "The installed application was verified and telemetry streaming may begin." \
        "The installed application did not verify before telemetry streaming." \
        launch_and_verify || return $?
      release_install_lock
      health_report complete || return $?
      HEALTH_TERMINAL=1
      RUN_COMPLETED=1
      announce_deploy_live
      /usr/bin/log stream --info --style compact --predicate "subsystem == \"$BUNDLE_ID\""
      ;;
  esac
}

if [[ "${EEVEE_BUILD_AND_RUN_LIB_ONLY:-0}" != "1" ]]; then
  run_build_and_run
fi
