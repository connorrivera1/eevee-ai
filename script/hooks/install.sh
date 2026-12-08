#!/usr/bin/env bash
# Install the repo's git hooks. `.git/hooks` is not versioned, so this has to be
# run once per clone and per worktree.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
hooks="$(git -C "$root" rev-parse --git-path hooks)"
install -m 0755 "$root/script/hooks/pre-commit" "$hooks/pre-commit"
echo "installed $hooks/pre-commit"
