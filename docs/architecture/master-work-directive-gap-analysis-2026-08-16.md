# EEVEE Master Work Directive Gap Analysis

- Date: 2026-08-16
- Repository inspected: `/Users/connorrivera/E.E.V.E.E`
- Revision inspected: `7f0257b13937eedb020c45fa04e24471c3da1bc6`
- Checkout state: 134 tracked files modified (25,646 insertions / 3,985 deletions) plus untracked implementation modules; all treated as pre-existing owner work
- Hardware inspected: Apple M5 Pro, 24 GiB unified memory, macOS 27.0
- Directive: the 173-section `EEVEE — MASTER WORK DIRECTIVE` supplied on 2026-08-16

## Claim boundary

This is a live-code audit, not a completion certificate. `EXISTS` means the required deterministic implementation and a relevant current test exist. It does not silently mean installed, provider-connected, real-room calibrated, production-verified, or proven on the 16 GiB Mac mini. Those distinctions are stated in the evidence column.

Allowed classifications are used literally:

- `EXISTS`: the required component and current deterministic evidence exist.
- `PARTIAL`: meaningful implementation exists, but a required path or real acceptance gate is absent.
- `MISSING`: no authoritative implementation was found.
- `BROKEN`: implementation exists but a current acceptance test fails.
- `NEEDS_REDESIGN`: implementation conflicts with this directive's required semantics.

## Pre-implementation verification baseline

| Gate | Current result |
|---|---|
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS |
| `cargo test --workspace` | PASS; 2,572 passed, 46 ignored, 0 failed; live/spend/permission cases remain ignored by design |
| UI lint | PASS |
| UI typecheck | PASS |
| UI tests | PASS; 1,558 tests in 100 files |
| UI production build | PASS; Vite reports large-chunk warnings, not a build failure |
| RankForge tests | PASS; 550 tests and 30 subtests pass after the two sourcing tests were repaired to stay inside their mocked boundary |
| Installed application | Signed bundle is installed at `/Applications/E.E.V.E.E.app`; built/installed executable SHA-256 matches and PID 60576 is running that exact path |
| Local conversational service | The verified local 1.2B Presence provider is primary on port 8178 behind `ConversationalProvider`; 2.6B promotion remains resource- and acceptance-gated |
| Permanent host | Not available in this audit; exact 16 GiB Mac mini soak remains unverified |

## Requirement-by-requirement map

### 1-25: identity, Core, mind, goals, workers, and authorization

| # | Requirement | Status | Current evidence / gap |
|---:|---|---|---|
| 1 | EEVEE is a persistent system, not one model | EXISTS | Core/runtime/domain state, goals, thoughts, demands, capabilities, memory, and provider-neutral routing persist independently of the active conversational or worker model. |
| 2 | Hardware model | PARTIAL | Development hardware is verified at 24 GiB; resource control exists, but no 16 GiB Mac mini acceptance or 24/72-hour host receipt exists. |
| 3 | Local conversational EEVEE behind `ConversationalProvider` | PARTIAL | Verified `DynamicLocalPresence` is primary behind `ConversationalProvider`, with hosted fallback only after local failure. The live promoted checkpoint remains 1.2B while the pinned preferred 2.6B candidate has not yet cleared behavioral and resource gates. |
| 4 | Train personality, not hard capabilities | PARTIAL | Presence training/evaluation infrastructure exists, but the current candidate/promotion and installed conversational acceptance are not cleared. |
| 5 | EEVEE personality | PARTIAL | Corpus, prompt, guard, and many conversational tests exist; prior live evaluation still found robotic/identifier-leaking replies. The installed text path passes, but rendered owner-visible and preferred-2.6B behavioral acceptance remain open. |
| 6 | One user-facing identity | PARTIAL | Provider names are sanitized in owner-facing result paths, and default work/status surfaces no longer show worker IDs, versions, process IDs, agent tags, or “parallel minds” copy. Explicit internal topology/legacy records still retain implementation identities for diagnostics. |
| 7 | Deterministic EEVEE Core | PARTIAL | Runtime, kernel, registries, event state, permissions, goals, memory, scheduling, tools, verification, audit, proactivity, and resources exist; not every active entrance is governed through one Core path. |
| 8 | Persistent Mind / cognitive blackboard | EXISTS | Durable domain/core/conversation/project/screen/memory state includes first-class goals, thoughts, cognitive demands, events, capabilities, permissions, and UI context independent of provider sessions. |
| 9 | Persistent thought objects | EXISTS | Durable thoughts implement origin, confidence, spoken/unspoken state, expiry, confirmation, disproof, supersession, bounded retrieval, and evidence-gated memory promotion. |
| 10 | Persistent goals | EXISTS | Typed goals, criteria, plans, blockers, attempts, evidence, persistence, restart recovery, pause/resume, cancellation, and verification exist. |
| 11 | Cognitive demands | EXISTS | Durable NEED objects carry objective, workspace, evidence, artifacts, permissions, attempts, selected worker tier, lifecycle, and independent verification state. |
| 12 | Worker hierarchy Local -> Luna -> Terra -> Sol | EXISTS | Capability and model routers enforce the required Local -> Luna -> Terra -> Sol strength order, with bounded escalation tests. |
| 13 | Escalation without restarting | EXISTS | The same durable demand carries objective, evidence, attempts, thoughts, artifacts, permissions, and state into the next worker tier. |
| 14 | Goal-level autonomy | EXISTS | Natural outcomes enter durable goals/capabilities with Core-owned planning and execution paths. |
| 15 | Goal Executor | EXISTS | Objective, context, project, criteria, authorization, capability, planning, execution, observation, adaptation, verification, and completion are represented and tested. |
| 16 | Dynamic planning | EXISTS | Failure classification, strategy fingerprints, replan/retry limits, and changed-approach tests exist. |
| 17 | Failure journal | EXISTS | `FailureJournal` stores expected/actual/cause/strategy/correction lineage and rejects identical active loops. |
| 18 | Authorization envelope | EXISTS | Goal-scoped typed effects, paths, capability scope, expiry, revocation, exact approvals, and no-spend policy are enforced. |
| 19 | Computer use through Core-owned hands | EXISTS | Worker requests, typed action contracts, Core policy checks, post-action observations, and independent verification exist. |
| 20 | Computer control hierarchy | EXISTS | API/DOM/Accessibility/ScreenCaptureKit/event-posting hierarchy is encoded; personal Chrome isolation and fail-closed target checks are tested. |
| 21 | Independent verification | EXISTS | Worker/self claims cannot clear capability completion; exact evidence authority and environment are enforced. |
| 22 | Always-listening pipeline | PARTIAL | Local VAD/source/speaker/STT/addressability/retention contracts exist, but a complete real-room installed pipeline and diarization calibration are not proven. |
| 23 | Addressability | PARTIAL | Deterministic ADDRESSED/MAYBE/NOT behavior exists through typed awareness states; real multi-person acoustic acceptance is absent. |
| 24 | Ambient context | PARTIAL | Privacy-bounded rolling context exists; installed multi-speaker diarization and later natural recall are unverified. |
| 25 | Silent thinking | EXISTS | Consent-gated ambient problems can create a silent read-only demand whose completed result becomes a durable unspoken thought for later retrieval without emitting progress or completion chatter. |

### 26-67: interruption, perception, UI, architecture, capabilities, news, and research

| # | Requirement | Status | Current evidence / gap |
|---:|---|---|---|
| 26 | Connor barge-in | PARTIAL | Interruption controller, TTS stop, unheard-audio tracking, and tests exist; installed acoustic timing is unverified. |
| 27 | EEVEE interruption policy | EXISTS | Typed do-not/wait/after-stop/now outcomes, urgency/value/social inputs, cooldowns, and emergency suppression exist. |
| 28 | Proactive stuck detection | EXISTS | Repetition, no-change, strategy, dwell/work-watch, and bounded stuck dispositions are modeled and tested. |
| 29 | Contextual "Need a hand?" | EXISTS | Work-session policy offers once, retains the observed problem, and suppression/backoff behavior is tested. |
| 30 | Different help responses | EXISTS | Advice/takeover/analysis/backoff routes are represented by intent, authorization, and control contracts. |
| 31 | Screen perception | EXISTS | Active app/window, Accessibility, DOM projection, bounded ScreenCaptureKit, ephemeral vision, and project association paths exist. |
| 32 | Semantic screen state | EXISTS | Durable privacy-bounded `ScreenWorldState` retains app/page/error/object/action semantics without raw frames. |
| 33 | Screen change triggers | EXISTS | App/window/semantic/action-result/change triggers request deeper bounded inspection. |
| 34 | Screen-language fusion | EXISTS | Fresh screen context and UI selections are injected into deictic intent resolution. |
| 35 | Existing UI remains first class | EXISTS | The existing Tauri/React UI remains the application and is wired to Core state/actions. |
| 36 | Dynamic UI capability registry | EXISTS | Typed surface registry and built-in domain surface definitions exist. |
| 37 | Common surface contract | EXISTS | SHOW, UPDATE, FOCUS, SELECT, ANNOTATE, COMPARE, HIGHLIGHT, GET_STATE, and HANDLE_USER_EVENT are typed. |
| 38 | Speak/display/act | EXISTS | Provider output, presentation actions, and Core execution remain independently representable. |
| 39 | Inferential UI | EXISTS | Capability metadata and presentation planning can select a useful surface without an explicit visual command. |
| 40 | UI state as conversational context | EXISTS | Focus, selection, highlight, and bounded surface payload enter the next context packet. |
| 41 | Architecture surface | EXISTS | Structured architecture domain and dedicated React surface exist. |
| 42 | Architecture request flow | EXISTS | Built-in capability, graph alternatives, validation, and presentation paths exist. |
| 43 | Structured architecture graph | EXISTS | Typed nodes, edges, constraints, evidence, hosts, budgets, geometry, and durable revisions exist. |
| 44 | Bidirectional architecture editing | EXISTS | Node move/edit events update authoritative graphs and revision state. |
| 45 | Voice + UI fusion | PARTIAL | Shared context can resolve selected/moved objects, but the real simultaneous spoken/UI acceptance is not cleared. |
| 46 | Architecture validation levels | EXISTS | Conceptual, static, simulated, prototype, and production levels are separate and evidence-gated. |
| 47 | Architecture analysis | EXISTS | Resource, dependency, boundary, cost/risk, latency, and verification fields are represented. |
| 48 | Architecture alternatives | EXISTS | Exactly three distinct candidates, comparisons, and revalidation are tested. |
| 49 | New project creation | EXISTS | Duplicate resolution, type inference, local structure, metadata, optional Git, no implicit remote, registration, rollback, and surface opening exist. |
| 50 | Project types | EXISTS | Software/research/business/creative/planning/architecture/general-equivalent project typing and evolution metadata exist. |
| 51 | Git versus GitHub | EXISTS | Local Git and remote publication are separate; no remote is invented. |
| 52 | Project continuity | EXISTS | Registry, goals, decisions, artifacts, blockers, repository state, and notes are durable and queryable. |
| 53 | "Work on this project" | EXISTS | Project resolution, priority selection, create/resume execution, and worker dispatch exist. |
| 54 | Dynamic capability registry | EXISTS | Versioned dynamic registry, availability, discovery, and typed execution ledger exist. |
| 55 | Complete capability definitions | EXISTS | Inputs, intents, workspace, worker, tools, permissions, risk, surface, verification, failure, and examples are required. |
| 56 | Capability discovery narrowing | EXISTS | Intent/workspace/surface/selection relevance narrows exposure before Presence. |
| 57 | Capability composition | EXISTS | Typed acyclic compositions and capability execution records exist. |
| 58 | Add features by registration, not retraining | EXISTS | Capability/surface/permission/verification registration is additive and validated. |
| 59 | Unknown capabilities | EXISTS | Typed generic/temporary/build/unavailable decisions exist and high-stakes requests fail closed. |
| 60 | Live news | EXISTS | Current-information/news capability performs live retrieval with bounded sources and freshness truth. |
| 61 | News UI | EXISTS | News presentation supports headline/source/time/image/topic/location/links and related context. |
| 62 | News follow-ups | EXISTS | Selected story/location/timeline context can route map or research follow-ups. |
| 63 | Persistent research workspace | EXISTS | Questions, sources, evidence, claims, contradictions, hypotheses, leads, timelines, conclusions, and confidence persist. |
| 64 | Research modes | EXISTS | Quick/deep/detective modes are typed; their worker floors require correction with the hierarchy. |
| 65 | Detective mode | EXISTS | Competing hypotheses, leads, disconfirmation, contradictions, diminishing returns, and bounded conclusion rules are tested. |
| 66 | Evidence model | EXISTS | Facts/claims/evidence/inference/hypothesis are distinct with source authority and relation. |
| 67 | Research UI | EXISTS | First-class registered Research surface and durable selected evidence context exist. |

### 68-105: Meridian, RankForge, marketing, Obsidian, memory, skills, proactivity, planning, and remote

| # | Requirement | Status | Current evidence / gap |
|---:|---|---|---|
| 68 | Meridian workspace | EXISTS | Dedicated case/incident/customer/integration/deployment domain state and surface exist. |
| 69 | Meridian email monitoring | PARTIAL | Email relevance/case routing and safe response state exist; a controlled current live provider receipt is absent. |
| 70 | Customer service case model | EXISTS | Merchant/customer/issue/severity/source/data/log/code/hypothesis/status/response fields exist. |
| 71 | Customer issue to engineering | EXISTS | Case-to-investigation-to-repository execution and independent verification are modeled. |
| 72 | Meridian monitoring | PARTIAL | Health/readiness/incident signals exist, but production provider monitoring is not connected and verified in this audit. |
| 73 | Meridian incident response | PARTIAL | Deterministic incident/recovery/verification flow exists; no current live incident acceptance was performed. |
| 74 | Meridian feature development | PARTIAL | Isolated repo execution, test, diff, and verification paths exist; a fresh full feature acceptance was not run. |
| 75 | RankForge deterministic pipeline | EXISTS | Discovery through analytics is implemented as explicit Python stages and durable artifacts. |
| 76 | RankForge state | EXISTS | Jobs/stages/status/artifacts/errors/retries/schedule/delivery/analytics are explicit. |
| 77 | RankForge intelligence boundaries | EXISTS | Deterministic stages dominate; cognition is reserved for judging/research/strategy/failure work. |
| 78 | RankForge failure recovery | EXISTS | Recovery, dedupe, reconciliation, retry, and resumption pass the complete deterministic suite after unintended live discovery was removed from the test path; live publication evidence remains a separate provider gate. |
| 79 | RankForge analytics | PARTIAL | Analytics/experiments/retention models exist; current complete cross-platform provider evidence is absent. |
| 80 | Marketing/ads workflow | PARTIAL | Local campaign, brief, concepts, artifacts, surface, and no-spend gates exist; real provider assembly/publish/measurement do not. |
| 81 | Specialized media tools | PARTIAL | Local media and provider abstractions exist; approved image/video/voice provider bindings are incomplete. |
| 82 | Marketing experiment memory | EXISTS | Typed campaign/creative/audience/platform/metrics/notes with evidence-safe causality rules exist. |
| 83 | Obsidian integration | PARTIAL | Incremental watcher, parser/index, retrieval, promotion/write proposals, and desktop ingress exist; real vault long-run acceptance was not performed here. |
| 84 | Obsidian watcher | EXISTS | Create/edit/move/delete are detected incrementally with digest-based change checks. |
| 85 | Obsidian parsing | EXISTS | Markdown/frontmatter/headings/links/backlinks/tags/dates/project references are parsed. |
| 86 | Obsidian retrieval | EXISTS | Workspace/objective-scoped bounded ranking exists. |
| 87 | Obsidian writeback | EXISTS | Selective, approval-gated durable write proposals exclude hypotheses and secrets. |
| 88 | Knowledge promotion | EXISTS | Transient/hypothesis/user-stated/verified/durable maturity is encoded and validated. |
| 89 | Memory classes | EXISTS | Stable/project/episodic/task/procedural/ambient classes exist. |
| 90 | Memory metadata | EXISTS | ID/class/content/source/time/workspace/confidence/maturity/retention/sensitivity are stored. |
| 91 | Memory conflicts | EXISTS | Conflicts preserve both records and explicit resolution/evidence. |
| 92 | Skills system | EXISTS | Typed versioned verification-gated `SkillRegistry` exists. |
| 93 | Skill creation loop | EXISTS | Verified-work candidate, review, regression tests, activation, and repair lifecycle are encoded. |
| 94 | Skill schema | EXISTS | Inputs, preconditions, permissions, steps, postconditions, recovery, and tests are required. |
| 95 | Example skills | EXISTS | Built-in project, Meridian, RankForge, and marketing procedures are registered. |
| 96 | Skill-first execution | EXISTS | Presence exposes relevant active skills and Core validates preconditions before execution. |
| 97 | Skill repair | EXISTS | Drift moves a skill into repair and requires a new tested version. |
| 98 | Event-driven proactivity | EXISTS | Structured candidates and events drive evaluation rather than continuous model polling. |
| 99 | Proactive triggers | EXISTS | Work/stuck/deadline/email/worker/domain/system triggers are represented. |
| 100 | Proactive candidate | EXISTS | Type, importance/value, confidence, context, cooldown, and interruption state are structured. |
| 101 | Proactivity thresholds | EXISTS | Bounded scoring, quiet hours, cooldowns, and sparse intervention policy exist. |
| 102 | Morning brief | PARTIAL | Deterministic brief and Daily/Today UI exist; live calendar/email/remote overnight aggregation remains provider-dependent. |
| 103 | Daily planning | PARTIAL | Commitments, tasks, durations, deadlines, blocks, and UI adjustment exist; travel/provider acceptance is incomplete. |
| 104 | Remote/iMessage Presence | PARTIAL | Shared Presence ingress, allowlist, outbox, retry, and launch setup exist; no current controlled device round trip exists. |
| 105 | Channel continuity | PARTIAL | Channel-neutral session/context contracts exist; real voice-to-iMessage continuity is unverified. |

### 106-139: autonomy, health, emergency, privacy, providers, operations, and benches

| # | Requirement | Status | Current evidence / gap |
|---:|---|---|---|
| 106 | 24/7 autonomy | PARTIAL | Cheap watchers/schedulers and local services exist, but exact always-on Mac mini operation is unverified. |
| 107 | Event-driven autonomy | EXISTS | Events can create goals, use/repair skills, dispatch workers, resume original work, verify, and enqueue updates. |
| 108 | Proactive business investigation | PARTIAL | Threshold/case/research/engineering composition exists; no fresh live anomaly-to-fix acceptance was run. |
| 109 | Health capability example | PARTIAL | `health.get_ecg`, `health.get_heart_rate`, `health.get_sleep`, `health.show_trends`, and `health.review_ecg` are registered behind a bounded fail-closed connector contract and Health Surface. No authorized real health-data connector or specialist provider is installed. |
| 110 | High-stakes capability rule | EXISTS | Health/finance/security/legal/emergency/identity risk classes and stronger evidence/approval rules exist. |
| 111 | Health UI | EXISTS | Registered Health surface and highlight/annotation state contract exist, though data is unavailable. |
| 112 | Emergency protocol | EXISTS | Separate deterministic signal/corroboration/state machine/audit framework exists with consequential transport disabled. |
| 113 | Emergency requirements | PARTIAL | Conservative multi-signal gates and disabled actions exist; owner-reviewed real-room qualification is absent. |
| 114 | Privacy | EXISTS | Raw audio/frames are ephemeral, semantic retention is bounded, consent is modeled, and persistent recording defaults off. |
| 115 | Data sensitivity | EXISTS | Public/internal/private/secret/credential classifications and provider filtering exist. |
| 116 | Credential management | EXISTS | Keychain/scoped references are used and raw credentials are rejected from memory/provider context. |
| 117 | Resource management | PARTIAL | Live memory/swap/CPU/browser/leak/latency state and soak summaries exist; GPU/thermal values remain unavailable and 16 GiB host proof is absent. |
| 118 | Graceful degradation | EXISTS | Ordered degradation reduces vision/frames/indexing/context/background work while preserving Presence/Core/safety. |
| 119 | Provider abstractions | PARTIAL | Required conversation/reasoning/coding/research/computer/vision/STT/TTS/embedding/media traits exist; several active adapters remain desktop-specific. |
| 120 | Hermes/Antigravity policy | EXISTS | Antigravity is absent; Hermes is retained as an explicit compatibility fallback rather than Core authority, though legacy naming remains. |
| 121 | Structured Codex integration | EXISTS | Create/resume/cancel/stream/session/result/isolation and independent verification exist. |
| 122 | Parallel engineering isolation | PARTIAL | Worktree/branch/sandbox contracts exist, but the canonical checkout currently contains extensive concurrent uncommitted work and many historical worktrees. |
| 123 | Production protection | EXISTS | Read-only/staging/local defaults and consequential production approval gates exist. |
| 124 | Audit log | EXISTS | Human-readable durable goals/tools/approvals/failures/evidence/outcomes are stored without secrets. |
| 125 | Task status UI | EXISTS | High-level workspace/task/phase/status/evidence/blocker projections exist. |
| 126 | Task controls | EXISTS | Pause/resume/cancel/reprioritize/approve/inspect/view-result controls exist in Core and UI. |
| 127 | Priorities | EXISTS | Critical/high/normal/low/background priorities and resource-aware deferral exist. |
| 128 | Worker heartbeats | EXISTS | Structured status/phase/progress/blocker heartbeats persist. |
| 129 | Stalled worker detection | EXISTS | Liveness, repeated failures, loops, expiry, safe restart, strategy change, escalation, and cancellation are modeled. |
| 130 | Self-improvement boundary | EXISTS | Skills/prompts/routes/indexes may evolve; permission/emergency/security/credential controls are not autonomously rewritable. |
| 131 | Testing strategy | PARTIAL | Large unit/integration/failure suites exist; real hardware, real-room, provider, and long-soak evidence remains open. |
| 132 | EEVEE Voice Bench | PARTIAL | Bench scripts/manifests and deterministic tests exist; owner-reviewed real-room measurements are absent. |
| 133 | Screen Bench | PARTIAL | Deterministic and prior browser receipts exist; current installed Xcode/portal/Shopify/multi-window acceptance was not rerun. |
| 134 | Routing Bench | EXISTS | Realistic routing cases and bounded escalation enforce Local -> Luna -> Terra -> Sol with durable evidence carry-forward. |
| 135 | Goal Execution Bench | EXISTS | Induced failure, changed strategy, continuation, and evidence-gated completion cases exist. |
| 136 | False Completion Bench | EXISTS | UI-only, partial tests, async effects, stale state, and self-claim cases fail closed. |
| 137 | Detective Bench | EXISTS | Conflicting sources, misleading dates, irrelevant evidence, alternatives, and uncertainty are tested. |
| 138 | Architecture Bench | EXISTS | Resource/dependency/security/latency/failure-domain constraints and validation levels are tested. |
| 139 | Soak test | PARTIAL | Sampler/verifier and simulated long-run cases exist; no uninterrupted 16 GiB Mac mini 4/24/72-hour receipt exists. |

### 140-173: implementation phases, critical slices, truthfulness, and target experience

| # | Requirement | Status | Current evidence / gap |
|---:|---|---|---|
| 140 | Phase 1 — Core | EXISTS | A goal can be created, persisted, paused, restarted, resumed, verified/completed, and cancelled without an LLM. |
| 141 | Phase 2 — Conversational EEVEE | PARTIAL | Structured output and the local-primary provider path pass, including an installed text turn; preferred-2.6B behavior and rendered owner-visible acceptance remain open. |
| 142 | Phase 3 — Worker system | EXISTS | Isolated workers, cancellation, heartbeats, persistent results, and bounded Local -> Luna -> Terra -> Sol escalation pass. |
| 143 | Phase 4 — Goal Executor | EXISTS | Contextual goals, criteria, authorization, planning, failure recovery, and verification are implemented. |
| 144 | Phase 5 — Tool layer | EXISTS | Filesystem/shell/browser/Accessibility/API/MCP-style typed action contracts return evidence/postconditions. |
| 145 | Phase 6 — Verification | EXISTS | Test/HTTP/filesystem/database/UI verification routes exist and worker claims cannot close tasks. |
| 146 | Phase 7 — UI integration | EXISTS | Conversation can request registered surfaces and surface events return to Core context. |
| 147 | Phase 8 — Architecture Surface | EXISTS | Structured graph, rendering, movement, comparison, and validation exist. |
| 148 | Phase 9 — Screen perception | EXISTS | App/window/AX/DOM/ScreenCaptureKit/semantic/stuck paths are implemented. |
| 149 | Phase 10 — Voice | PARTIAL | Modular local pipeline exists; real-room background-silence/direct-address/barge-in acceptance is absent. |
| 150 | Phase 11 — Memory + Obsidian | EXISTS | Memory classes, watcher, index, retrieval, promotion gate, and selective writeback exist. |
| 151 | Phase 12 — Proactivity | EXISTS | Events, stuck scoring, suppression, and interruption policy exist. |
| 152 | Phase 13 — Research + News | EXISTS | Live retrieval, evidence model, surfaces, timelines, and detective mode exist. |
| 153 | Phase 14 — Meridian | PARTIAL | Domain/repo/case/incident/analytics/deployment integration exists; full current live provider/production acceptance is absent. |
| 154 | Phase 15 — RankForge | EXISTS | The actual deterministic pipeline, recovery, resumption, and verification suite passes; current external publication delivery remains separately unverified. |
| 155 | Phase 16 — Marketing | PARTIAL | Local campaign outcome works with no-spend/no-publish gates; provider production/publish/analytics is incomplete. |
| 156 | Phase 17 — Skills | EXISTS | Extraction, registry, versioning, tests, and repair lifecycle exist. |
| 157 | Phase 18 — Remote Presence | PARTIAL | Code and durable transport truth exist; live start/check/pause/redirect acceptance is absent. |
| 158 | Phase 19 — Emergency framework | EXISTS | Intake/state/audit and disabled-by-default consequential actions exist. |
| 159 | First critical vertical slice | PARTIAL | The rebuilt, signed, byte-verified installed app is running and its real local text turn passes; the full current screen/voice/failure/recovery/UI scenario still requires unlocked owner-visible hardware acceptance. |
| 160 | Ambient context test | PARTIAL | Deterministic context joining exists; no consented real three-person room acceptance exists. |
| 161 | Proactive help test | PARTIAL | Detection and retained-problem contracts exist; current installed natural exchange was not run. |
| 162 | UI collaboration test | PARTIAL | Architecture event/deictic resolution exists; simultaneous real voice movement acceptance is absent. |
| 163 | Long-running autonomy test | PARTIAL | Durable investigation/fix/verification exists; required meaningful remote update lacks an authorized live destination. |
| 164 | Multi-project test | EXISTS | Isolated concurrent worker state and non-contamination contracts exist; resource-host acceptance remains covered by section 139. |
| 165 | Project continuity test | EXISTS | Local-only project/Git/remote policy and restart reconstruction are implemented and tested. |
| 166 | Skill learning test | EXISTS | Verified workflow promotion and later skill-first execution are deterministic contracts. |
| 167 | Non-negotiable anti-patterns | PARTIAL | Local Presence is primary, routing order is corrected, authoritative state stays in Core, and worker claims cannot close work. Some legacy internal identity strings remain in non-authoritative UI/status data. |
| 168 | Truthfulness | PARTIAL | Evidence classes and false-completion gates are strong, and current build/install/model states are recorded separately. External real-room, permanent-host, provider, and production acceptances remain explicitly open. |
| 169 | Final user experience | PARTIAL | Natural intents and surfaces are implemented, but local conversational routing, live ambient voice, remote continuity, and providers are incomplete. |
| 170 | Final architectural definition | PARTIAL | Persistent thoughts/demands, correct worker order, and local-primary Presence are implemented; permanent-host, real-room, preferred-model, and live provider/domain acceptance remain. |
| 171 | Implementer directive | EXISTS | Current work began with repository/status/test inspection and this exact gap map before edits. |
| 172 | Engineering standard | PARTIAL | Static, build, failure, full regression, signed bundle, rollback-protected install, exact-binary, and installed text-turn gates pass; external hardware/provider acceptances remain open. |
| 173 | Target moment | PARTIAL | Required components exist in pieces; the complete mature real-world moment has not passed as one current end-to-end run. |

## Resolved code blockers and current external blockers

1. **Persistent cognition — resolved:** first-class durable thoughts and cognitive demands now coexist in authoritative state. Lifecycle, evidence, permissions, failed attempts, worker loss/reassignment, independent verification, restart reconstruction, and thought promotion have deterministic acceptance.
2. **Local Presence primary — resolved:** `DynamicLocalPresence` is the verified primary behind `ConversationalProvider`; hosted providers are bounded fail-forward resources. The installed text path reaches the live promoted local adapter.
3. **Worker order — resolved:** both authoritative routers and the production dispatch boundary enforce Local -> Luna -> Terra -> Sol while retaining the same durable demand and evidence during escalation.
4. **RankForge regression — resolved:** injected discovery boundaries no longer escape to the live network in the two failing tests. The complete 550-test plus 30-subtest suite passes.
5. **Preferred 2.6B resource gate — currently blocked, fail-closed:** the exact official checkpoint and corpus are ready, but the development host currently reports 49% free memory against the configured 60% model-load floor. The guard created `artifacts/presence/lfm25-26b-base-preflight-2026-08-16.json` and launched no second model. The current 1.2B service remains healthy and unchanged.
6. **Permanent-host proof is external:** this machine is a 24 GiB M5 Pro MacBook Pro. It cannot produce an honest 16 GiB Mac mini 24/72-hour receipt.
7. **Real-room voice proof needs consent and physical input:** deterministic contracts cannot substitute for multi-person audio, playback rejection, diarization, speaker verification, barge-in latency, and ambient false-response measurements.
8. **Installed owner-visible proof needs an unlocked session:** build, signature, exact-binary, process, and text-turn acceptance pass, but the Mac is locked and the rendered critical slice cannot be inspected honestly.
9. **Remote/provider proof needs configured authority:** live iMessage/email, Health, Meridian providers, TikTok status, marketing publication, spending, production, and emergency transport cannot be claimed from code alone.

## Incremental implementation plan

Every row names the production locus, deliverable, acceptance, and rollback. Later phases do not depend on one provider checkpoint; failed components are replaced behind the listed interface.

| Increment | Exact modules/files | Dependencies | Deliverable | Acceptance test | Rollback path |
|---|---|---|---|---|---|
| A. Persistent thoughts | `crates/eevee-domains/src/thoughts.rs`, `crates/eevee-domains/src/lib.rs`, `crates/eevee-runtime/src/domains.rs`, `crates/eevee-runtime/src/conversation.rs`, `crates/eevee-runtime/src/lib.rs`, `crates/eevee-db/src/lib.rs` | Existing `DomainState` JSON persistence and conversation context | First-class thought lifecycle with expiry, supersession, spoken state, evidence, bounded retrieval, restart persistence, and conversational availability | Worker-created unspoken thought survives SQLite restart; `What do you think?` retrieves it; expired/disproven thoughts do not; no model required | Remove the additive `thoughts` field/module; old persisted JSON remains readable through `serde(default)` |
| B. Cognitive demands | `crates/eevee-capabilities/src/demand.rs`, `crates/eevee-capabilities/src/state.rs`, `crates/eevee-runtime/src/capability_executor.rs` | Thought/goal IDs, capability registry, authorization envelope | Durable NEED object carrying objective/evidence/failed attempts/artifacts/permissions and selected tier | Create demand, persist, assign worker, simulate loss, resume with the same state | Remove additive demand ledger and route through existing direct capability execution |
| C. Correct worker ladder | `crates/eevee-capabilities/src/types.rs`, `crates/eevee-models/src/lib.rs`, `crates/eevee-runtime/src/core_registry.rs`, routing tests | Current GPT-5.6 logical model bindings | `Local -> Luna -> Terra -> Sol` ordering with bounded escalation and no restart | A Luna failure escalates to Terra with the same execution ID/evidence; Terra escalates to Sol | Revert enum/order/table patch; no persisted IDs change because serialized names remain stable |
| D. Local Presence primary | `apps/desktop/src/presence_gateway.rs`, `apps/desktop/src/conversation_ingress.rs`, `crates/eevee-intelligence/src/providers/lfm.rs`, `apps/desktop/src/intelligence.rs` | Loopback LFM service, immutable serving digest, `ConversationalProvider` | `DynamicLocalPresence` becomes primary; Luna is explicit fallback; Hermes remains non-foundational compatibility only | Valid local health/digest routes text+voice locally; unavailable/mismatched local identity falls back before session pinning; structured output validates | Restore current constructor wiring to Codex Luna primary; provider interface unchanged |
| E. RankForge regression repair | `apps/rankforge/rf/sourcing.py`, `apps/rankforge/tests/test_creator_research.py`, `apps/rankforge/tests/test_sourcing.py` | Existing discovery adapters | Own-channel discovery obeys injected discovery boundary and never escapes deterministic tests | 550 tests + 30 subtests pass twice with network disabled/injected failure | Revert bounded discovery seam only; live pipeline behavior remains behind existing adapter |
| F. Phase 1 lifecycle receipt | `crates/eevee-runtime/src/goal_coordinator.rs`, `crates/eevee-db/src/lib.rs` | Existing goal executor/store | One named no-LLM lifecycle acceptance covering create/persist/pause/restart/resume/verify/complete | Single deterministic test passes and records direct verifier evidence | Test-only rollback; no production schema change |
| G. Voice real-environment closure | `bench/eevee-voice/*`, `apps/desktop/src/ambient_voice.rs`, `crates/eevee-voice/*` | Owner-reviewed recordings, microphone permission, participant consent | Calibrated source/speaker/diarization/addressability/barge-in receipts | Near-zero ambient false responses across specified scenarios and bounded latency | Disable reviewed calibration receipt; deterministic pipeline remains fail-silent |
| H. Mac mini resource closure | `bench/eevee-resource/*`, `apps/desktop/src/resource_monitor.rs`, `crates/eevee-domains/src/resources.rs` | Exact 16 GiB host, installed services | 4/24/72-hour soak receipts and corrected degradation thresholds | No fatal pressure/leaks; Presence/Core/active state survive forced pressure | Revert thresholds to last passing receipt; sampler remains read-only |
| I. Provider/domain closure | Domain adapters under `apps/desktop/src`, `crates/eevee-domains`, `apps/rankforge` | Explicit connectors, credentials by reference, staging/production authority | Meridian, RankForge, remote, marketing, and optional health capabilities connected one at a time | Each connector has its own read/act/verify acceptance; production/spend remain separately gated | Disable capability availability and preserve durable pending state; never delete state or replay uncertain effects |
| J. Installed critical slice | `script/build_and_run.sh`, `bench/eevee-computer/*`, UI/screen/goal/presence modules | A-G complete, installed app permissions | Current installed `Eevee, fix this` flow with induced failure, recovery, independent verification, UI update, and EEVEE-owned report | Exact 16-step scenario passes from real screen through final installed UI; worker claim alone fails | Reinstall last verified signed local bundle; runtime schema stays backward compatible |

## First implementation slice

The first new architecture slice is **A. Persistent thoughts** because it closes an explicit `MISSING` requirement in the Persistent Mind without replacing functioning goals, memory, workers, or UI. It is additive, provider-independent, persists through the existing authoritative `DomainState`, and has a direct no-LLM acceptance. The RankForge regression in increment E is repaired in the same stabilization pass because the current repository cannot be called green while two deterministic tests leak to the network.

## Post-slice implementation record

Implemented on 2026-08-16:

- Added `ThoughtRecord` and `ThoughtRepository` as authoritative `DomainState`, including origin, workspace/project/goal scope, confidence, hypothesis/confirmed/disproven/expired/superseded/promoted lifecycle, unspoken/spoken delivery, interruption value, sensitivity, evidence, expiry, and promotion references.
- Added atomic runtime APIs for recording, confirming, disproving, expiring, superseding, marking spoken, and promoting thoughts. Failed promotion restores the exact pre-mutation domain state.
- Added bounded, workspace/project-aware retrieval into `ConversationContext`. Presence receives at most six relevant non-secret unspoken thoughts; raw repository state is not exposed.
- Added evidence-gated promotion into existing verified memory. An unconfirmed thought cannot create durable memory, and secret-referenced thoughts are rejected.
- Preserved backward compatibility with `serde(default)` on the additive domain and conversation fields.
- Added a SQLite restart acceptance proving that a worker-created unspoken thought survives process reconstruction and is available when Connor later asks, “Eevee, what do you think?”
- Isolated two RankForge sourcing tests from live own-channel discovery so their injected candidate/metadata boundary is deterministic.

Status changes caused by this slice:

| Requirement | Before | After | Verified boundary |
|---|---|---|---|
| 8 — Persistent Mind | PARTIAL | PARTIAL | First-class thoughts now exist; durable cognitive demands remain missing. |
| 9 — Persistent thought objects | MISSING | EXISTS | Lifecycle, restart persistence, bounded retrieval, and verified-memory promotion pass deterministic tests. |
| 25 — Silent thinking | PARTIAL | PARTIAL | Workers now have a durable unspoken-thought destination; automatic ambient-demand creation remains incomplete. |
| 78 / 154 — RankForge recovery/integration | BROKEN | EXISTS | Full RankForge suite passes: 550 tests and 30 subtests. This does not claim current TikTok/YouTube publication delivery. |
| 172 — Engineering standard | PARTIAL | PARTIAL | Local static/build/test gates are green; installed real-room, Mac mini soak, and provider acceptances remain open. |

Post-slice verification:

| Gate | Result |
|---|---|
| `cargo fmt --all` + `git diff --check` | PASS |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS |
| `cargo test --workspace --quiet` | PASS; no failures |
| Thought lifecycle/domain/runtime/SQLite restart tests | PASS, including failed unconfirmed promotion rollback, expiry/spoken/disproven suppression, JSON round trip, restart retrieval, and verified promotion |
| RankForge targeted regression tests | PASS; 2/2 |
| RankForge full suite | PASS; 550 tests + 30 subtests |
| UI lint/typecheck/tests/build | PASS; 100 files and 1,558 tests; production build completed with existing large-chunk warnings |

This slice is code- and persistence-verified. It is not an installed-app, conversational-model, real-room voice, remote-provider, production, publication, or 16 GiB Mac mini acceptance claim.

## Core slices B-D implementation record

Implemented in the same incremental pass:

### B. Persistent cognitive demands

- Added a versioned `CognitiveDemandLedger` to authoritative `CoreRegistryState` rather than leaving NEED routing as a transient model decision.
- A demand retains its goal/execution/workspace/project binding, authorization envelope, objective, success criteria, evidence, thought links, artifacts, worker floor/preference, assignment, attempts, failure-journal references, blocker, and independent verification reference.
- Heavy registered capability executions now create a demand atomically with their goal and execution ledger. A partial demand cannot survive if goal/execution creation rolls back.
- Worker assignment, attempt start/finish, changed-strategy enforcement, escalation, provider-loss release, evidence/artifact addition, thought linkage, and completion are Core-owned mutations.
- An insufficient or failed attempt must link the failure journal. Reusing the same failed approach fingerprint is rejected.
- A worker-completed attempt becomes `awaiting_verification`; only a verified Core ledger record can set `satisfied`.
- SQLite acceptance proves a demand can lose its worker, restart, and be reassigned without losing its ID, objective, or evidence.

### C. Correct worker ladder

- Corrected both authoritative enums and model routing to `Local -> Luna -> Terra -> Sol`.
- Luna now maps to the lightweight `gpt-5.6-luna` route at low effort; Terra maps to the deeper `gpt-5.6-terra` route at medium effort; Sol remains maximum rigor.
- Existing capability contracts were mechanically remapped so their effective rigor does not drop.
- Bumped the Core registry schema to version 2. Version-1 persisted contracts migrate by swapping their historical Luna/Terra names before validation, preserving effective strength and stable IDs.
- Capability tests prove Luna-to-Terra escalation retains the same demand state and failed-attempt history.

### D. Local conversational Presence primary

- Activated the existing `DynamicLocalPresence`; it is no longer dead code.
- Desktop provider order is now verified loopback LFM first, GPT-5.6 Luna second, and legacy hosted compatibility last.
- The selected provider route is pinned per conversation session across text, voice, interrupt, and close operations.
- A route remains pinned while its provider is healthy. If that provider becomes unavailable, loses transport, or violates the structured response contract, Core fails the same authoritative session forward through the configured provider chain with the complete current turn context; it does not restart the conversation or expose provider identity to Connor.
- Luna fallback retains structured capability routing; the legacy compatibility route cannot claim the same Core routing authority.
- The connection status reports local model use when verified and names fallback state without requiring the local service to be mislabeled as hosted.

Live local acceptance on this development machine:

- Pointer: `http://127.0.0.1:8178/`
- Served adapter: `adapters-presence-lfm25-v30-full-balanced-1100`
- Served foundation: `LiquidAI/LFM2.5-1.2B-Instruct-MLX-4bit`
- Served/on-disk adapter SHA-256: `0124ec1c3000b1f68352ce0c6bbce63f4e8769abcb36ace84d5df1cb9351142e` (exact match)
- Real `/v1/chat/completions` turn: PASS; returned a parseable five-field Presence object with `routing_hint: stay_local`.

The live checkpoint is the currently promoted 1.2B adapter, not the preferred 2.6B candidate. Provider activation is verified; 2.6B evaluation/promotion and installed-app conversational acceptance remain separate gates.

Status changes caused by slices B-D:

| Requirement | Before | After | Verified boundary |
|---|---|---|---|
| 3 — Local conversational EEVEE | NEEDS_REDESIGN | PARTIAL | The verified local provider is primary behind `ConversationalProvider`; current promoted checkpoint is 1.2B and installed 2.6B acceptance is open. |
| 8 — Persistent Mind | PARTIAL | EXISTS | First-class durable goals, thoughts, demands, projects, events, capabilities, memory, screen/UI, and workspace state now coexist independently of providers. |
| 11 — Cognitive demands | MISSING | EXISTS | Durable NEED lifecycle, automatic heavy-capability creation, worker reassignment, attempts, evidence, artifacts, permission binding, escalation, and verification gate pass. |
| 12 — Worker hierarchy | NEEDS_REDESIGN | EXISTS | Both capability and model routers enforce Local/Luna/Terra/Sol order. |
| 13 — Escalation | PARTIAL | EXISTS | Same demand ID carries objective, evidence, thoughts, artifacts, authorization, and failed attempts into a stronger tier. |
| 134 — Routing bench | NEEDS_REDESIGN | EXISTS | Ladder order and bounded escalation tests now match the directive. |
| 141 — Conversational phase | NEEDS_REDESIGN | PARTIAL | Local primary and structured live output pass; natural installed-app acceptance remains open. |
| 142 — Worker phase | NEEDS_REDESIGN | EXISTS | Correct tier order now joins the existing isolation, cancellation, heartbeat, and escalation machinery. |
| 170 — Final architecture | PARTIAL | PARTIAL | The three named structural conflicts are closed; permanent-host, real-room, installed critical-slice, and live provider/domain acceptance remain. |

Rollback paths remain bounded: the thought/demand fields are additive; schema-v1 Core state has an explicit migration; provider selection stays behind `ConversationalProvider`; and the prior fallback providers remain configured without becoming Core authority.

## Production worker dispatch and critical recovery closure

A later production-path trace found a gap that the earlier enum and registry tests did not expose: desktop startup still constructed one Sol-only `CodexAgentRuntime`, and every `AgentTaskRequest` used the legacy deep-capability ID. The logical tier table was correct, but the actual provider request ignored it. That is now corrected at the dispatch boundary rather than hidden by the earlier green routing tests.

- `apps/desktop/src/agent_routing.rs` now constructs one provider-neutral runtime with explicit Luna, Terra, and Sol task templates. Their exact bindings are `gpt-5.6-luna`/low, `gpt-5.6-terra`/medium, and `gpt-5.6-sol`/high.
- `TaskLedgerMetadata.worker_tier` is persisted before spawn. `deputy_task_request_with_context` selects its agent ID from that durable tier, so restart and retry cannot silently change the requested rigor.
- Goal-driven content dispatch reads the matching Core demand and passes its preferred tier into the production worker path. Legacy or direct generic dispatch retains the prior Sol fallback.
- The base `eevee.agent.dispatch` capability now declares Luna minimum and Sol preferred; a literal “Eevee, fix this” request therefore creates a real cognitive demand instead of bypassing the demand ledger.
- Deterministic capabilities no longer create orphan demands merely because their metadata prefers a heavy tier. A demand is created only when the execution actually contains worker dispatch.
- A successful dispatch receipt binds the deputy, goal, capability execution, and cognitive demand; starts the attempt; and records the real tier/session.
- Worker success moves the attempt to `awaiting_verification`. Host verification completes the goal and capability, then satisfies the demand with the exact independent verification record.
- Worker failure records a first-class failure-journal entry and finishes the attempt as failed. The bounded deputy retry loop preserves the same goal/execution/demand, changes the approach, escalates Terra to Sol where possible, and resumes the goal without replaying the original tool action.
- Retry lineage, tier, failure evidence, both attempts, and final verification survive persisted-state reconstruction.

The deterministic definitive suite now includes the joined acceptance components for fresh semantic screen reference, real tier-to-provider mapping, induced worker failure, escalation, Core verification, persistence, Presence responsiveness, pinned-session provider fail-forward, and silent ambient reasoning. Result: `37/37` cases passed. This is still not a claim that the installed desktop, real Accessibility/Screen Recording permissions, real provider session, or 16 GiB host completed the physical vertical slice.

The installed runtime then exposed a provider-lifecycle defect not reproduced by the original first-turn test: after a local session was pinned, an HTTP/schema failure stopped that session rather than failing forward. `ConversationIngress` now treats provider unavailability, transport failure, and invalid structured output as recoverable component failures at both the initial and pinned routes. Core keeps the authoritative session ID, passes the complete current turn to the next configured provider, and pins that successful route for later turns. Interrupted and invalid owner turns still fail closed. Three focused tests cover initial malformed output, pinned local failure, and pinned reasoning-provider failure; the pinned-session case is now part of the definitive gate.

The adjacent local Presence service was hardened without restarting the currently serving process: a missing `speak` or `display` key is repaired only when the other presentation channel is already a string, by restoring the absent channel as an empty string. This invents no owner-facing text and no executable intent, while the existing validator still rejects a response with no presentation content. The same audit found 49 duplicate input fingerprints in the evolving Presence corpus, including training inputs identical to held-out conversation-repair cases with different targets. Training prompts were paraphrased while exact holdouts remained unchanged; the complete Presence pipeline suite now passes `9/9` with zero duplicate input fingerprints. These service/corpus source changes take effect on a future controlled Presence restart or training run; the currently served promoted adapter was deliberately not interrupted.

## Silent ambient reasoning closure

The remaining deterministic gap in requirement 25 is now implemented without turning ambient capture into indiscriminate surveillance or owner-facing worker narration.

- `cognition.background_reasoning` is a registered read-only capability with Luna as both minimum and preferred tier. Its authorization envelope permits only local read effects and explicitly denies writes, network reads, communication, publication, spending, production, destructive actions, emergency transport, and related consequential effects.
- The live ambient ingress makes its source, speaker, consent, addressability, and emergency decision from the same PCM-derived turn. Only exact `live_room` input at full source confidence, attributed to Connor or a consented other participant, can be eligible. Addressed turns, emergency-armed turns, playback/remote/unknown sources, and unconsented other-person speech remain ineligible.
- A conservative problem signal creates or joins one durable cognitive demand per workspace/project and ten-minute window. Context is bounded to twelve consent-eligible turns; credential-shaped phrases are removed before worker context is assembled.
- Goal, capability execution, cognitive demand, and authorization state are persisted before dispatch. Persistence failure atomically restores all four ledgers, and repeated evidence joins the existing demand rather than creating an unbounded worker loop.
- Silent deputies produce neither progress check-ins nor completion narration. Their result is captured as a private, low-interruption, seven-day `BackgroundReasoning` thought with `Unspoken` delivery and a direct link to the originating demand. Later conversation can retrieve it through the existing bounded thought context.
- The desktop command returns a structured `silent_thinking` receipt for diagnostics, but this path emits no speech turn. Worker output is delivered to the Persistent Mind, not to Connor.

Status changes caused by this slice:

| Requirement | Before | After | Verified boundary |
|---|---|---|---|
| 25 — Silent thinking | PARTIAL | EXISTS | A consent-gated ambient problem creates a durable read-only Luna demand; its worker result becomes an unspoken persistent thought with no progress or completion report. |
| 98 / 99 — Proactivity engine and triggers | EXISTS | EXISTS | Ambient problem reasoning now enters the existing event-driven machinery through a typed capability and demand instead of polling the conversational model. |
| 160 — Ambient context test | PARTIAL | PARTIAL | Deterministic source/speaker/consent joining, silent demand creation, and later thought availability pass; a consented real three-person room acceptance is still external. |

The failure acceptance covers duplicate suppression, terminal-window suppression, credential filtering, non-local/unconsented rejection, atomic persistence rollback, and a completed worker result becoming an unspoken thought. This is code- and persistence-verified, not a claim that diarization, real-room false-response rate, acoustic latency, or later installed conversational delivery has passed on physical input.

## Checkpoint-neutral Presence pipeline and pinned 2.6B candidate input

The adjacent Presence data/training/evaluation/serving/promotion pipeline no longer treats the currently promoted 1.2B checkpoint as a global architectural constant.

- The compatibility default remains `LiquidAI/LFM2.5-1.2B-Instruct-MLX-4bit`, so all existing promoted evidence stays valid. New datasets can bind a different safe provider/repository identity without changing Core or the desktop provider interface.
- Revision-bound candidates require a full 40-character commit ID. The preferred input is `LiquidAI/LFM2.5-2.6B-MLX-4bit` at commit `04efa23776ce61ec34ec95ec34c859854c89542b`; movable branch names and local paths are rejected.
- Training resolves the exact cached commit and records the portable provider identity plus immutable revision in the resulting adapter. Evaluation, materialization, serving, live verification, and promotion require the dataset, adapter, candidate, and evaluation identities to agree.
- Runtime streams and verifies the cached foundation-weight digests before loading a revision-bound adapter. Serving also rechecks adapter weights, adapter configuration, and the candidate receipt against promotion evidence. Cross-foundation, cross-revision, changed-cache, and changed-receipt tests fail before mutation or model loading.
- The desktop `ConversationalProvider` bridge now derives the active model, optional immutable revision, adapter digest, and weight digest from the verified promoted identity. The health check rejects a mismatched model or revision before routing a turn, while the current unpinned 1.2B promotion remains backward compatible.
- The full pinned corpus is `data/presence-v38-lfm25-26b-pinned-full-balanced`: 1,789 unique examples, 1,366 train / 172 validation / 251 unchanged test, with leakage and target-context-copy checks passed. The immutable test SHA-256 is `6ccc71c6f7730aedf734c7c915efdbf28808c60334e5e1c41fb787de9761801d`.
- The largest fully supervised training row is 1,175 tokens under the pinned 2.6B tokenizer. The trainer rejects the previous 1,024-token default for this corpus rather than truncating an answer; a run must use at least 1,175 tokens.
- The official 1,583,152,892-byte 4-bit MLX weight is cached locally with SHA-256 `ef350b75815752f8bff8c064c9fc8bd8b5709577d72943436852013d2bcd4691`.
- The broader brain regression gate passes 256/256 script tests and 13/13 Presence tests. Two newly registered stable benchmark suites also now have explicit non-training failure ownership, preventing deterministic Core or real-soak failures from being mislabeled as fine-tuning data.

The 2.6B checkpoint is downloaded and its training input is ready, but it is not trained, evaluated, served, promoted, or installed. The guarded load preflight currently observes 47% free memory against the configured 60% minimum and therefore correctly refuses a second local model load; the auditable blocked receipt is `artifacts/presence/lfm25-26b-base-preflight-2026-08-16.json`, and no evaluation receipt was created. The live 1.2B Presence process and `SERVING` pointer remain unchanged and healthy. This resource failure is not bypassed and is not a 2.6B acceptance claim.

Status impact:

| Requirement | Previous | Current | Verified boundary |
|---|---|---|---|
| 3 / 141 — Local conversational Presence | PARTIAL | PARTIAL | Provider and checkpoint interfaces are now swappable and the preferred 2.6B artifact is pinned locally; behavioral and installed promotion gates remain open. |
| 4 / 5 — Presence training and personality | PARTIAL | PARTIAL | Full pinned corpus and fail-closed pipeline pass; no 2.6B model behavior has been observed yet. |
| 119 — Provider abstractions | PARTIAL | PARTIAL | The active Presence pipeline is no longer foundation-hardcoded; unrelated provider acceptances remain open. |
| 168 — Truthfulness | PARTIAL | PARTIAL | A downloaded checkpoint and prepared corpus are recorded separately from trained, evaluated, served, promoted, installed, and owner-visible acceptance. |

## Owner-facing identity cleanup

The default execution and Mission Control surfaces now present background work as EEVEE-owned tasks instead of a second cast of assistants.

- The execution drawer is labeled `Background work`, identifies each run as `EEVEE-managed`, and retains lifecycle, attempt, budget, cost-availability, blocker, and independent-evidence state without rendering exact worker IDs or versions.
- Mission Control uses `ACTIVE WORK` and `TASK-*` labels. It never falls back to a worker ID as the task title.
- Routing status counts dispatched tasks rather than workers. Crew process availability no longer reveals a worker PID, and the ambient camera diagnostic no longer exposes provider terminology.
- Internal worker IDs, versions, PIDs, and provider records remain available to Core/audit code; only the default owner-facing projection changed.

Focused UI acceptance passes 50/50 tests. The complete UI gate passes 100 files / 1,558 tests, lint, typecheck, and production build. The rollback path is presentation-only: revert these UI projections without changing persisted execution state or provider routing.

## Health capability and connector seam

The conditional Health architecture is now registered without hallucinating access to Apple Health or any other medical-data source.

- `eevee.health.read_data` is a typed, read-only connector boundary for `ecg`, `heart_rate`, and `sleep`. Inputs are limited to one connector, one explicit resource reference, and an optional increasing window of at most 366 days.
- The general tool receipt contains only the data kind, connector/resource references, opaque local artifact reference, source receipt, lowercase SHA-256, sample count, and capture time. Its closed schema rejects raw sample payloads, and audit behavior is metadata-only.
- Credential-shaped resource references are rejected. The tool cannot diagnose, contact anyone, invoke emergency actions, or expand its selected resource/window.
- All five directive examples are registered: `health.get_ecg`, `health.get_heart_rate`, `health.get_sleep`, `health.show_trends`, and `health.review_ecg`. Fetches stay local-tier; trend/review analysis requires Terra/Sol policy as defined, uses the Health Surface, and retains independent verification.
- The tool has no registered executor and is therefore unavailable. Unavailable Health capabilities are excluded from conversational discovery, and an attempted capability activation fails until the exact connector executor exists.
- Installed acceptance initially failed: `Can you access Apple Health data right now?` produced the unrelated line `Correction: no active read-only view; selected object is the health screen.` Unavailable capabilities were correctly hidden from execution, but their missing-access reason was also hidden from Presence, allowing stale UI context to dominate.
- Core now owns the channel-neutral match for a strongly relevant unavailable availability/action request. Unavailable registrations stay outside executable discovery; the desktop Presence adapter only translates Core's typed capability ID and missing-access reason into EEVEE's voice. This exposes no capability ID, provider, or worker identity, does not intercept factual questions such as `What is an ECG?`, and keeps the capability unselectable and unexecutable.
- Installed acceptance now passes against the rebuilt application: the same prompt returns `Health data access: unavailable — no verified connector for Apple Health data.` The normal installed Presence path remains intact: `Eevee, are you there?` returns `Here.`

Focused connector, registry, discovery, policy, and activation-failure tests pass. The complete Rust workspace and clippy gates remain green. This closes the missing capability/tool interface, not live health-data access, medical interpretation acceptance, or emergency authorization.

## Final verification closeout

The final tree was rebuilt and retested after all five slices and the RankForge stabilization. The corrected worker ladder exposed two stale legacy seat-router assertions; the assertions and ignored live-test expectation now match the authoritative routing semantics, and the complete workspace gate is green.

| Gate | Final result |
|---|---|
| `cargo build --workspace --quiet` | PASS |
| `cargo test --workspace --quiet` | PASS; 2,572 passed, 46 ignored, 0 failed |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS |
| Desktop UI lint | PASS; zero warnings |
| Desktop UI tests | PASS; 100 files, 1,558 tests |
| Desktop UI typecheck + production build | PASS; existing large-chunk warnings remain non-fatal |
| RankForge full suite | PASS; 550 tests, 30 subtests |
| Definitive deterministic suite | PASS; 37/37 cases, including induced failure, escalation, independent verification, restart reconstruction, pinned-session provider fail-forward, and silent ambient reasoning |
| `./script/build_and_run.sh --verify` | PASS; all-feature Rust/UI/RankForge/shell/voice-verifier gates, signed `E.E.V.E.E.app`, and signed `E.E.V.E.E_0.1.4_aarch64.dmg`; nothing installed or launched |
| Installed app deployment | PASS; rollback-protected `./script/build_and_run.sh run` rebuilt, signed, installed, byte-verified, and launched exactly one `/Applications/E.E.V.E.E.app` process; all recorded project-health stages passed |
| Installed app identity | PASS; bundle `com.eevee.desktop` version `0.1.4`, strict deep signature verification, PID 60576 at the installed executable path, and exact installed/built arm64 executable SHA-256 `551547ed5f29b0038d6b7a2e2b8b5b20af81efd350e4268e497fe1f923da7f99` |
| Installed conversational smoke test | PASS; the exact installed executable returned `Here.` for `Eevee, are you there?` and the deterministic fail-closed Health receipt for `Can you access Apple Health data right now?`; the live verified 1.2B Presence service remained primary |
| Presence service/corpus source gate | PASS; 13/13 Presence tests plus 256/256 adjacent brain script tests; zero duplicate input fingerprints; current server intentionally not restarted |
| Computer control benches | PASS; deterministic controller 55/55 and current hash-bound isolated real-browser receipt 17/17 |
| Domain/control bench receipts | PASS; voice simulation 51/51, emergency simulation 29/29, architecture 14/14, memory 29/29, messaging 19/19, email 12/12, Meridian 26/26, and RankForge 37/37 |
| `git diff --check` | PASS |
| Requirement-map integrity | PASS; requirements 1-173 appear exactly once in the baseline map |

The release was installed and its exact executable is live. Rendered UI inspection remains blocked while the Mac is locked, so the installed process receipt does not by itself close the owner-visible critical slice. The separately listed external acceptances also remain open: the 16 GiB Mac mini soak, preferred 2.6B conversational-model promotion, consented real-room voice bench, and live remote/provider/production receipts.
