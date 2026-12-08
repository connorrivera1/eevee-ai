# The Company — team protocol (owner direction, 2026-08-06 night)

The crew is eight named teams; every agent has a human name and a team.
Eevee messages teams in plain English instead of "dispatching deputies".
The UI registry and job routing live in `apps/desktop/ui/src/crewTeams.ts`
(teams, charters, capability notes, rosters; `teamForJob`/`agentForJob`
derive placement for historical jobs). Eevee's own copy of the protocol is
in her core files (`core/teams.md` + a memory.md entry), which is what her
prompt assembly reads — no Rust change was needed for her to know it.

## What the runtime still owes (Phase B)

1. **Explicit fields at spawn**: `team: CrewTeamId` and `agent_name:
   string` on the crew job record. The UI already prefers them over its
   heuristics (`teamForJob`/`agentForJob` check the payload first), so the
   Rust change is additive and backward compatible.
2. **Inter-agent messages**: Customer Service → Engineering escalations
   (and any agent-to-agent exchange) as first-class events, so the team
   log can show agents talking to EACH OTHER. The UI renders only real
   exchanges; this is the data that unlocks that view.
3. **Capability wiring per team**, all inside the existing constitution:
   - Sales / Analytics: browser access; channel credentials from Keychain.
   - Ads & Marketing: Meta Ads MCP pipeline, DORMANT — every spend
     requires the owner's explicit per-campaign ask; no payment method
     wired until he provides one.
   - Customer Service: mail read + draft always; send only after owner
     approval of each draft; escalation authority to Engineering.
   - Engineering: full code read/write/create, strongest model
     (Opus-class); destructive/spending actions keep the approval gates.
   - Runtime: exactly two agents (Atlas, Sentry), health/schedulers.
4. **Naming at creation**: when Eevee creates an agent she names it and
   assigns a team; the registry gains the seat if it's new. Reject unnamed
   spawns.
5. **One issue, one open job** (owner, 2026-08-07: "she's dispatching all
   the agents at once for the same job"): the self-repair retry loop
   spawns a fresh job per attempt for the same repair record, which reads
   as the whole team piling onto one fault. The UI now pins every attempt
   of an issue to ONE named owner (`issueKeyForJob`), but the runtime
   should refuse to open a new job for a repair record / retry chain that
   already has one running — this is what `deputy_reconciliation` (in
   flight on the concurrent workstream) is for.
6. **Vocabulary rename**: runtime strings and ids still say "deputy"
   (`deputy-N`, "isolated deputies require…"). Eevee is instructed to
   translate when speaking; the durable fix renames the runtime's public
   vocabulary to agent/team.

## The one style rule

Team traffic reads like colleagues: one or two sentences, casual, plain
English, no code dumps. `crewPlainReply` enforces the reading side; the
writing side is prompt discipline (core/teams.md).
