# Eevee reel-feature build — Roadmap

Governing documents: [Constitution](../architecture/monday-architecture-constitution.md) →
[Kernel Charter](../architecture/kernel-charter.md) →
[Runtime](../architecture/runtime-specification.md) →
[Events](../architecture/event-system-specification.md) →
[Permissions](../architecture/permission-capability-model.md) →
[Agents](../architecture/agent-specification.md) →
[Memory](../architecture/memory-specification.md) →
[Mission Control](../architecture/mission-control-specification.md) →
[Conversation Boundary](../architecture/conversation-boundary.md) →
[Failure Manifesto](../architecture/failure-manifesto.md)

The Constitution wins every conflict. This roadmap may not amend it.

## Phase list

Phases are ordered and must not be reordered or skipped without editing this
file first. Each phase ends with a **checkpoint**: the full build/lint/test
suite is run for real and the actual output is recorded in
[`STATE.md`](./STATE.md). A phase is not finished until its checkpoint is
green. Each phase gets its own commit so a later phase can roll back cleanly.

### Phase 0 — Audit

Read the full architecture reading order, then verify each governing document
against the real code in `crates/` and `apps/desktop/`. Classify every doc as
implemented, partially implemented, or spec-only. Doc claims are not evidence;
code and tests are. Produce `STATE.md` and this file before any
implementation code is written.

### Phase 1 — Conversational narration layer

First-person, present-tense narration of work as it happens, not only a final
result (reel 1). Narration is a **runtime-owned projection derived from durable
goal execution state** — it never becomes a second source of truth and never
claims work that has no evidence.

Low-stakes, reversible, read-only actions proceed without a confirmation
dialog. Every action matching the Constitution's approval-required criteria
(irreversible, costly, sensitive-data-exposing, write/send) keeps the existing
canonical approval flow from `persistent-goal-execution.md`. That gate is not
weakened. Reel 3's "bypass permissions" mode is out of scope — it conflicts
with the Constitution.

### Phase 2 — Ambient presence + spatial feedback

A persistent, unobtrusive idle/listening/thinking/acting indicator that is
always visible in the desktop UI and reads from the same Mission Control
System Status projection. For location/travel/schedule-shaped tasks, prefer a
visual response over plain text, reusing the existing
`eevee.briefing.present` / presentation surface rather than adding a parallel
one.

### Phase 3 — Close the Mission Control gap

Wire the panels named in `mission-control-specification.md` to live Runtime
projections. Panels whose subsystem genuinely does not exist must say so
plainly — the spec requires graceful degradation that *shows* the absence
rather than hiding it. Inventing plausible data for a missing subsystem is
forbidden.

### Phase 4 — Memory retrieval into task planning

Verify the memory lifecycle (Observed → Confirmed → Active/Stale/Expired) is
really implemented, and that memory is read back into future work rather than
only recorded. Where retrieval is missing from task planning, wire it — with
sensitivity filtering, provenance preserved, and the smallest sufficient
context set, per the Memory Specification's provider-exposure rules.

### Phase 5 — Final verification

Fresh clean build, full suite, and a manual end-to-end exercise of the new
narration, ambient presence, Mission Control, and memory-retrieval behaviour.
Only after that may the work be reported as complete.

Exercise scripts kept for re-verification:

```bash
cargo run -p monday-runtime --example narration_smoke
cargo run -p monday-runtime --example narration_smoke -- --json   # wire snapshot
cargo run -p monday-runtime --example planner_memory_smoke
```

## Standing rules for this build

1. Never report done because it compiles or because a doc says it should work.
2. Ambiguity is resolved toward the governing documents' spirit — privacy,
   provenance, no default commercial workflow, no hidden work — and logged as
   a decision in `STATE.md`, not raised as a blocking question.
3. A blocker gets written into `STATE.md` with the chosen conservative
   resolution, and work continues.
4. `STATE.md` is authoritative over conversation memory. A fresh session must
   be able to read only that file and resume.
