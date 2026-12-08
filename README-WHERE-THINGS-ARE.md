# EEVEE locations

## Version-controlled source

The canonical source repository is `connorrivera1/eevee`. A clone contains all
source required to build the app, including the wake runtime/model and the
local Presence runtime/training inputs.

| Component | Repository path |
|---|---|
| Desktop app | `apps/desktop` |
| RankForge | `apps/rankforge` |
| Core/runtime/providers | `crates/` |
| Presence source and manifest | `modeling/presence` |
| Wake runtime and model | `tools/wake-sidecar`, `vendor/livekit-wakeword-swift`, `models/wake` |
| Build/install/update | `script/build_and_run.sh`, `script/bootstrap_mac_mini.sh`, `script/update_mac_mini.sh` |

## Machine-local state

These paths are intentionally not committed:

| State | Location |
|---|---|
| Runtime database, task state, logs | `~/Library/Application Support/com.eevee.desktop/` |
| Local Presence environment and promoted adapter | `~/E.E.V.E.E-brain/` |
| Obsidian memory | configured Obsidian vault |
| LaunchAgents | `~/Library/LaunchAgents/com.eevee.*` |
| Credentials | macOS Keychain or scoped provider stores |
| Model cache | Hugging Face cache |
| RankForge operational jobs/media | ignored runtime directories under `apps/rankforge` or the configured state directory |

The private GitHub release named in `modeling/presence/production.json` carries
the promoted adapter weights. The bootstrap verifies its archive and file
digests before installing it.
