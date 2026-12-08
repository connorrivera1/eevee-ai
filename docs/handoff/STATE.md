# Eevee reel-feature build — Durable state

**This file is authoritative.** If a session is cut off, the next invocation
should be able to read only this file plus [`ROADMAP.md`](./ROADMAP.md) and
resume with nothing lost.

Last updated: **all five phases complete and verified.**

## Right now

- **Phase:** 5 (Final verification) — complete. All checkpoints green from a
  clean `cargo clean` cold build, and all four new behaviours exercised
  end to end against a real runtime.
- **Next action:** nothing outstanding for this build. Follow-ups worth
  considering are listed under "Left undone" below.
- **Scope change (owner, mid-build):** a separate session is handling UI
  aesthetics and some functionality. From Phase 4 on I stay on
  runtime/logic and avoid further CSS and visual-design churn to prevent
  collisions. Phases 1–3 UI work is already committed.
- **Working tree caveat:** the repo had ~193 uncommitted pre-existing changes
  when this build started (see Decision D1). Only files touched by this build
  get committed.

## Baseline verification (before any of my changes)

Run from repo root on the working tree as found. Real output, not predicted:

| Command | Result |
| --- | --- |
| `cargo fmt --all --check` | exit 0 |
| `cargo clippy --workspace --all-targets` | exit 0, **0 warnings** |
| `cargo test --workspace` | exit 0, **507 passed**, 29 suites, 0 failed |
| `npm run lint` (apps/desktop/ui) | exit 0 |
| `npm run typecheck` | exit 0 |
| `npm test` | exit 0, **274 passed**, 27 files |
| `npm run build` | exit 0 |

The baseline is fully green. Any red after this point is mine.

## Phase 0 audit — spec vs. actual code

Verified against code and tests, not doc claims.

| Governing doc | Status | Evidence |
| --- | --- | --- |
| Constitution | **Implemented as constraint** | Enforced structurally: Kernel owns approvals (`monday-kernel`), providers cannot execute tools (planner is tool-free, `goal_planning.rs:146`), memory carries provenance. |
| Kernel Charter | **Implemented** | `crates/monday-kernel/src/lib.rs` (781 LOC): capability requests, bound approvals, single-use authorization, audit entries, restart invalidation. |
| Runtime Specification | **Implemented** | `monday-runtime/src/lib.rs` (6.2k LOC) owns state, snapshot revisions, projections. |
| Event System | **Implemented** | `monday-events` has Domain/Projection/Audit/Ephemeral classes; `ProjectionEvent` drives Mission Control updates. |
| Permission & Capability | **Implemented** | Deny-by-default registry in `tool_registry.rs`; unavailable tools rejected before invocation. |
| Agent Specification | **Partial** | `monday-agents` = Hermes runtime + availability. Agent *inspectability* projections exist; broader agent registry is thinner than spec. |
| Memory Specification | **Implemented for storage/lifecycle; partial for retrieval** | See "Memory finding" below. |
| Mission Control | **Partial** | See "Mission Control finding" below. |
| Conversation Boundary | **Implemented** | `conversation.rs` + `prompt.rs`: transport-neutral identity, owner-address policy, response validation. |
| Failure Manifesto | **Implemented** | Goal states include `blocked`/`failed`; startup validation rejects completion without evidence. |
| Persistent Goal Execution | **Implemented — and it is the real PAUL equivalent** | `goals.rs` (3.2k), `goal_coordinator.rs` (3.6k), `tool_registry.rs`. Durable, resumable, evidence-verified, interruption policies. This is stronger than reel 3's framework. |
| Briefing-driven App Control | **Implemented** | `briefing.rs` (1.8k runtime) + `briefing_navigation.rs` (2.1k desktop), with visibility verification. |

### Narration finding (Phase 1 target)

**Spec-only / absent.** There is no narration layer.

- `tool_activity.rs` produces `ToolActivityUiProjection` — sanitized tool
  metadata (ids, status, timestamps, evidence counts). Useful raw material,
  but it is a machine feed, not first-person narration.
- `crates/monday-runtime/src/conversation.rs:167` currently carries the
  personality boundary **"Do not narrate internal processing or use canned
  status acknowledgements."** This is a direct tension with build item 2 and
  is resolved by Decision D2 below.

### Mission Control finding (Phase 3 target)

`MissionControlSnapshot` (`lib.rs:170`) is already rich: active tasks, pending
approvals, session reports, agent reports/identities/executions, goals,
recommendations, analytics, scheduling, tool activity, memory records, owner
settings. Panels render in the Intel drawer in `App.tsx`.

Gaps against `mission-control-specification.md`:

- **Provider health** — not in the snapshot. Underlying state exists (Hermes
  gateway, ElevenLabs, Scribe) but is not projected.
- **Voice readiness** — not projected.
- **Degraded services** — `RuntimeStatus::Degraded` exists internally but is
  not aggregated into a System Status view.
- **Calendar Summary** — no calendar integration exists at all. Only
  referenced as a briefing evidence kind (`briefing.rs:47 CalendarConflict`).
- **Apple News Status** — no implementation anywhere. Zero hits in the tree.
- **Plugin health** — `monday-mcp` is 181 LOC of server config; no plugin
  lifecycle to report on.

### Memory finding (Phase 4 target)

Lifecycle is **genuinely implemented**, not aspirational:
`MemoryLifecycle` (`memory.rs:88`) has all ten spec states including
Observed / Confirmed / Active / Stale / Expired. Provenance, confidence,
sensitivity, scoped queries, and provider-exposure gating are real
(`MemoryProvenance`, `MemorySensitivity`, `MemoryProviderExposure::Never` as
default).

Retrieval is **half-wired**:

- ✅ *Conversation* recalls memory. `lib.rs:1543` and `lib.rs:1577` call
  `recall_scoped` for operational/analytical/interaction memories and user
  preferences, filtered to `Confirmed | Active`, non-sensitive, non-external.
- ❌ *Task planning does not.* `PlannerContext`
  (`apps/desktop/src/goal_planning.rs:101`) is exactly
  `{contract_version, untrusted_owner_request, untrusted_objective,
  available_tools, required_output_schema}`. **No memory reaches the
  planner.** This is the exact gap build item 5 predicted.

## Decisions made without asking

**D1 — Do not commit the pre-existing uncommitted working tree.**
The repo had ~193 modified/untracked files unrelated to this build when it
started. Committing them would mix someone else's in-flight work into my
phase commits and destroy the clean rollback points the roadmap requires.
I stage only files this build touches. *Reviewable later.*

*Amendment (Phase 5) — the honest limit of D1:* git stages whole files, so
every commit here also carries whatever **pre-existing uncommitted changes**
already sat in the files I edited (notably `crates/monday-runtime/src/lib.rs`,
`apps/desktop/src/lib.rs`, `apps/desktop/ui/src/App.tsx`, `types.ts`,
`styles.css`). There is no way to commit my edits to a modified file without
them. What D1 *did* preserve: I touched no file I did not need, and **95
modified + 92 untracked files remain uncommitted**, exactly as found.

Files that are wholly mine — safe to read as this build's work:
`narration.rs`, `system_status.rs`, `planner_memory.rs`, the two
`examples/*_smoke.rs`, `narrationModel.ts`, `presenceModel.ts`,
`systemStatusModel.ts`, `SystemStatusSection.tsx`, `schedulePresentation.ts`,
`TimelineScene.test.tsx`, their tests, and `docs/handoff/`.

*Amendment (Phase 2):* `apps/desktop/ui/src/presentation/` was entirely
**untracked** pre-existing work, and the timeline scene extends four files
inside it. Git cannot commit an edit to an untracked file without adding the
file, so the Phase 2 commit necessarily introduces that whole directory. I
staged the complete directory rather than a partial slice, so the committed
tree stays coherent and buildable. The bulk of those files is not my work —
only the `timeline` additions in `presentationTypes.ts`,
`SpatialSceneContent.tsx`, `SpatialScene.tsx`, `SpatialBriefingStage.tsx`, plus
the two new `schedulePresentation` and `TimelineScene` files.

**D2 — Narration is a projection, not a personality change.**
`conversation.rs:167` forbids narrating internal processing. Rather than
delete that boundary (which exists to stop canned "Working on it!" filler and
is good), narration becomes a **runtime projection derived from durable goal
state** — structured, evidence-backed, and rendered by the UI. The
conversational engine keeps its no-filler boundary. This satisfies reel 1's
visible-work-in-progress while respecting the Constitution's rule that Eevee
must never claim work without evidence, and Observability §16's requirement
that background work be visible.

**D4 — The spatial answer for schedule-shaped work is a timeline, not a map.**
Reel 2 shows a glowing geographic map. Eevee has no geographic data source,
so a map would have to invent coordinates — which violates the Constitution's
rule against claiming anything without evidence, and the presentation
surface's own rule that every scene element binds to a claim and an evidence
record. Eevee *does* hold real time-ordered data (`ScheduleView.next_run_unix_ms`,
`ScheduledJobView.scheduled_for_unix_ms`, consequence and approval flags), so a
timeline is the honest visual response with the data that actually exists.
Reel 2's network-map analogue already exists as the `agent_graph` scene type.
A map becomes possible the moment a real location source is authorized.
*Reviewable later.*

**D3 — Missing subsystems get honest "unavailable" panels, not fake data.**
Calendar and Apple News have no implementation. The Mission Control spec
requires a panel to "say so clearly rather than hiding the absence." I will
surface them as explicitly not-integrated rather than inventing plausible
content, which would violate the no-claiming-work-without-evidence rule.

## Phase 1 — what was built

**New:** `crates/monday-runtime/src/narration.rs`,
`apps/desktop/ui/src/narrationModel.ts`,
`apps/desktop/ui/src/NarrationFeed.tsx`,
`crates/monday-runtime/examples/narration_smoke.rs`, plus tests for each.

Narration is a projection over `GoalExecutionState`, wired into
`MissionControlSnapshot.narration` alongside the existing `tool_activity`
projection. It cannot narrate work the durable state does not contain.

Rules locked by tests:

- Live work reads first-person present tense
  (`"I'm bringing up the application — Open the analytics dashboard."`).
- A completion is only phrased as success when a `Verified` evidence record
  exists; otherwise the line explicitly says there is no verified evidence,
  and the UI tags it `unverified`.
- Read-only / low-stakes tools are never marked approval-gated.
- Approval-required work narrates as waiting on the owner, never as progress.
- No tool arguments, receipts, outputs, provider receipt IDs, log locators, or
  approach fingerprints reach the projection (leak test).
- An unmapped tool gets a neutral line rather than an invented description.

The `NarrationFeed` renders in the always-visible shell, not the Intel drawer,
because reel 1's behaviour is narration *while working*. Live lines sort above
settled ones; settled lines age out after 20s; owner-blocking lines never do.

**The approval gate was not touched.** Audit found it already correct:
`goal_coordinator.rs:470` routes only `ApprovalRequirement::Always` to
approval, and `tool_registry.rs:1061` already tests that high-consequence
tools require it. Phase 1 added narration plus a regression test that
read-only tools stay ungated, rather than changing behaviour.

### Manual end-to-end verification (real runtime, not fixtures)

`cargo run -p monday-runtime --example narration_smoke` — actual output:

```
── Read-only goal in flight ──
  [     Working      ] I'm checking the runtime's current state — Confirm the runtime and Kernel are ready.
     active=true approval_gated=false evidence_backed=false tool=eevee.runtime.inspect

── After requesting a consequential action ──
  [     Working      ] I'm checking the runtime's current state — Confirm the runtime and Kernel are ready.
     active=true approval_gated=false evidence_backed=false tool=eevee.runtime.inspect
  [ AwaitingApproval ] I need your go-ahead before I continue — Write the run summary to a workspace artifact.
     active=false approval_gated=true evidence_backed=false tool=eevee.goal.write_artifact

pending approvals: 1
narration entries: 2
```

The read-only goal dispatched with no approval; the consequential goal was
held at the canonical gate and narrated as waiting, not as progress.

## Phase 2 — what was built

**New:** `apps/desktop/ui/src/presenceModel.ts`,
`apps/desktop/ui/src/PresenceIndicator.tsx`,
`apps/desktop/ui/src/presentation/schedulePresentation.ts`, plus tests, a
`timeline` scene type, and its renderer in `SpatialSceneContent.tsx`.

**Ambient presence.** Audit found `CoreSemanticState` and
`CORE_SEMANTIC_RUNTIME_STATES` already declared in `stateVisuals.ts` and
covered by tests — but **never consumed by the app**. The HUD showed the raw
fourteen-state label at a screen edge. `presenceModel.ts` builds the single
reverse index from that existing map, so the two vocabularies are reconciled
in exactly one place, and `PresenceIndicator` renders it persistently in the
shell. It reads runtime/kernel/event status from the same Mission Control
projection System Status uses, distinguishes healthy / degraded / offline,
counts pending approvals plus blocked narration as "attention", and says
OFFLINE rather than guessing when the bridge is down. The live microphone
overrides the projection for `listening`, because that is a local fact the
snapshot cannot observe in time.

**Spatial feedback.** The presentation surface had four approved scene types
(`process_health`, `goal_progress`, `agent_graph`, `evidence_card`) and no
schedule/travel shape. Added a fifth, `timeline`, on the same surface with the
same discipline: every entry is bound to a claim and a direct evidence record,
parsed by the same validator, and drawn only from the Runtime's own scheduling
projection. See Decision D4 for why timeline and not map.

Two real bugs were found and fixed while verifying in the browser:

- The timeline footnote claimed the schedule's timezone while rendering in the
  viewer's local time. It now formats in the schedule's zone via `timeZone`,
  and says so plainly when the zone is unavailable in that environment.
- The stage eyebrow hardcoded "Project briefing" for every plan. Plans now
  carry an optional `kindLabel`; the schedule plan reads "Schedule".
- The presence chip collided with the centred CORTEX topline at the widest
  label on a narrow window; the detail line now drops below 720px.

### Manual end-to-end verification (real runtime snapshot in the live UI)

`cargo run -p monday-runtime --example narration_smoke -- --json` emits the
exact wire snapshot the UI consumes. Serving that real 8.6 KB snapshot into the
dev server via `window.__EEVEE_DEV__.setSnapshot` rendered:

```
presence: "presence-indicator is-idle health-offline"
          "Eevee status: OFFLINE. No runtime connection."  attention: 1
lines:    [WORKING]   narration-line working is-active
                      "I'm checking the runtime's current state — Confirm the runtime and Kernel are ready."
          [NEEDS YOU] narration-line awaiting_approval is-settled needs-owner
                      "I need your go-ahead before I continue — Write the run summary to a workspace artifact."
```

The real Kernel approval dialog fired for the consequential goal, confirming
the gate holds through the full stack. Typing `what's scheduled` produced the
timeline scene from live scheduling state:

```
"3 observed items, 1 waiting on your approval."
  Mon 4:42 AM  eevee.runtime.inspect   scheduled run
  Mon 7:12 AM  Morning health check     read only
  Tue 6:12 AM  Publish weekly short     external side effect, needs your approval  [NEEDS YOU]
Times shown in Europe/Dublin
```

Correctly time-ordered, timezone-accurate, and the consequential item flagged.

**Known harness limit:** in a plain browser there is no Tauri bridge, so the
presence indicator correctly reports OFFLINE and `activeState` stays `idle`.
The non-offline semantic mappings are covered by unit tests rather than by the
browser harness. Verifying them live needs `cargo tauri dev`.

## Phase 3 — what was built

**New:** `crates/monday-runtime/src/system_status.rs`,
`apps/desktop/ui/src/systemStatusModel.ts`,
`apps/desktop/ui/src/SystemStatusSection.tsx`, plus tests, a
`refresh_subsystem_health` Tauri command, and
`MissionControlSnapshot.system_status`.

Two rules govern the projection, both locked by tests:

1. **Deny by default.** A subsystem the runtime cannot observe is `Unknown`,
   never assumed healthy. Silence is not health.
2. **Absence is stated, not hidden.** Calendar, Apple News, and Plugins have
   no implementation, so they are listed as `NotIntegrated` *with the reason*
   rather than omitted. The spec requires the panel to show the gap.

What is now real and derived from runtime state: runtime, Kernel, and event
system health (healthy / degraded / offline distinguished); scheduler health
from the supervisor's own degraded flag; and tool-registry health from the
actual count of tools unavailable to the executor.

What the host reports, because the runtime cannot see it: voice readiness
(ElevenLabs credential presence) and Hermes gateway reachability (worker
executable availability). `refresh_subsystem_health` performs both — each is a
local check, no network call — so the panel shows real state instead of
staying permanently unreported. Host reports are **allowlisted**
(`REPORTABLE_SUBSYSTEMS`): a caller cannot invent a subsystem and declare it
healthy.

Counts are kept honest: a not-integrated subsystem counts as neither healthy
nor as a failure.

## Phase 4 — what was built

**New:** `crates/monday-runtime/src/planner_memory.rs`,
`crates/monday-runtime/examples/planner_memory_smoke.rs`,
`MondayRuntime::recall_for_goal_planning`,
`MondayRuntime::store_owner_memory`, plus `PlannerContext.
untrusted_recalled_memory` in `apps/desktop/src/goal_planning.rs`.

**Lifecycle verified as real, not aspirational.** `MemoryLifecycle` transitions
are driven by actual policy, not set by hand: owner-sourced → `Confirmed`,
inferred basis → `Inferred`, external → `Candidate`, verified → `Active`,
superseded → `Stale` (`memory.rs:1280`), and `recall_scoped` enforces
`expires_at_unix_ms` and `stale_after_unix_ms` by time (`memory.rs:1401-1402`).
A test proved this the hard way: an attempt to store an inferred memory as
`Active` is normalized back to `Inferred`, so it cannot reach planning until
the owner confirms it.

**Retrieval is now wired into planning.** `PlannerContext` previously held only
`{contract_version, owner_request, objective, available_tools, schema}`. It now
carries `untrusted_recalled_memory`, and both planner entry points — first
attempt and post-restart resume — recall before calling the provider. Resume
re-recalls rather than replaying a stale set, because the owner may have
confirmed, corrected, or revoked memory since the interrupted attempt.

## Decision D6 — planning memory goes through the *provider* gate

The goal planner runs on Hermes, which is a model provider. Reusing the
conversation path's `MemoryRequester::Runtime` would have pushed `Personal`
memories into a provider prompt, violating Constitution §13 ("Minimize provider
context", "Keep secrets out of model prompts") and the Memory Specification's
provider-exposure rules. Planning recall therefore uses
`MemoryRequester::Provider`, which is deny-by-default and requires **all** of:
owner enabled `allow_provider_recall`, planner on the owner's provider
allowlist, the individual memory marked `MemoryProviderExposure::AllowList`,
the planner on *that memory's* allowlist, and `Public` sensitivity.

Under stock settings this means **no memory reaches the planner**. That is the
correct default, not broken wiring, and it is locked by a test.

## Decision D7 — memory is inside the planner idempotency digest

The planner's `task_id` and `idempotency_key` are a SHA-256 of the whole
context, so adding memory changes them. Kept deliberately: the goal coordinator
already requires "a different context or action fingerprint" before another
attempt, so materially different memory *is* a different planning attempt.
Excluding memory from the digest would let two genuinely different contexts
collide on one idempotency key, which is worse. Identical memory still yields
an identical key — tested.

## Gap found and closed while wiring this

`MondayRuntime` had no public way to store a memory with an explicit scope.
`remember()` derives metadata from a legacy source label and always produces
`MemoryProviderExposure::Never`, so **no memory could ever qualify for provider
exposure** and the new retrieval path would have been permanently dead code.
Added `store_owner_memory(StoreMemoryInput)`, which takes explicit provenance,
sensitivity, and scope and is still bounded by owner settings and the same
validation.

Recalled memory is also re-screened for credential-like material in
`validate_input` before it enters a provider prompt — it is not trusted merely
because it came from the runtime — and is capped at `MAX_PLANNER_MEMORIES` (5).

### Manual end-to-end verification (real runtime, real settings gate)

`cargo run -p monday-runtime --example planner_memory_smoke` — actual output:

```
stored deployment window (Public)
stored deployment runbook (Public)
stored deployment contact (Personal)

── Stock owner settings (provider recall off) ──
  objective: plan a deployment window
  (no memory authorized for the planning provider)

── Owner authorized the planning provider ──
  objective: plan a deployment window
  [OwnerStated] deployment window: Deploys happen after 6pm on weekdays  (confidence 900)

── An unrelated objective ──
  objective: render a video thumbnail
  (no memory authorized for the planning provider)
```

Stock settings expose nothing. After opt-in, only the memory that is both
`Public` *and* marked provider-exposable passes — the `Public`-but-unmarked
runbook and the `Personal` contact are both withheld. An unrelated objective
recalls nothing, so retrieval is relevance-scoped rather than a context dump.

## Phase 5 — final verification

Run after `cargo clean`, so this is a cold build from scratch.

| Command | Real result |
| --- | --- |
| `cargo fmt --all --check` | exit 0 |
| `cargo clippy --workspace --all-targets` | exit 0, **0 warnings** |
| `cargo test --workspace` | exit 0, **546 passed / 0 failed / 3 ignored**, 34 suites |
| `npm run lint` | exit 0 |
| `npm run typecheck` | exit 0 |
| `npm test` | exit 0, **323 passed**, 34 files |
| `npm run build` | exit 0 |

Started at 507 cargo / 274 UI tests. Ended at 546 cargo / 323 UI — **+39 cargo,
+49 UI**, nothing removed, nothing skipped.

### Behaviour exercised end to end

1. **Narration** — `narration_smoke` against a real runtime: a read-only goal
   dispatched with `approval_gated=false` and narrated in first-person present
   tense; a consequential goal returned
   `AwaitingApproval { approval_id: "approval-1" }` and narrated as waiting on
   the owner, never as progress.
2. **Ambient presence** — real wire snapshot into the live UI: the indicator
   rendered persistently and reported `OFFLINE / No runtime connection` with
   an attention count of 1, which is the honest state in a browser with no
   Tauri bridge.
3. **Mission Control** — the System Status panel rendered from the same real
   snapshot: `1 need attention`, with
   *Tool registry — Degraded — "6 of 11 registered tools are unavailable to
   the executor"* (a genuinely derived count), Hermes and Voice as
   *Unreported*, and Calendar / Apple News / Plugins as *Not integrated* with
   their reasons. Ordering put the broken item first and healthy last.
4. **Memory retrieval** — `planner_memory_smoke`: nothing recalled under stock
   settings; after the owner authorized the provider, only the memory that was
   both `Public` and provider-marked was recalled, while a `Public`-but-unmarked
   memory and a `Personal` memory were both withheld; an unrelated objective
   recalled nothing.
5. **Timeline scene** — typing `what's scheduled` in the live UI produced
   `3 observed items, 1 waiting on your approval`, correctly time-ordered,
   rendered in the schedule's own timezone, with the consequential item
   flagged `NEEDS YOU`.

## Left undone (deliberate, for review)

- **Hermes and Voice show `Unreported` unless the desktop shell calls
  `refresh_subsystem_health`.** The command exists and both probes are local,
  but nothing calls it automatically yet — a UI-side change, and UI work moved
  to the other session mid-build. One `invoke("refresh_subsystem_health")` on
  connect finishes it.
- **A map scene** for genuinely geographic tasks, once a real location source
  is authorized (see D4).
- **No owner-facing control** yet for authorizing a memory for provider
  exposure. The runtime API (`store_owner_memory`, `update_owner_memory_settings`)
  supports it; there is no UI for it.
- **The browser harness cannot show non-offline presence states**, because
  there is no Tauri bridge in a plain browser. Those mappings are covered by
  unit tests; seeing them live needs `cargo tauri dev`.

## Blockers

None encountered. Nothing in this build was blocked or abandoned.

## Phase checkpoints

| Phase | Checkpoint result |
| --- | --- |
| 0 — Audit | ✅ Baseline green (table above). Audit complete. |
| 1 — Narration | ✅ Green. `cargo fmt --all --check` 0 · `clippy --workspace --all-targets` 0 warnings · `cargo test --workspace` **516 passed / 0 failed** (was 507) · ui `lint` 0 · `typecheck` 0 · `test` **287 passed / 29 files** (was 274) · `build` 0. |
| 2 — Ambient/spatial | ✅ Green. `cargo fmt --all --check` 0 · `clippy --workspace --all-targets` **0 issues** · `cargo test --workspace` **516 passed / 0 failed** · ui `lint` 0 · `typecheck` 0 · `test` **317 passed / 33 files** (was 287) · `build` 0. |
| 3 — Mission Control | ✅ Green. `cargo fmt --all --check` 0 · `clippy --workspace --all-targets` **0 issues** · `cargo test --workspace` **524 passed / 0 failed** (was 516) · ui `lint` 0 · `typecheck` 0 · `test` **323 passed / 34 files** (was 317) · `build` 0. |
| 4 — Memory retrieval | ✅ Green. `cargo fmt --all --check` 0 · `clippy --workspace --all-targets` **0 issues** · `cargo test --workspace` **546 passed / 0 failed** (was 524) · ui `lint` 0 · `typecheck` 0 · `test` **323 passed / 34 files** · `build` 0. |
| 5 — Final pass | ✅ Green from a clean `cargo clean` cold build. **546 cargo / 323 UI passed, 0 failed, 0 clippy warnings.** All four behaviours exercised end to end. |
