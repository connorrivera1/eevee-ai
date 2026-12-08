# Agent Specification

Status: Foundational architecture document  
Governing document: [Monday Architecture Constitution](./monday-architecture-constitution.md)

## Purpose

Agents are specialized workers that perform bounded work on behalf of the user. Agents may reason, plan, inspect context, request tools, and report results. Agents do not own authority.

This specification defines the stable contract that allows agents to be added, replaced, inspected, and eventually orchestrated by Hermes without rewriting the Kernel.

## Agent Contract

Every agent must declare:

- Stable agent ID.
- Human-readable name.
- Purpose.
- Capabilities.
- Input expectations.
- Output expectations.
- Required permissions.
- Memory policy.
- Tool access policy.
- Concurrency policy.
- Timeout policy.
- Progress reporting behavior.
- Trace behavior.
- Failure behavior.

An agent that cannot declare its purpose and authority requirements is not eligible to run.

## Agent Lifecycle

Agent lifecycle states:

- Registered
- Available
- Selected
- Starting
- Running
- WaitingForPermission
- WaitingForTool
- WaitingForUser
- Blocked
- Completing
- Completed
- Failed
- Cancelled
- Disabled

State transitions must be explicit. Agents may not continue privileged work after cancellation, disablement, or permission revocation.

## Capabilities

Capabilities describe what an agent can do, not what it is allowed to do in a specific run.

Examples:

- summarize_calendar
- research_topic
- organize_files
- draft_message
- monitor_news
- manage_task_plan

Capabilities are matched by the AgentRouter or Hermes. Actual authority still requires Kernel-issued capability grants.

## Permission Model

Agents request permissions through the Kernel.

Agents may not:

- Grant themselves permissions.
- Reuse another agent's capability grant unless delegation permits it.
- Convert model output into authority.
- Request broad access when a narrow scope is sufficient.

Every permission request must include:

- Actor.
- Purpose.
- Requested capability.
- Scope.
- Expected duration.
- User-visible explanation.
- Correlation ID.

## Memory Interaction

Agents may request memory access according to their memory policy.

Memory interactions are classified as:

- Read none.
- Read task-scoped.
- Read user-confirmed only.
- Read inferred with warning.
- Propose memory write.
- Request durable memory write.

Agents may propose memory changes, but memory promotion follows the Memory Specification and Kernel authorization policy.

## Progress Reporting

Agents must report progress for long-running work.

Progress reports should include:

- Current step.
- Status.
- Percent or phase when meaningful.
- Tool currently in use.
- Waiting condition.
- Partial result when useful.
- Estimated next action when known.

Agent Console depends on progress reporting. An agent that cannot report meaningful progress may only run short, bounded tasks.

## Tracing

Each agent run receives a trace ID.

Agent traces must capture:

- Run start and end.
- Inputs.
- Major reasoning steps where safe to expose.
- Tool requests.
- Permission requests.
- Provider calls.
- Memory reads and write proposals.
- Errors.
- Final output.

Traces must distinguish user-visible summaries from sensitive internal details.

## Concurrency Rules

Agents must declare concurrency policy:

- Single run globally.
- Single run per user task.
- Parallel read-only runs.
- Parallel runs with isolated state.
- Exclusive access to named resources.

The Kernel or Hermes enforces concurrency. Agents may not coordinate concurrency through hidden global state.

## Delegation

Agents may delegate only when:

- The AgentRouter or Hermes permits delegation.
- The delegated work is traceable.
- The delegated actor receives scoped authority.
- The parent run remains visible.

Delegation never transfers user sovereignty or Kernel authority.

## Failure Behavior

Agent failure must produce:

- Failure state.
- User-readable reason.
- Recoverability classification.
- Partial results when safe.
- Trace link.
- Recommended next action.

Agents should fail closed when permissions, memory, provider access, or tool results are ambiguous.

## Constitutional Compliance

Agents are workers, not authorities. This specification implements the Constitution's rules that all agent activity must be bounded, inspectable, permissioned, and subordinate to the user and Kernel.
