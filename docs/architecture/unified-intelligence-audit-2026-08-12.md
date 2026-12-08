# E.E.V.E.E. unified intelligence audit

Date: 2026-08-12  
Directive: E.E.V.E.E. Unified Intelligence Architecture  
Status: implementation in progress; benchmark protocol 2.0, not promoted or production-ready

## Executive finding

The active heavy-work path has been simplified to one task-scoped Codex/GPT-5.6
Sol capability owned by one persistent E.E.V.E.E. Named departments are no
longer selected for ordinary deep-capability dispatch. Start, resume, inspect,
cancel, collect, provider-session identity, bounded concurrency, and durable
task state are provider-neutral runtime contracts. Repository-writing Codex
tasks now receive a real host-created linked worktree; only a clean advancing
commit can enter the typed host verifier, and the owner checkout is not changed
before verification.

Channel-invariant messaging and authorized multi-alias Meridian email
awareness now have deterministic software contracts and stable scenario suites.
The existing Messages bridge has owner-only sender filtering, durable outbound
queueing, exact text-turn idempotency, ordered failure retry, and bounded
attachment metadata. Its dedicated Mac mini, Apple Account, permissions, and
visible end-to-end delivery remain explicitly pending hardware deployment.

The architecture is still not fully unified. Ordinary desktop conversation
continues through the Hermes compatibility gateway, and the legacy
`gpt-realtime-2.1` surface still exists as a separate cognitive/tool session.
The local Qwen3.5 candidate is not promoted. Real-room voice evidence,
production emergency transport readiness, and the behavioral benchmark gates
remain incomplete. Passing deterministic control-plane suites does not make
those missing layers production-ready.

## Implemented evidence in protocol 2.0

- `stable_codex_sol_architecture`: 14/14, including real linked-worktree
  creation, typed handoff, host verification, integration, and cleanup.
- `stable_channel_invariant_messaging`: 19/19 on the transport-neutral mock and
  durable desktop text-turn boundary;
  no real Apple Account or Messages recipient is contacted.
- `stable_email_reference_resolution`: 12/12 across authorized aliases,
  ambiguity, incident continuity, clustering, and justified action planning.
- Full runtime and desktop suites are the deterministic release layer; they do
  not substitute for held-out model behavior, real-room audio, installed-app
  interaction, or hardware deployment receipts.
- The recovered Qwen3.5 step-400 adapter remains quarantined under its original
  protocol result. A new protocol-2.0 benchmark is required before any further
  data curation or training decision.

The detailed "Current" sections below preserve the migration baseline and
therefore include compatibility paths that still exist in source. The
implementation notes above are authoritative where the baseline wording is
older.

## Live baseline observed during this audit

- Hardware: Apple M5 Pro MacBook Pro, 24 GB unified memory.
- The MLX training configuration is compatible with this machine: Qwen3-8B
  4-bit, batch size 1, 16 trained layers, gradient checkpointing. A recent run
  reported a peak near 5.9 GB for the training process itself.
- `/Users/connorrivera/E.E.V.E.E-brain` is not version-controlled. It contains
  many datasets, adapters, checkpoints, graders, deployment scripts, and logs.
- `SERVING` names `adapters-v7-10000`, but the local brain launch service is
  disabled, port 8766 is not listening, and the desktop local-brain pointer is
  absent. The live desktop therefore is not currently using that adapter.
- The v24 run stopped before its 900-iteration receipt; its post-grade script
  correctly refused to grade or promote it.
- The durable scheduler is enabled and the runtime database contains active
  scheduling, goals, agent execution, memory, audit, activity, and machine
  access state.
- The repository worktree was already heavily modified before this migration.
  Those changes are treated as owner/parallel-session work and are preserved.

## Current architecture map

### Model and conversation infrastructure

Current:

- `apps/desktop/src/hermes_gateway.rs` embeds a Python gateway that keeps a
  Claude CLI session alive, registers Rust tools over a local bridge, streams
  text, supports interruption, and can fall back across process failures.
- `E.E.V.E.E-brain/bin/eevee-brain-cli` can redirect that Claude protocol to a
  local Anthropic-compatible endpoint. It fails back to hosted conversation if
  the local endpoint is absent or unhealthy.
- `apps/desktop/src/realtime_voice.rs` and the webview open an independent
  OpenAI realtime model session. That model receives E.E.V.E.E.'s prompt and
  tools and therefore makes cognitive decisions rather than serving only as
  speech transport.
- `crates/eevee-models` routes roster seats across Claude and Codex models.

Classification:

- KEEP the proven streaming, interruption, session, tool-bridge, and fallback
  mechanics as compatibility transports.
- REFACTOR every caller behind `EeveeIntelligence`.
- MIGRATE local serving from a Claude-CLI-shaped switch to a first-class local
  backend adapter.
- REPLACE realtime model cognition with local-primary cognition; retain only
  the audio/turn-detection value that cannot yet be supplied locally at parity.
- REMOVE department-based model choice after the corresponding specialist
  capability has moved into a tool or skill.

### Training and evaluation

Current:

- MLX-LM LoRA training exists and respects the 24 GB machine.
- The corpus already mixes voice, tools, security, context inference,
  proactivity, recovery, and JARVIS-like behavior. It is closer to a unified
  behavioral fine-tune than the runtime architecture is.
- Many generators are hand-authored Python blocks. Provenance is carried in
  prose and filenames rather than one machine-readable sample manifest.
- Evaluation is broad but fragmented across many scripts, with several custom
  deployment gates and historical score formats.
- Training assets and model outputs are outside source control, and dataset
  version, foundation model, adapter ancestry, source provenance, and benchmark
  result are not bound by one immutable manifest.

Classification:

- KEEP the strongest behavioral trajectories, wall tests, contamination
  checks, MLX constraints, and promote-only-if-better behavior.
- REFACTOR into one versioned corpus schema and one EEVEE-BENCH runner.
- MIGRATE curated training sources and manifests into a versioned asset
  repository without committing large model weights.
- REPLACE checkpoint-directory naming as provenance with immutable run
  manifests and content digests.
- REMOVE obsolete duplicate builders only after their emitted samples are
  reconciled.

### System prompts and personality

Current:

- Identity and style live in runtime personality types, prompt assembly,
  core/vault files, the local training system message, realtime instructions,
  and response post-processing/restyling.
- Good behavioral material exists, but more than one layer can rewrite or
  constrain the same response.

Classification:

- KEEP the observed voice corpus and the concise, familiar, evidence-honest
  behavior.
- REFACTOR identity into one model-independent contract supplied to every
  primary backend.
- MIGRATE response guards that enforce security or factual invariants into
  deterministic runtime checks.
- REMOVE stylistic post-processing once the unified model passes voice parity;
  style should not be reconstructed after generation.

### Memory

Current:

- `eevee-runtime::memory` has typed memory kinds, provenance, source basis,
  sensitivity, lifecycle, provider-exposure policy, corrections, experience
  records, scoped recall, and secret detection.
- The Obsidian vault provides human-editable profile, goals, projects,
  capabilities, procedures, and journal context.
- Conversation and runtime state are persisted in SQLite.

Classification:

- KEEP the structured memory service, vault, provenance, sensitivity, and
  scoped retrieval.
- REFACTOR retrieval into the unified intelligence context builder.
- MIGRATE open commitments and corrections into explicit first-class recall
  categories where the current structures do not already cover them.
- REPLACE full prompt stuffing with ranked, task-scoped context packets.
- REMOVE no memory store at this stage.

### Agent and department hierarchy

Current:

- A lexical core router, a large persona roster, departments, specialist
  selection, deputy lifecycle, isolated worktrees, retries, and multi-backend
  model routing all participate in normal work.
- Durable receipts and worktree isolation are useful. Persona and department
  selection create competing cognitive identities and brittle lexical routing.

Classification:

- KEEP durable execution records, isolated repository work, cancellation,
  retry evidence, and bounded background-process ownership.
- REFACTOR the worker runtime as an execution tool invoked by E.E.V.E.E. when a
  separate process is technically required.
- MIGRATE persona knowledge into procedural skills and domain context.
- REPLACE lexical department routing with primary-model tool selection bounded
  by deterministic capability and permission checks.
- REMOVE named AI employee/personality semantics only after parity is proven.

### Tools, verification, and computer use

Current:

- The registry describes schemas, availability, permission scope, risk,
  idempotency, timeout, retry, verification, audit, dependencies, and restart
  behavior.
- Goal completion requires evidence, not merely an invoked command.
- `drive_app` sends events to one process without stealing the physical pointer
  and returns screenshots for observe-act-observe loops.
- `ui_action` has strict frontmost-control checks for the shared input stream.
- Browser and web capabilities exist through native tools and external MCP
  surfaces, but browser ownership is not yet one uniform runtime contract.

Classification:

- KEEP the registry, executor census, receipts, evidence model, scoped app
  drive, UI inspection, and post-action verification rules.
- REFACTOR browser capabilities behind the same authoritative registry.
- MIGRATE specialist-only terminal/browser functions into primary tools where
  their authority can be enforced by the host.
- REPLACE no working computer-use primitive before parity testing.
- REMOVE duplicate tool lists and snapshots after live registry projection is
  authoritative everywhere.

### Voice, TTS, STT, and interruption

Current:

- Local Whisper STT, wake-word infrastructure, ElevenLabs/local TTS paths,
  speech queues, quiet-hours gates, owner barge-in, and E.E.V.E.E.-initiated
  interjection machinery exist.
- Realtime voice achieves fluid turn-taking by making a separate cloud model
  the conversational brain.

Classification:

- KEEP barge-in, speech cancellation, queues, wake word, local STT, local TTS
  experiments, and quiet-hours/life-safety gates.
- REFACTOR realtime speech into a modular local-first I/O service: noise
  suppression, VAD, speaker/source identification, recognition, addressee and
  turn state, then the same local primary cognition used by text.
- MIGRATE conversational turn state out of provider-owned sessions.
- REPLACE the provider-owned always-open microphone/cognition path; do not
  expose rejected ambient audio to an expensive speech-to-speech model.
- MIGRATE the existing speech cancellation into a verified full-duplex barge-in
  receipt that records what Connor did not hear.
- REMOVE the second model's tool authority when local-primary voice parity is
  achieved.
- ADD a bounded, provenance-preserving ambient context buffer and fail-silent
  addressee state machine.
- ADD a silent, fail-closed emergency readiness state whose mock activation is
  impossible without exact, recent, emergency-verified Connor confirmation.

### Events, scheduling, and proactivity

Current:

- Typed event classes, durable scheduling, restart recovery, headless ticks,
  screen/activity sampling, machine health checks, work-watch notices, morning
  briefs, quiet hours, and initiative rules exist.
- Many substantive decisions are made by keyword tables, timers, and persona
  dispatch rather than waking one intelligence with structured evidence.

Classification:

- KEEP durable schedules, typed events, recovery, activity sampling, and
  deterministic interruption floors.
- REFACTOR events into `observe()` calls on the unified intelligence.
- MIGRATE substantive act/ignore/investigate/tell decisions to the primary
  model with auditable decision receipts.
- REPLACE keyword routing where it attempts to decide meaning.
- REMOVE timers only when an event source supersedes them; models cannot wake
  themselves.

### Permissions, communications, money, and security

Current:

- Kernel-bound approvals, exact action digests, audit trails, tool schemas,
  credential controls, and defensive machine monitoring are strong foundations.
- Current broad policy treats outbound mail/messages as autonomous and asks
  for approval for money and credential actions. The new directive is more
  specific: business communication requires notice before send; third-party
  texting requires explicit permission; texting Connor is allowed; personal
  spending requires specific verbal approval; established business remedies
  may follow business policy.
- Tool-name prefix policy cannot enforce recipient, funding source,
  communication channel, or whether a required notice was delivered.

Classification:

- KEEP kernel authority, exact bindings, audit, secret storage, deny-by-default
  unknown tools, and defensive-only cyber scope.
- REFACTOR policy from tool-name-only rules to typed semantic action envelopes.
- MIGRATE communication recipient/channel, sender identity, notice receipt,
  funding source, transaction amount, and approval modality into those
  envelopes.
- REPLACE conflicting broad outbound rules before enabling autonomous customer
  communication.
- REMOVE no security audit data.

### RankForge and MyMeridian

Current:

- RankForge has first-party production, publishing, reporting, status, cancel,
  analytics, and recovery tools plus an extensive Python pipeline.
- MyMeridian work is mostly reached through repository deputies and standing
  goals. There is no equivalent first-party operational tool surface for app
  health, merchant metrics, Shopify ingestion, billing, incidents, or customer
  support.

Classification:

- KEEP RankForge as a tool/skill domain and preserve its per-platform delivery
  evidence.
- REFACTOR RankForge strategy decisions to the unified primary model.
- MIGRATE RankForge runbooks out of persona prompts into procedural skills.
- REPLACE MyMeridian deputy-only operation with typed read/action tools backed
  by real Shopify, deployment, telemetry, and support sources.
- REMOVE no existing RankForge capability during migration.

### Self-improvement, telemetry, and UI

Current:

- Failures, tool receipts, jobs, goals, audit records, logs, and benchmark
  outputs exist, but there is no single durable self-improvement queue joining
  runtime failures to candidate trajectories and benchmark deltas.
- The React/Tauri UI already has dynamic maps, news, task/goal state, diffs,
  files, overlays, status, and presentation actions. It is substantially more
  than static chat.

Classification:

- KEEP operational telemetry, evidence, dynamic panels, and presentation
  primitives.
- REFACTOR failure records into a versioned self-improvement queue with cause,
  proposed remedy class, validation status, and training eligibility.
- MIGRATE benchmark results into comparable version reports.
- REPLACE hard-coded presentation flows with typed `show_*` intents only where
  existing components can render them safely.
- REMOVE no working UI surface during the cognition migration.

## Migration invariants

1. E.E.V.E.E. is the only user-facing identity.
2. The primary local model makes ordinary cognitive decisions.
3. Expert reasoning returns internal advice; the primary local model owns the
   final decision, tool choice, and wording.
4. Model identity, provider transport, memory, tools, events, permissions, and
   UI remain separate replaceable components.
5. No existing capability is removed until a representative parity test passes.
6. Tool execution authority remains deterministic and outside model output.
7. Action is never accepted as success without task-appropriate evidence.
8. Secrets and local-only context never enter remote expert packets.
9. Every long-running task has durable state, a checkpoint, and a recovery
   policy.
10. Capability status is reported as implemented, tested, experimental,
    planned, or blocked; no aspirational claim is presented as live.

## Staged migration

### Stage 1 — cognition boundary

- Introduce `eevee-intelligence` with `generate`, `reason`, `observe`, and
  `use_tool`.
- Add evidence-based expert escalation and context filtering.
- Wrap the existing conversation gateway as the first compatibility backend.
- Add runtime status and receipts for the actual selected primary model.

Exit: text turns traverse the interface with no behavior regression, and tests
prove expert output cannot become the owner-facing answer directly.

### Stage 2 — local primary

- Build a native local backend for the specified Qwen3.5-9B quantization.
- Version the exact model id, quantization, adapter, prompt, and benchmark
  receipt.
- Shadow hosted turns, compare outputs, then promote only after acceptance bars
  pass.

Exit: local primary handles ordinary text cognition with tools and verified
recovery; hosted fallback is visibly marked degraded in telemetry.

### Stage 3 — unified execution

- Convert department/specialist functions into tools and skills one domain at
  a time.
- Keep the existing worker runtime only as a bounded execution compatibility
  tool for isolated long-running work.
- Move event decisions to `observe()`.

Exit: normal work is Connor -> E.E.V.E.E. -> tools, with no persona routing in
the user-visible or cognitive path.

### Stage 4 — voice convergence

- Gate microphone audio locally before recognition or cognition.
- Feed ambient observations and addressed local STT into the same primary
  cognition state through separate context and addressed-turn ingress paths.
- Preserve barge-in and low-latency speech queues; move interruption timing into
  a benchmark-calibrated reflex controller.
- Add rolling privacy retention and the mock-only emergency authorization state
  machine.
- Remove the realtime provider's cognitive/tool authority only after
  EEVEE-VOICE-BENCH real-room parity.

Exit: text and voice share one mind and one conversation/task state; ambient
speech stays silent by default; emergency false activation is zero in the full
simulated suite; real-room voice receipts meet their calibrated thresholds.

### Stage 5 — operational domains and learning

- Add first-party MyMeridian operations and customer-support tools.
- Consolidate the training corpus and EEVEE-BENCH.
- Join runtime failures, corrections, candidate trajectories, training runs,
  and benchmark deltas through provenance manifests.

Exit: representative acceptance scenarios pass end to end, including simulated
overnight incidents, and version-to-version improvement is measurable.
