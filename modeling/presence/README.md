# Local conversational Presence

The promoted production Presence is the fine-tuned
`LiquidAI/LFM2.5-1.2B-Instruct-MLX-4bit` adapter recorded in
`production.json`. It is the local conversational model; it is not EEVEE Core
and it does not own authoritative tasks, permissions, tools, or verification.

The 2.6B candidate corpus is retained for a later resource-safe training run.
It is not trained, promoted, or served. Production remains on the verified
1.2B adapter until an unchanged acceptance suite and the 16 GB resource gate
both pass.

`runtime/` is the minimum source required to serve Presence on a clean Mac.
`training/` and `datasets/` retain the current reproducible fine-tuning inputs.
Model weights are distributed as the private GitHub release asset named in
`production.json`, rather than stored in Git history.
