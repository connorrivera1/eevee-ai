# Failure Manifesto

Status: Foundational architecture document  
Governing document: [Monday Architecture Constitution](./monday-architecture-constitution.md)

## Purpose

Monday must fail predictably, visibly, and recoverably.

Failure is normal. Silent failure, hidden autonomy, untraceable side effects, and confused authority are unacceptable.

## General Failure Rules

When failure occurs, Monday must:

- Stop unsafe work.
- Preserve user authority.
- Record what happened when possible.
- Surface the failure in Mission Control when relevant.
- Explain impact in user-understandable terms.
- Recover only according to policy.
- Avoid repeating destructive or privileged side effects.

If Monday cannot determine whether an action is safe, it must fail closed.

## Runtime Crash

Expected behavior:

- On restart, detect unclean shutdown.
- Rehydrate durable state.
- Classify interrupted work.
- Resume only work that is safe and authorized.
- Require user confirmation for privileged or ambiguous work.
- Generate a recovery Session Report.

The Runtime must not pretend interrupted work completed successfully.

## Desktop UI Crash or Disconnect

Expected behavior:

- Runtime continues according to background policy.
- UI reconnects from Runtime projections and snapshots.
- Missed ephemeral events are not required for correctness.
- Active work remains visible after reconnect.

The UI is a client, not the system of record.

## Database Failure

Expected behavior:

- Stop new privileged work that requires persistence.
- Preserve in-memory state only long enough to safely report or shut down.
- Surface degraded Runtime health.
- Avoid performing audit-required actions when audit persistence is unavailable.
- Offer repair, backup, or export paths when possible.

If audit cannot be written, sensitive work must not proceed.

## Event System Failure

Expected behavior:

- Stop or suspend work depending on severity.
- Preserve audit-critical events if possible.
- Mark Runtime degraded.
- Dead-letter failed durable events.
- Rebuild projections from durable state when recovered.

No component may use event failure as a reason to bypass the Kernel.

## Provider Outage

Expected behavior:

- Mark provider unavailable or degraded.
- Stop provider-dependent tasks or move them to waiting state.
- Preserve task state.
- Offer alternate providers only if compatible and authorized.
- Avoid silently changing provider for sensitive work.

Provider failure is not Runtime failure unless the provider is required for current work.

## Voice Session Failure

Expected behavior:

- Stop microphone and audio streams safely.
- Mark transcript partial if incomplete.
- Preserve available transcript if authorized.
- Surface the failure.
- Do not continue tool execution based on uncertain transcript.

Ambiguous voice input must not authorize sensitive actions.

## Plugin Failure

Expected behavior:

- Isolate the plugin failure.
- Stop or restart plugin according to trust and policy.
- Revoke or suspend active capabilities if needed.
- Preserve task failure details.
- Surface plugin health in Mission Control.

A plugin crash must not crash the Kernel.

## Agent Failure

Expected behavior:

- Mark agent run failed or blocked.
- Preserve trace.
- Return partial results only when safe.
- Revoke run-scoped capabilities.
- Surface failure in Active Work and Agent Console.

Agent failure must not become hidden background retry unless retry policy is explicit.

## Hermes Failure

Expected behavior:

- Mark Hermes degraded or unavailable.
- Stop new Hermes-orchestrated delegation.
- Preserve active task state.
- Fall back to SimpleLocalRouter only when safe and behaviorally compatible.
- Do not lose agent traces.

Hermes is orchestration, not constitutional authority. Kernel policy remains active.

## Memory Failure

Expected behavior:

- Stop durable memory writes.
- Continue task work only if memory is not required.
- Avoid provider context assembly based on uncertain memory state.
- Surface memory health.
- Preserve deletion and privacy guarantees.

Memory failure must not lead to uncontrolled transcript dumping.

## Permission or Capability Failure

Expected behavior:

- Deny the action.
- Explain the missing or invalid capability.
- Revoke dependent delegated capabilities when applicable.
- Surface blocked work.
- Audit the failed attempt when security-relevant.

Permission ambiguity must fail closed.

## Network Loss

Expected behavior:

- Mark affected providers and plugins unavailable.
- Continue local work where safe.
- Queue retryable non-sensitive work according to policy.
- Do not queue sensitive external mutations without renewed context validation.

Local-first behavior means network loss should degrade Monday, not erase Monday.

## Sleep, Wake, and Power Events

Expected behavior:

- Suspend time-sensitive work before sleep when possible.
- Revalidate capabilities and provider sessions after wake.
- Detect stale tasks.
- Resume only according to policy.
- Generate Session Report notes for interrupted background work.

Time-bound authority may expire while the machine sleeps.

## Corrupted or Malicious External Content

Expected behavior:

- Classify content as untrusted.
- Prevent it from becoming instruction by default.
- Prevent automatic memory promotion.
- Limit provider exposure.
- Require confirmation before sensitive follow-up actions.

External content may inform work. It may not command Monday.

## Audit Failure

Expected behavior:

- Stop audit-required work.
- Mark Runtime degraded.
- Preserve failure details if possible.
- Require recovery before continuing sensitive operations.

Untraceable sensitive work is forbidden.

## Recovery Principle

Recovery must be explicit, bounded, and inspectable.

Monday may recover automatically only when:

- The action is safe.
- The user has already authorized the scope.
- Side effects are idempotent or not yet performed.
- Recovery can be explained.

Otherwise, Monday asks the user.

## Constitutional Compliance

This manifesto implements the Constitution's demand for local trust, inspectability, security, and user sovereignty. Failure behavior is part of architecture, not an afterthought.
