#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd -P)"
BUILDER="$REPO_ROOT/script/build_and_run.sh"
DESKTOP_MANIFEST="$REPO_ROOT/apps/desktop/Cargo.toml"
TEST_ROOT="$(/usr/bin/mktemp -d "${TMPDIR:-/tmp}/eevee-build-contract.XXXXXX")"
TEST_ROOT="$(cd "$TEST_ROOT" && pwd -P)"

fail() {
  echo "test_build_and_run_contract.sh: $*" >&2
  exit 1
}

if ! /usr/bin/grep -Fq 'default-run = "eevee-desktop"' "$DESKTOP_MANIFEST"; then
  fail "desktop manifest must pin the GUI binary when scheduler-only binaries exist"
fi

# The lock-contention case below parks a competing lock holder in the
# background; an assertion that fails before it is killed must not leave it
# sitting on the lock file.
LOCK_HOLDER_PID=""

cleanup() {
  [[ -z "$LOCK_HOLDER_PID" ]] || /bin/kill "$LOCK_HOLDER_PID" 2>/dev/null || true
  /bin/rm -rf "$TEST_ROOT"
}
trap cleanup EXIT

/bin/bash -n "$BUILDER"

STUB_BIN="$TEST_ROOT/bin"
STUB_REPO="$TEST_ROOT/repository"
STUB_UI="$STUB_REPO/apps/desktop/ui"
STUB_RANKFORGE="$STUB_REPO/apps/rankforge"
STUB_TESTS="$STUB_REPO/script/tests"
COMMAND_LOG="$TEST_ROOT/commands.log"
PIPELINE_LOG="$TEST_ROOT/pipeline.log"
VERIFY_OUTPUT="$TEST_ROOT/verify-output.log"
/bin/mkdir -p "$STUB_BIN" "$STUB_UI" "$STUB_RANKFORGE" "$STUB_TESTS"

for command_name in cargo npm uv; do
  stub="$STUB_BIN/$command_name"
  /usr/bin/printf '%s\n' \
    '#!/usr/bin/env bash' \
    'set -euo pipefail' \
    '/usr/bin/printf "%s\\t%s\\t%s\\n" "$(basename "$0")" "$PWD" "$*" >>"$EEVEE_COMMAND_LOG"' \
    >"$stub"
  /bin/chmod 700 "$stub"
done

for test_name in \
  test_project_health_report.sh \
  test_eevee_autonomy_launchagent.sh \
  test_eevee_scheduler_launchagent.sh \
  test_eevee_imessage_launchagent.sh \
  test_reload_binary_launchagents.sh \
  test_state_dir_is_single.sh \
  test_agenda_probe.sh \
  test_desktop_info_plist_grants_vault_access.sh \
  test_eevee_claude_agent.sh \
  test_complete_state_transfer_contract.sh \
  test_build_and_run_contract.sh
do
  test_path="$STUB_TESTS/$test_name"
  /usr/bin/printf '%s\n' \
    '#!/usr/bin/env bash' \
    'set -euo pipefail' \
    '/usr/bin/printf "shell\\t%s\\n" "$(basename "$0")" >>"$EEVEE_COMMAND_LOG"' \
    >"$test_path"
  /bin/chmod 700 "$test_path"
done

(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  export EEVEE_COMMAND_LOG="$COMMAND_LOG"
  export PATH="$STUB_BIN:/usr/bin:/bin"
  set -- --verify
  # shellcheck source=/dev/null
  source "$BUILDER"

  ROOT_DIR="$STUB_REPO"
  UI_DIR="$STUB_UI"
  RANKFORGE_DIR="$STUB_RANKFORGE"
  SCRIPT_TESTS_DIR="$STUB_TESTS"

  ui_typecheck
  ui_lint
  ui_tests
  ui_production_build
  rust_format_check
  rust_clippy
  rust_tests
  rankforge_tests
  repository_shell_tests
)

/usr/bin/python3 - "$COMMAND_LOG" "$STUB_REPO" <<'PY'
import sys

log_path, root = sys.argv[1:]
ui = f"{root}/apps/desktop/ui"
rankforge = f"{root}/apps/rankforge"
with open(log_path, encoding="utf-8") as handle:
    actual = [line.rstrip("\n") for line in handle]

expected = [
    f"npm\t{ui}\tci --no-audit --no-fund",
    f"npm\t{ui}\trun typecheck",
    f"npm\t{ui}\trun lint",
    f"npm\t{ui}\ttest",
    f"npm\t{ui}\trun build",
    f"cargo\t{root}\tfmt --all -- --check",
    (
        f"cargo\t{root}\tclippy --workspace --all-targets "
        "--all-features -- -D warnings"
    ),
    f"cargo\t{root}\ttest --workspace --all-features",
    f"uv\t{rankforge}\trun --with pytest pytest -q tests",
    "shell\ttest_project_health_report.sh",
    "shell\ttest_eevee_autonomy_launchagent.sh",
    "shell\ttest_eevee_scheduler_launchagent.sh",
    "shell\ttest_eevee_imessage_launchagent.sh",
    "shell\ttest_reload_binary_launchagents.sh",
    "shell\ttest_state_dir_is_single.sh",
    "shell\ttest_agenda_probe.sh",
    "shell\ttest_desktop_info_plist_grants_vault_access.sh",
    "shell\ttest_eevee_claude_agent.sh",
    "shell\ttest_complete_state_transfer_contract.sh",
    "shell\ttest_build_and_run_contract.sh",
]
assert actual == expected, (actual, expected)
PY

(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  set -- --verify
  # shellcheck source=/dev/null
  source "$BUILDER"

  record() {
    /usr/bin/printf '%s\n' "$1" >>"$PIPELINE_LOG"
  }
  health_report() {
    :
  }
  ui_typecheck() {
    record ui_typecheck
  }
  ui_lint() {
    record ui_lint
  }
  ui_tests() {
    record ui_tests
  }
  ui_production_build() {
    record ui_production_build
  }
  rust_format_check() {
    record rust_format_check
  }
  rust_clippy() {
    record rust_clippy
  }
  rust_tests() {
    record rust_tests
  }
  rankforge_tests() {
    record rankforge_tests
  }
  repository_shell_tests() {
    record repository_shell_tests
  }
  bundle_build() {
    record bundle_build
  }
  verify_built_signature() {
    record verify_built_signature
  }
  install_bundle() {
    record install_bundle
  }
  launch_and_verify() {
    record launch_and_verify
  }

  MODE="--verify"
  run_build_and_run
) >"$VERIFY_OUTPUT"

# A verify proves the tree builds and signs and then stops. It deploys
# nothing: no bundle is moved into place and no process is launched.
/usr/bin/python3 - "$PIPELINE_LOG" <<'PY'
import sys

with open(sys.argv[1], encoding="utf-8") as handle:
    actual = [line.rstrip("\n") for line in handle]
expected = [
    "ui_typecheck",
    "ui_lint",
    "ui_tests",
    "ui_production_build",
    "rust_format_check",
    "rust_clippy",
    "rust_tests",
    "rankforge_tests",
    "repository_shell_tests",
    "bundle_build",
    "verify_built_signature",
]
assert actual == expected, (actual, expected)
PY
/usr/bin/grep -Fq "VERIFIED" "$VERIFY_OUTPUT" \
  || fail "a verify did not say that it verified and deployed nothing"
if /usr/bin/grep -Fq "DEPLOY LIVE" "$VERIFY_OUTPUT"; then
  fail "a verify claimed a live deploy"
fi

: >"$PIPELINE_LOG"
(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  set -- --verify
  # shellcheck source=/dev/null
  source "$BUILDER"

  record() {
    /usr/bin/printf '%s\n' "$1" >>"$PIPELINE_LOG"
  }
  health_report() {
    :
  }
  ui_typecheck() {
    record ui_typecheck
  }
  ui_lint() {
    record ui_lint
  }
  ui_tests() {
    record ui_tests
  }
  ui_production_build() {
    record ui_production_build
  }
  rust_format_check() {
    record rust_format_check
  }
  rust_clippy() {
    record rust_clippy
    return 41
  }
  rust_tests() {
    record rust_tests
  }
  rankforge_tests() {
    record rankforge_tests
  }
  repository_shell_tests() {
    record repository_shell_tests
  }
  bundle_build() {
    record bundle_build
  }
  verify_built_signature() {
    record verify_built_signature
  }
  install_bundle() {
    record install_bundle
  }
  launch_and_verify() {
    record launch_and_verify
  }

  MODE="--verify"
  if run_build_and_run; then
    fail "verification continued after a strict Clippy failure"
  else
    status=$?
  fi
  [[ "$status" -eq 41 ]] || fail "verification did not preserve the failing status"
)

/usr/bin/python3 - "$PIPELINE_LOG" <<'PY'
import sys

with open(sys.argv[1], encoding="utf-8") as handle:
    actual = [line.rstrip("\n") for line in handle]
expected = [
    "ui_typecheck",
    "ui_lint",
    "ui_tests",
    "ui_production_build",
    "rust_format_check",
    "rust_clippy",
]
assert actual == expected, (actual, expected)
PY

# The agent wrapper and its adjacent credentialless MCP worker are installed
# as one staged unit. This exercises only throwaway source and destination
# trees; install_bundle itself is never pointed at /Applications here.
AGENT_INSTALL_ROOT="$TEST_ROOT/agent-install"
AGENT_INSTALL_REPO="$AGENT_INSTALL_ROOT/repository"
AGENT_INSTALL_HOME="$AGENT_INSTALL_ROOT/home"
/bin/mkdir -p "$AGENT_INSTALL_REPO/script" "$AGENT_INSTALL_HOME"
/usr/bin/printf '%s\n' '#!/bin/bash' 'printf "agent-v1\n"' \
  >"$AGENT_INSTALL_REPO/script/eevee-claude-agent"
/usr/bin/printf '%s\n' '#!/usr/bin/env python3' 'print("worker-v1")' \
  >"$AGENT_INSTALL_REPO/script/eevee-worker-mcp"
/bin/chmod 755 \
  "$AGENT_INSTALL_REPO/script/eevee-claude-agent" \
  "$AGENT_INSTALL_REPO/script/eevee-worker-mcp"

(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  export HOME="$AGENT_INSTALL_HOME"
  set -- --verify
  # shellcheck source=/dev/null
  source "$BUILDER"
  ROOT_DIR="$AGENT_INSTALL_REPO"

  [[ "$(declare -f install_bundle)" == *"install_agent_engine_binaries"* ]] \
    || fail "install_bundle no longer installs the complete agent engine"
  install_agent_engine_binaries

  /usr/bin/cmp \
    "$AGENT_INSTALL_REPO/script/eevee-claude-agent" \
    "$HOME/.local/bin/eevee-claude-agent"
  /usr/bin/cmp \
    "$AGENT_INSTALL_REPO/script/eevee-worker-mcp" \
    "$HOME/.local/bin/eevee-worker-mcp"
  [[ -x "$HOME/.local/bin/eevee-claude-agent" ]] \
    || fail "the installed Claude agent is not executable"
  [[ -x "$HOME/.local/bin/eevee-worker-mcp" ]] \
    || fail "the installed worker MCP is not executable"
)

/usr/bin/python3 - \
  "$AGENT_INSTALL_HOME/.local/bin/eevee-claude-agent" \
  "$AGENT_INSTALL_HOME/.local/bin/eevee-worker-mcp" <<'PY'
import os
import stat
import sys

for path in sys.argv[1:]:
    assert stat.S_IMODE(os.stat(path).st_mode) == 0o755, path
PY

# Replacing an existing pair exercises the backup-and-publish transaction,
# not only the first-install path.
/usr/bin/printf '%s\n' '#!/bin/bash' 'printf "agent-v2\n"' \
  >"$AGENT_INSTALL_REPO/script/eevee-claude-agent"
/usr/bin/printf '%s\n' '#!/usr/bin/env python3' 'print("worker-v2")' \
  >"$AGENT_INSTALL_REPO/script/eevee-worker-mcp"
/bin/chmod 755 \
  "$AGENT_INSTALL_REPO/script/eevee-claude-agent" \
  "$AGENT_INSTALL_REPO/script/eevee-worker-mcp"
(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  export HOME="$AGENT_INSTALL_HOME"
  set -- --verify
  # shellcheck source=/dev/null
  source "$BUILDER"
  ROOT_DIR="$AGENT_INSTALL_REPO"
  install_agent_engine_binaries >/dev/null
)
/usr/bin/cmp \
  "$AGENT_INSTALL_REPO/script/eevee-claude-agent" \
  "$AGENT_INSTALL_HOME/.local/bin/eevee-claude-agent"
/usr/bin/cmp \
  "$AGENT_INSTALL_REPO/script/eevee-worker-mcp" \
  "$AGENT_INSTALL_HOME/.local/bin/eevee-worker-mcp"

AGENT_DIGEST_BEFORE="$(
  /usr/bin/shasum -a 256 \
    "$AGENT_INSTALL_HOME/.local/bin/eevee-claude-agent" \
    "$AGENT_INSTALL_HOME/.local/bin/eevee-worker-mcp"
)"
/usr/bin/printf '%s\n' '#!/bin/bash' 'printf "agent-v3\n"' \
  >"$AGENT_INSTALL_REPO/script/eevee-claude-agent"
/bin/rm "$AGENT_INSTALL_REPO/script/eevee-worker-mcp"

(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  export HOME="$AGENT_INSTALL_HOME"
  set -- --verify
  # shellcheck source=/dev/null
  source "$BUILDER"
  ROOT_DIR="$AGENT_INSTALL_REPO"

  if install_agent_engine_binaries >/dev/null 2>&1; then
    fail "agent engine installation continued without the worker MCP source"
  fi
)

AGENT_DIGEST_AFTER="$(
  /usr/bin/shasum -a 256 \
    "$AGENT_INSTALL_HOME/.local/bin/eevee-claude-agent" \
    "$AGENT_INSTALL_HOME/.local/bin/eevee-worker-mcp"
)"
[[ "$AGENT_DIGEST_BEFORE" == "$AGENT_DIGEST_AFTER" ]] \
  || fail "a failed adjacent install partially replaced the agent engine"
if /usr/bin/find "$AGENT_INSTALL_HOME/.local/bin" -maxdepth 1 \
  \( -name '.*.install.*' -o -name '.*.backup.*' \) -print -quit | /usr/bin/grep -q .; then
  fail "agent engine installation left a staging or backup file"
fi

# Autonomous deployment is a separate, opt-in contract. Every command below
# runs against recorders and throwaway files; none builds, installs, launches,
# signs, or inspects the real application.
AUTONOMOUS_ROOT="$TEST_ROOT/autonomous"
AUTONOMOUS_BIN="$AUTONOMOUS_ROOT/bin"
AUTONOMOUS_RECEIPT="$AUTONOMOUS_ROOT/state/latest.json"
FAKE_GIT="$AUTONOMOUS_BIN/git"
FAKE_CODESIGN="$AUTONOMOUS_BIN/codesign"
FAKE_DATE="$AUTONOMOUS_BIN/date"
FAKE_PS="$AUTONOMOUS_BIN/ps"
EXPECTED_HEAD="0123456789abcdef0123456789abcdef01234567"
OTHER_HEAD="89abcdef0123456789abcdef0123456789abcdef"
EXPECTED_SIGNER="Apple Development: Eevee Tests (AB12CD34EF)"
EXPECTED_TEAM="AB12CD34EF"
/bin/mkdir -p "$AUTONOMOUS_BIN"

/usr/bin/printf '%s\n' \
  '#!/usr/bin/env bash' \
  'set -euo pipefail' \
  'case "$*" in' \
  '  *"rev-parse --verify HEAD^{commit}"*) printf "%s\\n" "$EEVEE_FAKE_GIT_HEAD" ;;' \
  '  *"status --porcelain=v1 --untracked-files=all"*) printf "%s" "${EEVEE_FAKE_GIT_STATUS:-}" ;;' \
  '  *) printf "unexpected fake git arguments: %s\\n" "$*" >&2; exit 90 ;;' \
  'esac' \
  >"$FAKE_GIT"
/bin/chmod 700 "$FAKE_GIT"

/usr/bin/printf '%s\n' \
  '#!/usr/bin/env bash' \
  'set -euo pipefail' \
  'if [[ "$1" == "--verify" ]]; then exit 0; fi' \
  'if [[ "$*" == *"--entitlements"* ]]; then' \
  '  for ((i = 1; i <= $#; i++)); do' \
  '    if [[ "${!i}" == "--entitlements" ]]; then' \
  '      j=$((i + 1)); out="${!j}"' \
  '      printf "%s\\n" "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>com.apple.security.automation.apple-events</key><true/><key>com.apple.security.device.audio-input</key><true/><key>com.apple.security.device.camera</key><true/><key>com.apple.security.device.microphone</key><true/><key>com.apple.security.personal-information.calendars</key><true/><key>com.apple.security.personal-information.speech-recognition</key><true/></dict></plist>" >"$out"' \
  '      exit 0' \
  '    fi' \
  '  done' \
  'fi' \
  'printf "Executable=%s\\n" "${*: -1}" >&2' \
  'if [[ "${EEVEE_FAKE_SIGNATURE_KIND:-signed}" == "adhoc" ]]; then printf "Signature=adhoc\\n" >&2; fi' \
  'printf "Authority=%s\\n" "$EEVEE_FAKE_SIGNER" >&2' \
  'printf "TeamIdentifier=%s\\n" "$EEVEE_FAKE_TEAM" >&2' \
  >"$FAKE_CODESIGN"
/bin/chmod 700 "$FAKE_CODESIGN"

/usr/bin/printf '%s\n' \
  '#!/usr/bin/env bash' \
  'set -euo pipefail' \
  'printf "%s\\n" "2026-08-06T18:30:00Z"' \
  >"$FAKE_DATE"
/bin/chmod 700 "$FAKE_DATE"

/usr/bin/printf '%s\n' \
  '#!/usr/bin/env bash' \
  'set -euo pipefail' \
  '[[ "$1" == "-p" && "$2" == "4242" && "$3" == "-o" && "$4" == "comm=" ]]' \
  'printf "%s\n" "$EEVEE_FAKE_PROCESS_COMMAND"' \
  >"$FAKE_PS"
/bin/chmod 700 "$FAKE_PS"

# A matching full object ID and empty porcelain status are accepted. A moved
# HEAD and any dirty entry are rejected before a build function could run.
(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  export EEVEE_AUTONOMOUS_DEPLOY=1
  export EEVEE_EXPECTED_GIT_HEAD="$EXPECTED_HEAD"
  export EEVEE_EXPECTED_SIGNER="$EXPECTED_SIGNER"
  export EEVEE_EXPECTED_TEAM_IDENTIFIER="$EXPECTED_TEAM"
  export EEVEE_DEPLOYMENT_RECEIPT_PATH="$AUTONOMOUS_RECEIPT"
  export EEVEE_FAKE_GIT_HEAD="$EXPECTED_HEAD"
  export EEVEE_FAKE_GIT_STATUS=""
  set -- --verify
  # shellcheck source=/dev/null
  source "$BUILDER"
  GIT_BIN="$FAKE_GIT"
  validate_autonomous_configuration
  revalidate_autonomous_source
  [[ "$DEPLOYMENT_OBSERVED_HEAD" == "$EXPECTED_HEAD" ]]
  [[ "$DEPLOYMENT_SOURCE_CLEAN" -eq 1 ]]

  EEVEE_FAKE_GIT_HEAD="$OTHER_HEAD"
  if revalidate_autonomous_source >/dev/null 2>&1; then
    fail "autonomous source validation accepted a moved HEAD"
  fi

  EEVEE_FAKE_GIT_HEAD="$EXPECTED_HEAD"
  EEVEE_FAKE_GIT_STATUS=$' M apps/desktop/src/lib.rs\n'
  if revalidate_autonomous_source >/dev/null 2>&1; then
    fail "autonomous source validation accepted a dirty tree"
  fi
)

# Missing signer/team pins, shorthand object IDs, and interactive modes are
# invalid autonomous inputs. Manual mode remains valid with none of them.
(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  set -- --verify
  # shellcheck source=/dev/null
  source "$BUILDER"
  validate_autonomous_configuration

  AUTONOMOUS_DEPLOY=1
  EXPECTED_GIT_HEAD="deadbeef"
  EXPECTED_SIGNER=""
  EXPECTED_TEAM_IDENTIFIER=""
  if validate_autonomous_configuration >/dev/null 2>&1; then
    fail "autonomous configuration accepted shorthand or missing identity pins"
  fi

  EXPECTED_GIT_HEAD="$EXPECTED_HEAD"
  EXPECTED_SIGNER="$EXPECTED_SIGNER"
  EXPECTED_TEAM_IDENTIFIER="$EXPECTED_TEAM"
  MODE="--logs"
  if validate_autonomous_configuration >/dev/null 2>&1; then
    fail "autonomous configuration accepted an unbounded log-stream mode"
  fi
)

# The stable identity gate accepts the exact leaf authority/team pair and
# rejects both ad-hoc signatures and signer drift.
(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  export EEVEE_AUTONOMOUS_DEPLOY=1
  export EEVEE_EXPECTED_GIT_HEAD="$EXPECTED_HEAD"
  export EEVEE_EXPECTED_SIGNER="$EXPECTED_SIGNER"
  export EEVEE_EXPECTED_TEAM_IDENTIFIER="$EXPECTED_TEAM"
  export EEVEE_DEPLOYMENT_RECEIPT_PATH="$AUTONOMOUS_RECEIPT"
  export EEVEE_FAKE_SIGNER="$EXPECTED_SIGNER"
  export EEVEE_FAKE_TEAM="$EXPECTED_TEAM"
  export EEVEE_FAKE_SIGNATURE_KIND="signed"
  set -- --verify
  # shellcheck source=/dev/null
  source "$BUILDER"
  CODESIGN_BIN="$FAKE_CODESIGN"
  read_signature_metadata "$AUTONOMOUS_ROOT/Fake.app"
  [[ "$DEPLOYMENT_SIGNER" == "$EXPECTED_SIGNER" ]]
  [[ "$DEPLOYMENT_TEAM_IDENTIFIER" == "$EXPECTED_TEAM" ]]

  EEVEE_FAKE_SIGNATURE_KIND="adhoc"
  if read_signature_metadata "$AUTONOMOUS_ROOT/Fake.app" >/dev/null 2>&1; then
    fail "the autonomous signer gate accepted an ad-hoc signature"
  fi
  EEVEE_FAKE_SIGNATURE_KIND="signed"
  EEVEE_FAKE_TEAM="ZZ99YY88XX"
  if read_signature_metadata "$AUTONOMOUS_ROOT/Fake.app" >/dev/null 2>&1; then
    fail "the autonomous signer gate accepted a different team"
  fi
)

# A coordinator that waited for the deployment lock must recheck the fixed
# receipt after acquiring it. Exact fake artifact/signature/process evidence
# produces a no-op; stale or changed evidence cannot suppress a new attempt.
NOOP_ROOT="$AUTONOMOUS_ROOT/noop"
NOOP_BUNDLE="$NOOP_ROOT/E.E.V.E.E.app"
NOOP_BINARY="$NOOP_BUNDLE/Contents/MacOS/eevee-desktop"
NOOP_RECEIPT="$NOOP_ROOT/state/latest.json"
/bin/mkdir -p "$(/usr/bin/dirname "$NOOP_BINARY")"
/usr/bin/printf '%s\n' 'fake signed executable' >"$NOOP_BINARY"
/bin/chmod 700 "$NOOP_BINARY"
(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  export EEVEE_AUTONOMOUS_DEPLOY=1
  export EEVEE_EXPECTED_GIT_HEAD="$EXPECTED_HEAD"
  export EEVEE_EXPECTED_SIGNER="$EXPECTED_SIGNER"
  export EEVEE_EXPECTED_TEAM_IDENTIFIER="$EXPECTED_TEAM"
  export EEVEE_DEPLOYMENT_RECEIPT_PATH="$NOOP_RECEIPT"
  export EEVEE_FAKE_SIGNER="$EXPECTED_SIGNER"
  export EEVEE_FAKE_TEAM="$EXPECTED_TEAM"
  export EEVEE_FAKE_SIGNATURE_KIND="signed"
  export EEVEE_FAKE_PROCESS_COMMAND="$NOOP_BINARY"
  set -- run
  # shellcheck source=/dev/null
  source "$BUILDER"
  CODESIGN_BIN="$FAKE_CODESIGN"
  DATE_BIN="$FAKE_DATE"
  PS_BIN="$FAKE_PS"
  INSTALLED_BUNDLE="$NOOP_BUNDLE"
  APP_BINARY="$NOOP_BINARY"
  DEPLOYMENT_STARTED_AT="2026-08-06T18:00:00Z"
  DEPLOYMENT_OBSERVED_HEAD="$EXPECTED_HEAD"
  DEPLOYMENT_SOURCE_CLEAN=1
  DEPLOYMENT_BINARY_SHA256="$(file_sha256 "$APP_BINARY")"
  DEPLOYMENT_SIGNER="$EXPECTED_SIGNER"
  DEPLOYMENT_TEAM_IDENTIFIER="$EXPECTED_TEAM"
  DEPLOYMENT_LAUNCH_PID="4242"
  DEPLOYMENT_LAUNCH_EXECUTABLE="$APP_BINARY"
  DEPLOYMENT_LAUNCH_VERIFIED_AT="2026-08-06T18:29:59Z"
  write_deployment_receipt deployed "Fake exact deployment completed."

  exact_deployment_receipt_already_verified
  EXPECTED_GIT_HEAD="$OTHER_HEAD"
  if exact_deployment_receipt_already_verified >/dev/null 2>&1; then
    fail "an exact-receipt no-op accepted a stale Git head"
  fi
  EXPECTED_GIT_HEAD="$EXPECTED_HEAD"
  EEVEE_FAKE_PROCESS_COMMAND="$NOOP_ROOT/not-the-installed-binary"
  export EEVEE_FAKE_PROCESS_COMMAND
  if exact_deployment_receipt_already_verified >/dev/null 2>&1; then
    fail "an exact-receipt no-op accepted a different running executable"
  fi
  EEVEE_FAKE_PROCESS_COMMAND="$NOOP_BINARY"
  export EEVEE_FAKE_PROCESS_COMMAND

  RECEIPT_DIGEST_BEFORE="$(/usr/bin/shasum -a 256 "$NOOP_RECEIPT" | /usr/bin/awk '{print $1}')"
  health_report() { return 97; }
  revalidate_autonomous_source() { return 98; }
  run_build_and_run
  [[ "$DEPLOYMENT_ALREADY_VERIFIED" -eq 1 ]] \
    || fail "the exact under-lock receipt recheck did not mark the deployment verified"
  RECEIPT_DIGEST_AFTER="$(/usr/bin/shasum -a 256 "$NOOP_RECEIPT" | /usr/bin/awk '{print $1}')"
  [[ "$RECEIPT_DIGEST_BEFORE" == "$RECEIPT_DIGEST_AFTER" ]] \
    || fail "the duplicate-deployment no-op rewrote the verified receipt"
)

# A final receipt is assembled from fake source/signing/launch observations.
# The writer must leave one bounded 0600 JSON file in a 0700 directory, and a
# rejected oversized update must preserve that already-valid receipt.
(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  export EEVEE_AUTONOMOUS_DEPLOY=1
  export EEVEE_EXPECTED_GIT_HEAD="$EXPECTED_HEAD"
  export EEVEE_EXPECTED_SIGNER="$EXPECTED_SIGNER"
  export EEVEE_EXPECTED_TEAM_IDENTIFIER="$EXPECTED_TEAM"
  export EEVEE_DEPLOYMENT_RECEIPT_PATH="$AUTONOMOUS_RECEIPT"
  set -- --verify
  # shellcheck source=/dev/null
  source "$BUILDER"
  DATE_BIN="$FAKE_DATE"
  DEPLOYMENT_STARTED_AT="2026-08-06T18:00:00Z"
  DEPLOYMENT_OBSERVED_HEAD="$EXPECTED_HEAD"
  DEPLOYMENT_SOURCE_CLEAN=1
  DEPLOYMENT_BINARY_SHA256="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  DEPLOYMENT_SIGNER="$EXPECTED_SIGNER"
  DEPLOYMENT_TEAM_IDENTIFIER="$EXPECTED_TEAM"
  DEPLOYMENT_LAUNCH_PID="4242"
  DEPLOYMENT_LAUNCH_EXECUTABLE="$APP_BINARY"
  DEPLOYMENT_LAUNCH_VERIFIED_AT="2026-08-06T18:29:59Z"
  write_deployment_receipt deployed "Fake-only contract verification completed."

  RECEIPT_DIGEST_BEFORE="$(/usr/bin/shasum -a 256 "$AUTONOMOUS_RECEIPT" | /usr/bin/awk '{print $1}')"
  OVERSIZED_DETAIL="$(/usr/bin/python3 -c 'print("x" * 513)')"
  if write_deployment_receipt deployed "$OVERSIZED_DETAIL" >/dev/null 2>&1; then
    fail "the receipt writer accepted a detail beyond its bound"
  fi
  RECEIPT_DIGEST_AFTER="$(/usr/bin/shasum -a 256 "$AUTONOMOUS_RECEIPT" | /usr/bin/awk '{print $1}')"
  [[ "$RECEIPT_DIGEST_BEFORE" == "$RECEIPT_DIGEST_AFTER" ]] \
    || fail "a rejected receipt update damaged the prior atomic receipt"

  /bin/mkdir -p "$AUTONOMOUS_ROOT/symlink-target"
  /bin/ln -s "$AUTONOMOUS_ROOT/symlink-target" "$AUTONOMOUS_ROOT/linked-state"
  DEPLOYMENT_RECEIPT_PATH="$AUTONOMOUS_ROOT/linked-state/latest.json"
  if write_deployment_receipt deployed "Symlink traversal must fail." >/dev/null 2>&1; then
    fail "the receipt writer followed a symlinked state directory"
  fi
  [[ ! -e "$AUTONOMOUS_ROOT/symlink-target/latest.json" ]] \
    || fail "the rejected symlink path wrote outside the private receipt directory"
)

/usr/bin/python3 - "$AUTONOMOUS_RECEIPT" "$EXPECTED_HEAD" "$EXPECTED_SIGNER" "$EXPECTED_TEAM" <<'PY'
import json
import os
import stat
import sys

path, expected_head, expected_signer, expected_team = sys.argv[1:]
with open(path, encoding="utf-8") as handle:
    receipt = json.load(handle)

assert os.path.getsize(path) <= 8192
assert stat.S_IMODE(os.stat(path).st_mode) == 0o600
assert stat.S_IMODE(os.stat(os.path.dirname(path)).st_mode) == 0o700
assert receipt == {
    "schema_version": 1,
    "status": "deployed",
    "started_at": "2026-08-06T18:00:00Z",
    "updated_at": "2026-08-06T18:30:00Z",
    "completed_at": "2026-08-06T18:30:00Z",
    "expected_git_head": expected_head,
    "observed_git_head": expected_head,
    "source_tree_clean": True,
    "installed_executable": "/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop",
    "installed_executable_sha256": "a" * 64,
    "signature": {
        "signer": expected_signer,
        "team_identifier": expected_team,
    },
    "launch_proof": {
        "verified": True,
        "pid": 4242,
        "executable": "/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop",
        "verified_at": "2026-08-06T18:29:59Z",
    },
    "detail": "Fake-only contract verification completed.",
}
assert not [name for name in os.listdir(os.path.dirname(path)) if name.startswith(".latest.json.")]
PY

# The install-and-rollback seam, exercised end to end against a throwaway
# install root, home, and repository. It had never been covered: every earlier
# pipeline case stubs install_bundle away, so the 2026-08-06 incident — a
# bookkeeping failure after a verified launch silently restoring the previous
# bundle — could not have been caught here.
#
# stop_running_app is stubbed in every case below on purpose: no contract test
# may ever be one typo away from pkilling the owner's running Eevee.
DEPLOY_ROOT="$TEST_ROOT/deploy"
FAKE_LAUNCHCTL="$TEST_ROOT/launchctl"
/usr/bin/printf '%s\n' \
  '#!/usr/bin/env bash' \
  'set -euo pipefail' \
  '/usr/bin/printf "%s\\n" "$*" >>"$EEVEE_FAKE_LAUNCHCTL_LOG"' \
  'if [[ "$1" == "print" && "${EEVEE_FAKE_SCHEDULER_LOADED:-0}" != "1" ]]; then exit 1; fi' \
  'exit 0' \
  >"$FAKE_LAUNCHCTL"
/bin/chmod 700 "$FAKE_LAUNCHCTL"

prepare_deploy_case() {
  local case_root="$DEPLOY_ROOT/$1"
  local built_bundle="$case_root/repository/target/release/bundle/macos/E.E.V.E.E.app"
  local scheduler_dir="$case_root/home/Library/Application Support/com.eevee.desktop/bin"
  local scheduler_plist="$case_root/home/Library/LaunchAgents/com.eevee.scheduler.plist"

  /bin/mkdir -p \
    "$case_root/Applications/E.E.V.E.E.app/Contents/MacOS" \
    "$built_bundle/Contents/MacOS" \
    "$case_root/repository/script" \
    "$case_root/home/.local/bin" \
    "$case_root/home/Library/LaunchAgents" \
    "$scheduler_dir"

  /usr/bin/printf '%s\n' 'previous-application' \
    >"$case_root/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop"
  /usr/bin/printf '%s\n' 'new-application' \
    >"$built_bundle/Contents/MacOS/eevee-desktop"
  /bin/chmod 755 \
    "$case_root/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop" \
    "$built_bundle/Contents/MacOS/eevee-desktop"

  /usr/bin/printf '%s\n' '#!/bin/bash' 'printf "agent-v1\n"' \
    >"$case_root/home/.local/bin/eevee-claude-agent"
  /usr/bin/printf '%s\n' '#!/usr/bin/env python3' 'print("worker-v1")' \
    >"$case_root/home/.local/bin/eevee-worker-mcp"
  /usr/bin/printf '%s\n' '#!/bin/bash' 'printf "agent-v2\n"' \
    >"$case_root/repository/script/eevee-claude-agent"
  /usr/bin/printf '%s\n' '#!/usr/bin/env python3' 'print("worker-v2")' \
    >"$case_root/repository/script/eevee-worker-mcp"
  /bin/chmod 755 \
    "$case_root/home/.local/bin/eevee-claude-agent" \
    "$case_root/home/.local/bin/eevee-worker-mcp" \
    "$case_root/repository/script/eevee-claude-agent" \
    "$case_root/repository/script/eevee-worker-mcp"

  # The built scheduler records the arguments it is run with, so a test can
  # prove the new bytes were preflighted before they were published.
  /usr/bin/printf '%s\n' '#!/bin/bash' 'printf "scheduler-v1\n"' \
    >"$scheduler_dir/eevee-scheduler"
  /usr/bin/printf '%s\n' \
    '#!/bin/bash' \
    "/usr/bin/printf 'scheduler-v2 %s\\n' \"\$*\" >>'$case_root/scheduler-preflight.log'" \
    >"$case_root/repository/target/release/eevee-scheduler"
  /bin/chmod 700 "$scheduler_dir/eevee-scheduler"
  /bin/chmod 755 "$case_root/repository/target/release/eevee-scheduler"

  # This is the installed scheduler's real LaunchAgent shape.  The deploy
  # contract must prove a binary replacement re-bootstraps it, not merely
  # kickstarts the stale launchd registration.
  /usr/bin/python3 - "$scheduler_plist" "$scheduler_dir/eevee-scheduler" <<'PY'
import plistlib
import sys

path, binary = sys.argv[1:]
with open(path, "wb") as handle:
    plistlib.dump(
        {
            "Label": "com.eevee.scheduler",
            "ProgramArguments": [binary, "--scheduler-tick"],
            "RunAtLoad": True,
        },
        handle,
    )
PY
  /bin/chmod 600 "$scheduler_plist"
}

# Called inside the sourced subshell: it points every path the deploy touches
# at the throwaway root and replaces the neighbours that have their own suites.
configure_deploy_case() {
  local case_root="$1"

  ROOT_DIR="$case_root/repository"
  INSTALL_ROOT="$case_root/Applications"
  INSTALLED_BUNDLE="$INSTALL_ROOT/$APP_NAME.app"
  APP_BINARY="$INSTALLED_BUNDLE/Contents/MacOS/$PROCESS_NAME"
  BUILT_BUNDLE="$ROOT_DIR/target/release/bundle/macos/$APP_NAME.app"
  BUILT_BINARY="$BUILT_BUNDLE/Contents/MacOS/$PROCESS_NAME"
  CODESIGN_BIN="$FAKE_CODESIGN"
  LAUNCHCTL="$FAKE_LAUNCHCTL"
  PIPELINE_LOG="$case_root/pipeline.log"
  MODE="run"

  record() {
    /usr/bin/printf '%s\n' "$1" >>"$PIPELINE_LOG"
  }
  stop_running_app() {
    record stop_running_app
  }
  install_imessage_launchagent() {
    record install_imessage_launchagent
  }
  reload_binary_launchagents() {
    record reload_binary_launchagents
  }
  ui_typecheck() {
    record ui_typecheck
  }
  ui_lint() {
    record ui_lint
  }
  ui_verification() {
    record ui_verification
  }
  repository_verification() {
    record repository_verification
  }
  bundle_build() {
    record bundle_build
  }
}

prepare_deploy_case bookkeeping-failure
BOOKKEEPING_CASE="$DEPLOY_ROOT/bookkeeping-failure"
BOOKKEEPING_STATUS=0
if (
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  export HOME="$BOOKKEEPING_CASE/home"
  export EEVEE_FAKE_LAUNCHCTL_LOG="$BOOKKEEPING_CASE/launchctl.log"
  export EEVEE_FAKE_SCHEDULER_LOADED=1
  set -- run
  # shellcheck source=/dev/null
  source "$BUILDER"

  configure_deploy_case "$BOOKKEEPING_CASE"

  # The recorded incident, reproduced: install and launch both succeed and the
  # health report cannot be written afterwards.
  health_report() {
    case "$1" in
      complete)
        return 7
        ;;
      pass)
        case "$*" in
          *"--stage launch"*)
            return 7
            ;;
        esac
        ;;
    esac
    return 0
  }
  launch_and_verify() {
    record launch_and_verify
  }

  run_build_and_run
) >"$BOOKKEEPING_CASE/stdout.log" 2>"$BOOKKEEPING_CASE/stderr.log"; then
  BOOKKEEPING_STATUS=0
else
  BOOKKEEPING_STATUS=$?
fi

[[ "$BOOKKEEPING_STATUS" -eq 0 ]] \
  || fail "bookkeeping that failed after a verified launch failed the whole run"
if /usr/bin/grep -Fq "DEPLOY ROLLED BACK" "$BOOKKEEPING_CASE/stderr.log"; then
  fail "bookkeeping that failed after a verified launch rolled a good deploy back"
fi
/usr/bin/grep -Fq \
  "WARNING: the deploy stands, but the project health report could not be completed" \
  "$BOOKKEEPING_CASE/stderr.log" \
  || fail "the post-launch health report failure was not reported loudly"
/usr/bin/grep -Fq \
  "WARNING: the deploy stands, but the launch stage could not be recorded" \
  "$BOOKKEEPING_CASE/stderr.log" \
  || fail "the unrecorded launch stage was not reported loudly"
/usr/bin/grep -Fq "DEPLOY LIVE (BOOKKEEPING DEGRADED)" "$BOOKKEEPING_CASE/stdout.log" \
  || fail "the run did not end with a live-deploy line naming the degraded bookkeeping"
/usr/bin/grep -Fq new-application \
  "$BOOKKEEPING_CASE/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop" \
  || fail "the new bundle did not survive a post-launch bookkeeping failure"
/usr/bin/grep -Fq agent-v2 "$BOOKKEEPING_CASE/home/.local/bin/eevee-claude-agent" \
  || fail "the new agent wrapper did not survive a post-launch bookkeeping failure"
/usr/bin/grep -Fq worker-v2 "$BOOKKEEPING_CASE/home/.local/bin/eevee-worker-mcp" \
  || fail "the new worker MCP did not survive a post-launch bookkeeping failure"

# A deploy that leaves the headless scheduler at the replaced build is the
# 2026-08-05 silent-heartbeat failure with extra steps.
SCHEDULER_INSTALLED="$BOOKKEEPING_CASE/home/Library/Application Support/com.eevee.desktop/bin/eevee-scheduler"
/usr/bin/grep -Fq scheduler-v2 "$SCHEDULER_INSTALLED" \
  || fail "the install left the headless scheduler at the replaced build"
/usr/bin/grep -Fq -- '--scheduler-tick --preflight' \
  "$BOOKKEEPING_CASE/scheduler-preflight.log" \
  || fail "the refreshed scheduler was published without its preflight"
/usr/bin/python3 - "$BOOKKEEPING_CASE/launchctl.log" "$(/usr/bin/id -u)" \
  "$BOOKKEEPING_CASE/home/Library/LaunchAgents/com.eevee.scheduler.plist" <<'PY'
import sys

path, uid, plist = sys.argv[1:]
with open(path, encoding="utf-8") as handle:
    actual = [line.rstrip("\n") for line in handle]
expected = [
    f"print-disabled gui/{uid}",
    f"bootout gui/{uid}/com.eevee.scheduler",
    f"bootstrap gui/{uid} {plist}",
    f"kickstart gui/{uid}/com.eevee.scheduler",
]
assert actual == expected, (actual, expected)
PY
[[ -f "$BOOKKEEPING_CASE/home/Library/Application Support/com.eevee.desktop/deploy-install.lock" ]] \
  || fail "the install ran without taking the deploy lock"

# Nothing may read as settled before the run is terminal: the incident log
# said "Installed binary SHA-256: ..." and "running as PID ..." and then the
# old bundle came back.
if /usr/bin/grep -q '^Installed binary SHA-256' "$BOOKKEEPING_CASE/stdout.log"; then
  fail "the installed-binary line still reads as a settled success"
fi
/usr/bin/grep -Fq "provisional: the installed binary is SHA-256" \
  "$BOOKKEEPING_CASE/stdout.log" \
  || fail "the installed-binary line is no longer marked provisional"

prepare_deploy_case launch-failure
ROLLBACK_CASE="$DEPLOY_ROOT/launch-failure"
if (
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  export HOME="$ROLLBACK_CASE/home"
  export EEVEE_FAKE_LAUNCHCTL_LOG="$ROLLBACK_CASE/launchctl.log"
  export EEVEE_FAKE_SCHEDULER_LOADED=1
  set -- run
  # shellcheck source=/dev/null
  source "$BUILDER"

  configure_deploy_case "$ROLLBACK_CASE"

  health_report() {
    :
  }
  launch_and_verify() {
    record launch_and_verify
    return 9
  }

  run_build_and_run
) >"$ROLLBACK_CASE/stdout.log" 2>"$ROLLBACK_CASE/stderr.log"; then
  fail "an installed build that never launched reported success"
else
  ROLLBACK_STATUS=$?
fi

[[ "$ROLLBACK_STATUS" -eq 9 ]] \
  || fail "the rollback did not preserve the failing launch status"
/usr/bin/grep -Fq "DEPLOY ROLLED BACK — the previously installed build is live" \
  "$ROLLBACK_CASE/stderr.log" \
  || fail "the rollback did not say that the previous build is what is live"
if /usr/bin/grep -Fq "DEPLOY LIVE" "$ROLLBACK_CASE/stdout.log"; then
  fail "a rolled-back deploy printed a live-deploy line"
fi
/usr/bin/grep -Fq previous-application \
  "$ROLLBACK_CASE/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop" \
  || fail "the rollback did not put the previous bundle back"
/usr/bin/grep -Fq agent-v1 "$ROLLBACK_CASE/home/.local/bin/eevee-claude-agent" \
  || fail "the rollback left the agent wrapper at the reverted-away build"
/usr/bin/grep -Fq worker-v1 "$ROLLBACK_CASE/home/.local/bin/eevee-worker-mcp" \
  || fail "the rollback left the worker MCP at the reverted-away build"
/usr/bin/grep -Fq scheduler-v1 \
  "$ROLLBACK_CASE/home/Library/Application Support/com.eevee.desktop/bin/eevee-scheduler" \
  || fail "the rollback left the headless scheduler at the reverted-away build"
/usr/bin/python3 - "$ROLLBACK_CASE/launchctl.log" "$(/usr/bin/id -u)" \
  "$ROLLBACK_CASE/home/Library/LaunchAgents/com.eevee.scheduler.plist" <<'PY'
import sys

path, uid, plist = sys.argv[1:]
with open(path, encoding="utf-8") as handle:
    actual = [line.rstrip("\n") for line in handle]
expected_cycle = [
    f"print-disabled gui/{uid}",
    f"bootout gui/{uid}/com.eevee.scheduler",
    f"bootstrap gui/{uid} {plist}",
    f"kickstart gui/{uid}/com.eevee.scheduler",
]
assert actual == expected_cycle * 2, (actual, expected_cycle * 2)
PY
ROLLBACK_RELOADS="$(/usr/bin/grep -c '^reload_binary_launchagents$' "$ROLLBACK_CASE/pipeline.log" || true)"
[[ "$ROLLBACK_RELOADS" -eq 2 ]] \
  || fail "the rollback did not re-bootstrap the LaunchAgents against the restored bundle"

# The deploy lock is held by the kernel, so a second worktree cannot interleave
# its own /Applications swap, and a lock nobody released stops the wait rather
# than blocking until morning.
LOCK_CASE="$DEPLOY_ROOT/lock"
LOCK_FILE="$LOCK_CASE/deploy-install.lock"
LOCK_READY="$LOCK_CASE/holder-ready"
/bin/mkdir -p "$LOCK_CASE"
/bin/bash -c '
  exec 9>>"$1"
  /usr/bin/python3 -c "import fcntl; fcntl.flock(9, fcntl.LOCK_EX)"
  : >"$2"
  exec /bin/sleep 30
' _ "$LOCK_FILE" "$LOCK_READY" &
LOCK_HOLDER_PID=$!
for _ in $(/usr/bin/seq 1 100); do
  [[ -f "$LOCK_READY" ]] && break
  /bin/sleep 0.1
done
[[ -f "$LOCK_READY" ]] || fail "the competing lock holder never took the lock"

if (
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  set -- run
  # shellcheck source=/dev/null
  source "$BUILDER"
  INSTALL_LOCK_PATH="$LOCK_FILE"
  INSTALL_LOCK_WAIT_SECONDS=1
  acquire_install_lock
) 2>"$LOCK_CASE/stderr.log"; then
  fail "a second deploy took the install lock while another held it"
fi
/usr/bin/grep -Fq "another deploy holds $LOCK_FILE" "$LOCK_CASE/stderr.log" \
  || fail "the refused install lock did not name the lock it waited on"

/bin/kill "$LOCK_HOLDER_PID" 2>/dev/null || true
wait "$LOCK_HOLDER_PID" 2>/dev/null || true
LOCK_HOLDER_PID=""
(
  export EEVEE_BUILD_AND_RUN_LIB_ONLY=1
  set -- run
  # shellcheck source=/dev/null
  source "$BUILDER"
  INSTALL_LOCK_PATH="$LOCK_FILE"
  INSTALL_LOCK_WAIT_SECONDS=5
  acquire_install_lock || fail "a released deploy lock stayed held after its holder died"
  release_install_lock
)

echo "Eevee build-and-run contract tests passed"
