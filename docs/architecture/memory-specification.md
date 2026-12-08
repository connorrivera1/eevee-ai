# Memory Specification

Status: Foundational architecture document  
Governing document: [Monday Architecture Constitution](./monday-architecture-constitution.md)

## Purpose

Monday memory exists to improve continuity without sacrificing truth, privacy, consent, or user control.

Memory is not a transcript dump. Memory is structured, provenance-backed, inspectable context.

## Memory Classes

Monday recognizes these memory classes:

- Working memory: short-lived context for current work.
- Episodic memory: conversation and task history.
- Semantic memory: stable facts, preferences, and learned context.
- Procedural memory: user-approved routines and workflows.
- System memory: Runtime and configuration state.

These classes may share infrastructure but must retain distinct policies.

## Memory Lifecycle

Memory lifecycle states:

- Observed
- Candidate
- Inferred
- Proposed
- Confirmed
- Active
- Stale
- Expired
- Rejected
- Deleted

Not every observation becomes memory. Not every memory candidate becomes durable. Not every durable memory remains active forever.

## Provenance

Every durable memory must record provenance.

Provenance includes:

- Source type.
- Source actor.
- Source conversation, task, tool, file, or provider reference.
- Timestamp.
- Whether the user explicitly stated it.
- Whether it was inferred.
- Whether it came from external content.
- Confidence at creation.

Memory without provenance is not eligible for durable semantic use.

## Confidence

Memory confidence describes how reliable a memory is.

Confidence inputs may include:

- Explicit user confirmation.
- Repetition across trusted sources.
- Recency.
- Source trust level.
- Contradictions.
- Sensitivity.
- Whether the memory was inferred.

Low-confidence memories must not be treated as user truth. They may be surfaced for confirmation or used cautiously as weak context.

## Sensitivity

Memory must classify sensitivity.

Sensitivity categories:

- Public
- Personal
- Sensitive
- Secret
- Regulated or high-risk

Sensitive memories require stronger controls around provider exposure, plugin access, export, and deletion.

Secrets must not be stored as ordinary memory. Credentials belong in secure storage.

## Expiration

Memory should expire when it is likely to become stale, risky, or irrelevant.

Expiration may be:

- Time-based.
- Event-based.
- User-triggered.
- Confidence-based.
- Source-based.

Some memories may be durable until revoked, but durability must be intentional.

## Promotion Rules

Memory promotion is the movement from weaker memory states to stronger states.

Promotion examples:

- Observed to candidate.
- Candidate to inferred.
- Inferred to proposed.
- Proposed to confirmed.
- Confirmed to active.

Only user-confirmed or policy-approved memories may become strong semantic memory.

Inferred memories must remain distinguishable from explicit user facts.

## Poisoning Protection

Monday must defend against memory poisoning.

Poisoning sources include:

- Prompt-injected documents.
- Malicious websites.
- Emails or calendar descriptions from others.
- Tool outputs from compromised systems.
- Agent hallucinations.
- Overconfident summaries.

Protections:

- Mark external content as untrusted.
- Preserve source type and actor.
- Do not promote external assertions into user facts without confirmation.
- Prefer source-linked recall over unsupported summaries.
- Detect contradictions.
- Allow user rejection.
- Keep inferred memories separate from confirmed memories.

## User Inspection

The user must be able to inspect memory.

Inspection must show:

- Memory content.
- Source.
- Confidence.
- Sensitivity.
- Created time.
- Last used time when available.
- Expiration.
- Whether it is explicit or inferred.
- Where it has been used when practical.

The user must be able to edit, pin, confirm, reject, expire, and delete memory according to policy.

## Provider Exposure

Memory may be included in provider context only when:

- It is relevant.
- Its sensitivity permits exposure.
- The provider is allowed for that context.
- The user or policy authorizes the exposure.
- The amount of context is minimized.

Provider context should contain the smallest memory set necessary for the task.

## Deletion

Deletion must be real and understandable.

Deleting memory should remove it from active recall, semantic retrieval, projections, and future provider context. Audit records may retain minimal deletion metadata where required for system integrity, but deleted personal content should not remain casually recoverable.

## Constitutional Compliance

This specification implements the Constitution's memory rules: provenance, user control, privacy, and the principle that bad memory is worse than no memory.
