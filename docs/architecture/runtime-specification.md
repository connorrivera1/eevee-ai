# Runtime Specification

Status: Foundational architecture document  
Governing document: [Monday Architecture Constitution](./monday-architecture-constitution.md)

## Purpose

The Monday Runtime is the always-running local operating layer of Monday. It is separate from the Desktop UI. The Desktop UI is a client of the Runtime.

The Runtime exists so Monday can coordinate background work, recover cleanly, maintain system state, and remain inspectable even when no main window is open.

## Runtime Definition

The Runtime is the long-lived local process or process group responsible for:

- Kernel initialization.
- Local state access.
- Task scheduling.
- Event dispatch.
- Provider registration.
- Plugin lifecycle.
- Agent routing.
- Runtime health reporting.
- Session Report generation.
- Recovery after crash, sleep, shutdown, or network loss.

The Runtime is not the visual application. It may exist before, during, and after Desktop UI windows.

## Desktop UI Relationship

The Desktop UI is a Runtime client.

The UI may:

- Display Runtime state.
- Submit user intent.
- Request conversation or voice sessions.
- Show active tasks and agent progress.
- Surface approvals.
- Inspect Session Reports.

The UI may not:

- Execute privileged actions directly.
- Own task truth.
- Own permission truth.
- Mutate memory directly.
- Treat local UI state as authoritative Runtime state.

If the UI disconnects, the Runtime continues according to policy. When the UI reconnects, it synchronizes from Runtime state and projections.

## Startup

Runtime startup proceeds in ordered phases:

1. Load local configuration.
2. Initialize secure storage access.
3. Open persistence stores.
4. Initialize the Kernel.
5. Load permission and capability state.
6. Initialize event dispatch.
7. Rehydrate operational state.
8. Register providers, plugins, tools, and agents.
9. Recover interrupted tasks according to policy.
10. Publish RuntimeReady or RuntimeDegraded.

Startup must produce an inspectable status. Partial startup is allowed only when degraded capabilities are explicit.

## Shutdown

Runtime shutdown must be intentional and observable.

Shutdown phases:

1. Stop accepting new privileged work.
2. Notify connected clients.
3. Request cancellation or suspension for active tasks according to policy.
4. Flush durable state, audit records, and task checkpoints.
5. Close provider, plugin, and voice sessions.
6. Persist final Runtime status.
7. Emit a shutdown Session Report.

The Runtime must distinguish graceful shutdown from crash, forced termination, sleep interruption, and update restart.

## Recovery

On restart, the Runtime must inspect previous state and classify interrupted work:

- Completed and durable
- Safe to resume
- Requires user confirmation
- Failed and reportable
- Unsafe to resume
- Unknown and quarantined

Recovery must never silently resume privileged work that requires renewed user authority.

## Synchronization

Clients synchronize with the Runtime using:

- Current state snapshots.
- Projection read models.
- Durable task history.
- Event replay where appropriate.
- Fresh subscriptions for live updates.

The UI must tolerate missed ephemeral events. Mission Control and Agent Console must be reconstructable from authoritative Runtime state, not from fragile UI-local event history.

## Background Execution

Background execution is allowed only when:

- The work is user-authorized.
- The capability scope is valid.
- The task is visible in active work or Session Reports.
- The work has a cancellation and recovery policy.
- Sensitive actions are audited.

Invisible autonomy is forbidden by the Constitution.

## Session Reports

A Session Report is the user's readable account of what the Runtime did during a period of activity.

Session Reports summarize:

- Runtime start and stop times.
- Active tasks.
- Completed tasks.
- Failed or blocked tasks.
- Agent activity.
- Plugin activity.
- Provider health.
- Memory writes.
- Permission prompts and approvals.
- Recovery actions.
- Notable errors.

Session Reports are not raw logs. They are user-facing operational summaries backed by traceable records.

## Runtime Health

Runtime health includes:

- Kernel health.
- Event system health.
- Database health.
- Provider connectivity.
- Plugin runtime health.
- Agent router health.
- Memory subsystem health.
- Scheduler health.
- Pending approvals.
- Failed or quarantined work.

Runtime health must be available to Mission Control.

## Constitutional Compliance

The Runtime exists to make Monday local-first, inspectable, recoverable, and user-sovereign. It must never become a hidden automation daemon. Background work remains legitimate only while it is authorized, observable, and recoverable.
