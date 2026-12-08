# Kernel Charter

Status: Foundational architecture document  
Governing document: [Monday Architecture Constitution](./monday-architecture-constitution.md)

## Purpose

The Monday Kernel is the constitutional authority of the system. It exists to enforce boundaries, coordinate system-wide lifecycle, and preserve user sovereignty. The Kernel is not the place where every feature lives. It is the place where authority is decided.

This charter defines what the Kernel owns, what it must never own, and how future contributors decide whether something belongs inside the Kernel or outside it.

## Responsibilities

The Kernel is responsible for:

- Interpreting permission policy.
- Issuing, validating, revoking, and auditing capability grants.
- Owning privileged task lifecycle authority.
- Coordinating startup, shutdown, recovery, and runtime health.
- Coordinating the system event fabric.
- Enforcing security boundaries between UI, providers, agents, plugins, tools, memory, and runtime services.
- Owning the registration lifecycle for providers, plugins, agents, and tools.
- Mediating access to local files, devices, credentials, memory, and external accounts.
- Coordinating memory policy without owning memory implementation details.
- Coordinating task scheduling policy without owning all task execution details.
- Providing the authoritative active-work model used by Mission Control and Agent Console.
- Producing security-relevant audit records.

The Kernel decides whether an action is allowed. It does not need to perform every action itself.

## Non-Responsibilities

The Kernel must not become:

- The UI framework.
- The model provider implementation.
- The voice provider implementation.
- The memory database implementation.
- The plugin business logic container.
- The agent reasoning layer.
- The Hermes orchestration implementation.
- A kitchen-sink service where unrelated product features accumulate.

The Kernel must not contain feature-specific integrations such as calendar logic, news ingestion, email triage, file organization behavior, or domain-specific workflows. Those belong in plugins, tools, agents, or providers.

## Authority Boundaries

Only the Kernel may authorize privileged actions. This includes:

- Local filesystem access.
- Credential access.
- Microphone, camera, notification, automation, and OS integrations.
- Durable memory writes.
- Provider calls involving sensitive context.
- Plugin activation and background execution.
- Agent delegation requiring new capability scope.
- Task cancellation, suspension, resumption, and recovery.

The Kernel treats requests from UI, providers, agents, Hermes, plugins, and tools as proposals until authorized.

## Service Composition

The Kernel composes specialized services through explicit boundaries:

- Permission service
- Capability service
- Task lifecycle service
- Scheduler service
- Event coordination service
- Plugin lifecycle service
- Agent routing service
- Runtime health service
- Audit service
- Recovery service

These services may begin inside a single Kernel crate or package, but they must be designed as separable modules. Internal imports should follow the same discipline expected from future extracted packages.

## Future Extraction Boundaries

The following areas are expected candidates for future extraction if they grow:

- Permissions and capabilities
- Task lifecycle and scheduling
- Audit and trace storage
- Runtime health and recovery
- Agent routing contracts
- Plugin lifecycle management
- Event dispatch and projection coordination

Extraction should occur when a module develops independent state, independent test fixtures, independent release risk, or independent scaling concerns.

## Placement Test

A feature belongs in the Kernel only if the answer to at least one question is yes:

- Does it grant, deny, revoke, or constrain authority?
- Does it enforce a security boundary?
- Does it define system-wide lifecycle?
- Does it coordinate privileged task state?
- Does it mediate between independently replaceable subsystems?
- Does it produce audit records for sensitive actions?

If none of these are true, the feature belongs outside the Kernel.

## Anti-Patterns

The following are architecture violations:

- Adding provider-specific request logic directly to the Kernel.
- Adding plugin-specific business rules directly to the Kernel.
- Letting agents mutate Kernel state directly.
- Letting UI bypass the Kernel for privileged operations.
- Treating model output as Kernel policy.
- Adding new Kernel APIs because they are convenient rather than authoritative.
- Storing user memory in Kernel-owned structures rather than memory-owned stores.

## Constitutional Compliance

This charter implements the Constitution's rules on Kernel-exclusive authority, user sovereignty, inspectability, and replaceability. Any change that expands Kernel authority must justify why it preserves a smaller, clearer, more enforceable system rather than creating a monolith.
