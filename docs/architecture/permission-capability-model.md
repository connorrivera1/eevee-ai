# Permission and Capability Model

Status: Foundational architecture document  
Governing document: [Monday Architecture Constitution](./monday-architecture-constitution.md)

## Purpose

Monday uses a capability-based permission model. Authority is explicit, scoped, revocable, and inspectable.

No component receives authority merely because it is installed, trusted, intelligent, or convenient.

## Core Concepts

Permission is a durable user-approved policy.

Capability is a specific grant issued by the Kernel for a bounded action or class of actions.

Approval is the user interaction or policy match that permits the Kernel to issue a capability.

Actor is the component requesting or exercising authority.

Scope defines what the capability covers.

Delegation is the controlled transfer or subdivision of capability from one actor chain to another.

## Capability Tokens

A capability token represents Kernel-issued authority.

Every capability must include:

- Capability ID.
- Actor ID.
- Actor chain.
- Capability type.
- Scope.
- Issued time.
- Expiration.
- Issuing policy.
- Correlation ID.
- Revocation status.
- Audit requirement.

Capability tokens are not model-visible secrets. They are internal authority records.

## Trust Levels

Trust levels guide default policy. They do not remove the need for scoped authority.

Trust levels:

- Kernel trusted.
- First-party trusted within declared authority.
- Conditionally trusted provider adapter.
- Conditionally trusted voice adapter.
- Conditionally trusted local agent.
- First-party plugin.
- Local development plugin.
- Signed third-party plugin.
- Untrusted external content.

Trust may reduce friction. It must not erase boundaries.

## Approval Flows

Approval flows:

- One-time approval.
- Session approval.
- Time-bound approval.
- Resource-scoped approval.
- Durable approval.
- Denial.
- Revocation.

Approval prompts must explain:

- Who is requesting access.
- What access is requested.
- Why it is needed.
- How long it lasts.
- What will be visible or persisted.
- Whether data may leave the machine.

## Delegation

Delegation must be narrower than or equal to the parent authority.

Delegation records must include:

- Parent actor.
- Child actor.
- Parent capability.
- Delegated capability.
- Delegation reason.
- Scope reduction.
- Expiration.
- Correlation ID.

Agents, plugins, and Hermes may request delegation. Only the Kernel grants it.

## Revocation

Revocation invalidates future use of a capability.

Revocation may be triggered by:

- User action.
- Expiration.
- Task cancellation.
- Plugin disablement.
- Agent disablement.
- Provider disablement.
- Security policy.
- Runtime recovery policy.

Revocation must propagate to active tasks. Tasks must stop, suspend, or request new approval according to policy.

## Expiration

Capabilities should expire by default unless there is a clear reason for durability.

Expiration types:

- Immediate action.
- Task lifetime.
- Session lifetime.
- Time-bound.
- Durable until revoked.

Durable capabilities require stronger user understanding and stronger auditability.

## Audit Requirements

Audit is required for:

- Credential access.
- Sensitive file access.
- Durable memory writes.
- Provider calls containing sensitive context.
- Plugin tool execution.
- External account mutation.
- Background execution.
- Delegated capability issuance.
- Permission changes.

Audit records must include actor, action, scope, outcome, timestamp, and correlation ID.

## Deny-by-Default

If policy is unclear, Monday denies the action or asks the user.

The system must not silently broaden scope to make a task succeed.

## Constitutional Compliance

This model implements the Constitution's principle that authority is user-rooted and Kernel-enforced. Model output, agent intent, plugin installation, and provider capability never equal authorization.
