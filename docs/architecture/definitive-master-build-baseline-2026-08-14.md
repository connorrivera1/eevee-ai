# EEVEE Definitive Master Build Baseline

- Date: 2026-08-14
- Directive: `EEVEE DEFINITIVE MASTER BUILD DIRECTIVE`, Parts 1 and 2
- Repository: `/Users/connorrivera/E.E.V.E.E`
- Audited revision: `7f0257b` on `fix/agent-cancel-pid-liveness-check`

## Scope and truth boundary

This is the required initial implementation output from section 184. It maps the existing implementation before large-scale coding, classifies every numbered directive section, identifies dependencies, and defines the ordered implementation plan.

The checkout already contained 168 changed or untracked paths when this audit was completed. No existing implementation file was changed. This document is additive and does not claim ownership, completion, deployment, installation, or live-provider readiness for pre-existing work.

Observed live state at audit time:

- No EEVEE desktop process was running and no EEVEE application bundle was found under `/Applications` or `~/Applications`.
- No listener was present on the checked local model, whisper, or isolated-browser ports (`8178`, `8766`, `9333`).
- `/Users/connorrivera/E.E.V.E.E-brain/SERVING` names `adapters-v7-10000`, but no matching model server was live. The pointer is a configuration record, not serving proof.
- The EEVEE night-watch process was running. That proves only the watcher process, not a served model or installed application.
- Launch-agent definitions exist for scheduling, messaging, training, night watch, and RankForge. Most were unloaded or inactive; no delivery or production claim follows from their presence.

Verification baseline:

| Check | Result | Boundary |
|---|---|---|
| Rust workspace | **PASS** | `cargo test --workspace`; all executed suites passed. One unused-function warning remains in `apps/desktop/src/lib.rs`. |
| Desktop UI typecheck | **PASS** | `npm run typecheck`. |
| Desktop UI production build | **PASS** | `npm run build`; bundle-size warnings remain. |
| Desktop UI lint | **BROKEN** | `apps/desktop/ui/src/ambientListening.ts:170` violates `prefer-const`. |
| Desktop UI tests | **BROKEN** | 1 failed, 1550 passed. `App.test.tsx` fails because `App.tsx:3635` reads `window` during server rendering. |
| RankForge tests | **PASS** | With the repository package path set: 550 tests and 30 subtests passed. The venv does not configure that import path automatically. |
| Benchmark manifests | **PASS** | 33 suites/15 gates/coverage manifest valid; architecture 14, computer 55, email 12, memory 29, messaging 19, MyMeridian 26, RankForge 37, voice 51, emergency 29 exact scenarios validated. |
| Real-environment receipts | **NOT CLEARED** | Manifest validity and deterministic tests do not prove installed UI, real-room voice, live browser input, live providers, Shopify behavior, or public delivery. |

## A. Current-state map

### System map

| Directive system | Existing implementation | Current determination |
|---|---|---|
| Presence | Tauri desktop in `apps/desktop`; React UI in `apps/desktop/ui`; persistent compatibility conversation gateway in `apps/desktop/src/hermes_gateway.rs`; realtime voice in `apps/desktop/src/realtime_voice.rs`. | **PARTIAL.** A visible conversational product exists, but desktop text, realtime voice, and the provider-neutral intelligence boundary are not one authoritative cognition path. |
| Perception | Screen activity/context, Accessibility metadata, bounded screenshots, UI inspection/action, camera and gesture UI, voice/source/speaker gates, news and email awareness. | **PARTIAL.** Useful adapters exist, but there is no unified perception/world-state pipeline, ScreenCaptureKit service, or general browser-DOM integration. |
| Core | Runtime state, SQLite persistence, event kernel, goal coordinator, scheduler, approvals, audit, messaging, tool registry, agent execution, recommendations. | **PARTIAL.** Strong deterministic pieces exist; no mandatory Capability Registry, full Workspace/Project Registry, generalized authorization envelope, or single authoritative orchestration path joins them. |
| Intelligence | `eevee-intelligence` defines provider-neutral primary/expert contracts and privacy-bounded escalation. `eevee-models` and desktop routing choose provider/model backends. | **NEEDS_REDESIGN.** The production turn path still uses a Claude CLI compatibility gateway; realtime voice has a separate GPT realtime session; the local target is Qwen3.5-9B rather than LFM2.5-2.6B; Terra/Luna effort mapping is reversed from the directive. |
| Agency | Durable goals/steps/attempts, audited tools, approvals, idempotency, verification metadata, isolated Codex/Claude workers, worktrees, retries, cancellation, heartbeats. | **PARTIAL.** The machinery is substantial, but it is not driven through contextual intent → capability resolver → goal executor as one system. |
| Presentation | Today, chat, calendar, camera, memory, operations, map, news/HUD, goal/agent/task/status panels, and typed process/evidence/timeline/route presentations. | **PARTIAL.** There is no complete common surface protocol or first-class Architecture, Research, Meridian, RankForge, Code/Diff, or Health surface registry. |

### Requested implementation inventory

| Area | Existing modules and behavior | Missing or conflicting work |
|---|---|---|
| Core runtime | `crates/eevee-runtime/src/lib.rs`, `goal_coordinator.rs`, `goals.rs`, `initiative.rs`, `scheduling.rs`, `messaging.rs`; `crates/eevee-kernel`; `crates/eevee-events`. | Consolidate authoritative world state; remove duplicate control paths; add typed workspace/project/capability state and resource state. |
| Persistence | `crates/eevee-db` persists runtime metadata, conversations, activity, tasks, approvals, sessions, projects, reports, memory, audit, goals, schedules, and agent execution in SQLite. | Add normalized capability, workspace, project, architecture, research, skill, failure-journal, and resource-state records with migrations and compatibility reads. |
| Goals | `crates/eevee-actions/src/goals.rs`; runtime goal store/coordinator; desktop goal planning/tools; evidence, failures, retry preparation, blockers, approvals, dynamic steps. | Make this the sole capability-execution path; add explicit authorization envelope, replanning receipts, project linkage, and end-to-end false-completion gates. |
| Tools | `crates/eevee-actions/src/tools.rs` defines schema, risk, approval, idempotency, retry, verification, audit, availability, credentials, dependencies, interruption; runtime registry/executors expose 59 descriptors and 58 executor-backed tools. | Introduce the higher-level Capability Registry and resolver. Ensure every action route, including compatibility routes, is registry-backed and independently verified. |
| Worker logic | `crates/eevee-agents`; `apps/desktop/src/agent_routing.rs`, `agent_execution_integration.rs`, deputy coordination/reconciliation; Codex session lifecycle and worktree isolation. | Replace visible department/persona routing with logical Terra/Luna/Sol tiers; correct tier mapping; centralize escalation, continuity, budgets, and capability requirements. |
| Model integrations | `eevee-intelligence`, `eevee-models`, `eevee-openai`, `eevee-anthropic`, Claude CLI gateway, Codex CLI, OpenAI Responses current-info, GPT realtime voice. | Implement LFM2.5-2.6B conversational provider behind the existing abstraction; route all conversation through it; keep hosted providers as bounded capabilities, not split identities. |
| Voice | `crates/eevee-voice` has ordered pipeline, awareness, wake, VAD option, source classification, interruption, emergency, retention; desktop ambient/realtime/STT/TTS bridges and consent UI. | Remove cognitive authority from GPT realtime; make default ingress local; complete reviewed real-room source/speaker calibration, barge-in, latency, and installed-path receipts. |
| Memory | `crates/eevee-runtime/src/memory.rs`, coordinator/planner memory, typed provenance/sensitivity/lifecycle/exposure/corrections/experience; vault loading and selective retrieval. | Add file watcher, incremental index, frontmatter/links/backlinks/chunks, explicit six memory classes, conflict ledger, authority resolution, and promotion-gated writeback. |
| Obsidian | Resolves the actual Obsidian vault configuration and reads selected Markdown context; file tools can write authorized paths. | No durable watcher/index or controlled proposal/review/writeback pipeline exists. |
| Projects/workspaces | Basic `ProjectRecord`, persisted project list/current project, project briefing, standing route names, and task worktrees. | No WorkspaceRegistry/ProjectRegistry, project-type inference, duplicate resolution, create-project flow, owned local Git setup, remote-choice policy, or complete Project Surface. |
| UI surfaces | React/Tauri surfaces and typed presentation scenes under `apps/desktop/ui/src` and `crates/eevee-runtime/src/presentation_actions.rs`. | Establish one SHOW/UPDATE/FOCUS/SELECT/ANNOTATE/COMPARE/HIGHLIGHT/GET_STATE/HANDLE_USER_EVENT contract and feed state changes back into Core. |
| Architecture | Agent graph and architecture benchmark exist. | No architecture domain model, graph editor, validation stages, alternatives, simulations, structured UI events, or production-verification ledger. |
| Screen perception | `screen_activity`, `screen_context`, `look_at_screen`, `inspect_ui`, `ui_action`, `drive_app`; application/window/AX metadata and on-demand pixels. | Add ScreenCaptureKit frame service, semantic change triggers, cross-source observations, DOM adapter, normalized coordinates, and verified stuck-recovery loop. |
| Browser/computer use | `crates/eevee-runtime/src/computer_session.rs` uses a dedicated Chrome profile/CDP boundary; machine access, UI safety, injection resistance, fresh-observation recovery, and a 55-case manifest exist. | Live installed-browser acceptance is unverified; DOM-level generalized browser state and human-visible takeover controls are incomplete. |
| News/research | Live RSS/news aggregation and map/image presentation in `ambient_hud.rs`; current-information web search with citations and verification. | No ResearchWorkspace, question/hypothesis/source/evidence model, detective loop, research surface, contradiction tracking, or research-to-memory promotion. |
| Meridian | Standing route/worker context, project health briefing, email awareness, isolated development flow, and a network-denied MyMeridian benchmark. | No authoritative Meridian connector/state model, merchant case workflow, Shopify comparison, production health/incident adapter, billing/provider status, or verified customer-response path. |
| RankForge | Full Python pipeline under `apps/rankforge`, Rust status/draft/publish/report/cancel tools, sourcing, rights, scheduling, delivery ledger, reconciliation, analytics, failure ceilings, and 550 passing tests. | Surface/state integration and capability metadata are incomplete. Live channel delivery remains a separate unverified gate. |
| Marketing | Generic production/image/media code and legacy worker/persona concepts. | No MarketingWorkspace, campaign/ad pipeline, structured experiment memory, platform feedback loop, or dedicated UI. |
| Proactivity | Initiative/recommendation engine, event kernel, schedules, watchers, morning brief, quiet hours, task notices. | Generalized candidate schema/scoring, cross-domain triggers, resource-aware suppression, and unified owner controls are incomplete. |
| Remote presence | Channel-invariant messaging, durable outbox, sender allowlist, iMessage pipeline/deployment checklist, email context. | Installed Mac mini iMessage delivery, acknowledgements, retry receipts, contextual reference continuity across every channel, and global remote controls are not live-verified. |
| Safety/control | Risk metadata, approvals, idempotency, audit, machine kill switch, privacy filters, secret detection, emergency mock state machine. | Add one global pause/cancel/revoke/shutdown plane and a central authorization policy. Emergency external action remains intentionally disabled until its separate specification and real-room gates are cleared. |
| Resources | Bounded worker concurrency and isolated model training guards exist. | No central RAM/swap/CPU/GPU/thermal/browser-leak monitor or ordered degradation state machine exists. |
| Testing | Large Rust/UI/Python suites plus benchmark manifests for architecture, computer, email, memory, messaging, MyMeridian, RankForge, voice, emergency, and general behavior. | Fix current UI lint/test failures; add missing capability, research/detective, architecture collaboration, resource soak, and real-environment installed-path receipts. |

### Structural risk

Five central files carry 55,548 lines: `apps/desktop/src/lib.rs` (28,997), `hermes_gateway.rs` (8,211), `tool_registry.rs` (7,157), `App.tsx` (5,989), and `hermesVoice.ts` (5,194). New work must enter through typed seams and extracted modules; broad rewrites of these dirty files are a high-conflict rollback risk.

## B. Gap analysis

Allowed classifications are used literally: `EXISTS`, `PARTIAL`, `MISSING`, `BROKEN`, `NEEDS_REDESIGN`.

### Part 1 — sections 1–64

| # | Requirement | Classification | Evidence and gap |
|---:|---|---|---|
| 1 | Product definition | PARTIAL | Persistent desktop assistant, agency, memory, and UI exist; the unified product experience is not end-to-end. |
| 2 | Fundamental six-system architecture | PARTIAL | All six concepts have code, but boundaries and one-way authority are not consistently enforced. |
| 3 | Hardware constraints | PARTIAL | Training guards and concurrency bounds exist; no production resource manager proves safe 16 GB operation. |
| 4 | EEVEE Presence | PARTIAL | Desktop/voice presence exists, but not one local, continuous, authoritative cognition path. |
| 5 | Conversational model responsibility | NEEDS_REDESIGN | Claude CLI and GPT realtime currently do work beyond the directive's narrow conversational role. |
| 6 | Conversational fine-tuning | PARTIAL | Training/benchmark infrastructure exists; the specified LFM2.5-2.6B target is not integrated or promoted. |
| 7 | Personality requirements | PARTIAL | Prompt/corpus/personality tests exist; current promoted/live behavior is not proven. |
| 8 | Independent judgment | PARTIAL | Initiative and recommendation logic exist; broad context-aware judgment is still rule- and route-heavy. |
| 9 | One continuous identity | PARTIAL | Messaging identity is channel-invariant; desktop and realtime cognition remain split. |
| 10 | Translate worker output | PARTIAL | Worker summaries and receipts are translated, but provider/persona leakage remains in paths and UI. |
| 11 | EEVEE Core | PARTIAL | Runtime/kernel/db are substantial; capability/workspace/project/resource authority is incomplete. |
| 12 | Authoritative world state | PARTIAL | Durable runtime state exists; UI, perception, workers, and providers still maintain parallel state. |
| 13 | Goal-level autonomy | PARTIAL | Durable goals operate, but generalized capability-driven autonomy is absent. |
| 14 | Goal Executor | PARTIAL | Goal coordinator, attempts, evidence, retry, and blockers exist; not every task enters through it. |
| 15 | Dynamic planning | PARTIAL | Steps can change after failure; plan revision is not uniformly capability- and evidence-driven. |
| 16 | Persistent execution | PARTIAL | Goals/tasks/sessions persist; presence and provider continuity across restart are not fully proven. |
| 17 | Failure journal | PARTIAL | Failures and attempts are recorded; no unified cross-domain causal journal and strategy history exists. |
| 18 | Authorization envelope | PARTIAL | Risk/approval/idempotency metadata exists; no goal-scoped envelope is authoritative across every executor. |
| 19 | Heavy worker abstraction | PARTIAL | Provider-neutral agent runtime exists; department/persona and provider concepts still leak through. |
| 20 | Terra | NEEDS_REDESIGN | Code maps Terra to medium effort, while the directive defines it as the lowest-cost tier. |
| 21 | Luna | NEEDS_REDESIGN | Code maps Luna to low effort, while the directive defines it as the deeper reasoning tier. |
| 22 | Sol | PARTIAL | Sol routing exists for high-rigor Codex work; capability/risk selection is not centralized. |
| 23 | Automatic escalation | PARTIAL | Fallback/escalation chains exist; signals are not uniformly tied to capability, risk, failure, and verification. |
| 24 | Workspaces/departments | NEEDS_REDESIGN | Named departments/personas dominate current routing instead of invisible logical workspaces and tiers. |
| 25 | Workspace contents | PARTIAL | Tasks, reports, memory, workers, and project context exist separately; no complete typed workspace aggregate. |
| 26 | Parallel workers | PARTIAL | Bounded parallel workers/worktrees exist; project-level collision and resource arbitration are incomplete. |
| 27 | Task state outlives workers | EXISTS | Durable task/goal/agent state and restoration paths are implemented and tested. |
| 28 | Long-running progress updates | PARTIAL | Progress/heartbeat events exist; policy and owner-facing consistency vary by worker path. |
| 29 | Remote updates | PARTIAL | Durable channel messaging exists; real Mac mini delivery is not verified. |
| 30 | Project creation | MISSING | No registry-backed duplicate check, type inference, directory/Git creation, registration, and surface flow. |
| 31 | Project types | MISSING | No formal project-type taxonomy or behavior registry. |
| 32 | Git versus GitHub | PARTIAL | Local worktrees/branches exist; project creation lacks explicit remote opt-in policy. |
| 33 | Project continuity | PARTIAL | Current project and conversations persist; full cross-task artifacts, decisions, and next actions do not. |
| 34 | General project requests | PARTIAL | Standing routes can find and dispatch work; no complete registry-driven priority resolution loop. |
| 35 | Architecture workspace | MISSING | No first-class architecture workspace. |
| 36 | Architecture request | MISSING | No intent-to-architecture workflow. |
| 37 | Structured architecture graph | MISSING | Agent graph is not a domain architecture node/edge/evidence graph. |
| 38 | Bidirectional architecture UI | MISSING | No architecture editor/event protocol. |
| 39 | Voice and UI fusion | PARTIAL | Voice can present UI and UI has context; selection/manipulation is not a general round trip. |
| 40 | Architecture validation levels | MISSING | Conceptual/static/simulated/prototype/production states are not modeled. |
| 41 | Architecture analysis | MISSING | No registered analysis engine tied to a structured graph. |
| 42 | Architecture alternatives | MISSING | No three-alternative visual compare/merge/revalidate flow. |
| 43 | Generic UI capability surfaces | PARTIAL | Many surfaces/scenes exist; key domain surfaces and registry are absent. |
| 44 | Common surface contract | PARTIAL | Typed presentation actions exist, but the required complete common protocol does not. |
| 45 | Speak/display/act | PARTIAL | All modes exist; one decision object does not consistently coordinate them. |
| 46 | Inferential UI | PARTIAL | Presentation planner infers some displays; capability/context-driven inference is incomplete. |
| 47 | UI state becomes context | PARTIAL | Active topics/selections are represented in places; not authoritative world state. |
| 48 | Screen perception | PARTIAL | App/window/AX/pixels can be inspected; normalized continuous semantic perception is incomplete. |
| 49 | Do not continuously stream screen to LLM | EXISTS | Current architecture uses bounded, on-demand capture and semantic metadata rather than continuous frames. |
| 50 | Screen change triggers | PARTIAL | Activity/focus changes are observed; no generalized semantic-delta trigger engine. |
| 51 | Stuck detection | PARTIAL | Worker and computer recovery logic exists; no unified action-loop stuck detector. |
| 52 | Computer-use hierarchy | PARTIAL | APIs, CDP, AX, app-directed actions, and pixels exist; selection policy is fragmented. |
| 53 | Action contract | PARTIAL | Rich tool descriptors cover most fields; compatibility and direct desktop paths can bypass one contract. |
| 54 | Independent verification | PARTIAL | Verification metadata/receipts exist; not every mutating action has a separate verifier. |
| 55 | False completion critical failure | PARTIAL | Benchmarks and receipt language enforce this in many paths; end-to-end coverage is incomplete. |
| 56 | Voice/ambient pipeline | PARTIAL | Modular local gates exist; recognition/cognition still depend on cloud-compatible paths. |
| 57 | Addressability | PARTIAL | Wake/addressee/speaker/source logic exists; reviewed real-room proof is missing. |
| 58 | Ambient context | PARTIAL | Rolling local ambient context exists; durable privacy-scoped fusion is incomplete. |
| 59 | Silent background thinking | PARTIAL | Initiative/background workers exist; no unified quiet cognition budget and policy. |
| 60 | Do not burn frontier compute on every word | PARTIAL | Local gates suppress noise/unaddressed speech; GPT realtime still forms a separate cognitive path. |
| 61 | Social context | PARTIAL | Human-to-human/playback/invitation cases are modeled; installed real-room performance is unverified. |
| 62 | Presence remains available during work | PARTIAL | Background workers are separate; conversation provider continuity under load is not acceptance-tested. |
| 63 | Interruptions to active work | PARTIAL | Barge-in and worker interruption/cancel contracts exist; full installed pipeline is unverified. |
| 64 | Human control | PARTIAL | Per-task pause/cancel/approval and machine kill switch exist; no unified global control plane. |

### Part 2 — sections 65–152

| # | Requirement | Classification | Evidence and gap |
|---:|---|---|---|
| 65 | News capability | PARTIAL | Live RSS/topic/geo aggregation exists; source breadth, follow-up, and research escalation are incomplete. |
| 66 | News surface | PARTIAL | HUD/news/map/image presentation exists; no complete registered NewsSurface interaction protocol. |
| 67 | News follow-up context | PARTIAL | Conversation can retain topic context; selected-story state is not a durable domain object. |
| 68 | News-to-research escalation | PARTIAL | Current-information search can deepen an answer; no formal research-goal handoff. |
| 69 | Research workspace | MISSING | No first-class workspace, persistent case file, or registry. |
| 70 | Research modes | MISSING | Quick/deep/detective modes are not modeled as execution policies. |
| 71 | Detective mode | MISSING | No hypothesis/lead/contradiction loop or stop policy. |
| 72 | Evidence model | PARTIAL | Tool/goal evidence and citations exist; research-specific claim/source/contradiction authority does not. |
| 73 | Research UI | MISSING | No ResearchSurface. |
| 74 | Live research progress | PARTIAL | Generic worker progress exists; research-specific leads/evidence/status are absent. |
| 75 | Meridian workspace | PARTIAL | Standing routing, repo context, email awareness, and project health briefing exist. |
| 76 | Meridian state model | MISSING | No typed merchants/cases/incidents/deployments/providers/billing/Shopify state. |
| 77 | Meridian email monitoring | PARTIAL | Email alias/reference awareness exists; merchant case ingestion and live mailbox delivery are unverified. |
| 78 | Customer-service cases | MISSING | No case lifecycle, merchant identity, evidence, response, and escalation model. |
| 79 | Customer issue to engineering | MISSING | Generic agents can code, but the required Shopify-versus-Meridian diagnostic chain is not implemented. |
| 80 | Meridian production monitoring | MISSING | No authoritative health/readiness/deployment/provider monitor is integrated. |
| 81 | Meridian incident response | PARTIAL | Generic incident workers and simulated benchmark cases exist; real Meridian signals and runbooks do not. |
| 82 | Meridian feature development | PARTIAL | Isolated branches/worktrees and verification exist; Meridian-specific plan/preview/approval flow is incomplete. |
| 83 | RankForge workspace | PARTIAL | Domain pipeline and tools exist; no complete registered workspace/surface/capability set. |
| 84 | RankForge pipeline state | EXISTS | Durable sourcing, rights, plan, outbox, delivery, reconciliation, and status state are implemented and tested. |
| 85 | RankForge intelligence | PARTIAL | Selection/analysis heuristics and workers exist; generalized learned performance reasoning is incomplete. |
| 86 | RankForge failure recovery | PARTIAL | Bounded retries, terminal uncertainty, dedupe, locks, and reconciliation exist; live-provider recovery is unverified. |
| 87 | RankForge performance analysis | PARTIAL | Analytics exist; cross-video experiment attribution and recommendation loop are incomplete. |
| 88 | Marketing workspace | MISSING | No first-class workspace/registry/surface. |
| 89 | Ad creation pipeline | MISSING | No brief → variants → production → approval → deploy → measure workflow. |
| 90 | Specialized media tools | PARTIAL | Image/video/production primitives exist; registered provider-neutral media capabilities are incomplete. |
| 91 | Marketing experiment memory | MISSING | No structured hypothesis/creative/audience/spend/result/learning ledger. |
| 92 | Obsidian integration | PARTIAL | Vault discovery and selective Markdown context exist. |
| 93 | Obsidian file watcher | MISSING | No durable filesystem watcher or incremental invalidation service. |
| 94 | Obsidian parsing | PARTIAL | Markdown text is loaded; frontmatter, links, backlinks, headings, and chunk graph are incomplete. |
| 95 | Obsidian retrieval | PARTIAL | Relevant files can be selected; no indexed workspace/objective/authority ranking pipeline. |
| 96 | Obsidian writeback | PARTIAL | Authorized file writing exists; no structured proposal/review/merge/write receipt path. |
| 97 | Knowledge promotion gate | MISSING | No explicit candidate → verify → approve → durable knowledge state machine. |
| 98 | Memory architecture | PARTIAL | Typed stable/project/episodic/task/procedural-like records exist; the six required stores are not explicit. |
| 99 | Memory metadata | EXISTS | Provenance, sensitivity, lifecycle, exposure, correction, confidence-like evidence, and timestamps are represented. |
| 100 | Memory conflicts | PARTIAL | Corrections and provenance exist; no first-class contradiction set and authority resolver. |
| 101 | Skills system | MISSING | No runtime SkillRegistry or skill execution engine. |
| 102 | Skill creation loop | MISSING | No observed-workflow extraction, test, review, version, and registration loop. |
| 103 | Skill definition | MISSING | No required typed schema for preconditions, steps, tools, checks, risks, and examples. |
| 104 | Example skills | MISSING | Directive examples are not registered runtime skills. |
| 105 | Skill-first execution | MISSING | Current routing searches tools/workers, not reusable skills first. |
| 106 | Skill evolution | MISSING | No usage telemetry, regression, version, deprecation, or repair lifecycle. |
| 107 | Proactivity engine | PARTIAL | Initiative/recommendations/scheduling exist; cross-domain candidate evaluation is fragmented. |
| 108 | Proactive triggers | PARTIAL | Time, work, project, and selected status triggers exist; all directive triggers are not normalized. |
| 109 | Proactive candidate | PARTIAL | Recommendations carry evidence/priority; the full benefit/confidence/cost/interruptibility schema is absent. |
| 110 | Proactivity thresholds | PARTIAL | Quiet-hours and rule thresholds exist; one configurable scoring policy does not. |
| 111 | Morning brief | EXISTS | Morning-brief generation and presentation tools are implemented. |
| 112 | Daily plan | PARTIAL | Scheduling/task views exist; unified project-aware daily replanning is incomplete. |
| 113 | Plan UI interaction | PARTIAL | Task controls exist; drag/reprioritize/annotate/reschedule round trips are incomplete. |
| 114 | iMessage/remote presence | PARTIAL | Pipeline, allowlist, durable outbox, and deployment checklist exist; live installed delivery is unverified. |
| 115 | Channel continuity | EXISTS | Messaging uses a channel-invariant identity/context contract with durable records. |
| 116 | Contextual message resolution | PARTIAL | Reference-resolution suites exist; full UI/screen/project/ambient fusion across channels is incomplete. |
| 117 | Computer-control safety | PARTIAL | Scope, secret, injection, kill-switch, and target metadata controls exist; policy is not centralized across all routes. |
| 118 | Idempotency | EXISTS | Tool contracts and RankForge/messaging/action paths implement keys, locks, dedupe, and uncertainty handling. |
| 119 | Approval UX | PARTIAL | Approval records/detail UI exist; one consistent preview/scope/expiry/revoke experience is incomplete. |
| 120 | Emergency protocol | PARTIAL | Fail-closed mock state machine exists; live external action is structurally disabled as required for development. |
| 121 | Emergency design rules | EXISTS | Multi-signal, provenance, time binding, silence, explicit confirmation, cancellation, and mock-only rules are tested. |
| 122 | Emergency conversation | PARTIAL | Minimal challenge/cancel language is modeled; real-room stress-profile acceptance is missing. |
| 123 | Privacy | PARTIAL | Privacy filters, local gates, retention rules, and bounded machine access exist; unified policy and live audits are incomplete. |
| 124 | Data sensitivity | EXISTS | Tool and memory records carry sensitivity/risk classifications and secret-shaped data is rejected. |
| 125 | Credential management | PARTIAL | Keychain/security-framework and credential references exist; provider coverage and rotation/readiness UI are incomplete. |
| 126 | Resource management | MISSING | No central live RAM/swap/CPU/GPU/thermal/worker/browser model. |
| 127 | Resource degradation | MISSING | No ordered degradation state machine preserving presence, safety, and active work. |
| 128 | Provider abstractions | PARTIAL | Intelligence/agent/MCP abstractions exist; provider-specific logic remains scattered in desktop, voice, and current-info paths. |
| 129 | Model/worker selection | NEEDS_REDESIGN | Current department and model tables do not implement directive tier semantics or one capability/risk/cost selector. |
| 130 | Hermes policy | NEEDS_REDESIGN | Hermes-named compatibility gateway is the current conversation foundation despite the directive's optional-only policy. |
| 131 | Antigravity policy | EXISTS | No foundational Antigravity dependency was found. |
| 132 | Codex integration | PARTIAL | Structured create/resume/cancel/events/outcome support exists; the app still shells through compatibility wrappers in paths. |
| 133 | Worktree isolation | EXISTS | Concurrent coding work uses task-scoped branches/worktrees and reconciliation logic. |
| 134 | Production protection | PARTIAL | Risk/approval/worktree boundaries exist; domain-specific production mutation walls are not unified. |
| 135 | Audit log | EXISTS | Append-only audit persistence and action/approval/tool receipts are implemented. |
| 136 | EEVEE status UI | PARTIAL | System/tool/goal/agent status surfaces exist; capability/provider/resource/project truth is incomplete. |
| 137 | Task control UI | PARTIAL | Goal/task/agent cancel and some scheduling controls exist; pause-all/revoke/reassign are incomplete. |
| 138 | Task priorities | PARTIAL | Priority fields and schedules exist; cross-project arbitration policy is incomplete. |
| 139 | Concurrency management | EXISTS | Worker bounds, job coordination, and task-scoped isolation are implemented. |
| 140 | Worker heartbeats | EXISTS | Heartbeat/progress state and stale-worker evidence are implemented. |
| 141 | Stalled-worker detection | PARTIAL | Liveness/retry/cancel/reconciliation exist; automatic strategy change is not uniform. |
| 142 | Background research | PARTIAL | Background workers/current-info can research; no durable ResearchWorkspace or owner policy. |
| 143 | Self-improvement boundary | PARTIAL | Training/promotion gates and verification boundaries exist; skills/capability learning are absent. |
| 144 | Testing strategy | PARTIAL | Broad deterministic suites exist; real-environment, resource, and missing-domain coverage remain. |
| 145 | EEVEE Voice Bench | PARTIAL | 51-case simulated manifest exists; real-room calibrated and installed-path receipts are not cleared. |
| 146 | Screen Bench | PARTIAL | Deterministic computer/screen scenarios exist; live installed screen/action acceptance is not cleared. |
| 147 | Routing Bench | PARTIAL | Agent/model routing tests exist; they encode the wrong Terra/Luna semantics. |
| 148 | Goal Execution Bench | PARTIAL | Goal/retry/evidence suites exist; the complete vertical slice is not exercised. |
| 149 | Detective Bench | MISSING | No detective research engine or benchmark. |
| 150 | False Completion Bench | PARTIAL | Receipt/status-no-claim cases exist; one cross-capability adversarial suite is absent. |
| 151 | Architecture Bench | PARTIAL | Fourteen deterministic worker/architecture scenarios validate; no real ArchitectureSurface workflow exists. |
| 152 | Resource Soak Test | MISSING | No 16 GB long-duration pressure/degradation/latency receipt. |

### Implementation, acceptance, and capability architecture — sections 153–203

| # | Requirement | Classification | Evidence and gap |
|---:|---|---|---|
| 153 | Core implementation phase 1 | PARTIAL | Runtime/db/goals exist; capability and complete workspace/project foundations do not. |
| 154 | Phase 2 — Presence | NEEDS_REDESIGN | Current primary conversation is Claude compatibility, not the specified local conversational provider. |
| 155 | Phase 3 — Worker system | NEEDS_REDESIGN | Durable workers exist, but visible departments and reversed Terra/Luna semantics conflict with the directive. |
| 156 | Phase 4 — Goal Executor | PARTIAL | Strong implementation exists but is not the only authoritative execution entrance. |
| 157 | Phase 5 — Tool layer | PARTIAL | Rich registry exists; capability discovery/composition layer is absent. |
| 158 | Phase 6 — Verification | PARTIAL | Verification/receipts exist; universal independent checks and cross-domain false-completion tests do not. |
| 159 | Phase 7 — Existing UI integration | PARTIAL | Existing UI is integrated with runtime actions; common surface contract and bidirectional state are incomplete. |
| 160 | Phase 8 — Architecture Surface | MISSING | No first-class implementation. |
| 161 | Phase 9 — Screen perception | PARTIAL | Current screen/AX/computer layers provide a base; ScreenCaptureKit and semantic fusion are missing. |
| 162 | Phase 10 — Voice pipeline | PARTIAL | Modular safety pipeline exists; local-only unified cognition and real-room receipts are missing. |
| 163 | Phase 11 — Memory and Obsidian | PARTIAL | Typed memory/vault reads exist; watcher/index/conflict/writeback promotion do not. |
| 164 | Phase 12 — Proactivity | PARTIAL | Initiative/schedules/briefs exist; unified scoring and resource-aware policy are incomplete. |
| 165 | Phase 13 — Research/news | PARTIAL | News/current-info exist; research/detective workspace does not. |
| 166 | Phase 14 — Meridian | PARTIAL | Generic integration scaffolding exists; authoritative domain integration does not. |
| 167 | Phase 15 — RankForge | PARTIAL | Core pipeline is strong and tested; registry/surface/live-delivery gates remain. |
| 168 | Phase 16 — Marketing | MISSING | No dedicated implementation. |
| 169 | Phase 17 — Skills | MISSING | No runtime implementation. |
| 170 | Phase 18 — Remote presence | PARTIAL | Messaging/iMessage scaffolding exists; live continuity receipt is missing. |
| 171 | Phase 19 — Emergency protocol | PARTIAL | Safe mock framework exists; separate specification and real-world qualification remain required. |
| 172 | First critical vertical-slice test | BROKEN | Current system cannot complete the required screen → project → goal → worker → induced failure → replan → verify → UI loop. |
| 173 | Second critical test — ambient context | PARTIAL | Deterministic ambient cases exist; installed real-room contextual resolution is not proven. |
| 174 | Third critical test — UI collaboration | PARTIAL | UI selections/actions exist in pieces; architecture manipulation/revalidation is absent. |
| 175 | Fourth critical test — long-running autonomy | PARTIAL | Durable work/heartbeats/retries exist; full overnight verified delivery and continuous presence are not proven. |
| 176 | Fifth critical test — multi-project concurrency | PARTIAL | Workers can run concurrently; complete registry, resource arbitration, and UI truth are missing. |
| 177 | Sixth critical test — project continuity | PARTIAL | Persisted projects/tasks exist; full decision/artifact/next-action continuity is incomplete. |
| 178 | Seventh critical test — self-learning | MISSING | No verified workflow-to-skill/capability promotion loop. |
| 179 | Non-negotiable anti-patterns | BROKEN | Current split cognition, department/persona routing, monoliths, and compatibility foundation violate listed anti-patterns. |
| 180 | Truthfulness standard | PARTIAL | Many receipts distinguish simulated/live; some status paths still require universal enforcement. |
| 181 | User-facing experience | PARTIAL | Rich UI/voice/task behavior exists, but final seamless experience is not integrated. |
| 182 | Final architectural definition | PARTIAL | Components exist, but the mandatory relationship and authority model is not complete. |
| 183 | Implementer directive | PARTIAL | Inspection/mapping/testing are complete in this baseline; implementation phases remain. |
| 184 | Required initial implementation output | EXISTS | Sections A–D of this document provide the required map, exhaustive gaps, dependencies, and plan. |
| 185 | Required engineering discipline | PARTIAL | Current suites/logs were inspected; each future phase must repeat the complete build/run/test/correct receipt. |
| 186 | Final success experience | MISSING | The described unified multi-domain experience is not currently available. |
| 187 | Dynamic capability and intent architecture | MISSING | Tools are dynamic, but capability-level install/discovery/intent/composition is not. |
| 188 | Capability Registry | MISSING | `ToolRegistry` is not the required higher-level dynamic `CapabilityRegistry`. |
| 189 | Capability definition | MISSING | Required intents/inputs/worker/workspace/risk/presentation/verification/failure/examples schema is absent. |
| 190 | Intent resolution | PARTIAL | Keyword/department/context routing exists; no typed intent proposal and confidence resolver. |
| 191 | Contextual intent resolution | PARTIAL | Conversation/project/screen/UI context exists in pieces; one resolver does not combine them. |
| 192 | New capability installation | MISSING | No additive manifest/install/validation/registration path. |
| 193 | Capability discovery | PARTIAL | Tool queries and route selection exist; intent/workspace/screen/selection narrowing does not. |
| 194 | Capability execution | PARTIAL | Conversation, goals, workers, tools, and verification exist separately; no Capability Resolver connects the mandated flow. |
| 195 | New capability example — health | MISSING | No health connector, health capabilities, high-rigor analysis, or HealthSurface. |
| 196 | High-stakes capability policy | PARTIAL | Risk/approval/emergency/privacy controls exist; no capability-level health/finance/legal/security policy framework. |
| 197 | Capability-specific UI | MISSING | Surfaces are not registered as capability metadata with supported actions. |
| 198 | Capability-specific worker selection | PARTIAL | Routes encode model choices; capability minimum/preferred tiers and corrected semantics are absent. |
| 199 | Capability composition | PARTIAL | Goal plans can sequence tools; reusable multi-capability composition/resolution is not modeled. |
| 200 | Unknown capability behavior | PARTIAL | Unavailable tools fail closed and workers can research/build; no formal generic/temporary/build/unavailable decision policy. |
| 201 | Capability learning | MISSING | No repeatability analysis, candidate registry, tests, review, and promotion flow. |
| 202 | When retraining is required | PARTIAL | Training promotion is evidence-gated, but capability-versus-personality change policy is not encoded in Core. |
| 203 | Extensibility requirement | MISSING | Adding a feature does not yet reduce to build/register/permission/surface/verify/test. |

### Gap summary

Across the 203 numbered sections: 15 `EXISTS`, 133 `PARTIAL`, 45 `MISSING`, 8 `NEEDS_REDESIGN`, and 2 `BROKEN`.

The codebase is not a blank slate. Its strongest reusable foundations are durable goals, audited tool contracts, SQLite persistence, isolated workers/worktrees, RankForge, channel-invariant messaging, emergency safety scaffolding, and a broad presentation layer. The controlling gaps are architectural, not cosmetic:

1. no mandatory capability/intent layer;
2. split conversational cognition and incorrect local-model target;
3. worker tiers conflict with the directive;
4. no real workspace/project registry;
5. no Architecture or Research domain system;
6. no Obsidian watcher/index/promotion loop or skills engine;
7. no central resource degradation manager;
8. Meridian and Marketing are not real domain integrations;
9. UI lint/test and real-environment acceptance gates are open.

## C. Dependency map

No credential values were read. Dependencies below are requirements and observed adapters, not assertions that accounts, permissions, providers, or production systems are currently ready.

| Dependency | Used by | Current state | Required gate/failure behavior |
|---|---|---|---|
| macOS 16 GB production host | Entire installed system | Target documented; no soak receipt | Measure RAM, swap growth, CPU/GPU/thermal pressure, presence latency, and degradation order for the full duration. Fail closed on promotion. |
| macOS 24 GB M5 Pro development host | Build/training/integration | Current development environment | Development success cannot substitute for the 16 GB production receipt. |
| LFM2.5-2.6B local model + runtime | Conversational Presence | MISSING; code targets Qwen3.5-9B and no server is live | Implement provider, signed/digest-bound model identity, loopback health, latency/quality/safety gates, and fallback that does not split identity. |
| MLX/local inference service | Existing model staging | Scaffolded outside main repo; no live listener | Health, immutable weights digest, active adapter record, bounded resources, and process identity must agree. A `SERVING` file alone fails the gate. |
| Codex CLI/app-server | Terra/Luna/Sol engineering workers | Structured runtime exists | Version/model availability preflight, task contract, create/resume/cancel/events, worktree isolation, outcome receipt, independent verification. |
| Claude CLI | Current compatibility conversation and some workers | Foundational current dependency | Migrate conversation authority away from it. If retained as optional worker fallback, expose availability/cost/privacy/failure explicitly. |
| OpenAI Responses/API | Current-information research | Adapter exists | Keychain credential, network, citation provenance, bounded request, provider failure surfaced; never invent current results. |
| OpenAI Realtime | Current realtime voice | Separate cognition path exists | Remove cognitive/tool authority; if retained for transport/TTS, bind it to Core-produced turns and disclose availability. |
| ElevenLabs/Scribe/TTS | Existing recognition/speech paths | Optional/cloud path exists | Explicit consent, source/speaker gating before cognition, retention policy, timeout/fallback, and no claim of local-only operation. |
| Whisper local server | Local STT path | Code exists; port `8766` not live | One owned process, health/latency receipt, no race with cloud STT, bounded restart, clear unavailable state. |
| Tauri 2 + Rust 2024 | Desktop shell/backend | Builds and Rust tests pass | Signed bundle, exact installed path/identity, macOS permissions, crash/log inspection, rollback bundle. |
| React 19, TypeScript, Vite, Vitest | Desktop UI | Typecheck/build pass; lint and one test fail | Clear lint, SSR-safe test, visual geometry, accessibility, state round-trip, bundle-size follow-up. |
| SQLite/rusqlite | Authoritative durable state | Present and heavily used | Additive migrations, transaction/integrity tests, backup/rollback, schema-version compatibility, no silent missing-as-zero semantics. |
| MCP/rmcp | External tool providers | Client boundary exists | Capability manifests, scoped auth, health, schema validation, rate limits, timeout, audit, and unavailable behavior. |
| macOS Microphone/Camera/Speech | Voice/camera | Usage descriptions and entitlements exist | TCC grants must be checked in installed bundle; denial becomes visible unavailable state. |
| macOS Accessibility | Screen semantics/UI control | AX adapter exists | Grant is optional and explicit; read roles/labels only where allowed; never read secret field values. |
| macOS Screen Recording/CoreGraphics | Pixel perception | CGWindow/screenshots exist | Installed permission receipt; later ScreenCaptureKit adapter; bounded frame retention; no continuous LLM streaming. |
| macOS Automation/Apple Events | Mail/media/Messages/app actions | Usage description and scripts exist | Per-target permission, preview/approval according to risk, audit, and fail-closed denial. |
| Calendar/EventKit | Schedule/briefing | Native adapter exists | Full-access permission, timezone/duplicate/idempotency checks, mutation receipt. |
| Documents/Desktop/Downloads TCC | Obsidian and files | Usage descriptions exist | Resolve owner-selected roots; visible permission state; never hang silently on denied access. |
| macOS Keychain/security-framework | Provider credentials | Library and references exist | Domain-bound lookup, no secrets in prompts/logs/training, rotation/readiness state, zeroization. |
| Git + worktrees | Project/worker isolation | Strong current implementation | Clean target resolution, task branch ownership, conflict detection, no blind shared-checkout writes, reversible integration. |
| Chrome/Chromium + CDP isolated profile | Browser control | Source/deterministic bench exists | Dedicated profile, fixed loopback controller, injection safety, fresh observation after interruption, real-browser acceptance before live claim. |
| Obsidian vault/config | Memory/project knowledge | Direct read integration exists | Owner-selected vault, watcher permissions, incremental index, authority/conflict metadata, proposal-gated writeback. |
| RSS/HTTP/news sources | News | Live aggregation code exists | Network/source availability, timestamps, dedupe, provenance, stale-state labeling, research escalation. |
| Search/research providers | Research | Current-info adapter only | Source quality, query log, citations, contradiction model, privacy, rate/cost bounds, reproducible case receipt. |
| Meridian repo + Shopify/providers | Meridian | Generic benchmark/context only | Explicit connector, tenant isolation, authoritative Shopify/Meridian evidence, OAuth/provider readiness, read/write scopes, no production mutation without authorization. |
| RankForge Python venv | RankForge | `.venv-test`; suites pass only with `PYTHONPATH=.` | Make test/import configuration reproducible; keep network-denied stable suite separate from live-provider acceptance. |
| ffmpeg/yt-dlp/media host/channel APIs | RankForge/Marketing | Existing pipeline references | Version/rights/source checks, egress approval, per-platform receipt, terminal uncertain state, no replay. |
| iMessage/Messages on Mac mini | Remote presence | Pipeline/checklist; not live-proven | Owner allowlist, Automation/Full Disk requirements as applicable, durable outbox, delivery acknowledgement, retry/idempotency, channel truth. |
| Email provider/Mail | Meridian/remote context | Awareness/reference adapters exist | Account/alias binding, read/write scopes, customer-data sensitivity, draft/send approval policy, delivery receipt. |
| Image/video generation providers | Marketing/media | Generic production abstractions partial | Provider-neutral capability metadata, cost/spend wall, content provenance, review, artifact digest, publish approval. |

## D. Implementation plan

### Sequencing rule

Build the smallest genuine vertical slice first: one contextual request must resolve a project and capability, become a durable goal with authorization, dispatch an isolated correctly tiered worker, survive an induced failure, replan, verify independently, update a surface, and return through the same EEVEE identity. Domain expansion follows only after that path is real.

Every phase uses the same release discipline: implement → build → run deterministic tests → run the applicable real-environment test → inspect logs/state → correct → rerun → record the verified boundary. A feature flag and additive schema are retained until its replacement path clears acceptance.

| Phase | Exact files/modules | Concrete deliverable | Acceptance test | Rollback |
|---:|---|---|---|---|
| 0 | This document; existing test commands | Freeze evidence, dirty-tree boundary, and requirement matrix. | Re-run baseline and confirm no existing implementation diff was introduced by the audit. | Remove only this additive document. |
| 1 — Core + capability foundation | New `crates/eevee-capabilities/{Cargo.toml,src/lib.rs}`; workspace `Cargo.toml`; `crates/eevee-actions/src/{operations.rs,goals.rs,tools.rs}`; `crates/eevee-db/src/lib.rs`; `crates/eevee-runtime/src/{lib.rs,capability_registry.rs,workspace_registry.rs}` | Typed `CapabilityDefinition`, `IntentProposal`, `Workspace`, `Project`, `AuthorizationEnvelope`, failure-journal links; dynamic registry; additive persistence/migrations; compatibility import of current projects/tools. | A no-model test creates/resolves a project, registers/discovers a capability, persists/restarts, creates/pauses/resumes/cancels a goal, rejects invalid schemas/permissions, and leaves audit evidence. | Feature flag the resolver; retain current project/tool reads; additive tables remain inert and can be ignored. |
| 2 — Unified Presence | `crates/eevee-intelligence/src/lib.rs` plus new `providers/lfm.rs`; new `apps/desktop/src/conversation_ingress.rs`; `apps/desktop/src/{intelligence.rs,hermes_gateway.rs,realtime_voice.rs,lib.rs}`; UI `hermesVoice.ts` | LFM2.5-2.6B behind `EeveeIntelligence`; one structured response contract (`speak`, `display`, `intent`, `routing_hint`, `confidence`); desktop/voice enter one Core session; compatibility provider is explicit fallback only. | Same conversation/session ID across text and voice; realtime cannot execute cognition/tools; provider interruption works; cold/warm latency, personality, safety, memory, and resource receipts pass on 16 GB. | Runtime flag restores compatibility ingress without schema/data loss; local provider remains unloaded. |
| 3 — Worker tiers | `crates/eevee-models/src/lib.rs`; `crates/eevee-agents/src/{runtime.rs,routed.rs,codex.rs,claude.rs}`; `apps/desktop/src/{agent_routing.rs,agent_execution_integration.rs}` | Invisible logical Terra (lowest), Luna (deeper), Sol (maximum) tiers with centralized cost/risk/privacy/availability/failure selection and bounded escalation. | Routing bench asserts directive semantics, continuity, no visible persona leakage, escalation on induced insufficiency, and lowest-reliable-tier selection. | Preserve old routing table behind a compatibility flag; no task record migration reversal. |
| 4 — Authoritative Goal Executor | `crates/eevee-actions/src/goals.rs`; `crates/eevee-runtime/src/{goals.rs,goal_coordinator.rs,planner_memory.rs}`; `apps/desktop/src/{goal_planning.rs,goal_tools.rs}` | All nontrivial capability execution enters one durable goal; dynamic plans, authorization, failure journal, strategy changes, project/task continuity, and meaningful progress policy. | First critical vertical slice through induced failure/replan/restart; no already-authorized obvious-step re-ask; unauthorized expansion blocks. | Route flag returns specific legacy callers; persisted goals remain readable. |
| 5 — Capability discovery and tool composition | `crates/eevee-runtime/src/{tool_registry.rs,tool_executors.rs,capability_registry.rs}`; `crates/eevee-actions/src/tools.rs`; MCP adapters in `crates/eevee-mcp` | Capability manifests wrap skills/workers/tools/surfaces; contextual narrowing exposes only relevant definitions; unknown-capability policy and composition plans are explicit. | Install a synthetic capability without model retraining; discover by natural/contextual intent; compose two capabilities; reject missing access; never hallucinate availability. | Disable manifest source and fall back to current tool registry; manifests are additive files/records. |
| 6 — Universal verification | New `crates/eevee-runtime/src/verification.rs`; goal/tool/action records; `bench/eevee-bench` plus new `bench/eevee-false-completion` | Separate verifier contract, evidence authority, state-versus-attempt distinction, uncertain-terminal outcome, and false-completion adversarial suite. | Every mutating test has independent postcondition evidence; simulated/live labels cannot be promoted; induced partial remote result is never retried or called complete. | Verification can run observe-only while old routes remain; no evidence records deleted. |
| 7 — Common UI surface protocol | New UI `src/surfaces/{registry.ts,contract.ts}`; backend `crates/eevee-runtime/src/presentation_actions.rs`; `apps/desktop/src/presentation_bridge.rs`; incrementally extract `App.tsx` | Registered surface metadata/actions/events; SHOW/UPDATE/FOCUS/SELECT/ANNOTATE/COMPARE/HIGHLIGHT/GET_STATE/HANDLE_USER_EVENT; one speak/display/act decision; selected UI state enters Core. | Fix lint/SSR test first; then voice opens/focuses a surface, user selects an object, follow-up resolves it without restatement, and state survives refresh. | Per-surface adapter wraps current components; old rendering remains selectable by flag. |
| 8 — Architecture Surface | New `crates/eevee-runtime/src/architecture.rs`; UI `src/surfaces/architecture/*`; capability manifests `architecture.*`; `bench/eevee-architecture` | Typed nodes/edges/constraints/evidence, alternatives, validation states, graph manipulation, compare/merge/revalidate, production-evidence ledger. | Third critical UI-collaboration test plus static/simulated/prototype state transitions; production state requires external receipt. | Surface and tables are additive; disable capability and retain exported graph JSON. |
| 9 — Screen perception | New `apps/desktop/src/screen_capture.rs`; extend `screen_activity.rs`, `screen_context.rs`; runtime `screen_context.rs`, `computer_session.rs`, `ui_control.rs`; `bench/eevee-computer` | ScreenCaptureKit/AX/CDP adapters feed bounded semantic observations and change triggers; normalized coordinates; stuck detection and fresh-observation recovery. | Installed Screen Recording/Accessibility tests, app/window/selection grounding, induced layout change, no continuous frames to LLM, browser and app action verified independently. | Disable capture adapter; retain existing on-demand screenshot/AX paths. |
| 10 — Local voice pipeline | `crates/eevee-voice/src/{pipeline.rs,awareness.rs,source.rs,interruption.rs,wake.rs,retention.rs}`; desktop `ambient_voice.rs`, `voice_source.rs`, STT/TTS bridges; UI consent/listening modules | Local wake/VAD/source/speaker/addressability before STT/cognition; unified Core ingress; real barge-in; privacy retention; presence responsive during workers. | 51 deterministic cases plus owner-reviewed real-room calibration, playback/other-person rejection, interruption latency, long-worker responsiveness, installed-path receipt. | Keep voice disabled or push-to-talk/local text fallback; never fall back to unverified ambient activation. |
| 11 — Memory + Obsidian | `crates/eevee-runtime/src/{memory.rs,memory_coordinator.rs,planner_memory.rs}`; new `obsidian_index.rs`; `crates/eevee-db`; add `notify` dependency; memory benchmark | Six explicit memory classes, watcher, incremental parser/index, authority/conflict ledger, bounded retrieval, proposal-gated writeback and promotion. | Create/edit/rename/delete note updates index; conflicting facts stay separate; task receives only ranked relevant chunks; unverified output cannot become durable truth. | Stop watcher; rebuild index from vault; source notes remain untouched; additive DB can be discarded/reindexed. |
| 12 — Proactivity + resources + controls | `crates/eevee-runtime/src/{initiative.rs,scheduling.rs}`; new `resource_manager.rs`, `control_plane.rs`; desktop status/task UI | Typed proactive candidates, configurable thresholds/quiet hours, central resource measurements/degradation, pause-all/cancel/reprioritize/revoke/shutdown controls. | 16 GB soak under concurrent conversation/vision/workers; ordered degradation preserves presence/safety/active work; controls settle tasks and audit exact outcomes. | Disable proactive triggers; resource manager becomes observe-only; current per-task controls remain. |
| 13 — Research/news | New runtime `research.rs`; extend `ambient_hud.rs` and current-info adapter; UI `src/surfaces/research/*`, news adapter; new detective bench | Quick/deep/detective policies, cases/hypotheses/leads/sources/claims/contradictions, citations, progress, News→Research handoff. | Ambiguous current claim produces reproducible source set, contradiction handling, confidence/limits, stop condition, UI progress, and promotion-gated memory. | Disable research capability; existing news/current-info remains read-only. |
| 14 — Meridian | New `crates/eevee-runtime/src/meridian.rs` or isolated connector crate; capability manifests `meridian.*`; UI `src/surfaces/meridian/*`; expand MyMeridian bench | Read-first typed merchant/case/Shopify/Meridian/provider/deployment state; customer issue diagnostic and isolated engineering handoff. | Controlled staging case compares authoritative values, marks missing data unavailable, identifies defect versus config/data, verifies fix separately, drafts but does not send without policy. | Connector read-only flag/off switch; no production mutation; generic project flow remains. |
| 15 — RankForge | Wrap `apps/rankforge/rf/*`; Rust runtime tools; new RankForge surface/capability manifests; benchmark runner config | Register existing pipeline/state/analysis/recovery as capabilities; surface delivery truth and per-platform debt; make test imports reproducible. | 550 tests/30 subtests and 37 exact scenarios pass without manual `PYTHONPATH`; UI never turns accepted/scheduled/manual debt into delivery. Live tests remain separately gated. | Disable capability wrapper; Python pipeline unchanged. |
| 16 — Marketing | New runtime `marketing.rs`; media-provider abstractions; UI `src/surfaces/marketing/*`; experiment tables/manifests | Campaign/ad workflow, artifact provenance, review/spend/publish boundaries, structured experiment memory and measurement. | Network-denied pipeline creates reviewable variants and experiment plan; no spend/publish; controlled provider test records exact artifact/cost/status. | Disable workspace/capabilities; keep local artifacts and immutable receipts. |
| 17 — Skills | New `crates/eevee-skills`; runtime `skill_registry.rs`; skill storage/tests; capability links | Typed/versioned skills, preconditions, steps, tools, checks, risks, examples, extraction candidate, review, regression, repair/deprecate. | Novel generic workflow succeeds, is proposed—not auto-promoted—tested, registered, reused without worker, then blocked when precondition changes. | Unregister version; retain audit/history; generic goal path remains. |
| 18 — Remote presence | `crates/eevee-runtime/src/messaging.rs`; `script/eevee-imessage-pipeline.py`; email adapters; remote status/control UI | Channel-invariant task/reference continuity, durable delivery/ack/retry, concise progress, approved controls, Mac mini deployment receipt. | Controlled-recipient iMessage and email round trip resolves project/task context, dedupes retry, proves delivery, and never leaks another channel's private payload. | Unload adapters; preserve outbox as blocked/undelivered, never mark sent. |
| 19 — Emergency framework only | `crates/eevee-voice/src/emergency.rs`; `apps/desktop/src/emergency_failsafe.rs`; emergency benchmark/calibration tools | Keep live transport structurally disabled; finish specification, reviewed calibration, stress-profile, prompt/cancel UI, readiness status, audit/privacy boundaries. | 29 deterministic cases plus repeated real-room controlled receipt and owner review. Live activation requires a separate explicit authorization/specification beyond this plan. | Disable emergency monitoring and clear ephemeral armed state; mock transport remains the only executable transport. |

### Phase gates

A phase is complete only when its acceptance test passes in the environment it claims. Deterministic or simulated evidence may advance code maturity but cannot clear installed, real-room, live-browser, provider, staging, production, merchant, channel-delivery, spending, publishing, or emergency gates.

The first implementation change after this baseline should be Phase 1, not a UI rewrite or model retraining. It establishes the stable contract every later surface, provider, worker, skill, and domain integration can register against.
