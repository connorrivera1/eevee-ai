# Mission Control Specification

Status: Foundational architecture document  
Governing document: [Monday Architecture Constitution](./monday-architecture-constitution.md)

## Purpose

Mission Control is Monday's default screen and operational dashboard. It answers the user's most important question: what is Monday doing, what needs attention, and where can I start?

Mission Control is not a marketing page and not a decorative home screen. It is the user's live cockpit for the Runtime.

## Read Model

Mission Control reads from dedicated Runtime projections, not directly from every subsystem.

The read model should include:

- Runtime health.
- Kernel health.
- Provider health.
- Agent health.
- Plugin health.
- Active tasks.
- Pending approvals.
- Recent Session Reports.
- Calendar summary.
- Apple news status.
- Selected project health.
- Conversation entry point.

The read model is derived from authoritative Runtime state and events. It is optimized for display and is not the source of truth.

## Dashboard Architecture

Mission Control is composed of operational panels:

- System Status
- Active Work
- Agent Status
- Selected Project Health
- Apple News Status
- Calendar Summary
- Pending Approvals
- Conversation Entry
- Recent Session Reports

Each panel must degrade gracefully. If a subsystem is unavailable, the panel should say so clearly rather than hiding the absence.

## System Status

System Status shows:

- Runtime state.
- Kernel state.
- Event system state.
- Database state.
- Provider connectivity.
- Voice readiness.
- Background execution state.
- Degraded services.

System Status must distinguish healthy, degraded, offline, blocked, and recovering states.

## Active Work

Active Work shows currently running or queued work.

For each item:

- Title.
- Owner.
- State.
- Current step.
- Progress.
- Waiting condition.
- Start time.
- Link to Agent Console or trace.
- Cancellation availability.

No long-running work may be hidden from Active Work unless explicitly classified as low-level system maintenance and still visible in Session Reports.

## Agent Health

Agent Health shows:

- Registered agents.
- Available agents.
- Disabled agents.
- Running agents.
- Failed agents.
- Last run status.
- Capability readiness.
- Provider dependencies.
- Permission blockers.

Agent health must distinguish agent failure from provider failure, permission failure, plugin failure, and task failure.

## Selected Project Health

A project is shown only when Connor selects or supplies it. Monday does not assume a default company, agency, or commercial workflow.

The panel should show:

- Availability.
- Current status.
- Recent activity.
- Blockers.
- Dependencies.
- Required approvals.
- Last successful run.

Every project follows the same four-agent and capability rules. No project receives special authority unless the Kernel grants it.

## Apple News Status

Apple news status is a data-source or plugin health panel, not a privileged system authority.

The panel should show:

- Last refresh.
- Source availability.
- Ingestion state.
- Errors.
- Pending approvals.
- Whether content is untrusted external input.

News content must not become instruction or memory without classification.

## Calendar Summary

Calendar Summary shows user-authorized calendar state.

It should show:

- Current day overview.
- Upcoming events.
- Conflicts.
- Travel or preparation hints when authorized.
- Permission state.
- Sync health.

Calendar descriptions from others are untrusted input unless classified otherwise.

## Conversation Entry Point

Mission Control must provide a clear entry into:

- Text conversation.
- Voice conversation.
- Command palette.
- New task.

Conversation is a primary capability, but it is not the whole product.

## Pending Approvals

Pending approvals must be surfaced prominently when they block work.

Each approval should show:

- Requesting actor.
- Requested capability.
- Scope.
- Reason.
- Duration.
- Data exposure implications.
- Approve, deny, or inspect actions.

## Session Reports

Mission Control surfaces recent Session Reports and notable summaries.

Session Reports help users inspect what happened when the UI was closed, the system recovered, or agents ran in the background.

## Constitutional Compliance

Mission Control implements the Constitution's observability requirement. It must make Monday's work visible without letting the dashboard become a privileged actor or source of truth.
