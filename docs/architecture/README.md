# Monday Architecture Repository

This directory contains the governing architecture documents for Monday.

The highest governing document is the [Monday Architecture Constitution](./monday-architecture-constitution.md). It is immutable unless explicitly amended by project leadership. All other architecture documents must comply with it.

## Reading Order

1. [Monday Architecture Constitution](./monday-architecture-constitution.md)
2. [Kernel Charter](./kernel-charter.md)
3. [Runtime Specification](./runtime-specification.md)
4. [Event System Specification](./event-system-specification.md)
5. [Permission and Capability Model](./permission-capability-model.md)
6. [Agent Specification](./agent-specification.md)
7. [Memory Specification](./memory-specification.md)
8. [Mission Control Specification](./mission-control-specification.md)
9. [Conversation Boundary](./conversation-boundary.md)
10. [Failure Manifesto](./failure-manifesto.md)

## Product Workflow Specifications

- [Ranking Shorts Pipeline Specification](./ranking-shorts-pipeline-specification.md)
- [Persistent Goal Execution](./persistent-goal-execution.md)
- [Briefing-driven Application Control](./briefing-driven-application-control.md)

## Governance Rule

If a lower-level document conflicts with the Constitution, the Constitution wins.

If implementation pressure conflicts with these documents, either the implementation must change or the architecture must be explicitly amended.
