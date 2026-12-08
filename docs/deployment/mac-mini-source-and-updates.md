# Mac mini source and update contract

Canonical source is the private repository `connorrivera1/eevee`. The former
`projectKAIRA/Friday` remote and its oversized history are not part of the new
repository.

The repository includes the verbatim owner specification at
`docs/architecture/EEVEE_MASTER_WORK_DIRECTIVE.md` and the current evidence
mapping at `docs/architecture/master-work-directive-gap-analysis-2026-08-16.md`.

## First install

1. Install Xcode Command Line Tools and Homebrew.
2. Install `git`, `gh`, `rust`, `node`, `uv`, and `python@3.14` with Homebrew.
3. Authenticate `gh` for the private repository.
4. Clone `https://github.com/connorrivera1/eevee.git`.
5. Run `bash script/bootstrap_mac_mini.sh`.
6. If the signing identity is absent, run the explicitly owner-approved
   `bash script/create-signing-identity.sh`, then rerun bootstrap.

The bootstrap downloads the promoted adapter from a private GitHub release,
verifies every digest, downloads the exact foundation revision, starts the
local Presence service, validates its identity, installs the exact locked UI
dependencies, and only then builds/tests and installs the desktop app.

## Normal updates

Coding on the MacBook does not directly modify the mini. Changes are committed
and pushed to `main`; the mini installs them only when
`bash script/update_mac_mini.sh` is run. The updater fetches the requested
commit into an isolated worktree, runs the full build/test/install transaction,
and fast-forwards the mini checkout only after the installed app passes.

This creates one production boundary:

`MacBook edit -> local tests -> Git commit -> GitHub main -> mini update -> independent install verification`

An ordinary failed update leaves the previously installed application intact.
Runtime databases, Obsidian state, credentials, model caches, and RankForge
operational state remain outside Git and are not overwritten by source updates.

Outside Git does not mean omitted from the Mac mini handoff. Before the mini
becomes authoritative, transfer the complete private state with
`script/transfer_complete_state_to_mac_mini.sh`. That verified device-to-device
path includes the full Obsidian vault, EEVEE runtime state, brain/training
workspace, and Codex/ChatGPT continuity. See
[`mac-mini-complete-state-migration.md`](mac-mini-complete-state-migration.md).
