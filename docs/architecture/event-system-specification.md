# Event System Specification

Status: Foundational architecture document  
Governing document: [Monday Architecture Constitution](./monday-architecture-constitution.md)

## Purpose

Monday uses typed events to coordinate subsystems without collapsing them into direct dependencies. Events are contracts of communication, not substitutes for ownership.

The event system must preserve authority boundaries, observability, replayability where needed, and predictable failure behavior.

## Event Taxonomy

Monday events are divided into four primary classes:

- Domain events
- Ephemeral stream events
- Projection events
- Audit events

Each class has different durability, ordering, replay, and delivery expectations.

## Domain Events

Domain events describe meaningful state transitions in Monday's system of record.

Examples:

- TaskStarted
- TaskCompleted
- PermissionGranted
- AgentRunCreated
- PluginActivated
- MemoryPromoted
- ProviderUnavailable

Domain events should be durable when they affect recoverable state.

## Ephemeral Stream Events

Ephemeral stream events describe high-frequency or temporary activity.

Examples:

- ModelTokenDelta
- VoiceTranscriptPartial
- AudioLevelChanged
- AgentProgressTick
- ProviderStreamHeartbeat

Ephemeral events are not required to survive process restart. Clients must tolerate loss and resynchronize from snapshots or projections.

## Projection Events

Projection events update read models used by Mission Control, Agent Console, and other UI clients.

Examples:

- MissionControlStatusChanged
- ActiveTaskProjectionUpdated
- AgentHealthProjectionUpdated
- RuntimeHealthProjectionUpdated
- PendingApprovalProjectionUpdated

Projection events are derived from authoritative state. They are optimized for display and must not become the source of truth.

## Audit Events

Audit events record security-relevant or user-relevant actions.

Examples:

- CapabilityIssued
- CapabilityRevoked
- SensitiveFileRead
- CredentialAccessed
- MemoryWritten
- PluginToolExecuted
- ProviderReceivedSensitiveContext

Audit events are durable, append-oriented, and traceable. They must include actor, capability, correlation, timestamp, and outcome where applicable.

## Event Metadata

Every non-ephemeral event must include:

- Event ID
- Event type
- Event version
- Timestamp
- Correlation ID
- Causation ID when available
- Actor ID
- Source component
- Task ID when applicable
- Session ID when applicable

Ephemeral events should include correlation metadata when they participate in a task, voice session, or provider stream.

## Correlation IDs

Correlation IDs connect user intent, Kernel decisions, provider calls, tool use, agent runs, plugin activity, memory writes, and UI projections.

Every user-initiated unit of work must receive a correlation ID at ingress. That ID follows the work until completion, cancellation, or failure.

## Delivery Guarantees

Monday does not promise global exactly-once delivery.

Delivery guarantees are per event class:

- Ephemeral stream events: best effort.
- Projection events: at-most-once with snapshot repair.
- Domain events: at-least-once with idempotent handlers.
- Audit events: durable append with failure escalation.

Handlers for durable events must be idempotent.

## Ordering

Monday guarantees causal ordering only within bounded streams such as:

- A single task.
- A single agent run.
- A single voice session.
- A single provider stream.
- A single plugin execution.

Global event ordering must not be assumed.

## Versioning

Events that cross component boundaries are versioned contracts.

Rules:

- Event type names are stable.
- Payload changes require versioning when compatibility is affected.
- Consumers must ignore unknown fields.
- Deprecated events must have migration or compatibility policy.
- Persisted event formats must remain readable across app upgrades.

## Replay

Replay is supported for durable domain events and audit events.

Replay may be used to:

- Rebuild projections.
- Reconstruct Agent Console timelines.
- Generate Session Reports.
- Diagnose failure.
- Recover interrupted work.

Replay must not re-execute side effects unless explicitly routed through recovery policy.

## Backpressure

The event system must prevent high-volume producers from degrading the Runtime.

Backpressure strategies include:

- Dropping or coalescing ephemeral events.
- Rate-limiting plugin and provider streams.
- Buffer size limits.
- Priority queues for permission, audit, and cancellation events.
- Consumer isolation.
- Runtime health degradation signals.

## Dead-Letter Handling

Durable events that cannot be processed must be sent to a dead-letter path.

Dead-letter records must include:

- Original event.
- Failure reason.
- Handler identity.
- Retry count.
- Timestamp.
- Correlation ID.
- Recovery recommendation.

Dead-letter state must be visible in Mission Control when user attention is needed.

## Event Bus Failure

If the event system is degraded:

- New privileged work should stop unless safe.
- Current work should checkpoint or cancel according to policy.
- Audit event failure must escalate immediately.
- Mission Control must show degraded Runtime health.

The system must prefer stopping work over performing untraceable work.

## Constitutional Compliance

The event system exists to make work inspectable, bounded, and replaceable. It must not become an authority system. Authorization belongs to the Kernel; events communicate decisions and facts.
