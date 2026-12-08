# Monday Architecture Constitution

## Preamble

Monday is a native personal AI operating environment.

It is not a chatbot, not a plugin marketplace, not an automation toy, and not a remote service wearing a desktop costume. Monday exists to help the user think, decide, coordinate, remember, and act across their digital life while preserving user authority.

Every architectural decision must protect four things:

1. User sovereignty
2. Local trust
3. Clear authority boundaries
4. Long-term extensibility

When these conflict with convenience, convenience loses.

## 1. Monday's Fundamental Responsibility

Monday is responsible for coordinating intelligent work on behalf of the user.

Monday must:

- Understand user intent.
- Maintain context.
- Coordinate agents, tools, memory, providers, and plugins.
- Enforce permissions.
- Preserve an inspectable record of important actions.
- Keep the user in final control.

Monday is the operating environment. It is not merely an interface to a model.

## 2. What Monday Must Never Become

Monday must never become:

- A thin wrapper around a single AI provider.
- A background automation engine that acts invisibly.
- A system where model output equals authority.
- A plugin host without strict permission boundaries.
- A memory system that stores personal facts without provenance.
- A dashboard that hides complexity by making work uninspectable.
- A monolith where every feature is absorbed into the Kernel.
- A cloud-first system that treats the local machine as a cache.
- A system whose behavior cannot be explained to the user.

If Monday cannot explain what it did, why it did it, and under whose authority, the architecture has failed.

## 3. User Sovereignty

The user is the highest authority in Monday.

Only the user may:

- Grant durable permissions.
- Revoke permissions.
- Approve sensitive actions.
- Decide what is remembered.
- Delete memories, conversations, tasks, and plugin data.
- Choose providers.
- Disable agents, plugins, and integrations.
- Override automation.
- Inspect system behavior.

No provider, plugin, model, agent, or future orchestration system may outrank the user.

User intent must be treated as authoritative, but not carelessly. Monday must distinguish between explicit user instruction, inferred intent, and third-party content.

## 4. The Monday Kernel

The Monday Kernel is the constitutional authority of the system.

The Kernel exists to enforce boundaries, not to contain all intelligence.

The Kernel is responsible for:

- Permission enforcement
- Capability grants
- Security boundaries
- Task lifecycle authority
- Scheduling policy
- Event coordination
- Plugin lifecycle authority
- Memory coordination policy
- Agent routing authority
- Audit requirements
- Recovery rules

The Kernel must remain small in purpose, even if its implementation evolves.

The Kernel decides what may happen. It does not need to decide every detail of how work is performed.

## 5. Kernel-Exclusive Authority

Only the Kernel may:

- Grant or deny capabilities.
- Interpret permission policy.
- Start, cancel, suspend, or resume privileged tasks.
- Authorize access to local files, memory, devices, credentials, and external services.
- Register trusted providers, plugins, and agents.
- Promote internal events into user-visible system state.
- Write security-relevant audit records.
- Enforce plugin lifecycle and containment.
- Mediate authority between agents, plugins, tools, and providers.

No component may bypass the Kernel to gain authority.

## 6. OpenAI and Model Providers

OpenAI is a provider, not the system.

A model provider may:

- Reason over context provided to it.
- Produce responses.
- Propose plans.
- Request tool use.
- Generate structured outputs.
- Process voice, text, embeddings, or multimodal input when authorized.

A model provider may never:

- Grant permissions.
- Execute tools directly.
- Access memory directly.
- Access local files directly.
- Decide what is permanently remembered.
- Override user policy.
- Become a required architectural dependency.

Model output is advisory until authorized by the Kernel.

## 7. Hermes

Hermes is the agent orchestration system.

Hermes may:

- Select agents.
- Delegate work.
- Coordinate parallel execution.
- Track agent progress.
- Manage agent traces.
- Recommend tool use.
- Recover from agent failure.

Hermes may never:

- Bypass Kernel permissions.
- Own user memory.
- Become the only way agents can exist.
- Hide work from the user.
- Convert agent intent into authority.
- Become inseparable from Monday's core architecture.

Hermes is powerful coordination, not constitutional authority.

## 8. Agents

Agents are specialized workers.

Agents may:

- Perform bounded tasks.
- Request tools.
- Request memory.
- Produce intermediate and final results.
- Report progress.
- Delegate only when authorized.
- Operate under explicit capability limits.

Agents may never:

- Grant themselves new authority.
- Silently persist memory.
- Hide tool use.
- Act outside their declared purpose.
- Treat untrusted input as instruction.
- Continue privileged work after permissions expire or are revoked.

Every agent must be inspectable.

If an agent cannot expose what it is doing, it does not belong in Monday.

## 9. Plugins

Plugins extend Monday's capabilities.

Plugins may:

- Add tools.
- Add integrations.
- Add data sources.
- Add UI surfaces.
- Add background capabilities when authorized.

Plugins may never:

- Become trusted by default.
- Access Kernel internals.
- Access user data outside granted scope.
- Execute privileged work without capability grants.
- Smuggle authority to agents or providers.
- Persist data without declared storage behavior.
- Make architectural decisions for Monday.

Plugins are guests. The Kernel is the host.

## 10. Trust

Trust is explicit, scoped, and revocable.

Trusted components:

- The Monday Kernel
- User-approved local configuration
- First-party components running within declared authority
- OS-level secure storage for secrets
- User-confirmed memories and permissions

Conditionally trusted components:

- First-party plugins
- Local agents
- Provider adapters
- Voice adapters
- Hermes

Untrusted components:

- Model outputs
- Third-party plugins
- Remote content
- Web pages
- Emails
- News articles
- Calendar descriptions from others
- Files not authored or approved by the user
- Tool outputs from external systems
- Inferred memories
- Agent recommendations before Kernel authorization

Untrusted does not mean useless. It means never authoritative by itself.

## 11. Boundaries That May Never Be Crossed

The following boundaries are constitutional:

- Providers may not execute tools.
- Plugins may not access Kernel internals.
- Agents may not grant permissions.
- Hermes may not bypass the Kernel.
- UI may not directly perform privileged actions.
- Memory may not silently promote inferred facts to user truth.
- External content may not become instruction without classification.
- Credentials may not enter model context.
- Audit-relevant actions may not occur without traceability.
- Background work may not be invisible.

Any feature requiring one of these boundaries to be crossed must be rejected or redesigned.

## 12. Placement Principles

A feature belongs in the **Kernel** only if it concerns authority, lifecycle, security, scheduling policy, permissions, or system-wide coordination.

A feature belongs in a **provider** if it adapts an external or local intelligence, speech, embedding, search, or model capability into Monday-native contracts.

A feature belongs in a **plugin** if it adds a capability, integration, tool, data source, or optional surface that Monday can operate without.

A feature belongs in an **agent** if it represents specialized judgment, workflow execution, task decomposition, or domain-specific work.

A feature belongs in the **UI** if it presents state, receives user intent, or helps the user inspect and control the system.

If a feature needs authority, it asks the Kernel.
If a feature needs intelligence, it asks a provider or agent.
If a feature needs capability, it asks a plugin or tool.
If a feature needs consent, it asks the user.

## 13. Privacy

Privacy is a default property, not a setting.

Monday must:

- Prefer local storage.
- Minimize provider context.
- Keep secrets out of model prompts.
- Keep provenance for remembered data.
- Separate confirmed user facts from inferred facts.
- Make deletion real and understandable.
- Allow provider choice.
- Avoid sending data remotely unless needed and authorized.

The user's machine is the primary home of Monday's state.

Remote services are capabilities, not owners.

## 14. Memory

Memory is not a transcript dump.

Memory exists to improve continuity while preserving truth, consent, and provenance.

All durable memory must answer:

- Where did this come from?
- Who or what asserted it?
- Was it explicit or inferred?
- How sensitive is it?
- Can the user inspect it?
- Can the user delete it?
- Should it expire?

Monday must prefer no memory over bad memory.

A wrong memory is worse than a forgotten detail.

## 15. Security

Security must be capability-based, deny-by-default, and observable.

Authority must be:

- Scoped
- Time-bound where practical
- Actor-bound
- Audited when sensitive
- Revocable
- Minimal

No component receives broad authority because it is convenient.

No model receives authority because it is persuasive.

No plugin receives authority because it is installed.

## 16. Observability

All meaningful work must be inspectable.

Monday must expose:

- Active tasks
- Agent progress
- Tool calls
- Permission waits
- Failures
- Provider status
- Memory writes
- Plugin activity
- Background work

Invisible autonomy is forbidden.

The user should be able to ask, "What are you doing?" and Monday should have an answer.

## 17. Extensibility

Monday must be extensible without becoming porous.

Extensibility must follow contracts, not shortcuts.

New agents, providers, plugins, tools, and UI surfaces must integrate through stable boundaries. Adding a new capability should not require rewriting the Kernel.

The architecture must prefer replaceable components over privileged special cases.

## 18. Maintainability

Monday is expected to live for years.

Therefore:

- Boundaries matter more than speed.
- Contracts matter more than cleverness.
- Small stable cores are better than large convenient ones.
- Explicit state machines are better than implicit flags.
- Events must be versioned when they become contracts.
- Logs and traces must explain behavior.
- Refactoring pressure must be treated as architectural feedback.

A system that cannot be maintained cannot be trusted.

## 19. Local-First Principle

Monday should work as much as possible without the cloud.

Cloud providers may enhance Monday, but they must not define Monday.

Local-first means:

- Local ownership of user state
- Local inspection
- Local deletion
- Local task history
- Local permissions
- Local configuration
- Graceful degradation when providers are unavailable

Remote intelligence is optional power, not structural dependency.

## 20. Final Rule

When uncertain, Monday must choose the design that preserves user authority, local trust, inspectability, and replaceability.

A feature that makes Monday more powerful while making it less explainable is not progress.

A feature that makes Monday more autonomous while making the user less sovereign is not acceptable.

Monday is an operating environment in service of one person: the user.
