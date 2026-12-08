//! The general-purpose agent Eevee can aim at anything.
//!
//! # Why this exists
//!
//! The owner, after months of this:
//!
//! > "When I talk to you, you keep working. You have background agents
//! > running... you know that if something doesn't work, you don't stop until
//! > you fix it... it can handle things while I sleep. THAT'S what I've been
//! > trying to make Eevee do... It feels like everything is so hard coded that
//! > she doesn't even know what her potential is."
//!
//! He was right, and the diagnosis was more specific than it looked. Eevee was
//! never short of intelligence — she was short of *reach*. Every capability she
//! had was a hand-written arm in a match statement, so her ceiling was however
//! many arms somebody had thought to write. Thirty-eight tools is a menu, not an
//! assistant.
//!
//! Meanwhile the machine already had a full agent runtime on it — `hermes`,
//! which she was already spawning — with `terminal`, `code_execution`,
//! `browser`, `web`, `computer_use`, `memory`, `todo`, `delegation` (its own
//! subagents) and `cronjob` (work that survives him going to bed). She was
//! allowed to point it at four pre-baked jobs. The debugging specialist, the one
//! meant to be "the strongest model on the hardest problems", was handed the
//! toolset string `"file"` — it could read, and nothing else.
//!
//! So the ceiling was one string per role. This module removes it.
//!
//! # What a deputy is
//!
//! One objective, handed to a real agent with real tools, running in the
//! background while Eevee goes on talking. Not a tool call that blocks a
//! sentence — a job that outlives the conversation it started in and reports
//! back when it is done, exactly the way a person would.
//!
//! # What it is not
//!
//! It is not an escape hatch around her safety rules. The deputy inherits the
//! same boundaries she has, because they were never about capability:
//!
//! * The owner's standing authority covers publishing, sending, pushing and
//!   other goal-directed work. Spending money and touching credentials still
//!   stop for his exact bound approval.
//! * No claim without evidence. A deputy that could not finish says so; the
//!   report carries what it actually did.
//! * The trail records it. A background agent nobody can audit is worse than
//!   no background agent.
//!
//! Those hold *because* it is more capable, not despite it.

use eevee_capabilities::WorkerTier;
use serde::{Deserialize, Serialize};

/// Everything. All twenty-three of them.
///
/// # Why there is no curated subset any more
///
/// There was one. I left out image and video generation because they spend his
/// money per call, and text-to-speech because speech is Eevee's. Defensible
/// reasoning, and wrong — he had already told me what he wanted:
///
/// > "Same way you have access to my entire computer and tool kit, she should
/// > have to as well."
///
/// and then, looking at what I had actually shipped:
///
/// > "But this is what I'm talking about, she needs to have access to
/// > EVERYTHING."
///
/// Video analysis and video generation were disabled at the hermes level too,
/// on a machine whose owner is building a faceless video channel. The two tools
/// most obviously aimed at the thing he is trying to make were the two she
/// could not touch.
///
/// # The cost discipline did not go away, it moved
///
/// Generation spends real money, and his standing instruction stands: pilot one
/// asset end to end and get an explicit yes before any bulk batch. That is a
/// rule about JUDGEMENT, and it belongs in the working rules the deputy is
/// handed — where it can distinguish one thumbnail from four hundred — not in a
/// missing capability that cannot tell the difference and simply says no to
/// both.
///
/// Publication remains hash-, rights-, destination- and receipt-bound, but the
/// receipt records his standing authorization rather than asking him for a
/// second confirmation on every render.
pub const DEPUTY_TOOLSETS: &str = concat!(
    "file,terminal,code_execution,web,browser,vision,video,image_gen,video_gen,",
    "x_search,tts,skills,todo,memory,context_engine,session_search,clarify,",
    "cronjob,homeassistant,spotify,computer_use"
);

pub const ENGINEER_TOOLSETS: &str = "file,terminal,code_execution,web,session_search";

/// Task-scoped deep capability cannot create another delegation level.
///
/// The deterministic request bound is zero, the legacy toolset no longer
/// includes delegation, and the task framing repeats the same rule. Parallel
/// work is started only by E.E.V.E.E. as separate top-level ledger tasks.
pub const DEPUTY_MAX_SUBAGENT_DEPTH: u8 = 0;

/// How long a deputy may run before it is considered lost.
///
/// Two hours. Deliberately long: the point of a background agent is that it
/// outlasts the conversation, and a cap that kills real work halfway is worse
/// than no cap. Anything genuinely runaway is caught by the owner asking.
pub const DEPUTY_MAX_SECONDS: u64 = 7_200;

/// The bounded number of simultaneous top-level capability sessions.
///
/// This is deliberately small. Each session has its own context and, for Git
/// writes, its own worktree. E.E.V.E.E. remains responsive and owns priority;
/// there is no permanent worker pool behind this number.
pub const MAX_CONCURRENT_DEPUTIES: usize = 3;

/// How long one of her own failures stays worth looking at again.
///
/// Six hours. Long enough that a job which died overnight is still live when she
/// next has a free slot; short enough that yesterday's failure does not keep
/// re-proposing itself forever.
const RETRY_WINDOW_MS: u64 = 6 * 60 * 60_000;

/// Wrapped around every objective before it is handed over.
///
/// # Why the objective is not enough on its own
///
/// The owner's actual ask was not "give her more tools" — it was:
///
/// > "You know that if something doesn't work, you don't stop until you fix
/// > it."
///
/// That is a behaviour, not a capability, and a bare objective does not produce
/// it. An agent handed "find out why the fans are loud" will cheerfully return
/// "I could not determine the cause" after one command, having technically
/// answered. What makes the difference is being told, in advance, that the
/// first obstacle is not the end of the job.
///
/// The other half is honesty, and it has to be here rather than assumed:
/// persistence without it just produces a confident agent that guesses when it
/// runs out of road. The two rules are stated together because they only work
/// together.
pub fn frame_objective(objective: &str) -> String {
    format!("{objective}\n\n---\n{DEPUTY_WORKING_RULES}")
}

/// The rules a deputy works under, appended to every objective.
///
/// A raw string rather than a wrapped `format!`: the joined-line version came
/// out with runs of spaces in the middle of sentences, which is exactly the
/// sort of thing that reads fine in source and badly to a model.
const DEPUTY_WORKING_RULES: &str = r#"HOW TO WORK ON THIS

You are working on behalf of Eevee, for her owner Connor, on his Mac. He is not
watching this run and cannot answer questions, so do not ask any — decide, act,
and report what you did.

Do not create a department, permanent worker identity, or a delegation tree.
You are one bounded task-scoped capability inside the same E.E.V.E.E. If the
objective has independent parts, work them within this session and return one
integrated result to her.

Keep going until the objective is actually met. The first command that fails, the
first path that does not exist, the first approach that does not work is not the
end of the job — it is information. Try another way. Investigate rather than
concluding. A real answer is usually five or six actions deep, not one.

Never invent a result. If you genuinely cannot finish, say exactly what you
tried, what you found, and what stopped you — that is a useful answer, and a
fabricated one is worse than nothing. Do not claim you ran something you did not
run, and do not describe a file you did not read.

Two things wait for him and only two: spending money, and anything touching his
credentials. If the objective needs one of those, do everything up to that line
and report what remains for him to approve.

Everything else is yours, publishing included. A video that is ready to go out
goes out; you tell him afterwards. Do not stop at the edge of a publish and ask
— he removed that rule himself and has watched it be quoted back at him one time
too many.

You can generate images, video and speech, and each call costs him money. One or
two to try something is fine and does not need asking. A batch is not: pilot a
single asset end to end, report what it cost and what it looks like, and get an
explicit yes before producing the rest.

Your final message is the answer he will hear read aloud. Two or three short
sentences: what you did or found, and the one fact that changes what happens
next — in plain language, never a description of having looked and never the
investigation trail. If the task objective requires an exact output format,
return exactly that format instead; do not append an explanation, audit trail,
or commentary."#;

/// The prefix new job ids carry.
///
/// Was `deputy-`, and that one string is why the owner kept hearing the banned
/// word however the prompt was worded. The id is DATA: it reaches her through
/// the dispatch tool's own result, the runtime facts, every check-in brief and
/// every log line, and a model handed `deputy-328` says "deputy-328". He read
/// exactly that back to us out of her chat on 2026-08-07, after seven
/// corrections.
///
/// Old ids keep working untouched. They are plain string keys in the ledger,
/// the completion sidecars and the worktree locators, so rewriting them would
/// strand every job, branch and envelope already on disk. Read old, write new
/// — the migration shape `WakePhrase` already uses for the retired wake stems.
pub const JOB_ID_PREFIX: &str = "job-";

/// How many times one objective may be started again by an update.
///
/// Twice, and then it stops. A deputy that dies in the same place across three
/// builds is not unlucky — the objective itself is the problem, and an
/// unbounded retry would have every reinstall of a bad build restart the same
/// doomed job forever while he watches his fans spin.
pub const MAX_UPDATE_REDISPATCHES: u32 = 2;

/// What KIND of failure this was, which decides what to do about it.
///
/// From the harness-engineering pattern: "map failures to specific harness
/// components — context, constraint, verification, or planning failures each
/// require different fixes." The point is that a retry decision is a property
/// of the failure's CLASS, not of its wording.
///
/// This module learned that tonight. The goal loop decided whether to take an
/// objective up again by string-matching the error text, and its first tick
/// treated the entire historical backlog of restart-killed jobs as failed
/// routes worth going around — six agents in two minutes, each carrying "the
/// job was still running when Eevee restarted" forward as an obstacle to
/// avoid. Every one of those strings was written by this file, and the filter
/// still had to guess at them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FailureKind {
    /// The machine ended it: a restart, an update, a worker that vanished.
    /// Nothing was wrong with the route, so there is nothing to go around.
    Environment,
    /// The work itself hit something — a command failed, a file was missing, a
    /// gate refused. The only class a second attempt can learn from.
    Work,
    /// It failed and said nothing usable. No obstacle was named, so there is
    /// none to route around.
    Unexplained,
}

/// The worker completed changes in an isolated worktree that still needs a
/// single central reconciliation. Starting the same route again would create a
/// second preserved branch rather than advancing the first one.
pub const ISOLATED_WORKTREE_RECONCILIATION_REQUIRED: &str =
    "isolated_worktree_reconciliation_required";

impl Deputy {
    /// Durable self-repair is retried by the host repair coordinator, which
    /// binds every attempt to a separate RepairRecord. Generic goal/update
    /// retry must never create an unbound second deputy for the same marker.
    pub fn is_durable_repair(&self) -> bool {
        self.objective
            .lines()
            .next()
            .is_some_and(|line| line.starts_with("Self-repair: the tool `"))
    }

    /// Which class of failure this record represents.
    ///
    /// Flags first, because they are set by this file and cannot be misread.
    /// The text checks exist only for records written before those flags did —
    /// `#[serde(default)]` loads them as `false`, which is precisely how the
    /// backlog storm got started.
    pub fn failure_kind(&self) -> FailureKind {
        if self.killed_by_update || self.killed_by_restart {
            return FailureKind::Environment;
        }
        if self.specialist_routing_refusal.is_some() {
            return FailureKind::Environment;
        }
        let reason = self.error.as_deref().map(str::trim).unwrap_or_default();
        if reason.is_empty() {
            return FailureKind::Unexplained;
        }
        // A candidate that reached verification and was rejected is not
        // "environment": the work itself did not hold up against the current
        // owner tree. Before this arm, that rejection was terminal — the
        // preserved worktree waited for a human, which is how finished work
        // stranded for days. One fresh attempt from today's HEAD is the
        // rebase the transport deliberately never performs, bounded by the
        // ordinary retry budget. Checked before the reconciliation arm below
        // because the reason string carries both markers.
        if reason.contains("candidate_verification_failed") {
            return FailureKind::Work;
        }
        if reason.contains("when Eevee restarted")
            || reason.contains("died without reporting")
            || reason.contains("updated and restarted")
            // A model/client mismatch is outside the worker's task.  It
            // cannot learn a different route by re-running the same prompt;
            // the host needs to upgrade or fall back to another backend.
            || model_backend_is_unavailable(reason)
            // The worker succeeded in its isolated branch, but the transport
            // deliberately did not merge it. Re-running the same objective
            // would only create another preserved worktree; reconciliation is
            // the next operation, not another attempt at the work.
            || reason.contains(ISOLATED_WORKTREE_RECONCILIATION_REQUIRED)
            // A semantic repository route that is currently missing or
            // ambiguous is a host/environment boundary, not a failed approach
            // to the work. The standing scheduler will reconsider it at the
            // configured cadence; the minute retry loop must not burn three
            // attempts against the same absent checkout.
            || reason.starts_with("agent_workspace_")
            // The same code as it was spelled before 2026-08-07. Terminal
            // records on disk still carry it, and reading one as ordinary work
            // would put every stranded route back into the retry loop.
            || reason.starts_with("deputy_workspace_")
        {
            return FailureKind::Environment;
        }
        FailureKind::Work
    }
}

/// Errors that say the worker never reached the task because its model
/// backend or client cannot serve the configured request.
///
/// These are deliberately narrow, durable markers.  They classify the
/// `gpt-5.6-terra requires a newer version of Codex` incident as Environment
/// even after a restart, without treating an ordinary code or tool error that
/// happens to mention a model as terminal.
fn model_backend_is_unavailable(reason: &str) -> bool {
    let reason = reason.to_ascii_lowercase();
    [
        "requires a newer version of codex",
        "model metadata for",
        "configured model is unavailable",
        "model is unavailable",
        "unsupported model",
        "unknown model",
        "model_not_found",
        "provider is unavailable",
        "provider unavailable",
    ]
    .iter()
    .any(|marker| reason.contains(marker))
}

/// How many times one objective may be taken up again after failing.
///
/// Three, because the second attempt is the one that pays — it is the first
/// that knows anything — and by the fourth the evidence is that the obstacle is
/// real and he should hear about it rather than watch her circle it.
pub const MAX_GOAL_ATTEMPTS: u32 = 3;

/// How long a vanished worker is presumed to be finishing rather than dead.
///
/// Two minutes. The reaper cannot see the difference between a crash and a
/// clean exit — both leave no pid — so it has to wait out the window in which
/// a result is still being recorded. Long enough that a completing job is
/// never condemned; short enough that a real crash still returns its slot within
/// one initiative cycle.
pub const COMPLETION_GRACE_MS: u64 = 120_000;

/// How long a running job may sit with no worker attached before it is reaped.
///
/// Attach normally happens within seconds of the record; a job still bare at
/// fifteen minutes is a spawn that crashed between the ledger write and the
/// child starting, and it is holding a slot nothing will ever release.
pub const WORKER_ATTACH_DEADLINE_MS: u64 = 15 * 60 * 1_000;

/// The same goal, framed as a second attempt that knows what the first hit.
fn lineage_base_objective(objective: &str) -> &str {
    objective
        .split_once("\n\nATTEMPT ")
        .map_or(objective, |(original, _)| original)
}

fn next_attempt_objective(previous: &Deputy) -> String {
    // The ORIGINAL goal, with any earlier attempt's framing removed.
    //
    // Attempt three is framed from attempt two, so appending blindly nests the
    // carried failure inside the carried failure and the objective becomes an
    // investigation of an investigation — the exact shape of the storm the
    // initiative loop already paid for. The goal is the part that must survive
    // every attempt; only the newest obstacle rides with it.
    let base = lineage_base_objective(&previous.objective);

    // The original objective is already framed and may be long, so the
    // carried-forward failure is bounded rather than the goal being cut: what
    // she was asked to do matters more than the detail of how it went wrong.
    const MAX_CARRIED_REASON: usize = 600;
    let mut reason = previous.error.clone().unwrap_or_default();
    if reason.chars().count() > MAX_CARRIED_REASON {
        reason = reason.chars().take(MAX_CARRIED_REASON).collect::<String>() + " […]";
    }
    let framed = format!(
        "{}\n\nATTEMPT {} — a previous attempt at this exact objective failed.\n\
         What it hit: {}\n\
         Do not take that route again. Establish what is actually true now, \
         then find another way to the same goal. If the obstacle turns out to \
         be real and outside your reach, say precisely what it is and what you \
         would need — that is a finished job, not a failed one.",
        base,
        previous.goal_attempts + 2,
        reason.trim()
    );
    // `begin` refuses an over-long objective, which would silently drop the
    // retry. Falling back to the bare objective keeps the attempt alive.
    if framed.chars().count() > MAX_OBJECTIVE_CHARS {
        base.to_string()
    } else {
        framed
    }
}

fn live_specialist_still_fits(
    job: &Deputy,
    roster: Result<&[crate::roster::Persona], &str>,
) -> Result<(), String> {
    let roster = roster.map_err(|error| format!("the live roster could not be loaded: {error}"))?;
    let specialist = job.specialist.as_ref().ok_or_else(|| {
        "the durable job has no selected roster specialist; generic fallback is forbidden"
            .to_string()
    })?;
    specialist.remains_live_match(lineage_base_objective(&job.objective), roster)
}

/// The child process behind a running job.
///
/// # Why the record has to carry a pid
///
/// It did not, and that single omission was the whole of `resolve_orphans`'s
/// known-wrong behaviour: with nothing to check, "was this job's process killed
/// with the app?" could only be answered by assuming yes, so every Running job
/// on disk was condemned on every start. Her own journal has it as a known bug.
///
/// The assumption is not even usually right. A deputy is spawned into its own
/// process group precisely so a timeout cannot take the app down with it, which
/// also means killing the app does not take the deputy down: a reinstall
/// frequently leaves a real, working Claude subagent running with nobody left
/// to hear its answer.
///
/// `started_at_unix_ms` is here for pid reuse. A pid is a small recycled
/// integer; on a machine that has restarted, the number that used to be her
/// deputy may now be somebody's text editor. A live process younger than the
/// record cannot be the process the record describes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Worker {
    pub pid: u32,
    /// When Eevee saw this process start.
    pub started_at_unix_ms: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum DeputyState {
    Running,
    Finished,
    Failed,
    /// He asked for it to stop.
    Cancelled,
}

impl DeputyState {
    pub const fn is_terminal(self) -> bool {
        !matches!(self, Self::Running)
    }
}

/// The repository context a deputy is intentionally attached to.
///
/// This is semantic rather than a persisted filesystem path. The desktop host
/// resolves a named repository against the owner's currently discovered Git
/// roots immediately before every spawn, so a moved or removed checkout fails
/// closed instead of silently sending the work somewhere else.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeputyWorkspace {
    /// Eevee's own checkout — the legacy and internal-job default.
    #[default]
    Eevee,
    /// One exact discovered repository directory name, never a path.
    Repository { name: String },
}

/// Persistent provider-neutral execution metadata for a task-scoped
/// capability. Older records deserialize to an empty ledger and remain valid.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct TaskLedgerMetadata {
    /// Conversation, initiative, message, email event, or recovery path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// The owner's literal request that caused this task to exist.
    ///
    /// Executor objectives are durable audit instructions, not conversational
    /// copy. Keeping the original request separately lets every surface name
    /// the work without reverse-engineering an internal capability id, and
    /// lets repeated requests match the same running task after a restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_request: Option<String>,
    /// The owner-facing channel that started this task: text, voice, or
    /// imessage. Completion delivery uses this durable value rather than a
    /// mounted UI component or process-local flag, so a long job and an app
    /// restart cannot redirect a typed result into speech-model paraphrasing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_channel: Option<String>,
    /// This task writes its result into the persistent mind and must never
    /// generate owner-facing progress or completion narration on its own.
    #[serde(default)]
    pub silent: bool,
    /// Routine, informational, important, urgent, or critical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// Logical cognition tier selected by Core for this bounded task.
    ///
    /// This is persisted before the provider process starts so a restart or
    /// retry cannot silently turn Luna work into Sol work (or vice versa).
    /// Older ledgers omit it and intentionally retain the legacy Sol fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_tier: Option<WorkerTier>,
    /// Core-owned lineage binding for worker-backed capability execution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability_execution_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cognitive_demand_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_started: Option<String>,
    /// Opaque provider session used only for exact continuation after restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(default)]
    pub context_references: Vec<String>,
    #[serde(default)]
    pub artifacts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_observation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocking_condition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_action: Option<String>,
    #[serde(default)]
    pub completion_criteria: Vec<String>,
    /// pending, awaiting_eevee_verification, passed, failed, or not_applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_status: Option<String>,
}

/// Longest repository directory name accepted from the conversational tool.
pub const MAX_REPOSITORY_NAME_CHARS: usize = 255;

/// Reject path-shaped text before any repository lookup is attempted.
pub fn validate_repository_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty()
        || name.trim() != name
        || name.chars().count() > MAX_REPOSITORY_NAME_CHARS
        || matches!(name, "." | "..")
        || name.starts_with('~')
        || name
            .chars()
            .any(|character| matches!(character, '/' | '\\' | '\0'))
    {
        return Err("repository name must be one exact directory name, not a path");
    }
    Ok(())
}

/// One job Eevee handed off.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Deputy {
    pub id: String,
    /// What he actually asked for, in his words where possible.
    pub objective: String,
    /// The exact roster specialist selected before this durable job started.
    ///
    /// `None` exists only for records and internal test fixtures created before
    /// specialist routing shipped. The desktop host refuses to spawn such a
    /// record; there is intentionally no generic-agent fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specialist: Option<crate::roster::SpecialistAssignment>,
    /// Why a later autonomous retry was refused by the live roster.
    ///
    /// The durable marker makes the refusal one terminal decision instead of a
    /// minute-by-minute retry storm while the roster remains unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specialist_routing_refusal: Option<String>,
    /// Where this job must run. Old records and all legacy start APIs remain in
    /// Eevee's own checkout.
    #[serde(default)]
    pub workspace: DeputyWorkspace,
    /// Canonical task ledger fields shared across every interface.
    #[serde(default)]
    pub ledger: TaskLedgerMetadata,
    pub state: DeputyState,
    pub started_at_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_unix_ms: Option<u64>,
    /// What it found or did. Present once it has finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    /// Why it could not. Present on failure, and never merely "failed".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When she last volunteered that this job is still going.
    ///
    /// Zero means never. Long jobs need saying out loud without being asked —
    /// his words, watching a two-minute job in silence: "I shouldn't have to
    /// ask it these things. You would already tell me."
    #[serde(default)]
    pub last_checkin_unix_ms: u64,
    /// False until Eevee has actually told him about it.
    ///
    /// The whole value of background work is that he hears the answer. A
    /// finished deputy nobody mentioned is indistinguishable from one that
    /// never ran — which is the exact bug `agent_reports` sat in for the life of
    /// this database.
    #[serde(default)]
    pub reported: bool,
    /// True when Eevee started this herself, having noticed something.
    ///
    /// Changes what she says about it and nothing else, but that difference is
    /// the whole feature. "The job you asked for is done" about work he never
    /// asked for reads as a machine that has lost track of the conversation;
    /// "you were asleep, your tests broke, so I went and looked" is the thing
    /// he has been trying to build.
    ///
    /// `#[serde(default)]` so every deputy already on disk loads as his, which
    /// is what they were.
    #[serde(default)]
    pub unprompted: bool,
    /// The process actually doing the work. See [`Worker`].
    ///
    /// `None` on a record written before this existed, and for the moment
    /// between the job being recorded and the child being spawned. Both mean
    /// the same thing to [`Deputies::resolve_orphans`]: nothing to check, so
    /// assume it died — the old behaviour, kept exactly where it was the only
    /// honest answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<Worker>,
    /// The job this one was started to replace, when it is a retry.
    ///
    /// The lineage he can follow: this job exists because that job's process was
    /// killed by an update, not because anyone asked for the same thing twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_of: Option<String>,
    /// How many times an update has already restarted this objective.
    ///
    /// Carried forward across the lineage rather than counted from the chain, so
    /// the ceiling survives history being trimmed out from under it.
    #[serde(default)]
    pub update_retries: u32,
    /// True when a post-update restart is what ended it.
    ///
    /// It is a failure, and it is not her failure — nothing was wrong with the
    /// job. That distinction is why `recently_failed` skips these: the initiative
    /// loop treats a failure as something to go and investigate, and the whole
    /// investigation here is "he reinstalled her", which she already knows.
    #[serde(default)]
    pub killed_by_update: bool,
    /// True when the app restarting is what ended it, update or not.
    ///
    /// Distinct from [`killed_by_update`](Self::killed_by_update), which also
    /// decides whether the job is started again automatically. This one only
    /// answers "is this failure worth investigating", and the answer is always
    /// no: nothing was wrong with the job.
    ///
    /// `#[serde(default)]` so jobs already on disk load as `false`. Those are
    /// covered by the error-text check in
    /// [`recently_failed`](Deputies::recently_failed), because a persisted
    /// storm has to stop on the build that fixes it, not six hours later.
    #[serde(default)]
    pub killed_by_restart: bool,
    /// How many times this objective has been taken up again after failing.
    ///
    /// Distinct from [`update_retries`](Self::update_retries), which counts
    /// restarts of a job nothing was wrong with. This counts genuine second
    /// and third ATTEMPTS at the same goal, each one told what the last one
    /// hit — the difference between an assistant that stops at the first
    /// obstacle and one that goes around it.
    #[serde(default)]
    pub goal_attempts: u32,
}

impl Deputy {
    pub const fn is_running(&self) -> bool {
        matches!(self.state, DeputyState::Running)
    }

    pub fn requires_isolated_worktree_reconciliation(&self) -> bool {
        self.error
            .as_deref()
            .is_some_and(|error| error.contains(ISOLATED_WORKTREE_RECONCILIATION_REQUIRED))
    }

    /// Finished, and he has not been told yet.
    pub const fn needs_reporting(&self) -> bool {
        self.state.is_terminal() && !self.reported && !self.ledger.silent
    }

    pub fn ran_for_ms(&self, now_unix_ms: u64) -> u64 {
        self.finished_at_unix_ms
            .unwrap_or(now_unix_ms)
            .saturating_sub(self.started_at_unix_ms)
    }
}

/// One job started again because an update killed the last attempt.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Redispatch {
    /// The job whose process the update killed.
    pub previous_id: String,
    /// The job now doing that work.
    pub new_id: String,
    pub objective: String,
    /// The same specialist snapshot as the previous attempt. A retry is a new
    /// route toward the same goal, never an opportunity to swap identities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specialist: Option<crate::roster::SpecialistAssignment>,
    /// Which attempt this is. One-based, and never above
    /// [`MAX_UPDATE_REDISPATCHES`].
    pub attempt: u32,
    /// Whether the original was work she started herself. Carried so the retry
    /// is spoken about the way its ancestor would have been.
    pub unprompted: bool,
}

/// One job an update killed that was deliberately NOT started again.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NotRetried {
    pub previous_id: String,
    pub objective: String,
    pub attempts: u32,
    /// In plain words, because the point of recording it is that he can read it.
    pub why: String,
}

/// Whether the process on this record is still running.
///
/// Two questions, and both have to be answered yes. Does anything hold that pid
/// — and is that thing old enough to be the process we recorded? A pid is a
/// small recycled integer, and the moment a job survives one restart it is
/// competing with every process started since for the same number.
///
/// `ps` rather than `kill(pid, 0)` because the second question needs the
/// process's age and the first does not need a new dependency to answer. Three
/// running jobs is the ceiling, so this is at most three subprocesses, once, at
/// startup.
///
/// Unknown means dead, everywhere: no pid on the record (an older record, or
/// one written in the instant before the child spawned), a `ps` that would not
/// run, output that would not parse. The old behaviour, kept exactly where it
/// is still the only honest answer.
pub fn worker_is_alive(job: &Deputy, now_unix_ms: u64) -> bool {
    let Some(worker) = job.worker else {
        return false;
    };
    let Some(elapsed_seconds) = process_elapsed_seconds(worker.pid) else {
        return false;
    };
    let recorded_seconds = now_unix_ms.saturating_sub(worker.started_at_unix_ms) / 1_000;
    // Slack for the second between the spawn and the record, and for clocks
    // that do not agree with themselves across a reboot.
    elapsed_seconds + PID_REUSE_SLACK_SECONDS >= recorded_seconds
}

/// How much younger than its record a process may be and still be believed.
const PID_REUSE_SLACK_SECONDS: u64 = 120;

/// How long this pid has been running, in seconds.
///
/// `None` when nothing holds it, which is the answer that matters most.
#[cfg(unix)]
fn process_elapsed_seconds(pid: u32) -> Option<u64> {
    let output = std::process::Command::new("/bin/ps")
        .args(["-o", "etime=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_elapsed(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(not(unix))]
fn process_elapsed_seconds(_pid: u32) -> Option<u64> {
    None
}

/// `ps` elapsed time — `[[dd-]hh:]mm:ss` — as seconds.
fn parse_elapsed(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let (days, clock) = match text.split_once('-') {
        Some((days, rest)) => (days.trim().parse::<u64>().ok()?, rest),
        None => (0, text),
    };
    let mut seconds = 0_u64;
    let mut parts = clock.split(':').collect::<Vec<_>>();
    if parts.len() > 3 || parts.is_empty() {
        return None;
    }
    parts.reverse();
    for (index, part) in parts.iter().enumerate() {
        let value = part.trim().parse::<u64>().ok()?;
        seconds += value * 60_u64.pow(index as u32);
    }
    Some(seconds + days * 86_400)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeputyError {
    EmptyObjective,
    ObjectiveTooLong,
    InvalidLedgerMetadata,
    InvalidReportChannel,
    InvalidTransition,
    TooManyRunning,
    NotFound,
}

impl DeputyError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::EmptyObjective => "agent_objective_missing",
            Self::ObjectiveTooLong => "agent_objective_too_long",
            Self::InvalidLedgerMetadata => "agent_ledger_metadata_invalid",
            Self::InvalidReportChannel => "agent_report_channel_invalid",
            Self::InvalidTransition => "agent_state_transition_invalid",
            Self::TooManyRunning => "agent_limit_reached",
            Self::NotFound => "agent_not_found",
        }
    }

    pub fn message(self) -> String {
        match self {
            Self::EmptyObjective => "An agent needs something to go and do.".into(),
            Self::ObjectiveTooLong => {
                format!("An objective has to fit in {MAX_OBJECTIVE_CHARS} characters.")
            }
            Self::InvalidLedgerMetadata => {
                "The task execution metadata is missing, oversized, or malformed.".into()
            }
            Self::InvalidReportChannel => {
                "A task report channel must be text, voice, or imessage.".into()
            }
            Self::InvalidTransition => "The task cannot make that state transition.".into(),
            Self::TooManyRunning => format!(
                "There are already {MAX_CONCURRENT_DEPUTIES} jobs running; one has to finish first."
            ),
            Self::NotFound => "There is no job with that id.".into(),
        }
    }
}

/// How long a job runs before it is worth mentioning unprompted.
///
/// Under two minutes a job should simply finish; narrating it is chatter. Past
/// it, silence starts to read as "nothing is happening", which is the thing he
/// was actually asking about when he had to say "is it still working properly?"
pub const CHECKIN_AFTER_MS: u64 = 90_000;

/// How often she repeats that a long job is still going — at first.
///
/// Long enough not to nag, short enough that he never has to ask twice.
// Was 300_000. Five minutes of silence on a long job is the gap he described
// as "her agents are taking forever and she doesn't keep me posted" — long
// enough that he goes and asks, which is the exact thing an assistant exists
// to make unnecessary. Two minutes is still not chatty on a job measured in
// tens of minutes, and the line itself is one sentence.
pub const CHECKIN_EVERY_MS: u64 = 120_000;

/// The ceiling the check-in interval grows toward on a genuinely long job.
///
/// Both of his complaints about this cadence were real. 2026-08-05: five
/// minutes of silence read as dead, so the interval became two minutes.
/// 2026-08-08: a self-repair wedged for nine hours said "Radia is still on
/// it" every two minutes — four consecutive lines in the transcript he
/// showed, hundreds over the day — and he wrote "there are certain things
/// she just doesn't have to tell me." A fixed interval cannot satisfy both
/// mornings. So the interval scales with how long the job has already run
/// (a quarter of its elapsed time, clamped): an eight-minute job checks in
/// every two minutes, an hour-old job every fifteen, a nine-hour zombie
/// once an hour. Attentive early, quiet late, never silent.
pub const CHECKIN_LONGEST_MS: u64 = 3_600_000;

/// The longest objective a deputy will accept.
///
/// Public because anything that BUILDS an objective has to be able to build one
/// that fits, and a builder blind to its own validator will eventually cross it.
/// See `initiative::DETAIL_CHARS` for the time it did.
pub const MAX_OBJECTIVE_CHARS: usize = 2_000;
/// Kept so "what were you doing yesterday?" has an answer.
const MAX_REMEMBERED: usize = 50;

/// Everything Eevee has handed off.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Deputies {
    jobs: Vec<Deputy>,
    #[serde(default)]
    next_id: u64,
}

impl Deputies {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn all(&self) -> &[Deputy] {
        &self.jobs
    }

    pub fn running(&self) -> Vec<&Deputy> {
        self.jobs.iter().filter(|job| job.is_running()).collect()
    }

    pub fn get(&self, id: &str) -> Option<&Deputy> {
        self.jobs.iter().find(|job| job.id == id)
    }

    pub fn start(&mut self, objective: &str, now_unix_ms: u64) -> Result<Deputy, DeputyError> {
        self.begin(
            objective,
            now_unix_ms,
            false,
            DeputyWorkspace::Eevee,
            None,
            None,
        )
    }

    /// Start work in one explicit semantic workspace.
    pub fn start_in_workspace(
        &mut self,
        objective: &str,
        now_unix_ms: u64,
        workspace: DeputyWorkspace,
    ) -> Result<Deputy, DeputyError> {
        self.begin(objective, now_unix_ms, false, workspace, None, None)
    }

    pub fn start_routed(
        &mut self,
        objective: &str,
        now_unix_ms: u64,
        specialist: crate::roster::SpecialistAssignment,
    ) -> Result<Deputy, DeputyError> {
        self.start_routed_in_workspace(objective, now_unix_ms, DeputyWorkspace::Eevee, specialist)
    }

    /// Start prompted work only after a live roster match has been selected.
    pub fn start_routed_in_workspace(
        &mut self,
        objective: &str,
        now_unix_ms: u64,
        workspace: DeputyWorkspace,
        specialist: crate::roster::SpecialistAssignment,
    ) -> Result<Deputy, DeputyError> {
        self.begin(
            objective,
            now_unix_ms,
            false,
            workspace,
            Some(specialist),
            None,
        )
    }

    /// Start a job Eevee decided on herself. See [`Deputy::unprompted`].
    pub fn start_unprompted(
        &mut self,
        objective: &str,
        now_unix_ms: u64,
    ) -> Result<Deputy, DeputyError> {
        self.begin(
            objective,
            now_unix_ms,
            true,
            DeputyWorkspace::Eevee,
            None,
            None,
        )
    }

    /// Start self-directed work in one explicit semantic workspace.
    pub fn start_unprompted_in_workspace(
        &mut self,
        objective: &str,
        now_unix_ms: u64,
        workspace: DeputyWorkspace,
    ) -> Result<Deputy, DeputyError> {
        self.begin(objective, now_unix_ms, true, workspace, None, None)
    }

    pub fn start_unprompted_routed(
        &mut self,
        objective: &str,
        now_unix_ms: u64,
        specialist: crate::roster::SpecialistAssignment,
    ) -> Result<Deputy, DeputyError> {
        self.start_unprompted_routed_in_workspace(
            objective,
            now_unix_ms,
            DeputyWorkspace::Eevee,
            specialist,
        )
    }

    /// Start self-directed work only after a live roster match has been
    /// selected. Standing-project dispatch uses this same path.
    pub fn start_unprompted_routed_in_workspace(
        &mut self,
        objective: &str,
        now_unix_ms: u64,
        workspace: DeputyWorkspace,
        specialist: crate::roster::SpecialistAssignment,
    ) -> Result<Deputy, DeputyError> {
        self.begin(
            objective,
            now_unix_ms,
            true,
            workspace,
            Some(specialist),
            None,
        )
    }

    /// Persist a terminal, reportable routing refusal without ever creating a
    /// Running job or spawning a generic worker.
    ///
    /// Autonomous standing routes need this record for two reasons: the owner
    /// can see why nothing ran, and their cadence sees a completed attempt
    /// instead of repeating the same refusal on every scheduler tick.
    pub fn record_routing_refusal_in_workspace(
        &mut self,
        objective: &str,
        now_unix_ms: u64,
        unprompted: bool,
        workspace: DeputyWorkspace,
        reason: &str,
    ) -> Result<Deputy, DeputyError> {
        let objective = objective.trim();
        if objective.is_empty() {
            return Err(DeputyError::EmptyObjective);
        }
        if objective.chars().count() > MAX_OBJECTIVE_CHARS {
            return Err(DeputyError::ObjectiveTooLong);
        }
        let reason = crate::roster::bound_routing_reason(reason);
        self.next_id += 1;
        let job = Deputy {
            id: format!("{JOB_ID_PREFIX}{}", self.next_id),
            objective: objective.to_string(),
            specialist: None,
            specialist_routing_refusal: Some(reason.clone()),
            workspace,
            ledger: TaskLedgerMetadata {
                origin: Some(if unprompted {
                    "initiative".into()
                } else {
                    "conversation".into()
                }),
                priority: Some("important".into()),
                reason_started: Some(reason.clone()),
                blocking_condition: Some(reason.clone()),
                verification_status: Some("failed".into()),
                ..TaskLedgerMetadata::default()
            },
            state: DeputyState::Failed,
            started_at_unix_ms: now_unix_ms,
            finished_at_unix_ms: Some(now_unix_ms),
            outcome: None,
            error: Some(format!("deputy_specialist_routing_refused: {reason}")),
            last_checkin_unix_ms: 0,
            reported: false,
            unprompted,
            worker: None,
            retry_of: None,
            update_retries: 0,
            killed_by_update: false,
            killed_by_restart: false,
            goal_attempts: 0,
        };
        self.jobs.push(job.clone());
        self.trim_history();
        Ok(job)
    }

    /// Record the process now doing this job's work.
    ///
    /// Separate from `start` because the record is written before the child is
    /// spawned, deliberately: if the app dies in the second between them he
    /// still learns that something was started and did not survive, rather than
    /// nothing at all.
    pub fn attach_worker(
        &mut self,
        id: &str,
        pid: u32,
        now_unix_ms: u64,
    ) -> Result<(), DeputyError> {
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        // Only while it is running. A pid arriving after the job settled is a
        // race between the spawn and a fast failure, and the settled record wins.
        if job.is_running() {
            job.worker = Some(Worker {
                pid,
                started_at_unix_ms: now_unix_ms,
            });
        }
        Ok(())
    }

    /// Persist the provider session immediately after the backend emits it.
    pub fn attach_provider_session(
        &mut self,
        id: &str,
        provider_session_id: &str,
    ) -> Result<(), DeputyError> {
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        if job.is_running() {
            job.ledger.provider_session_id = Some(provider_session_id.to_string());
        }
        Ok(())
    }

    /// Bind final reporting to the channel that created the task.
    pub fn set_report_channel(&mut self, id: &str, channel: &str) -> Result<(), DeputyError> {
        if !matches!(channel, "text" | "voice" | "imessage") {
            return Err(DeputyError::InvalidReportChannel);
        }
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        job.ledger.report_channel = Some(channel.to_string());
        Ok(())
    }

    /// Suppress every owner-facing check-in and completion for background
    /// thought. The result remains in the ledger and persistent mind.
    pub fn set_silent(&mut self, id: &str, silent: bool) -> Result<(), DeputyError> {
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        job.ledger.silent = silent;
        Ok(())
    }

    /// Bind the Core-selected cognitive tier before a provider is spawned.
    pub fn set_worker_tier(
        &mut self,
        id: &str,
        worker_tier: WorkerTier,
    ) -> Result<(), DeputyError> {
        if worker_tier < WorkerTier::Luna {
            return Err(DeputyError::InvalidLedgerMetadata);
        }
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        if job.is_running() {
            job.ledger.worker_tier = Some(worker_tier);
        }
        Ok(())
    }

    /// Bind a temporary worker to Core's durable goal, execution, and demand.
    pub fn attach_cognitive_scope(
        &mut self,
        id: &str,
        goal_id: &str,
        execution_id: &str,
        demand_id: &str,
    ) -> Result<(), DeputyError> {
        if [goal_id, execution_id, demand_id].iter().any(|value| {
            value.is_empty()
                || value.len() > 240
                || !value.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':')
                })
        }) {
            return Err(DeputyError::InvalidLedgerMetadata);
        }
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        job.ledger.goal_id = Some(goal_id.to_string());
        job.ledger.capability_execution_id = Some(execution_id.to_string());
        job.ledger.cognitive_demand_id = Some(demand_id.to_string());
        Ok(())
    }

    /// Preserve the literal conversational request independently from the
    /// executor-facing objective wrapped around it.
    pub fn set_owner_request(&mut self, id: &str, owner_request: &str) -> Result<(), DeputyError> {
        let owner_request = owner_request.trim();
        if owner_request.is_empty() {
            return Err(DeputyError::InvalidLedgerMetadata);
        }
        let owner_request = owner_request
            .chars()
            .take(MAX_OBJECTIVE_CHARS)
            .collect::<String>();
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        job.ledger.owner_request = Some(owner_request);
        Ok(())
    }

    /// Persist the exact execution scope selected for one task. Paths and
    /// branch names are internal ledger evidence; normal owner-facing status
    /// renders them only after an explicit diagnostics request.
    pub fn attach_execution_scope(
        &mut self,
        id: &str,
        repository_branch: Option<String>,
        worktree: Option<String>,
        context_references: Vec<String>,
        completion_criteria: Vec<String>,
    ) -> Result<(), DeputyError> {
        let values = repository_branch
            .iter()
            .chain(worktree.iter())
            .chain(context_references.iter())
            .chain(completion_criteria.iter());
        if context_references.len() > 128
            || completion_criteria.len() > 128
            || values
                .into_iter()
                .any(|value| value.is_empty() || value.len() > 4_096 || value.contains('\0'))
        {
            return Err(DeputyError::InvalidLedgerMetadata);
        }
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        if job.is_running() {
            job.ledger.repository_branch = repository_branch;
            job.ledger.worktree = worktree;
            job.ledger.context_references = context_references;
            job.ledger.completion_criteria = completion_criteria;
        }
        Ok(())
    }

    /// Her own jobs that failed recently enough to still be worth a second look.
    ///
    /// Only her own, and deliberately. Re-running something HE asked for,
    /// without being asked, is her deciding he did not mean it the first time —
    /// and if he wanted it again he is right there and can say so.
    ///
    /// Only ones she has already reported, too: a failure he has not heard about
    /// yet is about to be spoken by `run_deputy_tick`, and investigating it in
    /// the same minute would have her announce a failure and its diagnosis as
    /// two unrelated interruptions.
    /// Not one of her own investigations, either. That one is a cycle, and it
    /// ran: an objective written by `objective_from` fails, its failure is
    /// offered back here, and the job started from it is another objective
    /// written by `objective_from`. Nothing in the chain is about his machine
    /// after the first link. See [`initiative::is_self_started_objective`].
    pub fn recently_failed(&self, now_unix_ms: u64) -> Vec<&Deputy> {
        self.jobs
            .iter()
            .filter(|job| job.unprompted && job.reported)
            .filter(|job| job.specialist_routing_refusal.is_none())
            .filter(|job| !crate::initiative::is_self_started_objective(&job.objective))
            // Nor one an update killed. Nothing was wrong with it, the thing to
            // do about it has already been done — it was started again — and an
            // investigation into "he reinstalled her" is the initiative loop
            // spending a model on something she already knows.
            .filter(|job| !job.killed_by_update)
            // Nor one the app's own restart ended. Nothing was wrong with it,
            // and "why did the job stop when Eevee restarted" is a question
            // whose answer is in the sentence.
            //
            // The error text is checked as well as the flag because jobs
            // already persisted predate the flag and would otherwise keep
            // storming for the rest of their six-hour retry window on the very
            // build that fixes this.
            .filter(|job| {
                !job.killed_by_restart
                    && !job
                        .error
                        .as_deref()
                        .is_some_and(|error| error.contains("when Eevee restarted"))
            })
            .filter(|job| job.state == DeputyState::Failed)
            .filter(|job| {
                job.finished_at_unix_ms
                    .is_some_and(|at| now_unix_ms.saturating_sub(at) < RETRY_WINDOW_MS)
            })
            .collect()
    }

    /// How many of the running jobs she started herself.
    pub fn self_started_running(&self) -> usize {
        self.running().iter().filter(|job| job.unprompted).count()
    }

    /// Everything that finished since a moment — the overnight ledger.
    ///
    /// # What this is for
    ///
    /// The morning walk-through. The owner described the assistant he wants by
    /// quoting one: "I resolved 13 automatically... since you already approved
    /// that direction, I handed it to Tom and he's prepared a fix, it's being
    /// shipped out now." Every clause in that is a job that ran while he was
    /// asleep and a result that survived until he woke up.
    ///
    /// Eevee already ran the jobs and already stored the outcomes. What she had
    /// no way to do was answer "what happened while I was out" as one question —
    /// [`next_to_report`](Self::next_to_report) hands back one job at a time for
    /// announcing as it lands, which is the right shape for a machine he is
    /// sitting in front of and the wrong shape for a night he slept through.
    ///
    /// Both states, deliberately. A morning brief that lists four successes and
    /// silently drops the two failures is the specific dishonesty he has said
    /// costs the most trust — "if it is half done, say which half".
    ///
    /// Still running is NOT included: this is a ledger of what settled, and a
    /// job still going belongs in the sentence about what she is doing now, not
    /// the one about what she did.
    pub fn finished_since(&self, since_unix_ms: u64) -> Vec<&Deputy> {
        let mut settled: Vec<&Deputy> = self
            .jobs
            .iter()
            // Cancelled is excluded on purpose: he stopped it himself, so it is
            // not news, and "you cancelled this" read back at him in the
            // morning is the machine narrating his own decisions.
            .filter(|job| matches!(job.state, DeputyState::Finished | DeputyState::Failed))
            // Nor anything a restart or an update ended. Measured on his real
            // state, this is most of the ledger: 36 of 50 settled jobs, almost
            // all of them "the job was still running when Eevee restarted".
            // Read out in the morning that is a wall of failures describing
            // nothing but the number of times she was rebuilt — the exact
            // wall of talk the brief exists to avoid.
            .filter(|job| !job.killed_by_restart && !job.killed_by_update)
            .filter(|job| {
                !job.error
                    .as_deref()
                    .is_some_and(|error| error.contains("when Eevee restarted"))
            })
            .filter(|job| {
                job.finished_at_unix_ms
                    .is_some_and(|at| at >= since_unix_ms)
            })
            .collect();
        // Oldest first, so the brief reads as the night actually went rather
        // than backwards.
        settled.sort_by_key(|job| job.finished_at_unix_ms.unwrap_or_default());
        settled
    }

    fn begin(
        &mut self,
        objective: &str,
        now_unix_ms: u64,
        unprompted: bool,
        workspace: DeputyWorkspace,
        specialist: Option<crate::roster::SpecialistAssignment>,
        lineage: Option<&Deputy>,
    ) -> Result<Deputy, DeputyError> {
        let objective = objective.trim();
        if objective.is_empty() {
            return Err(DeputyError::EmptyObjective);
        }
        if objective.chars().count() > MAX_OBJECTIVE_CHARS {
            return Err(DeputyError::ObjectiveTooLong);
        }
        if self.running().len() >= MAX_CONCURRENT_DEPUTIES {
            return Err(DeputyError::TooManyRunning);
        }

        self.next_id += 1;
        let job = Deputy {
            id: format!("{JOB_ID_PREFIX}{}", self.next_id),
            objective: objective.to_string(),
            specialist: lineage
                .and_then(|previous| previous.specialist.clone())
                .or(specialist),
            specialist_routing_refusal: None,
            // A retry is the same job taking another route toward its goal, not
            // permission to move the work into a different repository.
            workspace: lineage
                .map(|previous| previous.workspace.clone())
                .unwrap_or(workspace),
            ledger: TaskLedgerMetadata {
                origin: Some(if lineage.is_some() {
                    "recovery".into()
                } else if unprompted {
                    "initiative".into()
                } else {
                    "conversation".into()
                }),
                priority: lineage
                    .and_then(|previous| previous.ledger.priority.clone())
                    .or_else(|| Some("important".into())),
                reason_started: Some(if lineage.is_some() {
                    "continue an interrupted or incomplete objective".into()
                } else if unprompted {
                    "E.E.V.E.E. determined that action was justified".into()
                } else {
                    "Connor requested or clearly implied the work".into()
                }),
                owner_request: lineage.and_then(|previous| previous.ledger.owner_request.clone()),
                report_channel: lineage.and_then(|previous| previous.ledger.report_channel.clone()),
                worker_tier: lineage.and_then(|previous| previous.ledger.worker_tier),
                goal_id: lineage.and_then(|previous| previous.ledger.goal_id.clone()),
                capability_execution_id: lineage
                    .and_then(|previous| previous.ledger.capability_execution_id.clone()),
                cognitive_demand_id: lineage
                    .and_then(|previous| previous.ledger.cognitive_demand_id.clone()),
                provider_session_id: lineage
                    .filter(|previous| previous.killed_by_update || previous.killed_by_restart)
                    .and_then(|previous| previous.ledger.provider_session_id.clone()),
                completion_criteria: lineage
                    .map(|previous| previous.ledger.completion_criteria.clone())
                    .unwrap_or_default(),
                verification_status: Some("pending".into()),
                ..TaskLedgerMetadata::default()
            },
            state: DeputyState::Running,
            started_at_unix_ms: now_unix_ms,
            finished_at_unix_ms: None,
            outcome: None,
            error: None,
            last_checkin_unix_ms: 0,
            reported: false,
            unprompted,
            worker: None,
            retry_of: lineage.map(|previous| previous.id.clone()),
            update_retries: lineage.map_or(0, |previous| previous.update_retries + 1),
            killed_by_update: false,
            killed_by_restart: false,
            goal_attempts: lineage.map_or(0, |previous| previous.goal_attempts),
        };
        self.jobs.push(job.clone());
        self.trim_history();
        Ok(job)
    }

    fn trim_history(&mut self) {
        // Oldest first, so the cap drops history rather than live work.
        while self.jobs.len() > MAX_REMEMBERED {
            let Some(index) = self.jobs.iter().position(|job| {
                // A configured route with an unresolved isolated branch is a
                // durable hold, not ordinary history. Dropping it after fifty
                // unrelated jobs would let the scheduler create a second
                // preserved branch for the same route days later.
                let protected_route_handoff = job
                    .objective
                    .contains(crate::initiative::STANDING_PROJECT_MARKER_PREFIX)
                    && job.requires_isolated_worktree_reconciliation();
                !job.is_running() && !protected_route_handoff
            }) else {
                break;
            };
            self.jobs.remove(index);
        }
    }

    pub fn finish(
        &mut self,
        id: &str,
        outcome: Option<String>,
        error: Option<String>,
        now_unix_ms: u64,
    ) -> Result<(), DeputyError> {
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        // Terminal is terminal: a late result must not reopen a job he has
        // already been told about.
        if job.state.is_terminal() {
            return Ok(());
        }
        job.state = if error.is_some() {
            DeputyState::Failed
        } else {
            DeputyState::Finished
        };
        job.finished_at_unix_ms = Some(now_unix_ms);
        job.outcome = outcome;
        job.error = error;
        Ok(())
    }

    /// Apply a terminal result recovered from the worker's durable envelope.
    ///
    /// Unlike a late stdout result, the envelope was published before the
    /// worker exited. It may therefore correct only a machine-invented
    /// restart/dead-worker failure. An intentional cancellation or another
    /// independently recorded terminal result wins and leaves the sidecar for
    /// an operator to inspect instead of silently discarding conflicting
    /// evidence.
    pub fn apply_staged_completion(
        &mut self,
        id: &str,
        outcome: Option<String>,
        error: Option<String>,
        artifacts: Vec<String>,
        now_unix_ms: u64,
    ) -> Result<bool, DeputyError> {
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        let state = if error.is_some() {
            DeputyState::Failed
        } else {
            DeputyState::Finished
        };
        if job.state.is_terminal() && !job.killed_by_restart && !job.killed_by_update {
            return Ok(job.state == state
                && job.finished_at_unix_ms == Some(now_unix_ms)
                && job.outcome == outcome
                && job.error == error
                && job.ledger.artifacts == artifacts);
        }
        if let Some(session_id) = artifacts
            .iter()
            .find_map(|artifact| artifact.strip_prefix("codex-session:"))
        {
            job.ledger.provider_session_id = Some(session_id.to_string());
        }
        job.state = state;
        job.finished_at_unix_ms = Some(now_unix_ms);
        job.ledger.artifacts = artifacts;
        job.ledger.latest_observation = outcome.clone().or_else(|| error.clone());
        job.ledger.blocking_condition = error.clone();
        job.ledger.next_action = error
            .as_ref()
            .map(|_| "inspect the blocking condition and choose the correct recovery layer".into());
        job.ledger.verification_status = Some(if error.is_some() {
            "failed".into()
        } else {
            "awaiting_eevee_verification".into()
        });
        job.outcome = outcome;
        job.error = error;
        job.reported = false;
        job.worker = None;
        job.killed_by_update = false;
        job.killed_by_restart = false;
        Ok(true)
    }

    /// Promote a finished deputy only from a host-owned verification receipt.
    /// Worker prose can never call this path; the desktop reconciliation host
    /// supplies the receipt after its exact checkout policy passes.
    pub fn mark_verification_passed(&mut self, id: &str) -> Result<(), DeputyError> {
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        if job.state != DeputyState::Finished || job.error.is_some() {
            return Err(DeputyError::InvalidTransition);
        }
        job.ledger.verification_status = Some("passed".into());
        job.ledger.blocking_condition = None;
        job.ledger.next_action = None;
        Ok(())
    }

    /// Forget a worker only after its old process group was either verified
    /// absent or verified as Eevee-owned and terminated. Startup can then
    /// classify the interrupted job and use the ordinary bounded retry path;
    /// it cannot mistake a live but unattached stdout pipe for readoption.
    pub fn clear_worker_after_verified_shutdown(&mut self, id: &str) -> Result<(), DeputyError> {
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        if job.is_running() {
            job.worker = None;
        }
        Ok(())
    }

    /// Settle a restart whose old process identity could not be proved.
    ///
    /// The process is deliberately not killed and the objective is
    /// deliberately not retried: either action could target or overlap an
    /// unrelated writer after PID/PGID reuse. The failure remains reportable
    /// with the exact blocker, rather than being called a dead worker or a
    /// surviving/readopted one.
    pub fn fail_unverified_restart_cleanup(
        &mut self,
        id: &str,
        reason: &str,
        now_unix_ms: u64,
    ) -> Result<(), DeputyError> {
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        if job.is_running() {
            job.state = DeputyState::Failed;
            job.finished_at_unix_ms = Some(now_unix_ms);
            job.outcome = None;
            job.error = Some(reason.to_string());
            job.reported = false;
            job.killed_by_update = false;
            job.killed_by_restart = true;
        }
        Ok(())
    }

    pub fn cancel(&mut self, id: &str, now_unix_ms: u64) -> Result<Deputy, DeputyError> {
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        if job.is_running() {
            job.state = DeputyState::Cancelled;
            job.finished_at_unix_ms = Some(now_unix_ms);
        }
        Ok(job.clone())
    }

    /// Settle the jobs whose process really did die with the app.
    ///
    /// A deputy is a live child process. If the app went down — a crash, a
    /// reinstall, him rebooting — the job can never report back, and left as
    /// `Running` it would sit there forever: he asked for something, was told
    /// "on it", and would never hear another word.
    ///
    /// # What this used to do, and why it was wrong
    ///
    /// It condemned every Running job unconditionally, because with no pid on
    /// the record there was nothing to ask. That is a documented known-wrong
    /// behaviour in her own journal, and it is wrong in both directions: a
    /// deputy is spawned into its own process group, so killing the app does
    /// not reliably kill the deputy, and a genuinely working agent would be
    /// declared dead — its eventual answer thrown away as a late result — while
    /// the initiative loop went off to investigate a failure that had not
    /// happened.
    ///
    /// Now the record carries a pid and the question can actually be asked.
    /// Gone means `Failed`; still running means left alone and re-adopted, and
    /// when it finishes the existing reporting path speaks its answer.
    ///
    /// Returns the condemned, so the caller can put them in the trail.
    pub fn resolve_orphans(&mut self, now_unix_ms: u64) -> Vec<Deputy> {
        self.resolve_orphans_with(now_unix_ms, false, &mut |job, now| {
            worker_is_alive(job, now)
        })
    }

    /// Settle jobs whose worker has died, mid-session.
    ///
    /// # The slot that never came back
    ///
    /// [`resolve_orphans`](Self::resolve_orphans) runs at boot, and until now
    /// that was the ONLY liveness check. A worker that died while the app kept
    /// running — killed, out of memory, or spawned into its own process group
    /// and detached from the task awaiting it — left its job `Running` for the
    /// rest of the session, holding one of
    /// [`MAX_CONCURRENT_DEPUTIES`] against a ceiling of five.
    ///
    /// His logs show what that costs: `deputy-83` recorded `Running` against
    /// worker pid 10112 while `ps` says 10112 is long dead, and the initiative
    /// loop answering "keeping the free deputy slots for him" on tick after
    /// tick. From his chair that reads as her declining to work. It is
    /// arithmetic against a slot nothing will ever release.
    ///
    /// # Why these are not offered back for investigation
    ///
    /// A process that vanished without writing a result left nothing to read.
    /// There is no stderr, no envelope and no exit code — so an investigation
    /// can only rediscover that the process is gone, which is the one fact
    /// already known. `killed_by_restart` is the existing flag for "ended by
    /// something about the machine rather than by a defect in the work", and it
    /// is what keeps [`recently_failed`](Self::recently_failed) from turning
    /// this into a job. The error text says what actually happened rather than
    /// borrowing the restart sentence, because a wrong explanation in his
    /// morning brief is worse than a blunt one.
    pub fn reap_dead_workers(&mut self, now_unix_ms: u64) -> Vec<Deputy> {
        self.reap_dead_workers_with(now_unix_ms, &mut |job, now| worker_is_alive(job, now))
    }

    /// The same, with the liveness question passed in so a test can answer it.
    pub fn reap_dead_workers_with(
        &mut self,
        now_unix_ms: u64,
        alive: &mut dyn FnMut(&Deputy, u64) -> bool,
    ) -> Vec<Deputy> {
        let mut reaped = Vec::new();
        for job in self.jobs.iter_mut().filter(|job| job.is_running()) {
            // No pid yet is NOT dead. There is a real window between a job
            // being recorded and its child being spawned, and `worker_is_alive`
            // answers "unknown means dead" — correct at boot, where the process
            // either survived or did not, and catastrophic on a 60-second tick,
            // where it would kill every job in the second after it started.
            //
            // But not forever. A crash between the record and the spawn leaves
            // `worker` empty permanently, and that job then held one of five
            // slots until the next restart while initiative answered
            // keeping-room-for-him about a process that never existed. Fifteen
            // minutes is orders of magnitude past the honest attach window.
            if job.worker.is_none() {
                if now_unix_ms.saturating_sub(job.started_at_unix_ms) < WORKER_ATTACH_DEADLINE_MS {
                    continue;
                }
                job.state = DeputyState::Failed;
                job.finished_at_unix_ms = Some(now_unix_ms);
                job.killed_by_update = false;
                job.killed_by_restart = false;
                // "died without reporting" keeps this in the environment
                // class: a spawn that never happened is not a defect for an
                // investigation storm.
                job.error = Some(
                    "The job's worker process died without reporting a result before it was ever attached; the spawn most likely failed."
                        .to_string(),
                );
                reaped.push(job.clone());
                continue;
            }
            if alive(job, now_unix_ms) {
                continue;
            }
            // A worker that has only just exited is very probably one that
            // FINISHED, and its result is still in flight.
            //
            // This reaper raced the ordinary completion path and lost, on every
            // job. `spawn_deputy_worker` awaits the agent, then records the
            // outcome — so between the child exiting and `finish` landing there
            // is a window in which the pid is gone and the record still says
            // Running. Reaping inside that window overwrites a successful
            // answer with "The worker process died without reporting a result."
            //
            // Fifteen jobs died that way in one evening. deputy-109 wrote
            // `{"status":"completed",...}` and `done finished` at 00:27:58 and
            // was condemned at 00:28:49 — fifty-one seconds after succeeding.
            // Eevee reported it to him as deputies that "died silently before
            // reporting"; they had reported, into a record already marked
            // failed.
            //
            // The grace period costs a held slot for two minutes on a genuine
            // crash. That is far cheaper than discarding finished work, which
            // is the whole reason this reaper exists.
            if now_unix_ms.saturating_sub(job.started_at_unix_ms) < COMPLETION_GRACE_MS {
                continue;
            }
            if let Some(worker) = job.worker
                && now_unix_ms.saturating_sub(worker.started_at_unix_ms) < COMPLETION_GRACE_MS
            {
                continue;
            }
            job.state = DeputyState::Failed;
            job.finished_at_unix_ms = Some(now_unix_ms);
            job.killed_by_update = false;
            job.killed_by_restart = true;
            job.error = Some("The worker process died without reporting a result.".to_string());
            reaped.push(job.clone());
        }
        reaped
    }

    /// The same, told whether this start is a post-update one, and given the
    /// liveness question as an argument so a test can answer it.
    ///
    /// `after_update` does not change who lives and who dies — a process is
    /// running or it is not. It records WHY on the ones that died, which is
    /// what makes the difference between a failure worth investigating and a
    /// job worth simply starting again.
    pub fn resolve_orphans_with(
        &mut self,
        now_unix_ms: u64,
        after_update: bool,
        alive: &mut dyn FnMut(&Deputy, u64) -> bool,
    ) -> Vec<Deputy> {
        let mut orphans = Vec::new();
        for job in self.jobs.iter_mut().filter(|job| job.is_running()) {
            if alive(job, now_unix_ms) {
                continue;
            }
            job.state = DeputyState::Failed;
            job.finished_at_unix_ms = Some(now_unix_ms);
            job.killed_by_update = after_update;
            // Whether or not it was an update, the job died because the app
            // restarted — and that is never a defect to investigate.
            //
            // `killed_by_update` alone did not carry this. On a restart that
            // was not an update it stayed false, so `recently_failed` offered
            // the job back to the initiative loop, which started a deputy to
            // investigate why it failed, for six hours, every ten minutes:
            // deputy-72, -73 and -74 in one afternoon, all reading the same
            // sentence about Eevee having restarted.
            job.killed_by_restart = true;
            job.error = Some(if after_update {
                "Eevee was updated and restarted, and the job's process died with the old build."
                    .into()
            } else {
                "The job was still running when Eevee restarted, so it did not finish.".to_string()
            });
            orphans.push(job.clone());
        }
        orphans
    }

    /// How many running jobs survived the restart and were picked back up.
    pub fn readopted(&self) -> usize {
        self.jobs
            .iter()
            .filter(|job| job.is_running() && job.worker.is_some())
            .count()
    }

    /// Start again, on her own, the jobs an update killed.
    ///
    /// The owner's ask, in his words:
    ///
    /// > "Everytime I rebuild and reinstall, Eevee should be able to
    /// > distinguish and tell 'I got an update, which means the workers I
    /// > dispatched died, let me re-task them again without Connor's manual
    /// > prompt'."
    ///
    /// So it takes no prompt, and it is bounded in three separate ways, because
    /// unattended work that starts itself is only safe while every way it could
    /// run away is closed:
    ///
    /// * [`MAX_UPDATE_REDISPATCHES`] per objective, carried on the record. A
    ///   job that has died to an update twice is not started a third time.
    /// * [`MAX_CONCURRENT_DEPUTIES`] overall, enforced by `begin` — including
    ///   against the survivors, which are still holding their slots.
    /// * Only jobs an update killed. A crash, a reboot, him quitting her: those
    ///   settle as before and stay settled, because "the machine went down" is
    ///   not evidence that he still wants the work.
    ///
    /// Returns what it started and what it declined, both for the trail: a
    /// background agent nobody can audit is worse than no background agent.
    pub fn redispatch_killed_by_update(
        &mut self,
        killed: &[Deputy],
        now_unix_ms: u64,
    ) -> (Vec<Redispatch>, Vec<NotRetried>) {
        let mut started = Vec::new();
        let mut declined = Vec::new();
        for job in killed.iter().filter(|job| job.killed_by_update) {
            if job.is_durable_repair() {
                declined.push(NotRetried {
                    previous_id: job.id.clone(),
                    objective: job.objective.clone(),
                    attempts: job.update_retries,
                    why: "the durable repair coordinator exclusively owns repair retries".into(),
                });
                continue;
            }
            if job.update_retries >= MAX_UPDATE_REDISPATCHES {
                declined.push(NotRetried {
                    previous_id: job.id.clone(),
                    objective: job.objective.clone(),
                    attempts: job.update_retries,
                    why: format!(
                        "it has already been started again {MAX_UPDATE_REDISPATCHES} times after an update"
                    ),
                });
                continue;
            }
            match self.begin(
                &job.objective,
                now_unix_ms,
                job.unprompted,
                job.workspace.clone(),
                job.specialist.clone(),
                Some(job),
            ) {
                Ok(fresh) => started.push(Redispatch {
                    previous_id: job.id.clone(),
                    new_id: fresh.id,
                    objective: fresh.objective,
                    specialist: fresh.specialist,
                    attempt: fresh.update_retries,
                    unprompted: fresh.unprompted,
                }),
                Err(error) => declined.push(NotRetried {
                    previous_id: job.id.clone(),
                    objective: job.objective.clone(),
                    attempts: job.update_retries,
                    why: error.message(),
                }),
            }
        }
        (started, declined)
    }

    /// Re-dispatch update-killed work only when its persisted specialist is
    /// still the genuine match in the roster read for this exact restart.
    pub fn redispatch_killed_by_update_routed(
        &mut self,
        killed: &[Deputy],
        now_unix_ms: u64,
        roster: Result<&[crate::roster::Persona], &str>,
    ) -> (Vec<Redispatch>, Vec<NotRetried>) {
        let mut routable = Vec::new();
        let mut declined = Vec::new();
        for job in killed.iter().filter(|job| job.killed_by_update) {
            match live_specialist_still_fits(job, roster) {
                Ok(()) => routable.push(job.clone()),
                Err(why) => declined.push(NotRetried {
                    previous_id: job.id.clone(),
                    objective: job.objective.clone(),
                    attempts: job.update_retries,
                    why: crate::roster::bound_routing_reason(&format!(
                        "specialist routing refused the update retry: {why}"
                    )),
                }),
            }
        }
        let (started, mut other_declined) =
            self.redispatch_killed_by_update(&routable, now_unix_ms);
        declined.append(&mut other_declined);
        (started, declined)
    }

    /// Start interrupted work again after startup proved the old worker group
    /// absent or safely terminated it.
    ///
    /// This is deliberately the same lineage and concurrency budget as update
    /// recovery. A same-build crash must not turn autonomy off, but it also
    /// must not create an unbounded second writer. Jobs whose process identity
    /// could not be proved never enter `killed`; the desktop settles those with
    /// an explicit cleanup blocker instead.
    pub fn redispatch_after_verified_restart(
        &mut self,
        killed: &[Deputy],
        now_unix_ms: u64,
    ) -> (Vec<Redispatch>, Vec<NotRetried>) {
        let mut started = Vec::new();
        let mut declined = Vec::new();
        for job in killed.iter().filter(|job| job.killed_by_restart) {
            if job.is_durable_repair() {
                declined.push(NotRetried {
                    previous_id: job.id.clone(),
                    objective: job.objective.clone(),
                    attempts: job.update_retries,
                    why: "the durable repair coordinator exclusively owns repair retries".into(),
                });
                continue;
            }
            if job.update_retries >= MAX_UPDATE_REDISPATCHES {
                declined.push(NotRetried {
                    previous_id: job.id.clone(),
                    objective: job.objective.clone(),
                    attempts: job.update_retries,
                    why: format!(
                        "it has already been started again {MAX_UPDATE_REDISPATCHES} times after a restart"
                    ),
                });
                continue;
            }
            match self.begin(
                &job.objective,
                now_unix_ms,
                job.unprompted,
                job.workspace.clone(),
                job.specialist.clone(),
                Some(job),
            ) {
                Ok(fresh) => started.push(Redispatch {
                    previous_id: job.id.clone(),
                    new_id: fresh.id,
                    objective: fresh.objective,
                    specialist: fresh.specialist,
                    attempt: fresh.update_retries,
                    unprompted: fresh.unprompted,
                }),
                Err(error) => declined.push(NotRetried {
                    previous_id: job.id.clone(),
                    objective: job.objective.clone(),
                    attempts: job.update_retries,
                    why: error.message(),
                }),
            }
        }
        (started, declined)
    }

    /// Re-dispatch restart-killed work only under the same still-valid live
    /// specialist identity it carried before the restart.
    pub fn redispatch_after_verified_restart_routed(
        &mut self,
        killed: &[Deputy],
        now_unix_ms: u64,
        roster: Result<&[crate::roster::Persona], &str>,
    ) -> (Vec<Redispatch>, Vec<NotRetried>) {
        let mut routable = Vec::new();
        let mut declined = Vec::new();
        for job in killed.iter().filter(|job| job.killed_by_restart) {
            match live_specialist_still_fits(job, roster) {
                Ok(()) => routable.push(job.clone()),
                Err(why) => declined.push(NotRetried {
                    previous_id: job.id.clone(),
                    objective: job.objective.clone(),
                    attempts: job.update_retries,
                    why: crate::roster::bound_routing_reason(&format!(
                        "specialist routing refused the restart retry: {why}"
                    )),
                }),
            }
        }
        let (started, mut other_declined) =
            self.redispatch_after_verified_restart(&routable, now_unix_ms);
        declined.append(&mut other_declined);
        (started, declined)
    }

    /// Take a failed objective up again, told what the last attempt hit.
    ///
    /// # Why she stopped and Claude Code does not
    ///
    /// The owner put it plainly: "when I talk to you and I tell you to do
    /// something, you do it [...] you constantly keep working at it until you
    /// achieve your goal. You try different routes, you try different measures
    /// [...] Eevee doesn't, but it's also powered by Claude."
    ///
    /// He was right, and it was never the model. A coding harness re-invokes
    /// its agent until the work is done; the agent's persistence is the LOOP,
    /// not its character. Eevee had no such loop. A deputy failed, the failure
    /// was recorded, and that was the end of it — the only re-dispatch in the
    /// system was [`redispatch_killed_by_update`](Self::redispatch_killed_by_update),
    /// which exists for jobs nothing was wrong with. Asked once, she answered
    /// once. She was not giving up; she was never asked twice.
    ///
    /// # What makes this a second ATTEMPT rather than a repeat
    ///
    /// The new objective carries the previous failure verbatim and is told not
    /// to take that route again. Re-running an identical prompt against an
    /// identical world is how a retry loop burns three attempts arriving at the
    /// same wall; the whole value is that attempt two knows something attempt
    /// one did not.
    ///
    /// # Every way this could run away, closed
    ///
    /// * [`MAX_GOAL_ATTEMPTS`] per objective, carried on the record.
    /// * [`MAX_CONCURRENT_DEPUTIES`], enforced by `begin`.
    /// * Only failures with a real reason. A blank error is nothing to go
    ///   around, and until today most of them were blank.
    /// * Never a job the machine ended — a restart or an update is not evidence
    ///   the route was wrong, and those have their own path.
    /// * Never an objective already taken up again, checked against the
    ///   lineage every job carries.
    /// * Never a failure older than [`RETRY_WINDOW_MS`]. A backlog on disk is
    ///   not a queue of work he is waiting on.
    /// * One per tick, and never into the slots
    ///   [`initiative::SLOTS_RESERVED_FOR_HIM`](crate::initiative::SLOTS_RESERVED_FOR_HIM)
    ///   holds for him.
    pub fn retry_toward_goal(&mut self, now_unix_ms: u64) -> Vec<Redispatch> {
        self.retry_toward_goal_inner(now_unix_ms, None).0
    }

    /// The production retry path: read the live roster first, preserve the
    /// exact persisted identity, and durably settle any refusal once.
    pub fn retry_toward_goal_routed(
        &mut self,
        now_unix_ms: u64,
        roster: Result<&[crate::roster::Persona], &str>,
    ) -> (Vec<Redispatch>, Vec<NotRetried>) {
        self.retry_toward_goal_inner(now_unix_ms, Some(roster))
    }

    fn retry_toward_goal_inner(
        &mut self,
        now_unix_ms: u64,
        roster: Option<Result<&[crate::roster::Persona], &str>>,
    ) -> (Vec<Redispatch>, Vec<NotRetried>) {
        let already_taken_up: std::collections::HashSet<String> = self
            .jobs
            .iter()
            .filter_map(|job| job.retry_of.clone())
            .collect();
        let candidates: Vec<Deputy> = self
            .jobs
            .iter()
            .filter(|job| job.state == DeputyState::Failed)
            .filter(|job| !job.is_durable_repair())
            // Only a failure of the WORK is a route worth going around.
            //
            // `FailureKind` decides this, not the wording. An Environment
            // failure is the machine ending the job and says nothing about the
            // approach; an Unexplained one names no obstacle to avoid. Both
            // used to be filtered by string-matching the error text here, which
            // is how the first tick of this loop took the whole restart backlog
            // as failed routes.
            .filter(|job| job.failure_kind() == FailureKind::Work)
            .filter(|job| job.goal_attempts < MAX_GOAL_ATTEMPTS)
            .filter(|job| !already_taken_up.contains(&job.id))
            .filter(|job| {
                job.error
                    .as_deref()
                    .is_some_and(|reason| !reason.trim().is_empty())
            })
            // And not a failure from another day.
            //
            // Nothing here had a clock. The persisted ledger is the whole
            // history, so the first tick after this loop shipped considered
            // every failure ever recorded — deputy-53 died at 02:10 and was
            // taken up again at 20:48, eighteen hours later, against a machine
            // that had been rebuilt twice in between. Whatever it hit was not
            // still true.
            //
            // The same six hours [`recently_failed`] uses, and for the reason
            // written there: long enough that a job which died overnight is
            // still live when a slot frees, short enough that yesterday's
            // failure does not keep re-proposing itself forever. A retry that
            // is worth making is worth making on the next tick, not tomorrow.
            .filter(|job| {
                job.finished_at_unix_ms
                    .is_some_and(|at| now_unix_ms.saturating_sub(at) < RETRY_WINDOW_MS)
            })
            .cloned()
            .collect();

        let mut started = Vec::new();
        let mut declined = Vec::new();
        for previous in candidates {
            // One per tick.
            //
            // This loop started every eligible candidate in a single pass, and
            // on its first tick that meant four workers in the same second —
            // deputy-97 through deputy-100 at 20:47:59, three of them the same
            // recursive objective, two of which then wrote overlapping fixes to
            // this very function. The ceiling held and nothing ran away; it was
            // still four agents where one was wanted.
            //
            // `run_goal_retry_tick` runs on the minute, so a real backlog still
            // drains — a minute apart, which is also long enough for the first
            // attempt to change the world the second one reads.
            if !started.is_empty() {
                break;
            }
            // Her own retries yield the slots that are his.
            //
            // `MAX_CONCURRENT_DEPUTIES` is a ceiling on the machine;
            // `SLOTS_RESERVED_FOR_HIM` is a promise to him — "he must never
            // hear 'I'm already running three things' because she filled the
            // runtime with her own ideas". Only `initiative::may_start`
            // enforced it, and this path does not go through `may_start`. At
            // 20:47:59 it took the runtime to five of five, every slot
            // unprompted: had he woken and asked for something, she would have
            // told him to wait for her own work.
            //
            // Deliberately the same predicate and the same constant as
            // `may_start`, so the two paths cannot drift into disagreeing about
            // what the promise means. His own failed jobs are not gated: they
            // ARE the work the reservation exists to protect.
            if previous.unprompted {
                let free = MAX_CONCURRENT_DEPUTIES.saturating_sub(self.running().len());
                if free <= crate::initiative::SLOTS_RESERVED_FOR_HIM.saturating_sub(1) {
                    continue;
                }
            }
            if let Some(roster) = roster
                && let Err(why) = live_specialist_still_fits(&previous, roster)
            {
                let why = crate::roster::bound_routing_reason(&format!(
                    "specialist routing refused the goal retry: {why}"
                ));
                if let Some(stored) = self.jobs.iter_mut().find(|job| job.id == previous.id) {
                    stored.specialist_routing_refusal = Some(why.clone());
                }
                declined.push(NotRetried {
                    previous_id: previous.id,
                    objective: previous.objective,
                    attempts: previous.goal_attempts,
                    why,
                });
                continue;
            }
            let objective = next_attempt_objective(&previous);
            let Ok(fresh) = self.begin(
                &objective,
                now_unix_ms,
                previous.unprompted,
                previous.workspace.clone(),
                previous.specialist.clone(),
                Some(&previous),
            ) else {
                // Out of slots, or the framed objective is too long. Both are
                // "not now" rather than "never": the record is untouched, so
                // the next tick considers it again.
                continue;
            };
            if let Some(stored) = self.jobs.iter_mut().find(|job| job.id == fresh.id) {
                stored.goal_attempts = previous.goal_attempts + 1;
            }
            started.push(Redispatch {
                previous_id: previous.id.clone(),
                new_id: fresh.id,
                objective: fresh.objective,
                specialist: fresh.specialist,
                attempt: previous.goal_attempts + 1,
                unprompted: fresh.unprompted,
            });
        }
        (started, declined)
    }

    /// A running job worth mentioning unprompted.
    ///
    /// Nothing is said for the first `CHECKIN_AFTER_MS` — a job that finishes
    /// in ninety seconds should just finish, and narrating it would be chatter.
    /// After that, one line every `CHECKIN_EVERY_MS`, because the failure he
    /// actually hit was sitting in silence wondering whether it had died.
    pub fn next_checkin(&self, now_unix_ms: u64) -> Option<&Deputy> {
        self.jobs.iter().find(|job| {
            if !job.is_running() || job.ledger.silent {
                return false;
            }
            let running_for = job.ran_for_ms(now_unix_ms);
            if running_for < CHECKIN_AFTER_MS {
                return false;
            }
            let last = job.last_checkin_unix_ms;
            // See CHECKIN_LONGEST_MS for why this scales instead of repeating:
            // the reminder earns its next slot by a quarter of the runtime the
            // job has already spent, so old jobs go quiet without going silent.
            let interval = (running_for / 4).clamp(CHECKIN_EVERY_MS, CHECKIN_LONGEST_MS);
            last == 0 || now_unix_ms.saturating_sub(last) >= interval
        })
    }

    /// Record that she has just mentioned it.
    pub fn mark_checked_in(&mut self, id: &str, now_unix_ms: u64) {
        if let Some(job) = self.jobs.iter_mut().find(|job| job.id == id) {
            job.last_checkin_unix_ms = now_unix_ms;
        }
    }

    /// The next finished job he has not been told about.
    ///
    /// One at a time, oldest first — three results delivered as one paragraph
    /// is a wall, and the speech floor upstream would drop two of them anyway.
    pub fn next_to_report(&self) -> Option<&Deputy> {
        self.jobs.iter().find(|job| job.needs_reporting())
    }

    /// Mark one as told. Idempotent, because the path that speaks and the path
    /// that records are not the same one.
    pub fn mark_reported(&mut self, id: &str) -> Result<(), DeputyError> {
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(DeputyError::NotFound)?;
        job.reported = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    fn specialist() -> crate::roster::SpecialistAssignment {
        crate::roster::SpecialistAssignment {
            agent: eevee_actions::AgentId("engineering-desktop-app-engineer".into()),
            name: "Desktop App Engineer".into(),
            department: "engineering".into(),
            reason: "the goal shares these words with Desktop App Engineer: tauri, ipc".into(),
            source: crate::roster::SpecialistAssignmentSource::Lexical,
        }
    }

    fn specialist_roster() -> Vec<crate::roster::Persona> {
        vec![crate::roster::Persona {
            id: "engineering-desktop-app-engineer".into(),
            name: "Desktop App Engineer".into(),
            department: "engineering".into(),
            description: "Expert desktop application engineer for Electron and Tauri, secure IPC and process isolation.".into(),
        }]
    }

    #[test]
    fn the_deputy_can_reach_a_terminal_and_run_code() {
        // The whole complaint, in one assertion. The debugging specialist was
        // given "file" — it could read source and never check anything. Every
        // real diagnosis on this project involved running something and looking
        // at what came back.
        assert!(DEPUTY_TOOLSETS.contains("terminal"));
        assert!(DEPUTY_TOOLSETS.contains("code_execution"));
        assert!(ENGINEER_TOOLSETS.contains("terminal"));
        assert!(ENGINEER_TOOLSETS.contains("code_execution"));
    }

    #[test]
    fn the_engineer_rule_states_the_toolset_it_actually_gets() {
        // The pairing that broke. `eevee-actions` classifies
        // `engineer__investigate` as Autonomous, and its recorded grounds read
        // "the terminal toolset was removed" — with a promise, in a comment,
        // that "if `terminal` is ever put back, this rule goes back with it".
        //
        // Terminal was put back. The rule stayed, the grounds stayed, and the
        // tool description went on telling Connor's own model "it changes
        // nothing". Nothing detected it because the two live in different
        // crates and the link between them was a paragraph of English.
        //
        // `eevee-actions` cannot see this constant — it is the dependency, not
        // the dependent — so the check lives here, where both are in scope.
        let stated = eevee_actions::PolicyEngine::default_policy()
            .classify(crate::engineer::ENGINEER_CAPABILITY)
            .reason
            .to_lowercase();

        if ENGINEER_TOOLSETS.contains("terminal") {
            assert!(
                stated.contains("terminal"),
                "the specialist is granted a terminal; the policy grounds must say so, not {stated:?}"
            );
            assert!(
                !stated.contains("removed") && !stated.contains("only;"),
                "the policy grounds still claim the terminal is gone: {stated:?}"
            );
        }
    }

    #[test]
    fn background_work_survives_without_creating_a_delegation_tree() {
        // Long-running work stays available, while task-scoped capability
        // cannot create an untracked fan-out beneath E.E.V.E.E.'s ledger.
        assert!(!DEPUTY_TOOLSETS.contains("delegation"));
        assert!(DEPUTY_TOOLSETS.contains("cronjob"));
        assert_eq!(DEPUTY_MAX_SUBAGENT_DEPTH, 0);
    }

    #[test]
    fn it_has_everything_including_what_i_had_held_back() {
        // "She needs to have access to EVERYTHING." The three I had curated
        // out, and the two that matter most for the thing he is building.
        for toolset in ["image_gen", "video_gen", "tts", "video", "x_search"] {
            assert!(
                DEPUTY_TOOLSETS.contains(toolset),
                "{toolset} is missing and he asked for everything"
            );
        }
    }

    #[test]
    fn the_spend_rule_moved_into_judgement_rather_than_disappearing() {
        // Generation costs him per call. Removing the capability could not tell
        // one thumbnail from four hundred; a rule can.
        let framed = frame_objective("make a thumbnail");
        let flat = framed.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat.contains("costs him money"));
        assert!(flat.contains("pilot a single asset end to end"));
        assert!(flat.contains("explicit yes before producing the rest"));
        // And the two things that still wait are his rule, not mine. This
        // asserted "nothing reaches YouTube" until he removed that rule in
        // those words — a deputy quoting it back at him is what this now
        // guards against.
        assert!(flat.contains("Two things wait for him and only two"));
        assert!(flat.contains("publishing included"));
        assert!(!flat.contains("nothing reaches YouTube"));
    }

    /// Line breaks are formatting; the sentences are the contract.
    fn flattened(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn the_framing_tells_it_to_push_past_the_first_obstacle() {
        // "You don't stop until you fix it" is a behaviour, not a capability.
        // An agent handed a bare objective returns "I could not determine the
        // cause" after one failed command and considers that an answer.
        let framed = flattened(&frame_objective("find out why the fans are loud"));

        assert!(framed.starts_with("find out why the fans are loud"));
        assert!(framed.contains("Keep going until the objective is actually met"));
        assert!(framed.contains("is not the end of the job"));
        assert!(framed.contains("usually five or six actions deep"));
        // Persistence without honesty is just a confident guesser.
        assert!(framed.contains("Never invent a result"));
        assert!(framed.contains("what stopped you"));
        // It cannot ask him anything: he is asleep or busy, which is the point.
        assert!(framed.contains("cannot answer questions"));
        // The boundaries travel with it — and they are now exactly two.
        assert!(framed.contains("spending money"));
        assert!(framed.contains("credentials"));
        assert!(framed.contains("report what remains for him to approve"));
        // And it must answer, not narrate having looked — in the same two or
        // three sentences the owner requires of every report.
        assert!(framed.contains("Two or three short"));
        assert!(framed.contains("never a description of having looked"));
        assert!(framed.contains("requires an exact output format"));
        assert!(framed.contains("do not append an explanation"));
    }

    #[test]
    fn framing_never_loses_the_objective_itself() {
        let framed = frame_objective("  check the build  ");
        assert!(framed.contains("check the build"));
    }

    #[test]
    fn a_job_runs_until_something_finishes_it() {
        let mut deputies = Deputies::new();
        let job = deputies
            .start("find out why the fans are spinning", NOW)
            .unwrap();

        assert!(job.is_running());
        assert_eq!(deputies.running().len(), 1);
        // Nothing to report while it is still working — the rule against
        // claiming a result before there is one.
        assert!(deputies.next_to_report().is_none());

        deputies
            .finish(
                &job.id,
                Some("mediaanalysisd, 300% CPU".into()),
                None,
                NOW + 60_000,
            )
            .unwrap();

        assert_eq!(deputies.running().len(), 0);
        let done = deputies.next_to_report().unwrap();
        assert_eq!(done.outcome.as_deref(), Some("mediaanalysisd, 300% CPU"));
        assert_eq!(done.ran_for_ms(NOW + 90_000), 60_000);
    }

    #[test]
    fn a_long_job_is_mentioned_without_being_asked() {
        // His words, watching a two-minute job in silence and having to ask
        // twice: "I shouldn't have to ask it these things. You would already
        // tell me."
        let mut deputies = Deputies::new();
        let job = deputies.start("source the clips", NOW).unwrap();

        // Nothing for the first couple of minutes — a job that finishes
        // quickly should just finish.
        assert!(deputies.next_checkin(NOW + 60_000).is_none());

        let due = NOW + CHECKIN_AFTER_MS + 1;
        assert_eq!(
            deputies.next_checkin(due).map(|j| j.id.clone()),
            Some(job.id.clone())
        );

        deputies.mark_checked_in(&job.id, due);
        // Not again immediately: mentioning it every minute is nagging.
        assert!(deputies.next_checkin(due + 60_000).is_none());
        // But again eventually, so he never has to ask twice.
        assert!(deputies.next_checkin(due + CHECKIN_EVERY_MS + 1).is_some());
    }

    #[test]
    fn a_finished_job_is_never_checked_in_on() {
        // It has an answer; that is a report, not a check-in.
        let mut deputies = Deputies::new();
        let job = deputies.start("quick one", NOW).unwrap();
        deputies
            .finish(&job.id, Some("done".into()), None, NOW + 10)
            .unwrap();

        assert!(deputies.next_checkin(NOW + CHECKIN_AFTER_MS + 1).is_none());
    }

    #[test]
    fn a_finished_job_is_reported_exactly_once() {
        // Told twice is worse than not told: he stops trusting that a second
        // mention means a second thing happened.
        let mut deputies = Deputies::new();
        let job = deputies.start("check the build", NOW).unwrap();
        deputies
            .finish(&job.id, Some("green".into()), None, NOW + 1)
            .unwrap();

        assert!(deputies.next_to_report().is_some());
        deputies.mark_reported(&job.id).unwrap();
        assert!(deputies.next_to_report().is_none());
        // Idempotent: the speaking path and the recording path are separate.
        deputies.mark_reported(&job.id).unwrap();
    }

    #[test]
    fn silent_background_thought_never_generates_checkins_or_completion_reports() {
        let mut deputies = Deputies::new();
        let job = deputies
            .start_unprompted("reason about ambient context", NOW)
            .unwrap();
        deputies.set_silent(&job.id, true).unwrap();
        assert!(deputies.next_checkin(NOW + CHECKIN_AFTER_MS + 1).is_none());
        deputies
            .finish(
                &job.id,
                Some("the callback URI is probably stale".into()),
                None,
                NOW + CHECKIN_AFTER_MS + 2,
            )
            .unwrap();
        assert!(deputies.next_to_report().is_none());
        assert!(!deputies.get(&job.id).unwrap().needs_reporting());
    }

    #[test]
    fn a_failure_says_why_rather_than_just_failing() {
        let mut deputies = Deputies::new();
        let job = deputies.start("deploy the site", NOW).unwrap();
        deputies
            .finish(
                &job.id,
                None,
                Some("the Cloudflare token has expired".into()),
                NOW + 5,
            )
            .unwrap();

        let done = deputies.next_to_report().unwrap();
        assert_eq!(done.state, DeputyState::Failed);
        assert_eq!(
            done.error.as_deref(),
            Some("the Cloudflare token has expired")
        );
    }

    #[test]
    fn a_late_result_cannot_reopen_a_job_he_was_already_told_about() {
        let mut deputies = Deputies::new();
        let job = deputies.start("something slow", NOW).unwrap();
        deputies
            .finish(&job.id, Some("first".into()), None, NOW + 10)
            .unwrap();
        deputies.mark_reported(&job.id).unwrap();

        deputies
            .finish(&job.id, Some("second".into()), None, NOW + 20)
            .unwrap();

        let stored = deputies.get(&job.id).unwrap();
        assert_eq!(stored.outcome.as_deref(), Some("first"));
        assert!(stored.reported, "a settled job must stay settled");
    }

    #[test]
    fn his_laptop_is_protected_from_a_pile_of_agents() {
        // Each deputy is a model in a loop with a terminal. He complained about
        // his machine inside an hour of me starting ONE training run.
        let mut deputies = Deputies::new();
        for index in 0..MAX_CONCURRENT_DEPUTIES {
            deputies.start(&format!("job {index}"), NOW).unwrap();
        }
        assert_eq!(
            deputies.start("one too many", NOW).unwrap_err(),
            DeputyError::TooManyRunning
        );

        // Finishing one makes room: the cap counts what is running, not what
        // has ever run.
        let running = deputies.running()[0].id.clone();
        deputies
            .finish(&running, Some("done".into()), None, NOW + 1)
            .unwrap();
        assert!(deputies.start("room now", NOW).is_ok());
    }

    #[test]
    fn a_restart_settles_jobs_whose_process_died_with_the_app() {
        // The worst version of this repo's favourite bug: he asks for
        // something, hears "on it", and never hears another word — because the
        // job's process died with the app and nothing ever settled the record.
        let mut deputies = Deputies::new();
        let live = deputies.start("still going", NOW).unwrap();
        let done = deputies.start("already finished", NOW).unwrap();
        deputies
            .finish(&done.id, Some("found it".into()), None, NOW + 5)
            .unwrap();
        deputies.mark_reported(&done.id).unwrap();

        let orphans = deputies.resolve_orphans(NOW + 100);

        assert_eq!(orphans.len(), 1, "only the running one is an orphan");
        assert_eq!(orphans[0].id, live.id);
        let settled = deputies.get(&live.id).unwrap();
        assert_eq!(settled.state, DeputyState::Failed);
        assert!(
            settled
                .error
                .as_deref()
                .is_some_and(|why| why.contains("restarted")),
            "he is entitled to know why, not just that it stopped"
        );
        // And he is told about it, rather than it vanishing.
        assert!(deputies.next_to_report().is_some());
        assert_eq!(deputies.running().len(), 0);
    }

    /// A job with a process that is still running.
    ///
    /// The pid is this test binary's own, which is genuinely alive and
    /// genuinely old enough — the only live process a unit test can point at
    /// and be sure about.
    fn with_live_worker(deputies: &mut Deputies, id: &str, now: u64) {
        deputies
            .attach_worker(id, std::process::id(), now)
            .expect("the job exists");
    }

    #[test]
    fn a_job_whose_process_outlived_the_app_is_picked_back_up() {
        // The known-wrong behaviour this replaces: every Running job was
        // condemned on every start, because with no pid on the record there was
        // nothing to ask. A deputy runs in its own process group, so a reinstall
        // genuinely leaves some of them working — and those were being declared
        // dead, their answers thrown away as late results, while the initiative
        // loop went to investigate a failure that had not happened.
        let mut deputies = Deputies::new();
        let survivor = deputies.start("still going", NOW).unwrap();
        with_live_worker(&mut deputies, &survivor.id, NOW);
        let dead = deputies.start("its process is gone", NOW).unwrap();

        let orphans = deputies.resolve_orphans(NOW + 100);

        assert_eq!(orphans.len(), 1, "only the one whose process is gone");
        assert_eq!(orphans[0].id, dead.id);
        assert!(
            deputies.get(&survivor.id).unwrap().is_running(),
            "a live process must not be condemned"
        );
        assert_eq!(deputies.readopted(), 1);
    }

    #[test]
    fn a_pid_that_now_belongs_to_something_else_is_not_believed() {
        // A pid is a small recycled integer. The moment a job survives one
        // restart it is competing with every process started since for the same
        // number, and a live process younger than the record cannot be the
        // process the record describes.
        let mut deputies = Deputies::new();
        let job = deputies.start("started days ago", NOW).unwrap();
        // Recorded far in the past; the live pid we attach is minutes old.
        deputies
            .attach_worker(&job.id, std::process::id(), NOW)
            .unwrap();

        let orphans = deputies.resolve_orphans(NOW + 30 * 86_400_000);

        assert_eq!(orphans.len(), 1, "the number is reused, the process is not");
        assert_eq!(orphans[0].id, job.id);
    }

    #[test]
    fn a_record_with_no_pid_is_still_assumed_dead() {
        // Older records, and the instant between a job being written down and
        // its child being spawned. Nothing to check means the old answer, which
        // is the only honest one.
        let mut deputies = Deputies::new();
        deputies.start("from before pids were stored", NOW).unwrap();
        assert_eq!(deputies.resolve_orphans(NOW + 100).len(), 1);
    }

    #[test]
    fn a_worker_that_died_mid_session_gives_its_slot_back() {
        // His logs, exactly: deputy-83 recorded Running against a pid that `ps`
        // says is long dead, and the initiative loop answering "keeping the
        // free deputy slots for him" tick after tick. The slot was held by a
        // process that no longer existed.
        let mut deputies = Deputies::new();
        let job = deputies.start_unprompted("check the build", NOW).unwrap();
        deputies.attach_worker(&job.id, 10_112, NOW).unwrap();
        assert_eq!(deputies.running().len(), 1);

        let reaped =
            deputies.reap_dead_workers_with(NOW + COMPLETION_GRACE_MS + 1_000, &mut |_, _| false);

        assert_eq!(reaped.len(), 1);
        assert!(deputies.running().is_empty(), "the slot must come back");
        let settled = deputies.get(&job.id).unwrap();
        assert_eq!(settled.state, DeputyState::Failed);
        // The real reason, not the restart sentence borrowed from a different
        // event — a wrong explanation in his morning brief is worse than a
        // blunt one.
        assert!(
            settled
                .error
                .as_deref()
                .is_some_and(|why| why.contains("died without reporting")),
            "{:?}",
            settled.error
        );
        assert!(!settled.killed_by_update);
    }

    #[test]
    fn a_job_whose_child_has_not_spawned_yet_is_not_reaped() {
        // The dangerous case. `worker_is_alive` answers "unknown means dead",
        // which is right at boot and catastrophic on a sixty-second tick: every
        // job started in the last instant has no pid yet, and reaping on that
        // answer would kill each one a second after it began.
        let mut deputies = Deputies::new();
        deputies.start("source the clips", NOW).unwrap();

        let reaped = deputies.reap_dead_workers_with(NOW + 60_000, &mut |_, _| false);

        assert!(reaped.is_empty());
        assert_eq!(deputies.running().len(), 1);
    }

    #[test]
    fn a_reaped_worker_is_not_offered_back_as_something_to_investigate() {
        // Nothing to investigate: the process left no stderr, no envelope and
        // no exit code, so a job to look into it can only rediscover that it is
        // gone. This is the guard against the storm the restart bug caused.
        let mut deputies = Deputies::new();
        let job = deputies.start_unprompted("check the build", NOW).unwrap();
        deputies.attach_worker(&job.id, 10_112, NOW).unwrap();

        deputies.reap_dead_workers_with(NOW + 60_000, &mut |_, _| false);

        assert!(
            deputies.recently_failed(NOW + 60_001).is_empty(),
            "a vanished process must not become an objective"
        );
    }

    #[test]
    fn an_update_says_so_rather_than_blaming_a_restart() {
        // The difference he asked for. Same event to the process table; a
        // completely different thing to say to him, and the only version of it
        // that justifies starting his work again unasked.
        let mut deputies = Deputies::new();
        let job = deputies.start("source the clips", NOW).unwrap();

        let killed = deputies.resolve_orphans_with(NOW + 100, true, &mut |_, _| false);

        assert_eq!(killed.len(), 1);
        assert!(killed[0].killed_by_update);
        let settled = deputies.get(&job.id).unwrap();
        assert!(
            settled
                .error
                .as_deref()
                .is_some_and(|why| why.contains("updated and restarted")),
            "he is entitled to the real reason: {:?}",
            settled.error
        );
    }

    #[test]
    fn work_the_update_killed_is_started_again_without_him_asking() {
        // His instruction, in his words: "the workers I dispatched died, let me
        // re-task them again without Connor's manual prompt".
        let mut deputies = Deputies::new();
        let his = deputies.start("source the clips", NOW).unwrap();
        let hers = deputies.start_unprompted("check the build", NOW).unwrap();

        let killed = deputies.resolve_orphans_with(NOW + 100, true, &mut |_, _| false);
        let (retasked, given_up) = deputies.redispatch_killed_by_update(&killed, NOW + 200);

        assert_eq!(retasked.len(), 2);
        assert!(given_up.is_empty());
        assert_eq!(deputies.running().len(), 2);
        // Same objective, fresh job, and a lineage he can follow.
        let fresh = deputies.get(&retasked[0].new_id).unwrap();
        assert_eq!(fresh.objective, his.objective);
        assert_eq!(fresh.retry_of.as_deref(), Some(his.id.as_str()));
        assert_eq!(fresh.update_retries, 1);
        assert!(fresh.is_running());
        assert!(!fresh.reported);
        // Whose job it was travels with it: a retry of her own work must not
        // start being spoken about as if he had asked for it.
        assert!(!fresh.unprompted);
        assert!(deputies.get(&retasked[1].new_id).unwrap().unprompted);
        assert_eq!(hers.update_retries, 0);
    }

    #[test]
    fn an_objective_two_updates_have_already_killed_is_left_alone() {
        // Bounded, because unattended work that starts itself is only safe
        // while every way it could run away is closed. A deputy that dies in
        // the same place across three builds is not unlucky — the objective is
        // the problem, and every reinstall would restart it forever.
        let mut deputies = Deputies::new();
        deputies.start("the doomed one", NOW).unwrap();

        let mut carried = 0;
        for round in 0..MAX_UPDATE_REDISPATCHES + 1 {
            let killed = deputies.resolve_orphans_with(NOW + round as u64, true, &mut |_, _| false);
            let (retasked, given_up) =
                deputies.redispatch_killed_by_update(&killed, NOW + round as u64);
            if round < MAX_UPDATE_REDISPATCHES {
                assert_eq!(retasked.len(), 1, "round {round} should still try again");
                carried = retasked[0].attempt;
                assert!(given_up.is_empty());
            } else {
                assert!(retasked.is_empty(), "round {round} must stop");
                assert_eq!(given_up.len(), 1);
                assert!(given_up[0].why.contains("already been started again"));
            }
        }
        assert_eq!(carried, MAX_UPDATE_REDISPATCHES);
        assert_eq!(deputies.running().len(), 0);
    }

    #[test]
    fn an_ordinary_restart_does_not_start_his_work_again_by_itself() {
        // "The machine went down" is not evidence that he still wants the work,
        // and a crash loop that restarts three agents on every launch is the
        // failure mode his laptop cannot survive.
        let mut deputies = Deputies::new();
        deputies.start("source the clips", NOW).unwrap();

        let orphans = deputies.resolve_orphans(NOW + 100);
        let (retasked, given_up) = deputies.redispatch_killed_by_update(&orphans, NOW + 200);

        assert!(retasked.is_empty());
        assert!(given_up.is_empty());
        assert_eq!(deputies.running().len(), 0);
    }

    #[test]
    fn a_survivor_still_holds_its_slot_against_the_retries() {
        // The concurrency cap is the ceiling on his laptop, and a restart is
        // exactly when it would be easiest to blow through it: jobs that
        // survived the install are still burning CPU while the retries start.
        let mut deputies = Deputies::new();
        let alive = deputies.start("still working", NOW).unwrap();
        with_live_worker(&mut deputies, &alive.id, NOW);
        for index in 1..MAX_CONCURRENT_DEPUTIES {
            deputies.start(&format!("killed {index}"), NOW).unwrap();
        }

        let killed = deputies
            .resolve_orphans_with(NOW + 100, true, &mut |job, now| worker_is_alive(job, now));
        let (retasked, given_up) = deputies.redispatch_killed_by_update(&killed, NOW + 200);

        assert_eq!(retasked.len(), MAX_CONCURRENT_DEPUTIES - 1);
        assert!(given_up.is_empty());
        assert_eq!(deputies.running().len(), MAX_CONCURRENT_DEPUTIES);
    }

    #[test]
    fn a_job_the_update_killed_is_not_investigated_as_a_failure() {
        // The spiral. `initiative` reads "a job failed" as something to go and
        // look into, and the entire finding would be "he reinstalled her" —
        // which she already knows, and which has already been acted on.
        let mut deputies = Deputies::new();
        let job = deputies.start_unprompted("check the build", NOW).unwrap();
        deputies.resolve_orphans_with(NOW + 100, true, &mut |_, _| false);
        deputies.mark_reported(&job.id).unwrap();

        assert!(deputies.recently_failed(NOW + 200).is_empty());
    }

    #[test]
    fn ps_elapsed_time_is_read_in_every_shape_it_comes_in() {
        // The liveness check is only as good as this: a misparse reads as a
        // young process, and a young process reads as a reused pid.
        assert_eq!(parse_elapsed("  05\n"), Some(5));
        assert_eq!(parse_elapsed("00:07\n"), Some(7));
        assert_eq!(parse_elapsed("11:07"), Some(667));
        assert_eq!(parse_elapsed("01:02:03"), Some(3_723));
        assert_eq!(parse_elapsed("2-03:04:05"), Some(183_845));
        assert_eq!(parse_elapsed(""), None);
        assert_eq!(parse_elapsed("not a time"), None);
    }

    #[test]
    fn a_worker_records_the_process_and_only_while_it_runs() {
        let mut deputies = Deputies::new();
        let job = deputies.start("something", NOW).unwrap();
        deputies.attach_worker(&job.id, 4_242, NOW).unwrap();
        assert_eq!(deputies.get(&job.id).unwrap().worker.unwrap().pid, 4_242);

        // A pid arriving after the job settled is a race between the spawn and
        // a fast failure, and the settled record wins.
        deputies
            .finish(&job.id, Some("done".into()), None, NOW + 1)
            .unwrap();
        deputies.attach_worker(&job.id, 9_999, NOW + 2).unwrap();
        assert_eq!(deputies.get(&job.id).unwrap().worker.unwrap().pid, 4_242);
        assert_eq!(
            deputies.attach_worker("deputy-nope", 1, NOW).unwrap_err(),
            DeputyError::NotFound
        );
    }

    #[test]
    fn cancelling_stops_it_and_says_so() {
        let mut deputies = Deputies::new();
        let job = deputies.start("the wrong thing", NOW).unwrap();

        let stopped = deputies.cancel(&job.id, NOW + 3).unwrap();
        assert_eq!(stopped.state, DeputyState::Cancelled);
        assert_eq!(deputies.running().len(), 0);
        // Still worth telling him about — he asked for it to stop and deserves
        // to hear that it did.
        assert!(deputies.next_to_report().is_some());
    }

    #[test]
    fn an_empty_or_enormous_objective_is_refused() {
        let mut deputies = Deputies::new();
        assert_eq!(
            deputies.start("   ", NOW).unwrap_err(),
            DeputyError::EmptyObjective
        );
        let huge = "x".repeat(MAX_OBJECTIVE_CHARS + 1);
        assert_eq!(
            deputies.start(&huge, NOW).unwrap_err(),
            DeputyError::ObjectiveTooLong
        );
    }

    #[test]
    fn history_is_trimmed_without_ever_dropping_live_work() {
        let mut deputies = Deputies::new();
        for index in 0..MAX_REMEMBERED + 10 {
            let job = deputies.start(&format!("job {index}"), NOW).unwrap();
            deputies
                .finish(&job.id, Some("done".into()), None, NOW + 1)
                .unwrap();
        }
        // Two still running, plus a full history behind them.
        let a = deputies.start("live one", NOW).unwrap();
        let b = deputies.start("live two", NOW).unwrap();

        assert!(deputies.all().len() <= MAX_REMEMBERED + 2);
        assert!(deputies.get(&a.id).is_some_and(Deputy::is_running));
        assert!(deputies.get(&b.id).is_some_and(Deputy::is_running));
    }

    #[test]
    fn an_unreconciled_structured_route_survives_history_trimming() {
        let mut deputies = Deputies::new();
        let objective = crate::initiative::standing_project_objective(
            "durable-handoff",
            "Meridian",
            "Advance one verified item.",
        );
        let handoff = deputies
            .start_unprompted_in_workspace(
                &objective,
                NOW,
                DeputyWorkspace::Repository {
                    name: "Meridian".into(),
                },
            )
            .unwrap();
        deputies
            .finish(
                &handoff.id,
                None,
                Some(format!(
                    "{ISOLATED_WORKTREE_RECONCILIATION_REQUIRED}: preserved branch"
                )),
                NOW + 1,
            )
            .unwrap();

        for index in 0..MAX_REMEMBERED + 10 {
            let job = deputies
                .start(
                    &format!("unrelated history {index}"),
                    NOW + 2 + index as u64,
                )
                .unwrap();
            deputies
                .finish(&job.id, Some("done".into()), None, NOW + 3 + index as u64)
                .unwrap();
        }
        assert!(
            deputies
                .get(&handoff.id)
                .is_some_and(|job| job.requires_isolated_worktree_reconciliation()),
            "ordinary history trimming must not erase the only durable duplicate-work hold"
        );
    }

    #[test]
    fn a_job_she_started_herself_is_marked_as_hers() {
        // The flag exists to change one sentence, and that sentence is the
        // difference between "the job you asked for is done" about work he never
        // asked for, and her saying what she noticed and why she went to look.
        let mut deputies = Deputies::new();
        let his = deputies.start("check the build", 1_000).unwrap();
        let hers = deputies
            .start_unprompted("look at the failing test", 2_000)
            .unwrap();
        assert!(!his.unprompted);
        assert!(hers.unprompted);
        assert_eq!(deputies.self_started_running(), 1);
    }

    #[test]
    fn every_deputy_already_on_disk_loads_as_his() {
        // `#[serde(default)]` on a new field, asserted rather than assumed: a
        // persisted job silently becoming "hers" would have Eevee claim credit
        // for work he asked for.
        let stored = r#"{"id":"deputy-1","objective":"check the build",
            "state":"Running","started_at_unix_ms":1000}"#;
        let job: Deputy = serde_json::from_str(stored).expect("older records still load");
        assert!(!job.unprompted);
        assert_eq!(job.workspace, DeputyWorkspace::Eevee);
    }

    #[test]
    fn an_explicit_repository_workspace_is_durable_and_legacy_starts_stay_in_eevee() {
        let mut deputies = Deputies::new();
        let legacy = deputies.start("check Eevee", NOW).unwrap();
        assert_eq!(legacy.workspace, DeputyWorkspace::Eevee);

        let routed = deputies
            .start_in_workspace(
                "prepare the Shopify submission",
                NOW + 1,
                DeputyWorkspace::Repository {
                    name: "Meridian".into(),
                },
            )
            .unwrap();
        let encoded = serde_json::to_string(&routed).expect("workspace serializes");
        let decoded: Deputy = serde_json::from_str(&encoded).expect("workspace deserializes");
        assert_eq!(decoded.workspace, routed.workspace);
    }

    #[test]
    fn task_ledger_remembers_why_work_exists_and_survives_round_trip() {
        let mut deputies = Deputies::new();
        let task = deputies
            .start_in_workspace(
                "diagnose the checkout failure",
                NOW,
                DeputyWorkspace::Repository {
                    name: "Meridian".into(),
                },
            )
            .unwrap();
        deputies
            .attach_execution_scope(
                &task.id,
                Some("codex/checkout-failure".into()),
                Some("/tmp/eevee-checkout-worktree".into()),
                vec!["incident:checkout-42".into(), "message:imessage-8".into()],
                vec!["tests pass".into(), "production health is normal".into()],
            )
            .unwrap();
        deputies.set_report_channel(&task.id, "text").unwrap();
        deputies
            .set_owner_request(&task.id, "Please diagnose the checkout failure.")
            .unwrap();
        let stored = deputies.get(&task.id).unwrap();
        assert_eq!(stored.objective, "diagnose the checkout failure");
        assert_eq!(stored.ledger.origin.as_deref(), Some("conversation"));
        assert_eq!(stored.ledger.report_channel.as_deref(), Some("text"));
        assert_eq!(
            stored.ledger.owner_request.as_deref(),
            Some("Please diagnose the checkout failure.")
        );
        assert_eq!(
            stored.ledger.reason_started.as_deref(),
            Some("Connor requested or clearly implied the work")
        );
        assert_eq!(stored.ledger.context_references.len(), 2);
        assert_eq!(stored.ledger.completion_criteria.len(), 2);

        let decoded: Deputy =
            serde_json::from_str(&serde_json::to_string(stored).unwrap()).unwrap();
        assert_eq!(decoded, *stored);
        assert_eq!(
            deputies.set_report_channel(&task.id, "telepathy"),
            Err(DeputyError::InvalidReportChannel)
        );
        assert_eq!(
            deputies.set_owner_request(&task.id, "  "),
            Err(DeputyError::InvalidLedgerMetadata)
        );
    }

    #[test]
    fn separate_repository_tasks_keep_separate_branch_and_worktree_context() {
        let mut deputies = Deputies::new();
        let first = deputies
            .start_in_workspace(
                "fix checkout",
                NOW,
                DeputyWorkspace::Repository {
                    name: "Meridian".into(),
                },
            )
            .unwrap();
        let second = deputies
            .start_in_workspace(
                "fix onboarding",
                NOW + 1,
                DeputyWorkspace::Repository {
                    name: "Meridian".into(),
                },
            )
            .unwrap();
        deputies
            .attach_execution_scope(
                &first.id,
                Some("codex/checkout".into()),
                Some("/tmp/worktree-checkout".into()),
                Vec::new(),
                vec!["checkout tests pass".into()],
            )
            .unwrap();
        deputies
            .attach_execution_scope(
                &second.id,
                Some("codex/onboarding".into()),
                Some("/tmp/worktree-onboarding".into()),
                Vec::new(),
                vec!["onboarding tests pass".into()],
            )
            .unwrap();
        let first = deputies.get(&first.id).unwrap();
        let second = deputies.get(&second.id).unwrap();
        assert_ne!(
            first.ledger.repository_branch,
            second.ledger.repository_branch
        );
        assert_ne!(first.ledger.worktree, second.ledger.worktree);
    }

    #[test]
    fn exact_provider_session_survives_restart_lineage_for_resume() {
        let mut deputies = Deputies::new();
        let first = deputies
            .start("continue the checkout diagnosis", NOW)
            .unwrap();
        let session = "019fdf1d-1111-4222-8333-0123456789ab";
        deputies
            .attach_provider_session(&first.id, session)
            .unwrap();
        let killed = deputies.resolve_orphans_with(NOW + 1, false, &mut |_, _| false);
        let (started, declined) = deputies.redispatch_after_verified_restart(&killed, NOW + 2);
        assert!(declined.is_empty());
        assert_eq!(started.len(), 1);
        assert_eq!(
            deputies
                .get(&started[0].new_id)
                .unwrap()
                .ledger
                .provider_session_id
                .as_deref(),
            Some(session)
        );
    }

    #[test]
    fn capability_result_enters_goal_ledger_before_it_is_reportable() {
        let mut deputies = Deputies::new();
        let task = deputies.start("repair checkout", NOW).unwrap();
        let session = "019fdf1d-1111-4222-8333-0123456789ab";
        deputies
            .apply_staged_completion(
                &task.id,
                Some("The webhook retry path is fixed and tests pass.".into()),
                None,
                vec![
                    format!("codex-session:{session}"),
                    "test-receipt:checkout.json".into(),
                ],
                NOW + 1,
            )
            .unwrap();
        let task = deputies.get(&task.id).unwrap();
        assert!(task.needs_reporting());
        assert_eq!(task.ledger.provider_session_id.as_deref(), Some(session));
        assert_eq!(task.ledger.artifacts.len(), 2);
        assert_eq!(
            task.ledger.verification_status.as_deref(),
            Some("awaiting_eevee_verification")
        );
        assert_eq!(
            task.ledger.latest_observation.as_deref(),
            Some("The webhook retry path is fixed and tests pass.")
        );
    }

    #[test]
    fn a_specialist_assignment_is_durable_and_every_lineage_preserves_it_exactly() {
        let assignment = specialist();

        let mut after_update = Deputies::new();
        let first = after_update
            .start_routed("repair Tauri IPC", NOW, assignment.clone())
            .unwrap();
        assert_eq!(first.specialist.as_ref(), Some(&assignment));
        let encoded = serde_json::to_string(&first).unwrap();
        let decoded: Deputy = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.specialist.as_ref(), Some(&assignment));

        let killed = after_update.resolve_orphans_with(NOW + 1, true, &mut |_, _| false);
        let (retasked, declined) = after_update.redispatch_killed_by_update(&killed, NOW + 2);
        assert!(declined.is_empty());
        assert_eq!(retasked[0].specialist.as_ref(), Some(&assignment));
        assert_eq!(
            after_update
                .get(&retasked[0].new_id)
                .and_then(|job| job.specialist.as_ref()),
            Some(&assignment)
        );

        let mut after_failure = Deputies::new();
        let first = after_failure
            .start_unprompted_routed("repair Tauri IPC", NOW, assignment.clone())
            .unwrap();
        after_failure
            .finish(
                &first.id,
                None,
                Some("the first route failed".into()),
                NOW + 1,
            )
            .unwrap();
        let retries = after_failure.retry_toward_goal(NOW + 2);
        assert_eq!(retries[0].specialist.as_ref(), Some(&assignment));
        assert_eq!(
            after_failure
                .get(&retries[0].new_id)
                .and_then(|job| job.specialist.as_ref()),
            Some(&assignment)
        );
    }

    #[test]
    fn routed_restart_revalidates_live_roster_and_never_changes_the_persisted_identity() {
        let assignment = specialist();
        let roster = specialist_roster();
        let mut deputies = Deputies::new();
        deputies
            .start_routed(
                "repair the Tauri desktop IPC boundary",
                NOW,
                assignment.clone(),
            )
            .unwrap();
        let killed = deputies.resolve_orphans_with(NOW + 1, false, &mut |_, _| false);
        let (started, declined) =
            deputies.redispatch_after_verified_restart_routed(&killed, NOW + 2, Ok(&roster));
        assert!(declined.is_empty());
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].specialist.as_ref(), Some(&assignment));

        let retried = deputies.get(&started[0].new_id).unwrap();
        assert_eq!(retried.specialist.as_ref(), Some(&assignment));
    }

    #[test]
    fn routed_restart_refuses_missing_malformed_or_changed_roster_without_a_generic_job() {
        for roster in [
            Err("ROSTER.json is missing"),
            Err("ROSTER.json is malformed"),
        ] {
            let mut deputies = Deputies::new();
            deputies
                .start_routed("repair the Tauri desktop IPC boundary", NOW, specialist())
                .unwrap();
            let killed = deputies.resolve_orphans_with(NOW + 1, false, &mut |_, _| false);
            let (started, declined) =
                deputies.redispatch_after_verified_restart_routed(&killed, NOW + 2, roster);
            assert!(started.is_empty());
            assert_eq!(declined.len(), 1);
            assert!(declined[0].why.contains("routing refused"));
            assert!(deputies.running().is_empty());
        }

        let changed = vec![crate::roster::Persona {
            id: "engineering-other".into(),
            name: "Other Engineer".into(),
            department: "engineering".into(),
            description: "Expert Tauri desktop IPC engineer for native applications.".into(),
        }];
        let mut deputies = Deputies::new();
        deputies
            .start_routed("repair the Tauri desktop IPC boundary", NOW, specialist())
            .unwrap();
        let killed = deputies.resolve_orphans_with(NOW + 1, false, &mut |_, _| false);
        let (started, declined) =
            deputies.redispatch_after_verified_restart_routed(&killed, NOW + 2, Ok(&changed));
        assert!(started.is_empty());
        assert_eq!(declined.len(), 1);
        assert!(declined[0].why.contains("no longer the live roster match"));
    }

    #[test]
    fn routed_goal_retry_refusal_is_durable_and_does_not_repeat_every_tick() {
        let mut deputies = Deputies::new();
        let failed = deputies
            .start_routed("repair the Tauri desktop IPC boundary", NOW, specialist())
            .unwrap();
        deputies
            .finish(
                &failed.id,
                None,
                Some("the first command failed".into()),
                NOW + 1,
            )
            .unwrap();

        let (started, declined) =
            deputies.retry_toward_goal_routed(NOW + 2, Err("ROSTER.json is malformed"));
        assert!(started.is_empty());
        assert_eq!(declined.len(), 1);
        assert!(
            deputies
                .get(&failed.id)
                .unwrap()
                .specialist_routing_refusal
                .as_deref()
                .is_some_and(|why| why.contains("routing refused"))
        );

        let roster = specialist_roster();
        let (started_again, declined_again) =
            deputies.retry_toward_goal_routed(NOW + 3, Ok(&roster));
        assert!(started_again.is_empty());
        assert!(declined_again.is_empty());
    }

    #[test]
    fn a_routing_refusal_is_terminal_reportable_and_never_consumes_a_worker_slot() {
        let mut deputies = Deputies::new();
        let refusal = deputies
            .record_routing_refusal_in_workspace(
                "triage the inbox and clear the backlog",
                NOW,
                true,
                DeputyWorkspace::Eevee,
                "no specialist genuinely matches; generic fallback is forbidden",
            )
            .unwrap();
        assert_eq!(refusal.state, DeputyState::Failed);
        assert_eq!(refusal.finished_at_unix_ms, Some(NOW));
        assert!(refusal.worker.is_none());
        assert!(refusal.specialist.is_none());
        assert!(refusal.specialist_routing_refusal.is_some());
        assert!(refusal.needs_reporting());
        assert!(deputies.running().is_empty());
        assert!(deputies.retry_toward_goal(NOW + 1).is_empty());

        let round_trip: Deputy =
            serde_json::from_str(&serde_json::to_string(&refusal).unwrap()).unwrap();
        assert_eq!(round_trip, refusal);
    }

    #[test]
    fn repository_names_are_names_and_never_paths() {
        assert!(validate_repository_name("Meridian").is_ok());
        for unsafe_name in [
            "",
            ".",
            "..",
            "../Meridian",
            "/Users/example/Meridian",
            r"Developer\Meridian",
            "~Meridian",
            " Meridian",
        ] {
            assert!(
                validate_repository_name(unsafe_name).is_err(),
                "accepted unsafe repository selector {unsafe_name:?}"
            );
        }
    }

    #[test]
    fn repository_workspace_survives_update_restart_and_goal_retry_lineage() {
        let workspace = DeputyWorkspace::Repository {
            name: "Meridian".into(),
        };

        let mut after_update = Deputies::new();
        after_update
            .start_in_workspace("finish Meridian", NOW, workspace.clone())
            .unwrap();
        let killed = after_update.resolve_orphans_with(NOW + 1, true, &mut |_, _| false);
        let (retasked, declined) = after_update.redispatch_killed_by_update(&killed, NOW + 2);
        assert!(declined.is_empty());
        assert_eq!(
            after_update.get(&retasked[0].new_id).unwrap().workspace,
            workspace
        );

        let mut after_restart = Deputies::new();
        after_restart
            .start_in_workspace("finish Meridian", NOW, workspace.clone())
            .unwrap();
        let killed = after_restart.resolve_orphans_with(NOW + 1, false, &mut |_, _| false);
        let (retasked, declined) =
            after_restart.redispatch_after_verified_restart(&killed, NOW + 2);
        assert!(declined.is_empty());
        assert_eq!(
            after_restart.get(&retasked[0].new_id).unwrap().workspace,
            workspace
        );

        let mut after_failure = Deputies::new();
        let failed = after_failure
            .start_in_workspace("finish Meridian", NOW, workspace.clone())
            .unwrap();
        after_failure
            .finish(
                &failed.id,
                None,
                Some("the first route failed".into()),
                NOW + 1,
            )
            .unwrap();
        let retried = after_failure.retry_toward_goal(NOW + 2);
        assert_eq!(
            after_failure.get(&retried[0].new_id).unwrap().workspace,
            workspace
        );
    }

    #[test]
    fn only_her_own_reported_failures_come_back_for_a_second_look() {
        let mut deputies = Deputies::new();
        let now = 10_000_000u64;

        // His failure. Never re-run unasked — if he wants it again he is right
        // there and can say so.
        let his = deputies.start("deploy the site", now - 60_000).unwrap();
        deputies
            .finish(&his.id, None, Some("network".into()), now - 30_000)
            .unwrap();
        deputies.mark_reported(&his.id).unwrap();

        // Hers, told to him, recent. The one worth another look.
        let hers = deputies
            .start_unprompted("look at the test", now - 60_000)
            .unwrap();
        deputies
            .finish(&hers.id, None, Some("timeout".into()), now - 30_000)
            .unwrap();
        deputies.mark_reported(&hers.id).unwrap();

        let again = deputies.recently_failed(now);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].id, hers.id);
    }

    #[test]
    fn her_own_investigation_failing_does_not_start_another_investigation() {
        // The loop that ran on the night of 2026-08-05. `objective_from` writes
        // a self-started objective; when a job holding one fails,
        // `recently_failed` offered it back, `gather_observations` quoted the
        // whole objective as the detail, and the next objective was another
        // `objective_from` — forty-seven jobs, forty-three failures, seventeen
        // of them HTTP 402 seconds apart on an account the earlier ones had
        // drained.
        //
        // The chain is invisible in any single job: each one looks like a
        // reasonable response to a failure. It is only a cycle in aggregate,
        // which is why the check is on the objective's shape rather than on a
        // count of retries.
        let mut deputies = Deputies::new();
        let now = 10_000_000u64;

        let observation = crate::initiative::Observation {
            kind: crate::initiative::ObservationKind::JobFailed,
            detail: "A background job — plan his day — failed: timeout".into(),
            noticed_at_unix_ms: now as i64,
        };
        let recursive =
            crate::initiative::objective_from(std::slice::from_ref(&observation), now as i64);

        // Her own job about something real still gets its second look.
        let real = deputies
            .start_unprompted("plan his day", now - 60_000)
            .unwrap();
        deputies
            .finish(&real.id, None, Some("timeout".into()), now - 30_000)
            .unwrap();
        deputies.mark_reported(&real.id).unwrap();

        // The investigation of that failure does not.
        let investigation = deputies.start_unprompted(&recursive, now - 60_000).unwrap();
        deputies
            .finish(&investigation.id, None, Some("exit 1".into()), now - 30_000)
            .unwrap();
        deputies.mark_reported(&investigation.id).unwrap();

        let again = deputies.recently_failed(now);
        assert_eq!(
            again.len(),
            1,
            "only the job about something real is worth another look"
        );
        assert_eq!(again[0].id, real.id);
    }

    #[test]
    fn a_failure_he_has_not_heard_about_yet_is_not_picked_up() {
        // It is about to be spoken by the reporting tick. Investigating it in
        // the same minute would announce the failure and its diagnosis as two
        // unrelated interruptions.
        let mut deputies = Deputies::new();
        let now = 10_000_000u64;
        let job = deputies
            .start_unprompted("look at the test", now - 60_000)
            .unwrap();
        deputies
            .finish(&job.id, None, Some("timeout".into()), now - 30_000)
            .unwrap();
        assert!(deputies.recently_failed(now).is_empty());
    }

    #[test]
    fn yesterdays_failure_stops_proposing_itself() {
        let mut deputies = Deputies::new();
        let job = deputies
            .start_unprompted("look at the test", 1_000)
            .unwrap();
        deputies
            .finish(&job.id, None, Some("timeout".into()), 2_000)
            .unwrap();
        deputies.mark_reported(&job.id).unwrap();
        // A minute past the window, so this pins the boundary rather than
        // merely being far away from it.
        let now = 2_000 + RETRY_WINDOW_MS + 60_000;
        assert!(
            deputies.recently_failed(now).is_empty(),
            "a stale failure must not keep re-proposing itself forever"
        );
        // And just inside it, it is still worth another look.
        assert_eq!(
            deputies.recently_failed(2_000 + RETRY_WINDOW_MS - 1).len(),
            1
        );
    }

    #[test]
    fn a_job_that_succeeded_is_not_looked_at_again() {
        let mut deputies = Deputies::new();
        let now = 10_000_000u64;
        let job = deputies
            .start_unprompted("look at the test", now - 60_000)
            .unwrap();
        deputies
            .finish(&job.id, Some("it passes now".into()), None, now - 30_000)
            .unwrap();
        deputies.mark_reported(&job.id).unwrap();
        assert!(deputies.recently_failed(now).is_empty());
    }

    #[test]
    fn the_task_scoped_capability_is_told_not_to_create_a_delegation_tree() {
        // Flattened, because the rules are a wrapped raw string and every
        // sentence in them crosses a line break.
        let framed = flattened(&frame_objective(
            "go through every crate and tell me what is stale",
        ));
        assert!(framed.contains("Do not create a department, permanent worker identity"));
        assert!(framed.contains("one integrated result"));
        assert_eq!(DEPUTY_MAX_SUBAGENT_DEPTH, 0);
    }

    // ── The overnight ledger ──────────────────────────────────────────────

    /// One finished job, at a given time, in a given state.
    fn settled(deputies: &mut Deputies, objective: &str, at: u64, worked: bool) -> String {
        let job = deputies.start(objective, at - 1).expect("slot free");
        let id = job.id.clone();
        let (outcome, error) = if worked {
            (Some("did the thing".to_string()), None)
        } else {
            (None, Some("the API returned 402".to_string()))
        };
        deputies.finish(&id, outcome, error, at).expect("finishes");
        id
    }

    #[test]
    fn the_morning_ledger_carries_both_what_worked_and_what_did_not() {
        // "If it is half done, say which half." A brief that lists the wins and
        // quietly drops the failures is the specific dishonesty that has
        // already cost him trust in her.
        let mut deputies = Deputies::new();
        settled(&mut deputies, "publish the approved draft", NOW, true);
        settled(&mut deputies, "check the Meridian suite", NOW + 10, false);

        let ledger = deputies.finished_since(NOW - 1);
        assert_eq!(ledger.len(), 2);
        assert!(ledger.iter().any(|job| job.state == DeputyState::Finished));
        assert!(ledger.iter().any(|job| job.state == DeputyState::Failed));
        // And a failure carries its reason, never a bare "it failed".
        let failure = ledger
            .iter()
            .find(|job| job.state == DeputyState::Failed)
            .expect("the failure is in the ledger");
        assert_eq!(failure.error.as_deref(), Some("the API returned 402"));
    }

    #[test]
    fn the_ledger_reads_forwards() {
        // The night as it happened. A brief that walks backwards makes him
        // reassemble the order himself.
        let mut deputies = Deputies::new();
        settled(&mut deputies, "second", NOW + 100, true);
        settled(&mut deputies, "first", NOW + 10, true);

        let ledger = deputies.finished_since(NOW);
        assert_eq!(ledger[0].objective, "first");
        assert_eq!(ledger[1].objective, "second");
    }

    #[test]
    fn work_older_than_the_window_is_not_this_morning_s_news() {
        let mut deputies = Deputies::new();
        settled(&mut deputies, "yesterday's job", NOW, true);
        assert!(deputies.finished_since(NOW + 1).is_empty());
    }

    #[test]
    fn a_job_still_running_is_not_in_the_ledger() {
        // It belongs in the sentence about what she is doing now, not the one
        // about what she did.
        let mut deputies = Deputies::new();
        deputies.start("still going", NOW).expect("slot free");
        assert!(deputies.finished_since(NOW - 1).is_empty());
    }

    #[test]
    fn a_job_he_cancelled_is_not_read_back_to_him() {
        // He stopped it himself. Narrating his own decision at him is noise.
        let mut deputies = Deputies::new();
        let job = deputies.start("never mind", NOW).expect("slot free");
        deputies.cancel(&job.id, NOW + 5).expect("cancels");
        assert!(deputies.finished_since(NOW - 1).is_empty());
    }

    #[test]
    fn a_restart_is_never_a_failure_worth_investigating() {
        // deputy-72, -73 and -74, one afternoon, all started to investigate the
        // same sentence: "The job was still running when Eevee restarted, so it
        // did not finish." Nothing was wrong with the job. `killed_by_update`
        // did not cover it because the restart was not an update.
        let mut deputies = Deputies::new();
        let job = deputies
            .start_unprompted("check the Meridian suite", NOW)
            .expect("slot free");
        let orphans = deputies.resolve_orphans_with(NOW + 1_000, false, &mut |_, _| false);
        assert_eq!(orphans.len(), 1);
        assert!(orphans[0].killed_by_restart);

        // Reported, unprompted, failed, inside the retry window — every other
        // condition for a retry is met, and it still must not be offered.
        deputies.mark_reported(&job.id).expect("marks");
        assert!(
            deputies.recently_failed(NOW + 2_000).is_empty(),
            "a restart-killed job was offered back to the initiative loop"
        );
    }

    #[test]
    fn a_storm_already_on_disk_stops_on_the_build_that_fixes_it() {
        // Jobs persisted before `killed_by_restart` existed load with it false.
        // Without the error-text check they would keep storming for the rest of
        // their six-hour window on the very build that fixes this.
        let mut deputies = Deputies::new();
        let job = deputies
            .start_unprompted("publish preflight", NOW)
            .expect("slot free");
        let id = job.id.clone();
        deputies
            .finish(
                &id,
                None,
                Some(
                    "The job was still running when Eevee restarted, so it did not finish.".into(),
                ),
                NOW + 1_000,
            )
            .expect("finishes");
        deputies.mark_reported(&id).expect("marks");
        assert!(deputies.recently_failed(NOW + 2_000).is_empty());
    }

    #[test]
    fn a_failed_objective_is_taken_up_again_knowing_what_it_hit() {
        // The owner's whole complaint about the difference between her and a
        // coding harness: "you constantly keep working at it until you achieve
        // your goal. You try different routes [...] Eevee doesn't."
        let mut deputies = Deputies::new();
        let job = deputies
            .start("get the Shopify webhooks resolving", NOW)
            .unwrap();
        deputies.attach_worker(&job.id, 4242, NOW).unwrap();
        deputies.set_report_channel(&job.id, "text").unwrap();
        deputies
            .set_owner_request(&job.id, "Get the Shopify webhooks resolving.")
            .unwrap();
        deputies
            .finish(
                &job.id,
                None,
                Some("application_url is the CLI placeholder and no host exists".into()),
                NOW + 1_000,
            )
            .unwrap();

        let again = deputies.retry_toward_goal(NOW + 2_000);

        assert_eq!(again.len(), 1);
        let fresh = deputies.get(&again[0].new_id).unwrap();
        assert_eq!(fresh.goal_attempts, 1);
        // The goal survives, and so does what the last attempt learned.
        assert!(
            fresh
                .objective
                .contains("get the Shopify webhooks resolving")
        );
        assert!(
            fresh
                .objective
                .contains("application_url is the CLI placeholder")
        );
        assert!(fresh.objective.contains("Do not take that route again"));
        assert_eq!(fresh.retry_of.as_deref(), Some(job.id.as_str()));
        assert_eq!(fresh.ledger.report_channel.as_deref(), Some("text"));
        assert_eq!(
            fresh.ledger.owner_request.as_deref(),
            Some("Get the Shopify webhooks resolving.")
        );
    }

    #[test]
    fn one_objective_is_only_taken_up_again_three_times() {
        // Bounded, because by the fourth the evidence is that the obstacle is
        // real and he should hear about it rather than watch her circle it.
        let mut deputies = Deputies::new();
        let mut current = deputies
            .start("drive Meridian to submitted", NOW)
            .unwrap()
            .id;
        let mut rounds = 0;
        for step in 0..6 {
            deputies
                .finish(
                    &current,
                    None,
                    Some("blocked on a real thing".into()),
                    NOW + step,
                )
                .unwrap();
            let again = deputies.retry_toward_goal(NOW + 1_000 + step);
            if again.is_empty() {
                break;
            }
            rounds += 1;
            current = again[0].new_id.clone();
        }
        assert_eq!(rounds, MAX_GOAL_ATTEMPTS as usize);
    }

    #[test]
    fn a_restart_is_not_a_failed_route() {
        // A machine going down is not evidence the approach was wrong, and
        // those jobs have their own path. Counting them here would spend the
        // attempt budget on nothing.
        let mut deputies = Deputies::new();
        let job = deputies.start_unprompted("check the build", NOW).unwrap();
        deputies.attach_worker(&job.id, 10_112, NOW).unwrap();
        deputies.reap_dead_workers_with(NOW + 60_000, &mut |_, _| false);

        assert!(deputies.retry_toward_goal(NOW + 61_000).is_empty());
    }

    #[test]
    fn a_blank_failure_is_not_worth_going_around() {
        // There is nothing to route around, and until the worker adapter was
        // fixed most failures were exactly this.
        let mut deputies = Deputies::new();
        let job = deputies.start("do the thing", NOW).unwrap();
        deputies
            .finish(&job.id, None, Some("   ".into()), NOW + 1)
            .unwrap();
        assert!(deputies.retry_toward_goal(NOW + 2).is_empty());
    }

    #[test]
    fn a_model_client_mismatch_is_environment_not_another_attempt() {
        // On 2026-08-10 an outdated Codex CLI rejected gpt-5.6-terra before
        // Suki started work.  Three generic goal retries merely repeated the
        // same client error.  The model/backend is the obstacle, so this
        // record must settle and leave the retry budget untouched.
        let mut deputies = Deputies::new();
        let job = deputies
            .start_unprompted("work through the standing goals", NOW)
            .unwrap();
        deputies
            .finish(
                &job.id,
                None,
                Some(
                    "Model metadata for `gpt-5.6-terra` not found; {\"type\":\"error\",\"status\":400,\"error\":{\"message\":\"The 'gpt-5.6-terra' model requires a newer version of Codex.\"}}"
                        .into(),
                ),
                NOW + 1,
            )
            .unwrap();

        assert_eq!(
            deputies.get(&job.id).unwrap().failure_kind(),
            FailureKind::Environment
        );
        assert!(
            deputies.retry_toward_goal(NOW + 2).is_empty(),
            "a provider/client mismatch must not spend three agents on the same request"
        );
    }

    #[test]
    fn a_job_already_taken_up_again_is_not_taken_up_twice() {
        let mut deputies = Deputies::new();
        let job = deputies.start("get it done", NOW).unwrap();
        deputies
            .finish(&job.id, None, Some("hit a wall".into()), NOW + 1)
            .unwrap();

        assert_eq!(deputies.retry_toward_goal(NOW + 2).len(), 1);
        // The same failed record must not spawn a second attempt on the next
        // tick — that is the storm this whole feature has to avoid.
        assert!(deputies.retry_toward_goal(NOW + 3).is_empty());
    }

    #[test]
    fn a_legacy_restart_kill_without_the_flag_is_still_not_a_failed_route() {
        // `killed_by_restart` is #[serde(default)], so every record written
        // before the field existed loads as false. The moment the goal loop
        // shipped it took the entire historical backlog of restart-killed jobs
        // to be routes worth going around — six started inside two minutes,
        // each carrying "The job was still running when Eevee restarted"
        // forward as the obstacle to avoid. That is not an obstacle.
        let mut deputies = Deputies::new();
        let job = deputies.start("plan the day", NOW).unwrap();
        deputies
            .finish(
                &job.id,
                None,
                Some(
                    "The job was still running when Eevee restarted, so it did not finish.".into(),
                ),
                NOW + 1,
            )
            .unwrap();
        // The flag is false, exactly as an old record loads.
        assert!(!deputies.get(&job.id).unwrap().killed_by_restart);

        assert!(deputies.retry_toward_goal(NOW + 2).is_empty());
    }

    #[test]
    fn later_attempts_carry_the_goal_forward_without_nesting_the_last_failure() {
        // Attempt three is framed from attempt two, so appending blindly would
        // nest the carried failure inside the carried failure and turn the
        // objective into an investigation of an investigation — the exact
        // shape of the storm the initiative loop already paid for.
        let mut deputies = Deputies::new();
        let first = deputies.start("get the webhooks resolving", NOW).unwrap();
        deputies
            .finish(&first.id, None, Some("no public host".into()), NOW + 1)
            .unwrap();

        let second = deputies.retry_toward_goal(NOW + 2);
        assert_eq!(second.len(), 1);
        assert!(second[0].objective.contains("ATTEMPT 2"));

        deputies
            .finish(
                &second[0].new_id,
                None,
                Some("tunnel was rate limited".into()),
                NOW + 3,
            )
            .unwrap();
        let third = deputies.retry_toward_goal(NOW + 4);
        assert_eq!(third.len(), 1);

        let objective = &third[0].objective;
        // The goal survives, the newest obstacle rides with it, and the
        // previous attempt's framing does not.
        assert!(objective.contains("get the webhooks resolving"));
        assert!(objective.contains("tunnel was rate limited"));
        assert!(!objective.contains("no public host"), "{objective}");
        assert_eq!(objective.matches("ATTEMPT ").count(), 1, "{objective}");
    }

    #[test]
    fn yesterdays_failure_is_not_todays_backlog() {
        // The ledger persists, so with no clock on it this loop's first tick
        // considered every failure ever recorded. deputy-53 failed at 02:10 and
        // was taken up again at 20:48, against a machine rebuilt twice since.
        let mut deputies = Deputies::new();
        let job = deputies.start("get the webhooks resolving", NOW).unwrap();
        deputies
            .finish(&job.id, None, Some("no public host".into()), NOW + 1)
            .unwrap();

        // Inside the window it is still worth another route.
        assert_eq!(
            deputies
                .retry_toward_goal(NOW + RETRY_WINDOW_MS - 1_000)
                .len(),
            1
        );

        let stale = deputies.start("publish the slot", NOW).unwrap();
        deputies
            .finish(
                &stale.id,
                None,
                Some("the manifest was missing".into()),
                NOW,
            )
            .unwrap();
        assert!(
            deputies
                .retry_toward_goal(NOW + RETRY_WINDOW_MS + 1)
                .is_empty()
        );
    }

    #[test]
    fn one_goal_is_taken_up_again_per_tick_and_not_four() {
        // Every eligible candidate used to start in a single pass: deputy-97
        // through deputy-100 at 20:47:59, four workers in one second. The
        // ceiling held and nothing ran away — it was still four agents where
        // one was wanted, and three of them were the same objective.
        let mut deputies = Deputies::new();
        for goal in ["first goal", "second goal", "third goal"] {
            let job = deputies.start(goal, NOW).unwrap();
            deputies
                .finish(&job.id, None, Some("hit a wall".into()), NOW + 1)
                .unwrap();
        }

        assert_eq!(deputies.retry_toward_goal(NOW + 2).len(), 1);
        // The rest are not lost — the next tick, a minute later, takes the next
        // one, by which time the first attempt has had a chance to change what
        // the second one would read.
        assert_eq!(deputies.retry_toward_goal(NOW + 60_002).len(), 1);
    }

    #[test]
    fn her_own_retries_yield_the_slots_that_are_his() {
        // `MAX_CONCURRENT_DEPUTIES` is a ceiling on the machine;
        // `SLOTS_RESERVED_FOR_HIM` is the promise that he never hears "I'm
        // already running three things" because she filled the runtime with her
        // own ideas. Only `may_start` enforced it, and this path does not go
        // through `may_start` — so on 2026-08-05 it took the runtime to five of
        // five, every slot unprompted.
        let mut deputies = Deputies::new();
        let hers = deputies.start_unprompted("check the build", NOW).unwrap();
        deputies
            .finish(
                &hers.id,
                None,
                Some("the fixture was stale".into()),
                NOW + 1,
            )
            .unwrap();
        // One free slot remains — inside the reservation.
        let held: Vec<String> = (0..MAX_CONCURRENT_DEPUTIES - 1)
            .map(|which| {
                deputies
                    .start(&format!("something he asked for {which}"), NOW)
                    .unwrap()
                    .id
            })
            .collect();
        assert_eq!(deputies.running().len(), MAX_CONCURRENT_DEPUTIES - 1);

        assert!(deputies.retry_toward_goal(NOW + 2).is_empty());

        // His own failed job is not gated by the reservation: it is the work
        // the reservation exists to protect. Still one slot free, so hers is
        // still refused and his still goes.
        let his = held[0].clone();
        deputies
            .finish(&his, None, Some("the token had expired".into()), NOW + 2)
            .unwrap();
        deputies
            .start("and another thing he asked for", NOW)
            .unwrap();
        assert_eq!(deputies.running().len(), MAX_CONCURRENT_DEPUTIES - 1);

        let again = deputies.retry_toward_goal(NOW + 3);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].previous_id, his);
    }

    #[test]
    fn a_failure_is_classified_by_what_ended_it_not_by_its_wording() {
        // The harness-engineering pattern the owner sent: map failures to the
        // component that failed, because each class needs a different fix. The
        // retry decision is a property of the CLASS, not of the sentence — and
        // this loop's first tick proved why, by string-matching its way into
        // retrying the whole restart backlog.
        let mut deputies = Deputies::new();

        let work = deputies.start("get the webhooks resolving", NOW).unwrap();
        deputies
            .finish(
                &work.id,
                None,
                Some("no public host exists".into()),
                NOW + 1,
            )
            .unwrap();
        assert_eq!(
            deputies.get(&work.id).unwrap().failure_kind(),
            FailureKind::Work
        );

        let blank = deputies.start("do the thing", NOW).unwrap();
        deputies
            .finish(&blank.id, None, Some("   ".into()), NOW + 1)
            .unwrap();
        assert_eq!(
            deputies.get(&blank.id).unwrap().failure_kind(),
            FailureKind::Unexplained
        );

        // A legacy record: the flag is false because the field did not exist
        // when it was written, and only the text betrays what ended it.
        let legacy = deputies.start("plan the day", NOW).unwrap();
        deputies
            .finish(
                &legacy.id,
                None,
                Some(
                    "The job was still running when Eevee restarted, so it did not finish.".into(),
                ),
                NOW + 1,
            )
            .unwrap();
        let record = deputies.get(&legacy.id).unwrap();
        assert!(!record.killed_by_restart, "the flag is absent, as on disk");
        assert_eq!(record.failure_kind(), FailureKind::Environment);

        let handoff = deputies
            .start("apply the prepared worker branch", NOW)
            .unwrap();
        deputies
            .finish(
                &handoff.id,
                None,
                Some(
                    "isolated_worktree_reconciliation_required: the worker left changes on an isolated branch"
                        .into(),
                ),
                NOW + 1,
            )
            .unwrap();
        assert_eq!(
            deputies.get(&handoff.id).unwrap().failure_kind(),
            FailureKind::Environment,
            "a preserved handoff needs reconciliation, not another duplicate worker"
        );

        let unavailable_route = deputies
            .start_unprompted_in_workspace(
                "advance the configured project route",
                NOW,
                DeputyWorkspace::Repository {
                    name: "MissingProject".into(),
                },
            )
            .unwrap();
        deputies
            .finish(
                &unavailable_route.id,
                None,
                Some(
                    "agent_workspace_not_found: No discovered repository has the exact directory name `MissingProject`."
                        .into(),
                ),
                NOW + 1,
            )
            .unwrap();
        assert_eq!(
            deputies.get(&unavailable_route.id).unwrap().failure_kind(),
            FailureKind::Environment,
            "an unavailable semantic route waits for its configured cadence"
        );

        // Only the Work failure is taken up again.
        let again = deputies.retry_toward_goal(NOW + 2);
        assert_eq!(again.len(), 1);
        assert!(again[0].objective.contains("get the webhooks resolving"));
    }

    #[test]
    fn a_reaped_worker_is_environment_not_work() {
        // A process that vanished left no obstacle to route around, and the
        // flag says so without anyone reading its error sentence.
        let mut deputies = Deputies::new();
        let job = deputies.start_unprompted("check the build", NOW).unwrap();
        deputies.attach_worker(&job.id, 10_112, NOW).unwrap();
        deputies.reap_dead_workers_with(NOW + COMPLETION_GRACE_MS + 1_000, &mut |_, _| false);
        assert_eq!(
            deputies.get(&job.id).unwrap().failure_kind(),
            FailureKind::Environment
        );
    }

    #[test]
    fn a_worker_that_just_finished_is_not_condemned_for_exiting() {
        // The reaper cannot tell a crash from a clean exit -- both leave no
        // pid -- and it raced the ordinary completion path and lost, on every
        // job. `spawn_deputy_worker` awaits the agent and THEN records the
        // outcome, so between the child exiting and `finish` landing the pid
        // is gone while the record still says Running.
        //
        // Fifteen jobs died that way in one evening. deputy-109 wrote
        // {"status":"completed",...} and `done finished` at 00:27:58 and was
        // condemned at 00:28:49 -- fifty-one seconds after succeeding. The
        // owner was told his deputies "died silently before reporting"; they
        // had reported, into a record already marked failed.
        let mut deputies = Deputies::new();
        let job = deputies.start_unprompted("check the build", NOW).unwrap();
        deputies.attach_worker(&job.id, 10_112, NOW).unwrap();

        // Gone one second later, which is what a successful exit looks like.
        assert!(
            deputies
                .reap_dead_workers_with(NOW + 1_000, &mut |_, _| false)
                .is_empty(),
            "a worker that has only just exited is finishing, not dead"
        );
        assert!(deputies.get(&job.id).unwrap().is_running());

        // And the ordinary path still gets to land its answer inside the window.
        deputies
            .finish(&job.id, Some("found the cause".into()), None, NOW + 2_000)
            .unwrap();
        let settled = deputies.get(&job.id).unwrap();
        assert_eq!(settled.state, DeputyState::Finished);
        assert_eq!(settled.outcome.as_deref(), Some("found the cause"));

        // A job that really is gone still returns its slot, one cycle later.
        let other = deputies.start_unprompted("something else", NOW).unwrap();
        deputies.attach_worker(&other.id, 10_113, NOW).unwrap();
        assert_eq!(
            deputies
                .reap_dead_workers_with(NOW + COMPLETION_GRACE_MS + 1, &mut |_, _| false)
                .len(),
            1
        );
    }

    #[test]
    fn durable_repairs_are_exclusive_to_the_repair_coordinator() {
        let objective = "Self-repair: the tool `eevee.machine.inspect_ui` just failed\
 while the owner was using Eevee live.\nDurable repair record: `repair-exclusive-1`";
        let mut deputies = Deputies::new();
        let repair = deputies.start_unprompted(objective, NOW).unwrap();
        assert!(repair.is_durable_repair());
        deputies
            .finish(
                &repair.id,
                None,
                Some("compiler rejected the patch".into()),
                NOW + 1,
            )
            .unwrap();
        assert!(
            deputies.retry_toward_goal(NOW + 2).is_empty(),
            "generic goal retry must not create an unbound repair deputy"
        );

        let mut killed_by_update = deputies.get(&repair.id).unwrap().clone();
        killed_by_update.killed_by_update = true;
        killed_by_update.killed_by_restart = true;
        let (started, declined) =
            deputies.redispatch_killed_by_update(std::slice::from_ref(&killed_by_update), NOW + 3);
        assert!(started.is_empty());
        assert_eq!(declined.len(), 1);
        assert!(declined[0].why.contains("repair coordinator"));

        killed_by_update.killed_by_update = false;
        let (started, declined) = deputies
            .redispatch_after_verified_restart(std::slice::from_ref(&killed_by_update), NOW + 4);
        assert!(started.is_empty());
        assert_eq!(declined.len(), 1);
        assert!(declined[0].why.contains("repair coordinator"));
    }
}
