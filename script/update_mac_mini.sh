#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPOSITORY="connorrivera1/eevee"
REQUESTED_REF="${1:-origin/main}"

fail() {
  printf 'ERROR: %s\n' "$*" >&2
  exit 1
}

[[ "$(uname -s)" == "Darwin" && "$(uname -m)" == "arm64" ]] || fail "Apple Silicon macOS required"
[[ -z "$(git -C "$ROOT_DIR" status --porcelain)" ]] || fail "refusing to update a dirty checkout"
remote_url="$(git -C "$ROOT_DIR" remote get-url origin)"
case "$remote_url" in
  "https://github.com/$REPOSITORY.git"|"git@github.com:$REPOSITORY.git") ;;
  *) fail "origin must be $REPOSITORY, observed $remote_url" ;;
esac

git -C "$ROOT_DIR" fetch --prune origin '+refs/heads/*:refs/remotes/origin/*' '+refs/tags/*:refs/tags/*'
target="$(git -C "$ROOT_DIR" rev-parse --verify "$REQUESTED_REF^{commit}")"
[[ "$target" =~ ^[0-9a-f]{40}$ ]] || fail "could not resolve a full deployment commit"

stage="$(mktemp -d "${TMPDIR:-/tmp}/eevee-update.XXXXXX")"
cleanup() {
  git -C "$ROOT_DIR" worktree remove --force "$stage" >/dev/null 2>&1 || true
}
trap cleanup EXIT

git -C "$ROOT_DIR" worktree add --detach "$stage" "$target"
bash "$stage/script/build_and_run.sh"

current_branch="$(git -C "$ROOT_DIR" branch --show-current)"
if [[ "$current_branch" == "main" && "$REQUESTED_REF" == "origin/main" ]]; then
  git -C "$ROOT_DIR" merge --ff-only "$target"
fi

printf 'Installed and verified EEVEE commit %s\n' "$target"
