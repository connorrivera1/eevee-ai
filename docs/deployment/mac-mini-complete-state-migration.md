# Mac mini complete state migration

Cloning the EEVEE source repository does **not** recreate Connor's persistent
EEVEE state. A complete handoff has two separate transports:

1. private GitHub carries versioned EEVEE source, tests, documentation, and the
   promoted model manifest;
2. direct encrypted SSH transfer carries private and mutable continuity state.

The direct transfer includes the complete Obsidian vault, the EEVEE runtime
database and operational state, the full brain/training workspace, Codex
sessions and memories, ChatGPT conversation/project cache, attachments, and
scheduler state. This preserves the master-directive conversation and its
actual stopping point as well as EEVEE's durable project context.

The only deliberate exclusions are `~/.codex/auth.json`, the Codex
`installation_id`, macOS Keychain contents, and stale process lock/socket/PID
files. Those are machine-scoped credentials or ephemeral process identity, not
project knowledge. Connor must sign in on the Mac mini and recreate
Keychain-backed provider credentials.

## One-time transfer

On the Mac mini, enable **System Settings → General → Sharing → Remote Login**
for Connor's account.

Then quit ChatGPT/Codex and EEVEE on the MacBook, stop any active EEVEE training
jobs, and run this from Terminal on the MacBook:

```bash
cd "$HOME/EEVEE"
bash script/transfer_complete_state_to_mac_mini.sh connorrivera@Connors-Mac-mini.local
```

The script:

- inventories every required source;
- refuses an inconsistent live snapshot;
- checks available space on the mini;
- transfers resumably without deleting destination data;
- preserves replaced destination files under `~/.eevee-migration/backups/`;
- reruns `rsync` in verification mode for every tree;
- writes `~/.eevee-migration/latest-complete-state-transfer.txt` on the mini.

The current MacBook inventory is large because `~/E.E.V.E.E-brain` contains the
full training history. Expect roughly 90 GB plus safety headroom. The script
streams directly to the mini so it does not require a second 90 GB archive on
the MacBook.

## Source repositories

After private state is present, clone or update source separately:

```bash
git clone https://github.com/connorrivera1/eevee.git "$HOME/EEVEE"
git clone https://github.com/connorrivera1/MyMeridian.git "$HOME/MyMeridian"
```

MyMeridian remains its own repository. Register `$HOME/MyMeridian` as the
Meridian project/workspace after cloning so EEVEE can combine the repository
with the restored runtime and Obsidian context.

## Subsequent updates

Normal EEVEE source updates still use:

```bash
cd "$HOME/EEVEE"
bash script/update_mac_mini.sh
```

Normal MyMeridian updates use committed branches:

```bash
git -C "$HOME/MyMeridian" pull --ff-only
```

Do not rerun the complete state migration as a routine source update. The Mac
mini becomes the authoritative 24/7 runtime after handoff; later state backups
must flow from that host rather than overwriting it with an older MacBook copy.
