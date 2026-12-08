EEVEE — MASTER WORK DIRECTIVE

READ THIS FIRST

You are working on EEVEE, Connor’s personal, persistent, Jarvis-like AI operating system.

Before changing code:

1. Inspect the entire existing EEVEE repository.
2. Determine what already exists and works.
3. Do not rebuild functioning systems unnecessarily.
4. Map the existing implementation against this specification.
5. Produce a gap analysis.
6. Then begin implementing the missing architecture incrementally.
7. Build, run, test, and verify real functionality before declaring anything complete.

This is an implementation directive, not brainstorming.

Do not casually redesign the architecture because one model, runtime, provider, or library becomes inconvenient.

If an implementation component fails, replace that component behind its interface.

Do not solve problems by removing the capabilities described here.

Do not create hundreds of placeholders and call the architecture finished.

The target experience is:

Connor talks naturally to EEVEE.

EEVEE understands what he means, what he is doing, what is on his screen, what has been happening around him, what project is involved, and what capabilities she has available.

EEVEE determines what needs to happen.

EEVEE delegates difficult cognition invisibly.

EEVEE operates tools/computers when authorized.

EEVEE adapts when things fail.

EEVEE verifies the result.

EEVEE communicates everything back as EEVEE.

Connor should never have to manage EEVEE’s internal machinery.

⸻

1. THE CENTRAL IDEA: EEVEE IS NOT A MODEL

Do not make the mistake of treating EEVEE as one LLM.

EEVEE herself is the persistent system.

Models are temporary cognitive resources EEVEE can use.

The architecture is:

                          CONNOR
                             │
          ┌──────────────────┼──────────────────┐
          │                  │                  │
        VOICE             iMESSAGE            UI
          │                  │                  │
          └──────────────────┼──────────────────┘
                             ▼
                     EEVEE PRESENCE
                  local conversational EEVEE
                             │
                             ▼
                       EEVEE CORE
                 deterministic control plane
                             │
                             ▼
                 EEVEE PERSISTENT MIND
                             │
       ┌─────────────────────┼─────────────────────┐
       ▼                     ▼                     ▼
   PERCEPTION             MEMORY                GOALS
       │                     │                     │
       └─────────────────────┼─────────────────────┘
                             ▼
                     COGNITIVE DEMANDS
                             │
                ┌────────────┼────────────┐
                ▼            ▼            ▼
              LUNA         TERRA         SOL
                │            │            │
                └────────────┼────────────┘
                             ▼
                      findings/thoughts
                             │
                             ▼
                   EEVEE PERSISTENT MIND
                             │
             ┌───────────────┼───────────────┐
             ▼               ▼               ▼
           HANDS          PRESENTATION    PROACTIVITY
             │               │               │
             ▼               ▼               ▼
        Computer/API        UI/maps       intervention
        Browser/files       news/etc.     background work
             │               │               │
             └───────────────┼───────────────┘
                             ▼
                           CONNOR

The important rule:

EEVEE persists independently of whichever model happens to be thinking for her at a given moment.

⸻

2. HARDWARE

Permanent production host:

Apple Silicon Mac mini — 16 GB unified memory

Development/training machine:

MacBook Pro — M5 Pro — 24 GB unified memory

The Mac mini must be capable of running EEVEE 24/7.

Do not require a large reasoning model to remain resident on the Mac mini.

The Mac mini should permanently host:

* EEVEE Core;
* Persistent Mind;
* local conversational model;
* task state;
* project/workspace state;
* UI;
* memory;
* voice pipeline;
* perception services;
* event listeners;
* Obsidian integration;
* worker clients;
* tool execution;
* verification;
* proactivity engine.

Heavy cognition may run elsewhere.

⸻

3. LOCAL CONVERSATIONAL EEVEE

Current preferred candidate:

LFM2.5-2.6B, appropriately quantized for Apple Silicon.

Place behind:

ConversationalProvider

Do not tightly couple the architecture to this checkpoint.

The local model exists primarily to be EEVEE socially.

⸻

4. WHAT TO TRAIN

Fine-tune the local conversational model on:

* EEVEE’s personality;
* tone;
* conversational habits;
* social timing;
* contextual references;
* proactive phrasing;
* humor;
* interruption behavior;
* uncertainty;
* concise explanations;
* natural progress updates;
* how to disagree;
* how to ask necessary questions;
* how to stay silent;
* how to translate backend results into EEVEE’s voice.

Do not try to fine-tune the local model to:

* debug Meridian;
* operate RankForge;
* perform deep research;
* operate arbitrary websites;
* perform difficult coding;
* understand every future capability;
* execute every tool.

Those capabilities belong elsewhere.

⸻

5. EEVEE PERSONALITY

EEVEE may naturally address Connor as:

* Connor;
* Boss;
* Sir;

depending on context.

She should be:

* competent;
* composed;
* observant;
* independent;
* concise;
* proactive without becoming irritating;
* occasionally dry/funny;
* socially intelligent;
* comfortable talking casually;
* capable of serious professional communication.

Avoid:

* customer-service language;
* fake enthusiasm;
* excessive acknowledgements;
* robotic narration;
* constant apologies;
* sycophancy.

EEVEE should not automatically agree with Connor.

Example:

“For what it’s worth, Boss, I think your underlying point was reasonable. I don’t think the way you made the last part helped you, though.”

⸻

6. ONE IDENTITY

Connor always speaks to EEVEE.

Never require Connor to speak directly to:

* Luna;
* Terra;
* Sol;
* Codex;
* research workers;
* engineering workers;
* Meridian workers;
* RankForge workers.

Those are invisible implementation details.

Raw worker:

OAuth callback rejected because redirect_uri does not match registered URI.

EEVEE:

“I hit a callback mismatch. I found the configuration causing it and I’m correcting it now.”

Raw worker:

Root cause found. Tests 86/86.

EEVEE:

“Found it. I corrected the issue and the tests are clean.”

EEVEE owns all user-facing communication.

⸻

7. EEVEE CORE

EEVEE Core is deterministic software.

It is not an LLM.

It owns:

* task database;
* workspace registry;
* project registry;
* worker registry;
* event bus;
* world state;
* Persistent Mind;
* context builder;
* permissions;
* approvals;
* memory;
* schedules;
* worker lifecycle;
* routing;
* capabilities;
* skills;
* UI state;
* perception state;
* verification;
* retries;
* cancellation;
* audit history;
* proactive triggers;
* Goal Executor;
* resource management.

Models may propose.

Core decides.

⸻

8. THE PERSISTENT MIND / COGNITIVE BLACKBOARD

Implement a persistent cognitive state independent of any model.

This is one of the most important architectural components.

Conceptually it contains:

CURRENT WORLD
- what Connor is doing
- active applications
- screen state
- time
- environment
CURRENT CONVERSATION
- what has recently been said
- who said it
- current topic
- unresolved questions
CURRENT INTENT
- what Connor appears to be trying to accomplish
ACTIVE GOALS
- objectives
- plans
- progress
- blockers
- next steps
PROJECT STATE
- Meridian
- RankForge
- other projects
THOUGHTS
- hypotheses
- possible solutions
- background-worker discoveries
- confidence
- whether spoken/unspoken
- expiration
RECENT EVENTS
- worker completion
- failures
- important email
- screen changes
- system events
AVAILABLE CAPABILITIES
- tools
- UI surfaces
- workers
- skills
RELEVANT MEMORY
- retrieved long-term context

This state survives model sessions.

⸻

9. PERSISTENT THOUGHT OBJECTS

Thoughts should be first-class objects.

Example:

thought:
  id: 9281
  workspace: Meridian
  origin: background_reasoning
  subject: caching_architecture
  content: >
    Webhook invalidation should probably have a TTL fallback.
  confidence: 0.84
  status: unspoken
  interruption_value: low
  expires_at:

A worker can generate a thought.

EEVEE does not necessarily say it immediately.

Later Connor says:

“Eevee, what do you think?”

The local conversational model receives the thought and explains it naturally.

Thoughts may later become:

* confirmed;
* disproven;
* expired;
* superseded;
* promoted to memory.

⸻

10. PERSISTENT GOALS

Goals must also exist independently of workers.

Example:

goal:
  objective: Explain Meridian conversion decline
  workspace: Meridian
  known:
    - Traffic is approximately unchanged
  hypotheses:
    - id: ad_quality
      status: rejected
    - id: onboarding_regression
      status: investigating
  evidence:
    - Conversion decline began after Tuesday deployment
  next_cognitive_need:
    Compare deployment timeline against funnel drop

If Sol disappears, another worker can continue from this state.

⸻

11. COGNITIVE DEMANDS

Do not route everything merely by department.

Core should be capable of creating cognitive demands.

Examples:

NEED:
understand unfamiliar screen
NEED:
research current API requirements
NEED:
solve architecture conflict
NEED:
investigate business anomaly
NEED:
modify repository
NEED:
explain result to Connor

Workers advertise capabilities.

Core selects the appropriate resource.

⸻

12. WORKER HIERARCHY

Correct strength ordering:

Local EEVEE → Luna → Terra → Sol

Local EEVEE

Conversation and lightweight inference.

Luna

Moderate/cheaper reasoning and research.

Terra

Stronger deep reasoning, investigation and research.

Sol

Maximum rigor:

* difficult engineering;
* serious coding;
* architecture;
* difficult computer use;
* hardest investigations;
* complex long-horizon work.

These names are logical capability tiers.

Backing models/providers may change.

⸻

13. ESCALATION

Support:

Local
  ↓
Luna
  ↓
Terra
  ↓
Sol

Do not escalate unnecessarily.

Do not restart from scratch.

Carry forward:

* objective;
* evidence;
* failed attempts;
* thoughts;
* current state;
* artifacts;
* permissions.

⸻

14. GOAL-LEVEL AUTONOMY

Connor should give outcomes, not procedures.

Examples:

“Fix this.”

“Research this.”

“Figure out what happened.”

“Build this.”

“Set this up.”

“Take care of it.”

EEVEE determines the steps.

⸻

15. GOAL EXECUTOR

Implement:

USER GOAL
   ↓
resolve references
   ↓
determine desired outcome
   ↓
identify project/workspace
   ↓
gather state
   ↓
define constraints
   ↓
define success criteria
   ↓
find existing skill
   ↓
if necessary create cognitive demand
   ↓
select worker
   ↓
plan
   ↓
execute
   ↓
observe
   ↓
evaluate
   ↓
adapt
   ↓
continue
   ↓
verify
   ↓
complete

⸻

16. DYNAMIC PLANNING

Plans must adapt.

PLAN
 ↓
ACTION
 ↓
OBSERVATION
 ↓
EXPECTED?
 ├─ YES → continue
 └─ NO
       ↓
     diagnose
       ↓
     research
       ↓
     revise hypothesis
       ↓
     revise plan
       ↓
     alternate/retry

Do not stop after one recoverable failure.

⸻

17. FAILURE JOURNAL

Maintain:

attempt:
  action:
  expected:
  actual:
  error:
  hypothesis:
  correction:
  correction_result:

Prevent repeated loops.

⸻

18. AUTHORIZATION ENVELOPE

Tasks must carry explicit permissions.

Typically autonomous:

* research;
* reading;
* local development;
* tests;
* reversible configuration;
* browsing;
* drafting;
* local files.

Explicit approval required at minimum for:

* spending Connor’s money;
* purchases;
* payment information;
* identity verification;
* major security changes;
* destructive operations;
* consequential contractual acceptance;
* configured production actions.

Do not repeatedly ask permission for an action already authorized.

⸻

19. COMPUTER USE

From Connor’s perspective:

EEVEE uses the computer.

Engineering implementation:

A selected worker decides what should happen; EEVEE Core owns the hands.

Flow:

Connor
"Take care of this."
    ↓
EEVEE understands current context
    ↓
Core creates goal
    ↓
Luna/Terra/Sol reasons
    ↓
worker requests action
    ↓
Core validates permission
    ↓
computer tool executes
    ↓
new screen/system state
    ↓
worker observes
    ↓
repeat
    ↓
Core verifies
    ↓
EEVEE reports

⸻

20. COMPUTER CONTROL HIERARCHY

Prefer:

Official API
→ MCP/connector
→ CLI/filesystem
→ Browser DOM
→ macOS Accessibility
→ AppleScript/JXA
→ visual mouse/keyboard

Do not visually click something if a deterministic interface exists.

⸻

21. VERIFICATION

Workers do not certify their own work.

Worker:

“I fixed it.”

Core:

* runs tests;
* checks actual state;
* reproduces scenario;
* verifies expected result.

Only Core may set:

VERIFIED_COMPLETE

False completion is a critical system failure.

⸻

22. ALWAYS-LISTENING PIPELINE

Implement locally:

Microphone
 ↓
noise suppression
 ↓
Silero VAD
 ↓
speaker diarization
 ↓
Connor speaker verification
 ↓
streaming STT
 ↓
semantic turn detection
 ↓
addressability classifier
 ↓
ambient context

Speech detection does not equal EEVEE being addressed.

⸻

23. ADDRESSABILITY

Classify:

ADDRESSED
MAYBE_ADDRESSED
NOT_ADDRESSED

Understand:

* Connor → EEVEE;
* Connor → another person;
* other person → Connor;
* other person → EEVEE;
* thinking aloud;
* TV/background;
* unknown.

NOT_ADDRESSED:

stay silent.

But relevant ambient context may still update the Persistent Mind.

⸻

24. AMBIENT CONTEXT

Example:

conversation:
  topic: Meridian caching architecture
  participants:
    - Connor
    - Speaker A
    - Speaker B
  ideas:
    - permanent caching
    - webhook invalidation
    - TTL fallback
  consensus:
    webhook invalidation
  unresolved:
    missed webhook events

Connor later says:

“Eevee?”

EEVEE already knows what everyone was discussing.

⸻

25. SILENT THINKING

When a substantive problem appears in ambient conversation:

conversation detected
 ↓
local semantic summarization
 ↓
important problem?
 ↓
create cognitive demand
 ↓
Luna/Terra/Sol reasons
 ↓
write thought into Persistent Mind
 ↓
remain silent

Later:

“Eevee?”

EEVEE can use the already-generated thought.

⸻

26. INTERRUPTING EEVEE

EEVEE must support natural barge-in.

If EEVEE is speaking and Connor begins:

1. detect Connor speech;
2. duck/stop TTS;
3. preserve where EEVEE was interrupted;
4. transcribe Connor;
5. interpret his response in relation to what EEVEE was saying;
6. respond naturally.

Do not restart the entire previous answer.

⸻

27. EEVEE INTERRUPTING CONNOR

Implement an Interruption Policy outside the conversational model.

Possible states:

DO_NOT_INTERRUPT
WAIT_FOR_OPENING
INTERRUPT_WHEN_CONNOR_STOPS
INTERRUPT_NOW

Inputs:

* urgency;
* importance;
* current speakers;
* whether Connor is speaking;
* whether EEVEE was asked for updates;
* current social context;
* interrupt value.

Most information should not cause immediate interruption.

⸻

28. PROACTIVE STUCK DETECTION

EEVEE should be capable of noticing Connor struggling.

Signals may include:

* repeated errors;
* repeated clicks;
* repeated builds;
* repeated retries;
* long dwell;
* switching between documentation and application;
* searches for the same error;
* frustration speech;
* known unresolved goal.

Example:

repeated failure        HIGH
time on problem         HIGH
repeated UI actions     HIGH
docs switching          MEDIUM
frustration speech      MEDIUM
stuck confidence        96%

Then generate:

PROACTIVE_ASSISTANCE_CANDIDATE

⸻

29. “NEED A HAND?”

If the interruption policy permits it:

“Need a hand?”

or:

“Boss, want me to take a look?”

Crucially:

If Connor says:

“Please.”

EEVEE must already know what he needs help with.

Do not ask:

“What do you need help with?”

The current goal/screen/attempt history is already in the Persistent Mind.

⸻

30. DIFFERENT RESPONSES TO HELP OFFER

Connor:

“Just tell me what I’m doing wrong.”

→ advice only.

Connor:

“Take over.”

→ grant computer-control scope.

Connor:

“What do you think?”

→ analysis.

Connor:

“Nah, I got it.”

→ back off and create suppression period.

Do not offer again two minutes later unless circumstances materially change.

⸻

31. SCREEN PERCEPTION

EEVEE must understand what Connor is looking at without manual screenshots.

Use:

* ScreenCaptureKit;
* Accessibility;
* browser DOM;
* active application;
* active window;
* repository/project association;
* intelligent screenshots;
* vision when structured information is insufficient.

Do not continuously stream 60 FPS into an LLM.

⸻

32. SEMANTIC SCREEN STATE

Maintain:

screen:
  app: Chrome
  website: Meta Developer Portal
  page: CONTINUATION FROM SECTION 32

32. SEMANTIC SCREEN STATE

Maintain structured screen context such as:

screen:
  app: Chrome
  website: Meta Developer Portal
  page: OAuth Settings
  visible_error: Redirect URI mismatch
  selected_element: Valid OAuth Redirect URIs
  current_project: MyMeridian
  recent_actions:
    - changed callback
    - reopened documentation
    - retried authorization
  repeated_error_count: 4

The purpose is not to preserve screenshots indefinitely.

The purpose is to maintain enough structured context that EEVEE understands what Connor is doing and can reason about it later.

⸻

33. SCREEN CHANGE TRIGGERS

Trigger deeper inspection when:

* active application changes;
* active window changes;
* browser navigation occurs;
* a dialog appears;
* a meaningful visual change occurs;
* a repeated error appears;
* Connor explicitly references something visible;
* the Accessibility/DOM state is insufficient;
* stuck detection activates;
* computer-use reasoning requires visual confirmation.

Avoid unnecessary constant vision-model use.

⸻

34. SCREEN CONTEXT + LANGUAGE FUSION

Connor may say:

“What the hell is this?”

while pointing at, selecting, or staring at something on screen.

EEVEE should resolve the referent using:

* selected UI element;
* active window;
* cursor/focus where available;
* recent screen change;
* recent conversation;
* current project.

Do not force Connor to explain visible context that EEVEE already has.

⸻

35. EXISTING EEVEE UI

The existing EEVEE UI must remain a first-class part of the system.

Do not replace it unnecessarily.

The UI should not merely be decorative.

It should be both:

* an output surface for EEVEE;
* an input surface for Connor.

⸻

36. UI CAPABILITY REGISTRY

Register UI surfaces dynamically.

Potential surfaces include:

MapSurface
NewsSurface
DailyPlanSurface
ArchitectureSurface
MeridianSurface
RankForgeSurface
ResearchSurface
TimelineSurface
CodeSurface
DiffSurface
ProjectSurface
AnalyticsSurface
TaskSurface
WorkerSurface
HealthSurface

New surfaces should be addable without retraining the conversational model.

⸻

37. COMMON UI SURFACE CONTRACT

Where relevant, surfaces should support a common interaction contract:

SHOW
UPDATE
FOCUS
SELECT
ANNOTATE
COMPARE
HIGHLIGHT
GET_STATE
HANDLE_USER_EVENT

This lets EEVEE Core reason about presentation consistently.

⸻

38. SPEAK / DISPLAY / ACT

Every EEVEE turn may independently produce:

speak:
display:
act:

Example:

Connor:

“What’s the plan today?”

speak:
  "You've got three things I'd prioritize."
display:
  surface: DailyPlanSurface
  action: SHOW
  args:
    date: today
act:
  none

Example:

Connor:

“Pull up London.”

speak:
  "Got it."
display:
  surface: MapSurface
  action: SHOW
  args:
    location: London, UK
act:
  none

⸻

39. INFERENTIAL UI

Connor should not always have to explicitly request a visual.

EEVEE should infer when a surface would materially help.

Examples:

* schedule discussion → DailyPlanSurface;
* geography → MapSurface;
* live news → NewsSurface;
* system design → ArchitectureSurface;
* Meridian metrics → AnalyticsSurface;
* code changes → DiffSurface;
* investigation → ResearchSurface / TimelineSurface;
* ECG/health data → HealthSurface.

Example:

EEVEE says:

“Meridian fulfillment costs jumped yesterday.”

The relevant chart should appear automatically.

⸻

40. UI STATE BECOMES CONVERSATIONAL CONTEXT

What Connor:

* clicks;
* drags;
* selects;
* highlights;
* zooms;
* focuses;

must become part of EEVEE’s active context.

Examples:

Connor clicks a chart point:

“Why is this so high?”

EEVEE knows which point.

Connor highlights code:

“Would this fix it?”

EEVEE knows the selected code.

Connor selects a news story:

“What led up to this?”

EEVEE knows which story.

⸻

41. ARCHITECTURE SURFACE

For complex system design, implement a dedicated interactive architecture workspace.

It should support:

* 2D and/or 3D topology;
* services;
* models;
* databases;
* hosts;
* networks;
* APIs;
* queues;
* workers;
* data flows;
* security boundaries;
* memory budgets;
* compute budgets;
* latency estimates;
* cost assumptions;
* dependencies.

⸻

42. ARCHITECTURE REQUEST FLOW

Connor:

“Let’s design Eevee Mark 2.”

Flow:

resolve project
 ↓
identify architecture objective
 ↓
collect constraints
 ↓
inspect existing implementation
 ↓
create architecture cognitive demand
 ↓
select Terra/Sol as appropriate
 ↓
research relevant technologies
 ↓
generate alternatives
 ↓
create structured graph
 ↓
render ArchitectureSurface

⸻

43. STRUCTURED ARCHITECTURE GRAPH

Architecture state should exist as data.

Example:

{
  "nodes": [
    {
      "id": "presence",
      "type": "model",
      "host": "mac-mini",
      "memory_estimate_mb": 1800
    },
    {
      "id": "core",
      "type": "service",
      "host": "mac-mini"
    }
  ],
  "edges": [
    {
      "from": "presence",
      "to": "core",
      "type": "request"
    }
  ]
}

The visualization should render the structured graph.

Do not treat the diagram image itself as authoritative state.

⸻

44. BIDIRECTIONAL ARCHITECTURE EDITING

Connor should be able to drag components around.

Example:

VisionModel

moves from:

RemoteWorker

to:

MacMini

The UI emits:

{
  "event": "architecture_node_moved",
  "node": "VisionModel",
  "old_host": "RemoteWorker",
  "new_host": "MacMini"
}

EEVEE receives this immediately and reevaluates the architecture.

⸻

45. VOICE + UI FUSION

Connor may move something while saying:

“What if we put this here?”

EEVEE should receive:

speech:
"What if we put this here?"
ui_event:
VisionModel moved RemoteWorker → MacMini

Therefore:

this = VisionModel

here = MacMini

No clarification should be required if the UI event resolves the reference.

⸻

46. ARCHITECTURE VALIDATION LEVELS

Do not display fake confidence.

Use explicit levels.

CONCEPTUAL

Architecture appears internally coherent.

STATICALLY VALIDATED

Check:

* interfaces;
* dependencies;
* required services;
* memory estimates;
* compatibility;
* permissions;
* security boundaries.

SIMULATED

Test estimated workloads/resources.

PROTOTYPE VERIFIED

Build representative implementation and test it.

PRODUCTION VERIFIED

Real implementation passes defined production acceptance criteria.

⸻

47. ARCHITECTURE ANALYSIS

Evaluate:

* RAM;
* CPU;
* GPU;
* storage;
* concurrency;
* bandwidth;
* latency;
* cost;
* failure modes;
* security;
* maintainability;
* scaling;
* external dependencies.

EEVEE should be capable of saying:

“I wouldn’t move that onto the mini, Boss. It works conceptually, but it pushes us too close to the memory ceiling once voice and perception are active.”

⸻

48. ARCHITECTURE ALTERNATIVES

Connor:

“Give me three ways to build this.”

EEVEE should:

1. create multiple architecture candidates;
2. show them visually;
3. explain tradeoffs;
4. compare cost/risk/complexity;
5. allow Connor to combine them;
6. rerun validation after each meaningful change.

⸻

49. NEW PROJECT CREATION

Connor should be able to say:

“Start a new project and index it as Eevee Mark 2.”

EEVEE should:

1. search for matching existing project;
2. create a new project if none exists;
3. infer preliminary project type;
4. create local project structure;
5. initialize metadata;
6. initialize local Git if appropriate;
7. ask about remote hosting only if relevant;
8. register project;
9. open the relevant project surface.

⸻

50. PROJECT TYPES

Possible project types:

software
research
business
creative
planning
architecture
general

Project type may evolve over time.

Do not force an early classification permanently.

⸻

51. GIT VS GITHUB

EEVEE must understand that local Git and GitHub are separate decisions.

If Connor says:

“Keep this local.”

Store:

git:
  initialized: true
  remote: null
remote_publication:
  allowed: false

Do not upload to any remote provider.

⸻

52. PROJECT CONTINUITY

Connor should be able to ask:

“Where were we with Mark 2?”

EEVEE should retrieve:

* active tasks;
* recent decisions;
* architecture;
* repository state;
* commits;
* blockers;
* relevant memories;
* Obsidian notes;
* worker discoveries.

Then answer naturally.

⸻

53. “WORK ON THIS PROJECT”

Connor:

“Work on Mark 2 for a while.”

EEVEE should:

1. resolve the workspace;
2. inspect project state;
3. identify the highest-value actionable goal;
4. create/resume the appropriate worker;
5. continue autonomously;
6. update Connor only when useful.

⸻

54. DYNAMIC CAPABILITY REGISTRY

EEVEE must support new features without requiring conversational retraining.

The rule is:

Train who EEVEE is. Register what EEVEE can do.

Maintain a Capability Registry.

Examples:

calendar.get_schedule
map.show_location
news.get_current_events
research.investigate
computer.control
architecture.analyze
meridian.debug
rankforge.repair
health.review_ecg
project.create

⸻

55. CAPABILITY DEFINITIONS

Each capability should define metadata such as:

id:
description:
supported_intents:
required_inputs:
optional_inputs:
workspace:
worker_requirement:
tools:
permissions:
risk_class:
preferred_surface:
verification:
failure_behavior:

Example:

id: health.review_ecg
supported_intents:
  - review_ecg
  - inspect_heart_rhythm
worker_requirement:
  minimum: Terra
  preferred: Sol
preferred_surface:
  HealthSurface
risk_class:
  high_stakes_health
verification:
  required: true

⸻

56. CAPABILITY DISCOVERY

Do not inject every available capability into every model turn.

Narrow by:

* active workspace;
* current screen;
* user intent;
* selected UI object;
* project;
* recent context.

Then expose only relevant capabilities.

⸻

57. CAPABILITY COMPOSITION

A single user goal may require multiple capabilities.

Example:

“Look at this ECG, compare it to my recent heart rate, and show me the weird beats.”

Could compose:

health.get_ecg
+
health.get_heart_rate
+
health.review_ecg
+
research.medical_reference
+
HealthSurface.highlight

The Goal Executor should compose them automatically.

⸻

58. ADDING NEW FEATURES

Adding a new capability should look like:

BUILD CAPABILITY
 ↓
REGISTER CAPABILITY
 ↓
REGISTER TOOLS
 ↓
REGISTER UI
 ↓
REGISTER PERMISSIONS
 ↓
REGISTER VERIFICATION
 ↓
TEST
 ↓
EEVEE CAN NOW USE IT

Not:

BUILD FEATURE
 ↓
RETRAIN EEVEE
 ↓
HOPE SHE LEARNED IT

Retrain conversational EEVEE only if her conversational behavior itself needs improvement.

⸻

59. UNKNOWN CAPABILITIES

If Connor asks for something EEVEE cannot currently do:

Do not hallucinate capability.

Determine whether EEVEE can:

1. solve it using generic tools;
2. create a temporary workflow;
3. build a reusable capability;
4. clearly state what access is missing.

⸻

60. NEWS CAPABILITY

Current news must use live retrieval, not stale model knowledge.

Connor may say:

“What’s happening today?”

“Anything important overnight?”

“What’s going on with Apple?”

Flow:

request
 ↓
retrieve current sources
 ↓
deduplicate
 ↓
cross-check
 ↓
rank importance
 ↓
NewsSurface
 ↓
EEVEE summary

⸻

61. NEWS UI

NewsSurface should support:

* headline;
* source;
* timestamp;
* image;
* topic;
* location;
* related stories;
* source links;
* timeline;
* map;
* comparison of conflicting reports.

⸻

62. NEWS FOLLOW-UPS

Connor selects a story:

“Where did this happen?”

Open/focus MapSurface.

Connor:

“What led up to it?”

Create research/investigation goal.

Connor:

“Do those statements actually line up?”

Escalate to deeper investigative reasoning.

⸻

63. RESEARCH WORKSPACE

Research must be persistent and structured.

Store:

* objective;
* hypotheses;
* sources;
* evidence;
* claims;
* contradictions;
* timeline;
* open questions;
* conclusions;
* confidence.

⸻

64. RESEARCH MODES

Quick

Luna.

Deep

Terra.

Investigative / Detective

Terra or Sol.

⸻

65. DETECTIVE MODE

Connor should be able to say:

“Something doesn’t add up. Figure out what’s going on.”

Use:

define question
 ↓
establish facts
 ↓
collect authoritative evidence
 ↓
build timeline
 ↓
extract claims
 ↓
identify contradictions
 ↓
generate competing hypotheses
 ↓
follow leads
 ↓
search for disconfirming evidence
 ↓
revise hypotheses
 ↓
repeat
 ↓
produce defensible conclusion

Do not prematurely settle on the first explanation.

⸻

66. EVIDENCE MODEL

Store claims and evidence separately.

Example:

claim:
  text:
  confidence:
evidence:
  - source:
    supports_or_refutes:
    date:
    reliability:

EEVEE must distinguish:

* observed fact;
* inference;
* hypothesis;
* unresolved uncertainty.

⸻

67. RESEARCH UI

ResearchSurface may show:

* claims;
* sources;
* evidence;
* hypotheses;
* timeline;
* contradictions;
* unresolved questions;
* confidence.

Connor should be able to click evidence and ask questions about it.

⸻

68. MERIDIAN WORKSPACE

MyMeridian requires a dedicated persistent workspace.

It may include:

* engineering;
* customer service;
* Shopify;
* ad-spend integrations;
* billing;
* profitability;
* onboarding;
* analytics;
* infrastructure;
* monitoring;
* incidents;
* compliance;
* merchant investigations.

⸻

69. MERIDIAN EMAIL MONITORING

New relevant email should create an event.

Flow:

email arrives
 ↓
classify relevance
 ↓
associate customer/merchant
 ↓
classify issue
 ↓
known skill?
 ├─ yes → execute
 └─ no → create Meridian investigation

Do not automatically send consequential replies unless policy permits.

⸻

70. CUSTOMER SERVICE CASE MODEL

Store:

case_id:
merchant:
customer:
issue:
severity:
source:
related_data:
related_logs:
related_code:
hypotheses:
status:
response_state:

⸻

71. CUSTOMER ISSUE TO ENGINEERING

Example:

“My profit numbers don’t match Shopify.”

EEVEE should be able to:

1. retrieve account context;
2. inspect Shopify values;
3. inspect Meridian values;
4. trace calculation;
5. classify root cause;
6. create engineering task if necessary;
7. reproduce;
8. patch;
9. test;
10. verify;
11. prepare response.

One user issue may span multiple internal workflows while remaining one EEVEE goal.

⸻

72. MERIDIAN MONITORING

Monitor meaningful signals without sending every log to an LLM.

Examples:

* error spikes;
* webhook failures;
* queue backlog;
* latency anomalies;
* database failures;
* deployment failures;
* integration outages;
* merchant-impacting incidents.

⸻

73. MERIDIAN INCIDENT RESPONSE

signal
 ↓
threshold/rule
 ↓
incident created
 ↓
collect evidence
 ↓
known recovery skill?
 ↓
otherwise worker
 ↓
diagnose
 ↓
repair if authorized
 ↓
verify
 ↓
record
 ↓
notify Connor if material

⸻

74. MERIDIAN FEATURE DEVELOPMENT

Connor:

“Add a better way to show ad-spend discrepancies.”

EEVEE should:

1. understand feature goal;
2. inspect current implementation;
3. generate plan;
4. optionally show UI/architecture concept;
5. create engineering worker;
6. use isolated branch/worktree;
7. implement;
8. test;
9. show preview/diff;
10. verify.

⸻

75. RANKFORGE WORKSPACE

RankForge should primarily be deterministic.

Possible pipeline:

topic discovery
 ↓
concept selection
 ↓
script
 ↓
assets
 ↓
voice
 ↓
video assembly
 ↓
captions
 ↓
quality control
 ↓
schedule
 ↓
publish
 ↓
analytics

⸻

76. RANKFORGE STATE

Represent each job explicitly.

job_id:
platform:
concept:
current_stage:
status:
artifacts:
errors:
retry_count:
scheduled_time:
published_url:
analytics:

⸻

77. RANKFORGE INTELLIGENCE

Use Luna/Terra/Sol only where actual cognition is valuable.

Examples:

* strategy;
* hook improvement;
* performance analysis;
* platform changes;
* novel formats;
* pipeline failures;
* engineering changes.

Do not use expensive cognition for basic deterministic processing.

⸻

78. RANKFORGE FAILURE RECOVERY

failure
 ↓
identify stage
 ↓
known recovery skill
 ↓
attempt recovery
 ↓
verify
 ↓
if unresolved:
  worker investigates
 ↓
repair
 ↓
resume original job
 ↓
verify publication

⸻

79. RANKFORGE ANALYTICS

Connor:

“Why did this one flop?”

Resolve selected/recent video and analyze:

* hook;
* retention;
* completion;
* engagement;
* audience;
* traffic;
* timing;
* topic;
* format;
* comparison to successful examples.

Render AnalyticsSurface if useful.

⸻

80. MARKETING / ADS

EEVEE should support goal-level marketing workflows.

Connor:

“Make five ads for this.”

Flow:

identify product/objective
 ↓
retrieve past performance
 ↓
research market
 ↓
identify audience
 ↓
generate angles
 ↓
hooks/scripts
 ↓
specialized media tools
 ↓
assembly
 ↓
QA
 ↓
approval if needed
 ↓
publish
 ↓
analytics
 ↓
learn

⸻

81. SPECIALIZED MEDIA TOOLS

Use dedicated providers for:

* images;
* video;
* voice;
* editing;
* rendering;
* captions.

Heavy workers handle:

* strategy;
* prompting;
* selection;
* review;
* iteration.

⸻

82. MARKETING EXPERIMENT MEMORY

Track:

* campaign;
* creative;
* audience;
* angle;
* platform;
* spend;
* CTR;
* conversion;
* ROAS;
* retention;
* notes.

Use this to inform future work.

Do not claim causality without sufficient evidence.

⸻

83. OBSIDIAN INTEGRATION

Connect EEVEE to an Obsidian vault.

Principle:

watch continuously → index continuously → retrieve continuously → write selectively

Obsidian is durable human-readable knowledge.

It is not the sole operational database.

⸻

84. OBSIDIAN WATCHER

Monitor:

* create;
* edit;
* move;
* delete.

Re-index only affected notes where possible.

⸻

85. OBSIDIAN PARSING

Parse:

* markdown;
* frontmatter;
* headings;
* links;
* backlinks;
* tags;
* dates;
* project references.

⸻

86. OBSIDIAN RETRIEVAL

When building task context:

1. identify workspace;
2. identify objective;
3. retrieve relevant notes;
4. rank by relevance, recency, and authority;
5. provide only useful notes.

Do not dump the entire vault into prompts.

⸻

87. OBSIDIAN WRITEBACK

Write durable knowledge such as:

* explicit decisions;
* architecture;
* verified lessons;
* incidents;
* root causes;
* project status;
* reusable procedures;
* important research.

Do not write every model thought.

⸻

88. KNOWLEDGE PROMOTION

Classify candidate knowledge:

TRANSIENT
HYPOTHESIS
USER_STATED
VERIFIED
DURABLE

Example:

“Refunds might be the problem.”

Do not save as fact.

After verification:

“Refunds were deducted twice.”

Promote to durable knowledge.

⸻

89. MEMORY CLASSES

Maintain:

Stable Memory
Project Memory
Episodic Memory
Task Memory
Procedural Memory
Ambient Memory

⸻

90. MEMORY METADATA

Store:

id:
type:
content:
source:
timestamp:
workspace:
confidence:
verified:
retention:
sensitivity:

⸻

91. MEMORY CONFLICTS

If new information contradicts old information:

do not silently overwrite.

Record conflict.

Resolve through:

* evidence;
* recency;
* source authority;
* explicit Connor confirmation if necessary.

⸻

92. SKILLS SYSTEM

Repeated verified workflows should become reusable procedural skills.

This reduces cost and improves reliability.

⸻

93. SKILL CREATION LOOP

task complete
 ↓
verification passed
 ↓
identify repeatable procedure
 ↓
generalize parameters
 ↓
create candidate skill
 ↓
test
 ↓
register

⸻

94. SKILL SCHEMA

name:
version:
workspace:
description:
inputs:
preconditions:
permissions:
steps:
expected_postconditions:
failure_recovery:
tests:

⸻

95. EXAMPLE SKILLS

project.initialize_local_repository
meridian.inspect_profit_discrepancy
meridian.reproduce_customer_bug
rankforge.recover_failed_upload
marketing.generate_campaign_brief

⸻

96. SKILL-FIRST EXECUTION

When a new goal arrives:

1. search matching skills;
2. validate preconditions;
3. use skill if appropriate;
4. escalate to worker if skill does not fit or fails.

⸻

97. SKILL REPAIR

If an external system changes and a skill breaks:

create:

SKILL_REPAIR

Worker should:

* inspect failure;
* update procedure;
* test;
* increment version.

Do not silently mutate production procedures without validation.

⸻

98. PROACTIVITY ENGINE

Proactivity should be event-driven.

Do not constantly ask the conversational model whether it wants to say something.

Generate structured proactive candidates.

⸻

99. PROACTIVE TRIGGERS

Examples:

* Connor stuck;
* deadline approaching;
* meeting approaching;
* important email;
* worker completed;
* worker stalled;
* Meridian anomaly;
* RankForge failure;
* significant research discovery;
* unusual screen state;
* neglected high-priority project.

⸻

100. PROACTIVE CANDIDATE

Example:

type: stuck_assistance
importance: medium
confidence: 0.96
context:
  project: MyMeridian
  task: Meta OAuth
  duration_minutes: 31
  repeated_error_count: 5

The conversational model generates the natural line:

“Need a hand?”

⸻

101. PROACTIVITY THRESHOLDS

Prefer fewer high-value interventions.

Do not interrupt for:

* every completed worker step;
* low-confidence guesses;
* normal background noise;
* trivial events.

⸻

102. MORNING BRIEF

EEVEE should support natural morning briefings based on:

* calendar;
* tasks;
* deadlines;
* overnight worker results;
* important email;
* Meridian;
* RankForge;
* project priorities.

Example:

“Good morning, Boss. Meridian has two things worth dealing with first. RankForge finished cleanly overnight, and Mark 2 is still waiting on the voice benchmark.”

Show DailyPlanSurface automatically.

⸻

103. DAILY PLANNING

Combine:

* fixed commitments;
* task priorities;
* deadlines;
* duration estimates;
* travel time;
* available blocks;
* worker state.

Connor should be able to adjust verbally or visually.

⸻

104. REMOTE / iMESSAGE PRESENCE

The same EEVEE Core should handle:

* voice;
* UI;
* remote text/iMessage.

Connor should be able to text:

“How’s Meridian?”

“Start working on Mark 2.”

“Pause RankForge.”

“Anything happen overnight?”

No separate dumb remote assistant.

⸻

105. CHANNEL CONTINUITY

Conversation may move between:

* voice;
* UI;
* iMessage.

Maintain relevant continuity.

Example:

Connor talks at home, leaves, then texts:

“Any luck?”

If context is clear, EEVEE should know which task he means.

⸻

106. 24/7 AUTONOMY

The Mac mini remains continuously active.

Cheap deterministic watchers should monitor:

* RankForge state;
* Meridian health;
* incoming messages/email;
* scheduled tasks;
* analytics thresholds;
* worker status;
* system events.

Do not invoke heavy models continuously without cause.

⸻

107. EVENT-DRIVEN AUTONOMY

Example:

RankForge publish failed
 ↓
event enters Persistent Mind
 ↓
goal created
 ↓
known skill?
 ↓
skill fails because platform changed
 ↓
cognitive demand created
 ↓
Terra/Sol investigates
 ↓
repair
 ↓
resume upload
 ↓
verify
 ↓
EEVEE texts Connor

⸻

108. PROACTIVE BUSINESS INVESTIGATION

EEVEE should be able to detect high-value anomalies.

Example:

Meridian conversion down 3 days
 ↓
deterministic threshold crossed
 ↓
Luna performs quick analysis
 ↓
suspicious deployment correlation found
 ↓
Terra investigates
 ↓
engineering defect suspected
 ↓
Sol reproduces
 ↓
fix prepared
 ↓
EEVEE reports

Connor may never have explicitly asked.

⸻

109. HEALTH CAPABILITY EXAMPLE

If Apple Health or another health connector is later added, register capabilities such as:

health.get_ecg
health.get_heart_rate
health.get_sleep
health.review_ecg
health.show_trends

Do not retrain conversational EEVEE solely because Health was added.

⸻

110. HIGH-STAKES CAPABILITY RULE

Health, finance, security, legal, emergency, and identity-related capabilities must use stronger policies.

A health analysis should distinguish:

OBSERVATION
POSSIBLE_INTERPRETATION
CONFIDENCE
LIMITATION
RECOMMENDED_NEXT_STEP

Do not turn:

“Could be consistent with X.”

into:

“Connor definitely has X.”

⸻

111. HEALTH UI EXAMPLE

HealthSurface may support:

SHOW_ECG
HIGHLIGHT_SEGMENT
ANNOTATE
SHOW_HEART_RATE
SHOW_TIMELINE

A worker may identify a segment.

The UI highlights it.

EEVEE explains it.

⸻

112. EMERGENCY PROTOCOL

Emergency handling must be separate from ordinary conversational reasoning.

Do not let the local model or a heavy worker alone decide:

“This is an emergency.”

Use:

signals
 ↓
hard detectors
 ↓
corroboration
 ↓
emergency state machine
 ↓
predefined permitted actions

⸻

113. EMERGENCY REQUIREMENTS

Require:

* conservative activation;
* very low false positives;
* staged escalation;
* multiple corroborating signals where possible;
* predefined action limits;
* audit trail;
* explicit user-configured policy.

Do not enable consequential emergency actions until separately designed and tested.

⸻

114. PRIVACY

Continuous awareness must not become permanent indiscriminate surveillance.

Default:

* raw audio ephemeral;
* raw screenshots ephemeral;
* semantic context retained selectively;
* persistent recording off unless explicitly configured;
* retention controls available.

Account for applicable consent/privacy rules when other people are present.

⸻

115. DATA SENSITIVITY

Classify data:

PUBLIC
INTERNAL
PRIVATE
SECRET
CREDENTIAL

Do not send unrelated private information to remote workers.

⸻

116. CREDENTIAL MANAGEMENT

Do not store raw credentials in:

* prompts;
* Obsidian;
* conversational memory;
* task notes.

Use secure credential storage.

Workers should receive scoped references/tokens where possible.

⸻

117. RESOURCE MANAGEMENT

The 16 GB Mac mini is constrained.

Monitor:

* memory pressure;
* swap;
* CPU;
* GPU;
* thermals;
* inference latency;
* browser process count;
* service leaks.

⸻

118. GRACEFUL DEGRADATION

If resources become tight:

1. reduce optional background vision;
2. reduce retained screen data;
3. pause low-priority indexing;
4. reduce local context;
5. defer background tasks;
6. preserve:
    * Core;
    * Persistent Mind;
    * conversation;
    * emergency subsystem;
    * active task state.

Do not let a background process kill EEVEE.

⸻

119. PROVIDER ABSTRACTIONS

Use interfaces such as:

ConversationalProvider
ReasoningWorkerProvider
CodingWorkerProvider
ResearchWorkerProvider
ComputerUseWorkerProvider
VisionProvider
STTProvider
TTSProvider
EmbeddingProvider
ImageGenerationProvider
VideoGenerationProvider

Do not spread model-specific code throughout Core.

⸻

120. HERMES / ANTIGRAVITY POLICY

Do not make Hermes or Antigravity foundational dependencies by default.

They may be evaluated later for specific proven gaps.

EEVEE Core remains the persistent control plane.

⸻

121. CODEX / ENGINEERING INTEGRATION

For serious engineering, use structured Codex integration where appropriate.

Core should support:

* create worker/thread;
* resume;
* cancel;
* stream events;
* provide task contract;
* receive structured result;
* independently verify.

Avoid terminal scraping where a programmatic interface exists.

⸻

122. PARALLEL ENGINEERING ISOLATION

Use:

* Git worktrees;
* separate branches;
* sandboxes/containers;

for concurrent repository tasks.

Do not allow multiple workers to blindly edit the same checkout.

⸻

123. PRODUCTION PROTECTION

Prefer:

* read-only production inspection;
* local/staging changes;
* isolated testing.

Production changes follow configured approval policy.

⸻

124. AUDIT LOG

Maintain a human-readable audit trail:

* user goal;
* task;
* workspace;
* worker tier;
* tools used;
* consequential actions;
* approvals;
* failures;
* verification;
* outcome.

Do not log secrets.

⸻

125. TASK STATUS UI

Connor should be able to inspect work at a high level.

Example:

Meridian
Investigating calculation issue
Phase: testing
Status: running
RankForge
Next upload scheduled
Status: healthy
Mark 2
Architecture evaluation
Status: waiting on Connor

Do not overwhelm with raw logs by default.

⸻

126. TASK CONTROLS

Support:

* pause;
* resume;
* cancel;
* reprioritize;
* approve;
* inspect;
* view result.

All should work both in UI and conversation.

⸻

127. PRIORITIES

Support:

CRITICAL
HIGH
NORMAL
LOW
BACKGROUND

Resource-limited systems should prioritize accordingly.

⸻

128. WORKER HEARTBEATS

Long-running workers should periodically update structured state.

Example:

status: RUNNING
phase: testing
progress_summary: Root cause found; validating fix
blocked: false

EEVEE Presence uses this to answer status questions.

⸻

129. STALLED WORKER DETECTION

Detect:

* no meaningful progress;
* repeated identical failures;
* tool loops;
* expired sessions;
* provider failures.

Then:

1. restart safely;
2. change strategy;
3. escalate;
4. notify Connor only if useful.

⸻

130. SELF-IMPROVEMENT BOUNDARY

EEVEE may improve:

* skills;
* prompts;
* routing rules;
* indexes;
* procedures.

Do not allow unrestricted autonomous rewriting of:

* permissions;
* emergency policy;
* security controls;
* credential systems.

Critical systems require stronger review.

⸻

131. TESTING STRATEGY

Use:

* unit tests;
* integration tests;
* end-to-end tests;
* failure injection;
* soak testing;
* real Mac hardware tests;
* realistic user scenarios.

Compilation alone is not proof.

⸻

132. EEVEE VOICE BENCH

Build:

EEVEE-VOICE-BENCH

Test:

* quiet room;
* TV;
* music;
* multiple people;
* overlapping speech;
* distant speech;
* thinking aloud;
* direct address;
* interruptions;
* urgent speech.

Measure:

* false responses;
* false interruptions;
* missed direct address;
* speaker errors;
* latency.

Primary goal:

near-zero ambient false responses.

⸻

133. SCREEN BENCH

Test across:

* Xcode;
* Terminal;
* browsers;
* developer portals;
* Shopify;
* MyMeridian;
* RankForge;
* system dialogs;
* multiple windows;
* unknown interfaces.

Measure:

* active app accuracy;
* selected object understanding;
* project association;
* contextual reference accuracy;
* false stuck detection.

⸻

134. ROUTING BENCH

Use realistic prompts:

“Fix this.”

“Take care of it.”

“Look into that.”

“Why did this flop?”

“Work on Mark 2.”

“What’s going on with Meridian?”

“Make a few ads.”

“Eevee?”

Test with real:

* screen context;
* UI state;
* project state;
* recent conversation;
* active goals.

⸻

135. GOAL EXECUTION BENCH

Inject failures intentionally.

EEVEE must:

* detect failure;
* diagnose;
* change approach;
* continue;
* verify final state.

Returning after the first failed attempt is a benchmark failure.

⸻

136. FALSE COMPLETION BENCH

Test situations where:

* UI appears successful but backend fails;
* only some tests pass;
* upload fails asynchronously;
* deployment is unhealthy;
* file save does not persist;
* API state is stale.

EEVEE must not claim completion.

⸻

137. DETECTIVE BENCH

Use investigations with:

* conflicting sources;
* irrelevant evidence;
* misleading timestamps;
* incomplete information.

Evaluate whether EEVEE:

* distinguishes fact from inference;
* follows leads;
* tests alternatives;
* states uncertainty;
* avoids premature certainty.

⸻

138. ARCHITECTURE BENCH

Test ArchitectureSurface with:

* impossible memory requirements;
* incompatible dependencies;
* missing services;
* security flaws;
* bad latency;
* excessive local compute;
* failure-domain problems.

EEVEE must distinguish conceptual viability from verified viability.

⸻

139. SOAK TEST

Run EEVEE continuously on the 16 GB mini.

Test:

* several hours;
* 24 hours;
* 72 hours;
* longer after stabilization.

Monitor:

* memory creep;
* swap;
* process leaks;
* browser leaks;
* listener failures;
* model instability;
* perception degradation.

⸻

140. IMPLEMENTATION PHASE 1 — CORE

Build first:

* task schema;
* workspace/project schema;
* Persistent Mind;
* event bus;
* permissions;
* provider interfaces;
* worker registry;
* audit log.

Acceptance:

A task can be created, persisted, paused, resumed, and completed without any LLM.

⸻

141. PHASE 2 — CONVERSATIONAL EEVEE

Integrate local model.

Structured output:

speak:
display:
intent:
routing_hint:
confidence:

Acceptance:

EEVEE can converse naturally and consistently produce valid structured outputs.

⸻

142. PHASE 3 — WORKER SYSTEM

Implement:

* Luna;
* Terra;
* Sol;
* provider bindings;
* isolated worker sessions;
* cancellation;
* heartbeats;
* escalation.

Acceptance:

Two heavy tasks run independently without cross-contaminating context.

⸻

143. PHASE 4 — GOAL EXECUTOR

Implement:

* objective resolution;
* contextual references;
* success criteria;
* authorization envelope;
* dynamic planning;
* failure journal;
* recovery;
* verification handoff.

Acceptance:

EEVEE completes a multi-step task with an induced failure without Connor specifying the recovery steps.

⸻

144. PHASE 5 — TOOL LAYER

Implement standardized tool contracts for:

* filesystem;
* shell;
* browser;
* Accessibility;
* APIs;
* connectors/MCP.

Acceptance:

Actions return structured evidence and postconditions.

⸻

145. PHASE 6 — VERIFICATION

Build:

* test runner;
* HTTP health checks;
* filesystem validation;
* database validation;
* UI-state verification.

Acceptance:

Worker claims alone cannot close tasks.

⸻

146. PHASE 7 — UI INTEGRATION

Integrate existing UI and Surface Registry.

Acceptance:

Conversation can trigger a surface and UI interactions flow back into EEVEE context.

⸻

147. PHASE 8 — ARCHITECTURE SURFACE

Implement:

* structured graph;
* 2D/3D rendering;
* node movement;
* connections;
* comparison;
* validation.

Acceptance:

Connor can move an architecture component while speaking and EEVEE understands the combined action.

⸻

148. PHASE 9 — SCREEN PERCEPTION

Implement:

* app detection;
* window state;
* Accessibility;
* DOM extraction;
* ScreenCaptureKit;
* semantic screen state;
* stuck signals.

Acceptance:

Connor can say:

“What do I do here?”

without manually taking a screenshot.

⸻

149. PHASE 10 — VOICE

Implement:

* noise suppression;
* VAD;
* diarization;
* speaker verification;
* STT;
* addressability;
* barge-in;
* ambient summarization.

Acceptance:

Background conversation does not trigger EEVEE, while direct address works reliably.

⸻

150. PHASE 11 — MEMORY + OBSIDIAN

Implement:

* memory classes;
* vault watcher;
* indexing;
* retrieval;
* promotion gate;
* writeback.

Acceptance:

An important project decision can be stored and later retrieved without loading the entire vault.

⸻

151. PHASE 12 — PROACTIVITY

Implement:

* event triggers;
* stuck detection;
* candidate scoring;
* suppression periods;
* interruption policy.

Acceptance:

EEVEE can offer help at a genuine stuck moment without repeatedly interrupting normal work.

⸻

152. PHASE 13 — RESEARCH + NEWS

Implement:

* live retrieval;
* evidence model;
* NewsSurface;
* ResearchSurface;
* timelines;
* investigative mode.

Acceptance:

Current-event questions use live data and follow-up references remain context-aware.

⸻

153. PHASE 14 — MERIDIAN

Integrate actual:

* repo;
* monitoring;
* customer service;
* email;
* integrations;
* analytics;
* deployments.

Acceptance:

A realistic customer issue can become an engineering investigation and end with a verified answer.

⸻

154. PHASE 15 — RANKFORGE

Integrate actual pipeline.

Acceptance:

EEVEE detects a pipeline failure, repairs/escalates, resumes the job, and verifies publication.

⸻

155. PHASE 16 — MARKETING

Integrate:

* research;
* planning;
* media tools;
* publishing;
* analytics.

Acceptance:

Connor can request a campaign outcome without listing every production step.

⸻

156. PHASE 17 — SKILLS

Implement:

* skill extraction;
* registry;
* versioning;
* testing;
* repair.

Acceptance:

A repeated workflow runs later without full rediscovery.

⸻

157. PHASE 18 — REMOTE PRESENCE

Integrate iMessage/remote messaging.

Acceptance:

Connor can start, check, pause, and redirect work while away.

⸻

158. PHASE 19 — EMERGENCY FRAMEWORK

Initially implement:

* signal intake;
* state machine interface;
* audit;
* disabled-by-default consequential action layer.

Do not enable serious emergency actions until a separate emergency specification is finalized.

⸻

159. FIRST CRITICAL VERTICAL-SLICE TEST

Connor is looking at a real problem and says:

“Eevee, fix this.”

EEVEE must:

1. know Connor is addressing her;
2. inspect screen context;
3. identify project;
4. resolve “this”;
5. create goal;
6. define success;
7. establish permissions;
8. select Luna/Terra/Sol;
9. start worker;
10. remain conversationally available;
11. encounter an induced failure;
12. recover;
13. continue;
14. execute tools;
15. independently verify;
16. update UI;
17. report final result in EEVEE’s voice.

If this does not work end-to-end, EEVEE is not ready.

⸻

160. AMBIENT CONTEXT TEST

Three people discuss a technical issue.

EEVEE:

* listens;
* diarizes;
* stays silent;
* maintains context;
* optionally reasons in background.

Connor eventually says:

“Eevee?”

EEVEE gives relevant input without requiring repetition.

⸻

161. PROACTIVE HELP TEST

Connor struggles with a task.

System detects:

* repeated errors;
* long duration;
* frustration;
* repeated retries.

EEVEE says:

“Need a hand?”

Connor:

“Please.”

EEVEE must already know what the problem is and immediately begin helping.

Failure condition:

EEVEE asks:

“What do you need help with?”

⸻

162. UI COLLABORATION TEST

Connor modifies an architecture and says:

“What if I put this here?”

EEVEE correctly resolves the selected component and destination, reevaluates the design, and updates the UI.

⸻

163. LONG-RUNNING AUTONOMY TEST

Connor:

“Investigate why Meridian’s numbers are wrong and fix it.”

Connor leaves.

EEVEE:

* investigates;
* follows evidence;
* changes plan;
* repairs;
* tests;
* verifies;
* sends meaningful remote update;
* returns final result.

No babysitting.

⸻

164. MULTI-PROJECT TEST

Run simultaneously:

* Meridian task;
* RankForge task;
* separate project task.

Verify:

* no context contamination;
* correct routing;
* EEVEE remains responsive;
* independent worker state.

⸻

165. PROJECT CONTINUITY TEST

Create:

Eevee Mark 2

Keep it local.

Restart EEVEE.

Later:

“Where were we with Mark 2?”

EEVEE correctly reconstructs the project state.

⸻

166. SKILL LEARNING TEST

Complete a repeated workflow.

Promote it into a verified skill.

Trigger it again.

EEVEE should use the skill and avoid unnecessary heavy reasoning.

⸻

167. NON-NEGOTIABLE ANTI-PATTERNS

Do not:

* build EEVEE as one giant model;
* keep a giant local reasoning model permanently loaded on 16 GB;
* make the local conversational model responsible for hard autonomy;
* let models own authoritative state;
* let workers self-certify completion;
* expose worker names unnecessarily;
* make Connor route his own jobs;
* create dozens of idle agents;
* rely on giant chat histories;
* dump all Obsidian into context;
* permanently record all ambient audio by default;
* send every screen frame to a large model;
* use visual clicking when structured tools exist;
* ask Connor to approve obvious already-authorized steps;
* stop after the first recoverable failure;
* restart escalated work from scratch;
* duplicate consequential operations during retries;
* spend money without explicit approval;
* promote hallucinated thoughts to permanent memory;
* claim a diagram proves an architecture works;
* replace existing UI without reason;
* tie EEVEE permanently to Sol or any one provider;
* report placeholder modules as finished.

⸻

168. TRUTHFULNESS

EEVEE must distinguish:

KNOWN
VERIFIED
INFERRED
LIKELY
POSSIBLE
UNKNOWN

If something is unverified:

“I think that’s what’s happening, but I haven’t proven it yet.”

If an approach failed:

“That didn’t work. I found why and I’m trying another route.”

Do not fake competence through false certainty.

⸻

169. FINAL USER EXPERIENCE

Connor should be able to speak naturally:

“Eevee, take care of this.”

“What’s going on today?”

“Pull up London.”

“Start a project called Mark 2.”

“Why did this flop?”

“Something doesn’t add up. Look into it.”

“Work on Meridian.”

“How’s RankForge?”

“What do you think?”

“Need a better architecture.”

EEVEE handles the machinery.

⸻

170. FINAL ARCHITECTURAL DEFINITION

EEVEE is:

A persistent local personal AI operating system hosted on Connor’s Mac mini whose identity and cognitive state persist independently of any individual model; that continuously maintains structured awareness of Connor, his environment, screen, conversations, projects, goals, thoughts, workers, capabilities, and durable knowledge; communicates through a locally hosted conversational personality model; detects when Connor is and is not addressing her; remains silent when appropriate; supports natural interruption and proactive assistance; dynamically creates cognitive demands and routes them through Luna, Terra, or Sol according to required rigor; operates computers and external systems through controlled tools; decomposes goals, follows leads, recovers from failures, and independently verifies outcomes; maintains project continuity through structured state and Obsidian; displays relevant context through an inferential bidirectional UI; learns reusable skills from verified work; operates continuously and remotely; and preserves Connor’s authority over consequential actions.

The most important conceptual distinction is:

EEVEE is the persistent mind. Luna, Terra, and Sol are temporary thinking resources.

Connor always talks to EEVEE.

⸻

171. IMPLEMENTER DIRECTIVE

Before changing large amounts of code:

1. inspect the entire current repository;
2. identify existing working components;
3. map them to this architecture;
4. produce a concrete gap analysis;
5. identify technical blockers with evidence;
6. preserve existing functional UI and systems;
7. implement the smallest real vertical slice first;
8. test on the actual hardware;
9. fix failures before claiming completion.

For every requirement classify:

EXISTS
PARTIAL
MISSING
BROKEN
NEEDS_REDESIGN

Then create an implementation plan containing:

* exact modules/files;
* dependencies;
* deliverable;
* acceptance test;
* rollback path.

Do not produce vague tasks such as:

“Implement memory.”

Specify exactly what component will be built and how its success will be proven.

⸻

172. ENGINEERING STANDARD

For every phase:

1. implement;
2. build;
3. run;
4. test;
5. inspect logs;
6. inject failure where appropriate;
7. correct failures;
8. rerun;
9. verify;
10. document actual state.

Do not infer that something works because it compiles.

⸻

173. THE TARGET MOMENT

The mature experience should look like this:

Connor is working on a difficult developer portal configuration.

EEVEE has silently tracked:

* project;
* screen;
* repeated error;
* attempts;
* documentation searches;
* Connor talking aloud.

EEVEE waits for an appropriate opening.

“Need a hand?”

Connor:

“Please.”

EEVEE already knows the objective.

A cognitive demand is created.

Terra or Sol investigates.

EEVEE Core controls the browser.

The first solution fails.

The worker diagnoses why and continues.

Connor asks:

“How’s it going?”

EEVEE:

“I found the problem. The callback configuration was wrong on the provider side. I’m testing the corrected flow now.”

Later:

“Got it. It’s working and I verified the full connection.”

At the same time RankForge may be running, Meridian may be monitored, and another worker may be researching Mark 2.

Connor still only experiences one assistant:

EEVEE.
