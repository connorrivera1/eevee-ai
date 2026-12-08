# Persistent goal execution

Eevee's durable execution authority is the versioned `GoalExecutionState` in
`monday-actions`. The runtime persists that state inside the existing SQLite
runtime snapshot; there is no second goal database.

An executable goal must contain an owner request, parsed objective, explicit
success criteria, a durable plan, and at least one registered tool action.
Completion is valid only after every planned step is verified and direct
criterion-matching evidence is attached. Startup validation rejects persisted
states that claim completion without completed steps, timestamps, verified
attempts, or supporting evidence.

The owner-objective entry point persists a goal in `planning` before calling
Hermes. Planning is a bounded, tool-free canonical agent execution: the
planner receives only the owner request, objective, and available registered
tool contracts; it must return one strict 1-16 step JSON DAG. Runtime core then
independently validates tool availability, input schemas, dependencies,
identity, and attempt budgets before committing that plan onto the same goal
ID. A timeout, malformed plan, unavailable tool, or planner failure leaves a
durable blocked planning goal and a failed or blocked planning execution. It
cannot disappear or become completed.

Committed steps dispatch sequentially through the same registry executor.
Dependencies prevent a later step from starting early, and a failed
verification stops the plan before the next step. The compatibility command
that accepts an already typed `RegisteredGoalPlanRequest` remains available
for trusted internal callers, but free-form owner objectives use the
persistent planner path.

The production text and Scribe voice surfaces route `task_assignment` intent
to this same persistent entry point. They do not give executable requests to
the conversational Hermes session. Questions and ordinary conversation remain
conversation turns; task assignments create a goal first and speak only the
observed completed, awaiting-approval, blocked, failed, or active state.
Context-bound tools such as `eevee.briefing.present` are omitted from generic
planning because they require a separately persisted briefing plan.

## Lifecycle and recovery

The canonical states are `queued`, `planning`, `executing`, `verifying`,
`awaiting_approval`, `blocked`, `failed`, `completed`, and `cancelled`.
Interrupted attempts remain interrupted until the registered interruption
policy is evaluated:

- `resume_automatically` reuses the same durable idempotent invocation.
- `verify_before_resume` schedules verifier-only work and never replays the
  original side effect.
- `renew_approval` invalidates the former single-use authorization and creates
  a new exact request.
- `never_resume` records a blocker and the smallest required owner action.

If termination interrupts the external planner before it returns a complete
plan, restart converts the planless goal to `blocked` with
`planning_interrupted_by_restart`; it is never left silently planning or
marked complete. The UI exposes Resume. A revision-bound owner resume must
match the durable owner request and objective, resolves that exact blocker,
preserves the goal ID, and starts a fresh canonical planning execution. The
interrupted provider execution remains non-successful audit history.

Retryable failures create an explicit blocker. A retry is prepared only after a
different context or action fingerprint is observed, and it is limited by the
tool's registered maximum attempts. Repeating an unchanged failed approach is
rejected.

## Authoritative tool contract

`monday-runtime::ToolRegistry` is the execution authority for tool identity,
version, schemas, permission scope, risk, approval, idempotency, timeout,
retry, verification, audit, dependencies, availability, and interruption
policy. The desktop executor currently implements:

- `eevee.runtime.inspect`
- `eevee.application.open`
- `eevee.briefing.present`
- `eevee.goal.write_artifact`
- `eevee.workspace.read_file`

Other known tools remain registered so their contracts are discoverable, but
they are marked unavailable to the Phase 3 executor until their legacy
transport is migrated. The registry rejects those actions before invocation;
it never reports an unimplemented executor as available.

`eevee.briefing.present` is available only through the separately persisted
briefing-plan path. It is deliberately omitted from generic free-form planning
because its exact item, evidence, resource, locator, and owner-notice binding
must already exist before execution.

`eevee.application.open` version `2.0.0` accepts only one exact installed
application display name. It cannot carry a URL, file, deep link, or navigation target; those
read-only supporting-resource cases remain exclusively owned by
`eevee.briefing.present`. The application-open executor resolves only
non-symlink bundles inside the standard macOS application roots, reads the
bundle identifier and executable from bundle metadata, and checks one matching
process by bundle identifier and single-PID executable path. It never scans or
records process command lines.

Success requires the exact bundle executable, a frontmost application process,
and at least one non-minimized visible window. A previously visible window is
returned without relaunching the application; a background window is focused
and reported as reused only when its stable window identity is retained. The
receipt records exact process verification, visibility, focus, visible-window
count, reuse, whether a launch request occurred, and a sanitized visible-state
reference. Restart recovery runs this verifier only and never replays
open/focus.

## Canonical approvals

Kernel approvals bind a goal, step, tool invocation, typed action digest,
idempotency key, exact scope, consequence, authorization type, approving
party, expiration, resolution, execution result, and audit trail. A
single-use authorization is consumed only by the exact approved invocation.

Working legacy transports use canonical compatibility adapters:

- Hermes navigation stores and revalidates the canonical typed binding while
  retaining its protected session transport. Sanitized audit events omit
  session identifiers and turn tokens.
- RankForge publishing carries the canonical binding into its durable
  single-use approval receipt, revalidates the digest, bytes, privacy, rights,
  expiry, and revocation state immediately before upload, and records the
  execution result.

## Evidence and UI

Tool receipts and verifier results become structured direct, inferred, or
unverified evidence records associated with a goal, step, attempt, criterion,
and invocation. Goal completion creates separate goal-level evidence that
explains which verified step result satisfied the objective.

The Intel drawer exposes an owner-objective form, every active goal, recent
terminal history, current and completed steps, blockers, pending approvals
with exact consequences, evidence, revision-bound cancel/resume controls, and
a safe registered runtime health check. Planning, registered-tool execution,
verification, approval, and recovery are visible through the same durable goal
and canonical agent projections. Snapshot revisions prevent stale UI actions
from mutating newer goal state.
