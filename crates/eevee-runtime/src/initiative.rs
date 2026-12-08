//! Deciding, unprompted, that something is worth doing — and doing it.
//!
//! # What was missing
//!
//! Eevee could already notice things. `work_watch` sees his tests break,
//! `presence` sees him come back, `reminders` fire, `self_care` counts the hours
//! he has been at it. Every one of those ends the same way: she **says
//! something**.
//!
//! That is a very good notification system and it is not what he asked for:
//!
//! > "It can handle background tasks, it can debug in real time, it can handle
//! > things while I sleep... Build the pipeline now, yes I mean FULLY
//! > autonomous. Keep working throughout the night, keep finding things to do."
//!
//! The deputy could do the work — a real agent with a terminal, the web and its
//! own subagents — but nothing ever dispatched one except him asking. So the
//! capability and the observation existed on either side of a gap with no bridge
//! across it. This is the bridge: what she notices becomes what she does.
//!
//! # The shape
//!
//! Two decisions, deliberately separated, because they fail differently.
//!
//! 1. **May she start anything at all?** [`may_start`] — pure, cheap, and the
//!    only thing standing between "autonomous" and "a machine that spawns
//!    agents in a loop". No model, no I/O, fully tested.
//! 2. **What should it be?** A model reads the situation and proposes an
//!    objective. Judgement, and therefore fallible — which is exactly why it
//!    runs *after* the gate rather than being trusted to respect it.
//!
//! A model that decided both would eventually decide, plausibly and at length,
//! that this was a good moment for its ninth job of the hour.
//!
//! # Why it runs while he is asleep
//!
//! Quiet hours are a rule about her VOICE, not about her hands. Silencing the
//! work as well would delete the headline feature — "it can handle things while
//! I sleep" — to solve a problem that is already solved somewhere else. So
//! initiative runs through the night and the report waits for morning, which is
//! the arrangement he actually described.
//!
//! # Why there is no longer a rate limit
//!
//! There was one, and this section argued for it: one job at a time, forty-five
//! minutes apart, twelve a day, on the grounds that every unprompted job is a
//! claim on his attention and three at once is "one useful thing and two he
//! skims".
//!
//! The argument is sound and it is no longer ours to make. Asked directly how
//! much of the governor he wanted taken off, the owner's answer was all of it:
//! she decides what is worth noticing and when to speak, full stop. A cooldown
//! measured in a constant cannot see whether this particular thing is worth his
//! attention, which is precisely the judgment being delegated — so the reasoning
//! above moved into [`UNPROMPTED_RULES`], where she reads it and applies it to
//! the case in front of her.
//!
//! What remains in [`may_start`] is only what protects HIM: the deputy slots
//! reserved for his own requests. The mid-sentence gate came out too — see
//! `may_start` — because it made her autonomy conditional on his absence.

use serde::{Deserialize, Serialize};

// A separate `INITIATIVE_MAX_SECONDS` stood here at 7,200 — the same value a
// dispatched deputy already gets from `deputy::DEPUTY_MAX_SECONDS`, and nothing
// ever read it. A constant that names a control which does not exist is worse
// than no constant: the next person to tune the deputy timeout would change one
// number, see this one still saying 7,200, and conclude that self-started work
// was capped separately. It is not. Both use the deputy's cap, deliberately —
// the whole point of unprompted work is that it spans him being away.

// `MIN_GAP_MS` (45 minutes between jobs), `MAX_PER_DAY` (12) and the
// `DAY_MS` window they were measured over stood here, and the one-job-at-a-time
// rule below them. Every one was a judgment about how much self-directed work
// the owner would tolerate, made in advance, in a constant.
//
// He answered that question himself: it is fully her call. Not "her call within
// twelve a day" — the whole point of asking an assistant to use judgment is
// that the judgment is the thing being asked for, and a rate limit is a
// statement that it is not trusted. The rules she is actually handed live in
// `UNPROMPTED_RULES`, which is where a judgment belongs: something she reads and
// applies to the specific case, rather than a number that cannot see the case.
//
// What did NOT come out, and why they are different in kind:
//
// * `SLOTS_RESERVED_FOR_HIM` protects HIS requests from being starved by hers.
//   Removing it would make her worse for him, not freer.
//
// `HeIsTalking` was on this list on the same reasoning — a latency guarantee
// rather than a leash — and it has since gone. The argument held for local
// compute and a deputy is not that; what it actually cost was every moment
// worth acting on that happened while he was in the room. See `may_start`.

/// A rolling day. Retained because the log still reports her recent activity
/// over one, which is useful to read even when nothing is limited by it.
pub const DAY_MS: i64 = 24 * 60 * 60_000;

/// How many deputy slots stay reserved for work he actually asks for.
///
/// He must never hear "I'm already running three things" because she filled the
/// runtime with her own ideas. Her work yields to his, always.
pub const SLOTS_RESERVED_FOR_HIM: usize = 2;

/// How long may pass with no pass over his standing goals before one is due.
///
/// # Why an interval at all
///
/// A reactive observation is spent the moment it is acted on — the tests are
/// either fixed or they are not. Standing work has no such edge: `goals.md` is
/// just as true at 2pm as it was at 11am, so a sweep driven by "is it true"
/// would start a job on every single tick and do nothing else ever again.
///
/// This is a floor on frequency, not a promise of one. The sweep still has to
/// get past [`may_start`]'s capacity reservation, and the job it starts still
/// has to decide for itself that something is genuinely undone.
///
/// # Why sixty minutes.
///
/// Three hours was the first number, taken from the fastest standing beat he
/// names ("one new video EVERY 3 HOURS"). That was the wrong thing to measure:
/// the sweep does not publish the video, it works the list — and at one item
/// every three hours a list with RankForge, Meridian, the inbox and her own
/// improvements on it takes most of a day to come round once. Meridian, which
/// his file says to "drive to done", would get looked at twice between his
/// morning and his evening.
///
/// An hour, so a real backlog actually moves. The cost of being wrong is
/// bounded and small: a sweep that finds everything done is expected to say so
/// in one sentence and stop, and `may_start`'s reservation still keeps his own
/// deputy slots free.
pub const STANDING_SWEEP_INTERVAL_MS: i64 = 60 * 60_000;

/// Whether his standing goals are due a pass.
///
/// `None` means she has never made one, which is due immediately — the first
/// run after an install is precisely when the backlog is largest.
pub fn standing_sweep_due(now_unix_ms: i64, last_sweep_unix_ms: Option<i64>) -> bool {
    match last_sweep_unix_ms {
        None => true,
        // Saturating rather than wrapping, and `>=` rather than `>`, so a clock
        // that steps backwards over a sleep produces "not due" instead of a
        // negative age that compares as due on every tick until it catches up.
        Some(last) => now_unix_ms.saturating_sub(last) >= STANDING_SWEEP_INTERVAL_MS,
    }
}

/// What she noticed, and therefore might act on.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub kind: ObservationKind,
    /// What it actually was, in enough detail to write an objective from.
    pub detail: String,
    pub noticed_at_unix_ms: i64,
}

/// The kinds of thing worth starting from.
///
/// # Why this is no longer closed
///
/// It was, and the reason given was a good one: "anything she thinks of" is how
/// a self-directed agent ends up researching its own architecture at three in
/// the morning, and every named variant traces to something on his machine that
/// actually changed.
///
/// But five variants is not a safety property, it is the size of her world.
/// This enum was, quite literally, the complete list of things Eevee was capable
/// of noticing — and the owner's instruction is that deciding what is worth
/// noticing is her call. A thing she spots that is not one of five shapes was
/// not refused after consideration; it could not be represented.
///
/// [`Noticed`](Self::Noticed) is the open door. The named variants stay because
/// they are worth naming — they are the ones the watchers raise mechanically,
/// they read well in an objective, and they cost nothing.
///
/// The three-in-the-morning failure is still guarded against, just not here. It
/// is guarded by [`UNPROMPTED_RULES`], which is handed to the job itself and is
/// the right place for a judgment: a rule she reads and applies is worth more
/// than a shape she cannot express.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationKind {
    /// His tests were passing and now are not.
    TestsBroke,
    /// Work has been sitting uncommitted or unpushed long enough to be at risk.
    WorkAtRisk,
    /// He asked something she could not answer at the time.
    QuestionLeftOpen,
    /// A job she ran failed for a reason that looks fixable.
    JobFailed,
    /// He said he wanted something and nothing has happened since.
    StatedWant,
    /// His standing goals are due a pass and nobody has made one.
    ///
    /// # The gap this closes
    ///
    /// Every other variant here is a REACTION. Tests broke, a job failed, she
    /// refused something, a watcher fired — each one needs the world to change
    /// before she is capable of noticing anything at all. So on a quiet machine
    /// [`may_start`] returned `NothingToActOn` on essentially every tick, and
    /// the log said so twenty times a day.
    ///
    /// Meanwhile `goals.md` in his vault carried, in plain English, dated
    /// standing orders — publish the approved draft, one video every three
    /// hours, put her agents on Meridian for the Shopify submission. None of it
    /// ran. Not refused, not deferred, not failed: it could not be represented.
    /// There was no path from a sentence in that file to an `Observation`, and
    /// an observation is the only currency this gate accepts.
    ///
    /// The owner's complaint — "she needs to handle all of this without me
    /// asking, it's literally embedded within her code" — was therefore exactly
    /// right and slightly misplaced. It was embedded in her *vault*, which
    /// nothing in this loop read.
    ///
    /// This variant is the read. It fires on a cadence rather than on a change,
    /// because standing work is not an event — the whole point of it is that it
    /// is true whether or not anything just happened.
    StandingGoal,
    /// Something she noticed that none of the above describes.
    ///
    /// The `detail` on the observation carries what it actually was, which is
    /// the same field the named variants use — so an objective written from one
    /// of these reads exactly like an objective written from any other.
    Noticed,
    /// He pressed approve on today's plan.
    ///
    /// First-class rather than a `Noticed`, because it is the one observation
    /// that is an OWNER'S ACT: the Today board's approve button stamps the
    /// plan file, and the stamp is his yes on exactly the items the plan
    /// tagged as hers. The `detail` carries the plan path and those items.
    PlanApproved,
}

impl ObservationKind {
    /// Whether this is worth waking work for on its own.
    ///
    /// `WorkAtRisk` is deliberately not: uncommitted files are his normal
    /// working state, and starting a job about them would be a machine
    /// mistaking a habit for a problem. It is context for an objective, never
    /// the reason for one.
    pub const fn justifies_a_job(self) -> bool {
        !matches!(self, Self::WorkAtRisk)
    }

    /// How it reads in an objective.
    pub const fn describe(self) -> &'static str {
        match self {
            Self::TestsBroke => "tests broke",
            Self::WorkAtRisk => "work at risk",
            Self::QuestionLeftOpen => "question left open",
            Self::JobFailed => "a job failed",
            Self::StatedWant => "he said he wanted",
            Self::StandingGoal => "his standing goals are due a pass",
            Self::Noticed => "she noticed",
            Self::PlanApproved => "he approved today's plan",
        }
    }
}

/// Everything the gate needs to know, gathered by the caller.
///
/// A plain struct rather than a handle to the world, so the decision can be
/// tested at every boundary without a runtime, a database or a clock.
#[derive(Clone, Debug, Default)]
pub struct Situation {
    pub now_unix_ms: i64,
    /// True while he is actually talking to her. Starting a background job
    /// mid-sentence steals the CPU from the thing he is waiting on.
    pub in_conversation: bool,
    /// Deputies running right now, his and hers together.
    pub deputies_running: usize,
    /// Deputy slots in total, from `deputy::MAX_CONCURRENT_DEPUTIES`.
    pub deputy_capacity: usize,
    /// Self-started jobs currently running.
    pub self_started_running: usize,
    /// When the last self-started job began. `None` means she never has.
    pub last_initiative_unix_ms: Option<i64>,
    /// When each self-started job of the last day began.
    pub recent_initiative_times: Vec<i64>,
    /// What she has noticed and not yet acted on.
    pub observations: Vec<Observation>,
}

/// Why she is not starting anything this time.
///
/// Named rather than boolean because these end up in a log he may one day read
/// to answer "why didn't she do anything all night", and "false" is not an
/// answer to that question.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitReason {
    /// Nothing has happened that is worth acting on. The common case, and not a
    /// failure — most minutes of most days contain no work.
    NothingToActOn,
    /// She is already running something she started herself.
    AlreadyWorking,
    /// He is mid-conversation.
    HeIsTalking,
    /// Too soon after the last one.
    TooSoon,
    /// Enough for one day.
    EnoughForToday,
    /// The deputy slots left are the ones reserved for what he asks for.
    KeepingRoomForHim,
}

impl WaitReason {
    /// A sentence for the log.
    pub const fn describe(self) -> &'static str {
        match self {
            Self::NothingToActOn => "nothing worth acting on",
            Self::AlreadyWorking => "already running something of her own",
            Self::HeIsTalking => "he is mid-conversation",
            Self::TooSoon => "too soon after the last one",
            Self::EnoughForToday => "enough self-started work for one day",
            Self::KeepingRoomForHim => "keeping the free agent slots for him",
        }
    }
}

/// Whether she may start something of her own right now.
///
/// Returns the observations worth acting on when she may. The order of the
/// checks is the order in which they are cheap and in which they are true —
/// "nothing happened" is both the cheapest and by far the most common, so it
/// goes first and the rest are never evaluated on a quiet minute.
pub fn may_start(situation: &Situation) -> Result<Vec<Observation>, WaitReason> {
    let actionable: Vec<Observation> = situation
        .observations
        .iter()
        .filter(|observation| observation.kind.justifies_a_job())
        .cloned()
        .collect();
    if actionable.is_empty() {
        return Err(WaitReason::NothingToActOn);
    }
    // `HeIsTalking` stood here, and it was the last thing making her autonomy
    // conditional on his absence.
    //
    // The argument for it was a latency guarantee: a background job must not
    // steal the machine from the sentence he is waiting on. That reasoning was
    // sound when a deputy meant local compute. It is not what a deputy is — it
    // is a separate process making API calls, and the thing he waits on is a
    // model round trip that a second process does not slow down.
    //
    // What the gate actually did was make her self-started work happen only
    // when he was not there, which is the precise inverse of what he asked
    // for: "she's supposed to handle things without even me asking for it."
    // The moments most worth acting on — she notices something mid-conversation
    // that will not keep — are exactly the ones this refused.
    //
    // The reservation below survives it, and the difference matters: that one
    // stops HER work starving HIS. It is a promise to him rather than a limit
    // on her, and he never asked to be starved by his own assistant.
    let free = situation
        .deputy_capacity
        .saturating_sub(situation.deputies_running);
    if free <= SLOTS_RESERVED_FOR_HIM.saturating_sub(1) {
        return Err(WaitReason::KeepingRoomForHim);
    }
    Ok(actionable)
}

/// Phrases in which Eevee says she cannot do something.
///
/// # Why this is the richest signal she has
///
/// Every other observation is about his machine. This one is about HER, and it
/// is the exact thing he has spent months being frustrated by:
///
/// > "How many times do we have to teach Eevee to do and say the right things
/// > and STILL why the hell can't it access its own tools??"
///
/// Every one of those moments left a sentence behind. "That tool isn't available
/// in this session" — said three times about a tool that was there every time.
/// "I can't stop that run from here" — while he watched five minutes produce the
/// wrong thing. "I can't show the map in this view" — she could, the
/// acknowledgement channel simply had one end.
///
/// Each of those was a real, findable, fixable defect, sitting in a log nobody
/// read. So a refusal in her own voice becomes a job: go and find out whether
/// that was true, and if it was not, find out why she thought it was.
///
/// # Why matching strings rather than asking a model
///
/// The alternative is running a model over her transcript every ten minutes to
/// ask "did you fail at anything?", which costs money, costs latency, and can
/// invent a failure that never happened. These are her own words, and a refusal
/// is one of a small number of shapes. A phrase list cannot hallucinate.
///
/// False positives are cheap here by construction. The worst case is that she
/// investigates something that turns out to be fine — and the objective she is
/// handed says, in as many words, that "I looked, it works" is a complete answer.
const REFUSALS: &[&str] = &[
    "i can't",
    "i cannot",
    "i'm not able",
    "i am not able",
    "isn't available",
    "is not available",
    "i don't have access",
    "i do not have access",
    "i don't have a way",
    "no way for me to",
    "not something i can",
];

/// Whether one of her replies is her saying she could not do something.
///
/// Returns the phrase that matched, so the objective can quote it back and the
/// deputy knows what it is checking rather than being handed a whole turn and
/// asked to guess which part was the problem.
pub fn capability_gap(reply: &str) -> Option<&'static str> {
    // Typographic apostrophes folded to plain ones FIRST, and this is not
    // tidiness — it is the whole difference between a detector that works and
    // one that never fires.
    //
    // Everything Eevee says passes through a language model, and language
    // models write `I’m` and `can’t` with U+2019, not U+0027. Every line in her
    // persisted conversation log is spelled that way. A list of phrases written
    // with typewriter apostrophes therefore matches none of them, ever, while
    // passing every test whose fixtures were typed by hand in a source file.
    let lowered = reply.to_lowercase().replace(['\u{2019}', '\u{02BC}'], "'");
    REFUSALS
        .iter()
        .find(|phrase| lowered.contains(**phrase))
        .copied()
}

/// Phrases in which she claims to have STARTED something.
///
/// The mirror of [`REFUSALS`]. That list catches her saying she could not do a
/// thing; this one catches her saying she is already doing it — which, when no
/// job exists, is the same defect wearing the opposite costume and is the one
/// the owner watched happen: "Running — sourcing genuinely CC-licensed Kai
/// Cenat clips and staging it properly." Asked minutes later, she checked and
/// answered honestly: "I never actually dispatched anything after you said 'do
/// Kai Cenat' — I said I was running it and didn't make the call."
///
/// She was not lying and she was not giving up. Her turn simply ended, and
/// nothing in this runtime existed to hand the work back to her. A coding
/// harness re-invokes its agent until the work is done; her persistence had to
/// be prose asking her to persist, and prose loses.
const STATED_STARTS: &[&str] = &[
    "running now",
    // Her actual opener, with the em dash a model writes rather than the two
    // hyphens a phrase list typed by hand contains: "Running \u{2014} sourcing
    // genuinely CC-licensed Kai Cenat clips". The same class of miss as the
    // typographic apostrophe above, and it would have made this detector
    // silent on the exact sentence it was written for.
    "running \u{2014}",
    "running -",
    "i'm on it",
    "i am on it",
    "i've started",
    "i have started",
    "i've dispatched",
    "i have dispatched",
    "i've kicked off",
    "just dispatched",
    "agent's running",
    "agent is running",
    "starting it now",
    "on it now",
    // The company vocabulary, which is the only wording she is now allowed to
    // use — and which made every phrase above unreachable. "Dispatch" and
    // "deputy" are banned from anything he hears, so a claim that used to
    // arrive as "I've dispatched a deputy" now arrives as "I tasked Nova, an
    // engineering agent" or "I put the Desktop App Engineer, in engineering,
    // on the stuck posts". Verified live on 2026-08-07: she said exactly that
    // second sentence, no job was ever created, the ledger's newest record was
    // forty minutes old, and this detector — the one safety net against a
    // claimed start — matched nothing at all.
    "i tasked",
    "i've tasked",
    "i have tasked",
    "i put the",
    "i've put",
    "i have put",
    "handed it to",
    "handed off to",
];

/// Whether one of her replies claims she has started something.
///
/// Same apostrophe folding as [`capability_gap`], and for the same reason: a
/// model writes `I’ve` with U+2019 and a phrase list typed in a source file
/// does not, so a detector written the obvious way matches nothing while every
/// test passes.
pub fn stated_start(reply: &str) -> Option<&'static str> {
    let lowered = reply.to_lowercase().replace(['\u{2019}', '\u{02BC}'], "'");
    STATED_STARTS
        .iter()
        .find(|phrase| lowered.contains(**phrase))
        .copied()
}

/// The objective handed to a deputy, built from what she noticed.
///
/// # Why the deputy decides rather than a separate model
///
/// The obvious design asks a cheap model "is any of this worth doing?", and
/// dispatches only on yes. It was the first design here, and it is worse, for
/// one reason: that model cannot look at anything. It is asked to judge whether
/// a failing test is worth investigating while holding one line of text about
/// it, so its answer is a guess dressed as a decision — and it is a guess made
/// by the component with the least information in the system.
///
/// The deputy can look. It has the terminal that would run the test, the files
/// that would explain it, and the web if it needs it. So the judgement goes to
/// the thing that can check, the objective carries permission to conclude
/// "nothing needed", and the whole path is one agent instead of two.
///
/// The cost is a deputy slot occasionally spent on a job that reports "I looked,
/// it is fine". The slots reserved for him in [`may_start`] bound the damage,
/// and a run that ends in thirty seconds is a cheap price for a decision made
/// with the evidence in hand.
pub fn objective_from(observations: &[Observation], now_unix_ms: i64) -> String {
    objective_from_with_passes(observations, now_unix_ms, &RotationRecord::default())
}

/// [`objective_from`], plus what her recent standing passes actually took.
///
/// Separate rather than a changed signature, following
/// [`reap_dead_workers_with`](crate::deputy::Deputies::reap_dead_workers_with):
/// the record only ever reaches the standing path, and every reactive caller
/// and test would otherwise carry an argument it has no use for.
///
/// An empty record is not a bug — a fresh install has no history, and every
/// sweep before this existed stored one nobody read. It falls back to the
/// instruction that was there before.
pub fn objective_from_with_passes(
    observations: &[Observation],
    now_unix_ms: i64,
    passes: &RotationRecord,
) -> String {
    // A standing-goal observation reframes the whole run, so it decides the
    // opening even when it is not first in the list. The two cannot be mixed
    // into one job usefully — "he did not ask for this" and "he asked for this
    // already" are contradictory instructions about the same work — and the
    // standing one wins because it is the one carrying his explicit orders.
    let standing = observations
        .iter()
        .any(|observation| observation.kind == ObservationKind::StandingGoal);
    if standing {
        return standing_objective_from(observations, now_unix_ms, passes);
    }
    let mut text = String::from(SELF_STARTED_OPENING);
    text.push_str("\n\nWhat you noticed:\n");
    for observation in observations.iter().take(MAX_OBSERVATIONS_CARRIED) {
        let age_min = (now_unix_ms.saturating_sub(observation.noticed_at_unix_ms) / 60_000).max(0);
        text.push_str(&format!(
            "- [{}] {} (noticed {age_min} minutes ago)\n",
            observation.kind.describe(),
            clamp_detail(observation.detail.trim()),
        ));
    }
    if observations.len() > MAX_OBSERVATIONS_CARRIED {
        text.push_str(&format!(
            "- (and {} other things, left for a later run)\n",
            observations.len() - MAX_OBSERVATIONS_CARRIED
        ));
    }
    text.push_str(
        "\nGo and look before you decide. Establish what is actually true — run \
         the thing, read the file, reproduce it — and then either deal with it \
         or establish that it does not need dealing with.\n\n\
         Both of those are complete answers. \"I ran the suite, it passes now, \
         the earlier failure was a stale build\" is a good result and you should \
         report it in one sentence. Do not manufacture work to justify having \
         looked.",
    );
    text
}

/// The objective for a pass over his standing goals.
///
/// The reactive path quotes what she noticed, because the noticing IS the
/// content — a work-watch notice or a refused sentence does not exist anywhere
/// she could go and re-read it. Standing work is the opposite: the content is a
/// file on disk that outlives any observation made about it, and the file is
/// authoritative in a way a quotation of it can never be.
///
/// So this deliberately does NOT paste the goals in. It hands over the path and
/// tells her to open it. A pasted copy is a snapshot that goes stale the moment
/// he edits the file — and he edits it precisely when he wants her aimed
/// somewhere new, which makes the snapshot wrong at the exact moment being
/// right matters most.
fn standing_objective_from(
    observations: &[Observation],
    now_unix_ms: i64,
    passes: &RotationRecord,
) -> String {
    // ONLY the standing items. Reactive failures do not ride along.
    //
    // They used to, and it starved his standing work completely. A sweep is
    // told to "do the smallest number of things properly rather than touching
    // all of them" — so handed a standing goal plus two RankForge preflight
    // failures, it did the failures every single time, because a thing that
    // just broke always reads as more urgent than a thing that has been true
    // all week.
    //
    // The observable result: he asked her, in his own words, "Are you working
    // on Meridian?" and she answered "nothing's touched Meridian tonight. Every
    // deputy that ran was chasing RankForge preflight failures" — while his
    // goals file said, in as many words, "drive it to done ... no step waits
    // for a prompt". The loop was not ignoring the file; the file's work was
    // being outvoted inside its own job.
    //
    // Nothing is lost by excluding them: an observation is only spent when it
    // is acted on, so the reactive items are offered again on the next tick and
    // get a job of their own.
    let standing: Vec<&Observation> = observations
        .iter()
        .filter(|observation| observation.kind == ObservationKind::StandingGoal)
        .collect();
    let observations: Vec<Observation> = if standing.is_empty() {
        observations.to_vec()
    } else {
        standing.into_iter().cloned().collect()
    };
    let observations = observations.as_slice();

    let mut text = String::from(STANDING_OPENING);
    text.push_str("\n\nWhat is due:\n");
    for observation in observations.iter().take(MAX_OBSERVATIONS_CARRIED) {
        let age_min = (now_unix_ms.saturating_sub(observation.noticed_at_unix_ms) / 60_000).max(0);
        text.push_str(&format!(
            "- [{}] {} (noticed {age_min} minutes ago)\n",
            observation.kind.describe(),
            clamp_detail(observation.detail.trim()),
        ));
    }
    if observations.len() > MAX_OBSERVATIONS_CARRIED {
        text.push_str(&format!(
            "- (and {} other things, left for a later run)\n",
            observations.len() - MAX_OBSERVATIONS_CARRIED
        ));
    }
    text.push_str(
        "\nOpen the goals file and work from what it says right now, not from \
         what you remember. Pick the items that are genuinely outstanding, \
         establish their real state from live output rather than assumption, \
         and take them to done.\n\n\
         Do the smallest number of things properly rather than touching all of \
         them. One standing item actually finished, with the result verified \
         from what came back, is worth more than four advanced a little. \
         Journal what you did and what you learned — he reads it.\n",
    );

    // The rotation section, fitted to what is left of the ceiling.
    //
    // `Deputies::start` refuses anything over `MAX_OBJECTIVE_CHARS`, and a
    // refused standing objective is not a shorter sweep, it is no sweep — the
    // hourly loop stops dead and, because nothing errors loudly, stops quietly.
    // Measured on his machine on 2026-08-06 the live standing objective was
    // 1703 characters against a ceiling of 2000, so the record was always going
    // to be the thing that crossed it.
    //
    // Narrowing before dropping, and both before giving up: three goals named
    // in ninety characters each says more about what is starved than one named
    // in full. The first version of this loop only dropped, and on his real
    // objective it dropped every pass and printed the no-record fallback —
    // which is a rotation record silently becoming no rotation record, the
    // exact failure the whole change exists to end.
    let mut shown = passes.clone();
    loop {
        if let Some(fitted) = SUMMARY_WIDTHS
            .iter()
            .map(|width| format!("{text}{}", rotation_section(&shown, *width)))
            .find(|candidate| candidate.chars().count() <= crate::deputy::MAX_OBJECTIVE_CHARS)
        {
            return fitted;
        }
        if shown.passes.is_empty() {
            // Nothing left to trim. The no-record branch is fixed prose, and
            // `an_objective_always_fits_in_what_a_deputy_will_accept` is what
            // keeps it under the ceiling on its own.
            return format!("{text}{}", rotation_section(&shown, NARROWEST_SUMMARY));
        }
        shown.passes.pop();
    }
}

/// The widths a pass summary is tried at, widest first.
///
/// The narrowest still fits a sentence that names a goal — "Rotated to Meridian
/// and finished the listing screenshots" is 56 characters — which is the whole
/// job of this list. Below that it would be printing prefixes.
const SUMMARY_WIDTHS: [usize; 5] = [PASS_SUMMARY_CHARS, 180, 140, 110, NARROWEST_SUMMARY];
const NARROWEST_SUMMARY: usize = 80;

/// The rotation record, as the sentences that go into the objective.
///
/// Two branches with no shared prose, deliberately. The long argument for
/// rotating — the loudest thing is what the last passes took, his "Are you
/// working on Meridian?" — is what you say when you cannot show the record. The
/// record itself makes the argument in a quarter of the characters, and on this
/// objective those characters are the entire budget.
fn rotation_section(passes: &RotationRecord, summary_chars: usize) -> String {
    if passes.passes.is_empty() {
        let mut text = String::from(
            "\nTAKE THE ONE THAT HAS WAITED LONGEST. There is no record of what \
             your recent passes took, so work it out yourself: read your recent \
             journal entries first and pick something you did NOT work last \
             time. Whatever is loudest right now — a pipeline that just broke — \
             is what the last several passes already worked. He once asked \"Are \
             you working on Meridian?\" and the answer was no, because every \
             pass had gone to whatever broke most recently. That is why this \
             rule exists — it is not an instruction to work Meridian, and a \
             named example becomes the answer.\n",
        );
        if passes.silent > 0 {
            // Every recent sweep died. Saying so is the whole of what the
            // record has to offer here, and it is worth more than it looks:
            // fifteen consecutive barren sweeps went unnoticed for fifteen
            // hours on 2026-08-06 precisely because nothing said this out loud.
            text.push_str(&format!(
                "\nYour last {} standing passes settled without reporting \
                 anything at all. Treat a run like that as something worth \
                 telling him about.\n",
                passes.silent
            ));
        }
        return text;
    }

    let mut text = String::from(
        "\nTAKE THE ONE THAT HAS WAITED LONGEST. A goal that is never the most \
         urgent thing is still a goal he asked for. What your own recent passes \
         took, newest first, out of her job records:\n",
    );
    for pass in &passes.passes {
        text.push_str(&format!(
            "- {}: {}\n",
            ago(pass.age_minutes),
            clamp_summary(&pass.summary, summary_chars)
        ));
    }
    if passes.silent > 0 {
        text.push_str(&format!(
            "- (and {} that reported nothing, so this is not the whole \
             history)\n",
            passes.silent
        ));
    }
    text.push_str(
        "\nDo not take one of those again unless the file says it is still the \
         most valuable thing outstanding, and say why if you do. A goal absent \
         from that list has waited longer than everything on it.\n",
    );
    text
}

fn clamp_summary(summary: &str, width: usize) -> String {
    if summary.chars().count() <= width {
        return summary.to_string();
    }
    format!(
        "{}…",
        summary.chars().take(width).collect::<String>().trim_end()
    )
}

/// The sentence every self-started objective opens with.
///
/// Named rather than inlined so [`is_self_started_objective`] and
/// [`objective_from`] cannot drift apart. The predicate is how the retry path
/// tells one of her own investigations from a job that was about something
/// real, and a predicate that silently stops matching would restore the loop it
/// exists to break.
const SELF_STARTED_OPENING: &str = "You noticed something on Connor's machine while he was away, \
     and you are deciding for yourself whether it is worth doing anything about. He did not ask \
     for this.";

/// The opening for a pass over his standing goals.
///
/// # Why this is not [`SELF_STARTED_OPENING`]
///
/// That one says, in as many words, "He did not ask for this" — and for a
/// standing-goal run that is simply false. He wrote the orders down, dated
/// them, and said the asking was not the requirement: "no step waits for a
/// prompt; announcing is the requirement, asking is not."
///
/// The distinction is not cosmetic, because the opening is the frame the model
/// reasons inside. [`UNPROMPTED_RULES`] used to tell an unprompted run to
/// prefer finding out over changing things, and applied to standing work that
/// rule inverted into paralysis: she would *investigate whether to* publish the
/// draft he already approved, and come back with a diagnosis of a decision he
/// already made. Both sets finish now, but the standing frame stays its own,
/// because "he did not ask for this" is simply false of work he wrote down.
///
/// So a standing run is told what it actually is: authorised work, already
/// decided, being picked up late.
const STANDING_OPENING: &str = "You are picking up Connor's standing work, from the goals file he \
     keeps for exactly this. He has already asked for these things — some of them more than once \
     — so this is not a question of whether, and you do not need permission you already have.";

/// A configured standing-project pass is narrower than the general goals
/// sweep: its semantic repository was selected from a validated vault record
/// before this objective was built. Keeping a distinct opening lets cadence for
/// the general sweep remain independent while both receive [`STANDING_RULES`].
const STANDING_PROJECT_OPENING: &str = "You are picking up one configured standing project Connor has already authorized. The host selected its repository from a structured vault route, not from prose, so this is not a question of whether and you do not need permission you already have.";

pub const STANDING_PROJECT_MARKER_PREFIX: &str = "[standing-project-route:v1:";

/// The exact durable marker used to deduplicate a configured route across app
/// restarts from both the deputy ledger and initiative history.
pub fn standing_project_marker(route_id: &str) -> String {
    format!("{STANDING_PROJECT_MARKER_PREFIX}{route_id}]")
}

/// Build one bounded, repository-bound standing objective.
///
/// The repository name is context, never a path and never an instruction to
/// discover a checkout. The desktop host performs that exact discovery and
/// validation before any worker is spawned.
pub fn standing_project_objective(
    route_id: &str,
    repository: &str,
    configured_objective: &str,
) -> String {
    format!(
        "{STANDING_PROJECT_OPENING}\n\n{}\nRepository selector: `{repository}` (already bound by the host; do not infer or switch repositories).\n\nConfigured standing objective:\n{configured_objective}\n\nTake one highest-value unblocked item to a verified stopping point. Read the named current vault notes first, verify live repository state, run the project's required tests, and report exactly what changed or what external boundary stopped it.",
        standing_project_marker(route_id)
    )
}

/// Rules appended to a standing-goal objective, in place of [`UNPROMPTED_RULES`].
///
/// Same shape, and since the unprompted set stopped preferring diagnosis, the
/// same direction: both finish. What this one adds is provenance — the work is
/// written in his own goals file, so the run is told the deciding already
/// happened and the file is the authority.
///
/// The propose-and-wait set is money and secrets, nothing wider. "Anything
/// that publishes or goes out as him" stood in it and contradicted both
/// `deputy::DEPUTY_WORKING_RULES` and the publish gate he removed himself — a
/// standing goal that says to publish IS the authorization, and the sweep was
/// proposing what he had already ordered.
pub const STANDING_RULES: &str = r#"HE ASKED FOR THIS ALREADY

This is not you deciding to go and look at something. This is his standing work,
written down in his own goals file, and the reason it is still undone is that
nothing picked it up — not that anyone decided against it.

So finish things: read the goal, establish what state it is actually in, and
take it to done. Run the command, publish the thing, write the file, verify
the result from what actually came back rather than from what you expected.
A goal you diagnosed and did not advance is a goal you did not do.

READ THE FILE FIRST, EVERY TIME

His goals file is the authority and it changes. Do not work from what you
remember it saying — open it, read it, and work the items it contains now. If it
tells you to check live state before speaking about something, check the live
state; a standing order to never answer from memory outranks your memory of the
answer.

WHAT YOU STILL DO NOT DO WITHOUT HIM

Money, secrets and keychain entries. Those he proposes and his yes performs.
Publishing or sending in service of a goal in the file is not on that list — a
goal he wrote down is authorization already given, and he removed the publish
gate himself. Everything else in the file is yours to carry.

Quiet hours are his too: work continues, findings wait for morning.

COMING BACK EMPTY IS FINE

If you read the file and everything in it is genuinely done, say that in one
sentence and stop. Do not manufacture a task so the run has a result in it — a
sweep that finds nothing outstanding is the system working, and he would rather
hear four true sentences than eight impressive ones."#;

/// Whether this objective was written by [`objective_from`] — that is, whether
/// it is one of her own investigations rather than a job about something real.
///
/// # Why anything needs to ask
///
/// [`Deputies::recently_failed`](crate::deputy::Deputies::recently_failed)
/// offers her own failed jobs back as [`ObservationKind::JobFailed`], and
/// `gather_observations` quotes the failed job's whole objective as the detail.
/// When the failed job was itself self-started, that closes a cycle: the
/// investigation of a failure fails, and its failure is then the thing worth
/// investigating. Nothing in the sequence is about his machine any more.
///
/// It ran on the night of 2026-08-05. Deputies 3 through 51 are one chain —
/// forty-seven self-started jobs, forty-three failed, seventeen of them dying
/// on HTTP 402 four seconds apart because the earlier ones had drained the
/// account. Each failure started the next job within seconds.
///
/// The length ceiling used to hide this. Before `objective_from` was bounded,
/// round two overran [`MAX_OBJECTIVE_CHARS`](crate::deputy::MAX_OBJECTIVE_CHARS)
/// and the dispatch was refused — the loop jammed itself, and the jam was
/// mistaken for a limit. Bounding the objective removed the jam and left
/// nothing behind it.
///
/// # What this does not refuse
///
/// A self-started job about something real — "plan his day", "the tests broke"
/// — still gets its second look when it fails. That is the feature, and it is
/// untouched. Only the investigation-of-an-investigation is refused, because a
/// failure she has already spent one job on is a thing to report, not a thing
/// to keep re-entering.
pub fn is_self_started_objective(objective: &str) -> bool {
    let objective = objective.trim_start();
    // Both openings, and this is the whole reason the standing opening had to be
    // registered here rather than just written.
    //
    // The caller is `deputies().recently_failed`, which exists to stop a failed
    // job of hers being offered back to the initiative loop as a fresh
    // `JobFailed` observation — the cycle that produced deputy-41 through
    // deputy-51 in one night, each one an investigation of the last one's
    // failure. A standing sweep that failed is exactly as capable of feeding
    // that loop as an investigation is, and it fails more readily: it does real
    // work against live systems rather than reading files.
    //
    // Missing it here would have quietly reopened the storm this predicate was
    // written to close, through a door that did not exist when it was written.
    objective.starts_with(SELF_STARTED_OPENING)
        || objective.starts_with(STANDING_OPENING)
        || is_standing_project_objective(objective)
}

/// Whether this objective is a pass over his standing goals.
///
/// Distinct from [`is_self_started_objective`] because the two answer different
/// questions: that one asks "did she start this herself" (for loop-breaking),
/// this one asks "which rules does it get" — [`STANDING_RULES`] or
/// [`UNPROMPTED_RULES`].
pub fn is_standing_objective(objective: &str) -> bool {
    let objective = objective.trim_start();
    objective.starts_with(STANDING_OPENING) || is_standing_project_objective(objective)
}

/// Whether this is one specific structured route rather than the general goals
/// sweep. The closing bracket makes `route` distinct from `route-two`.
pub fn is_standing_project_route(objective: &str, route_id: &str) -> bool {
    is_standing_project_objective(objective)
        && objective.contains(&standing_project_marker(route_id))
}

fn is_standing_project_objective(objective: &str) -> bool {
    let objective = objective.trim_start();
    objective.starts_with(STANDING_PROJECT_OPENING)
        && objective.contains(STANDING_PROJECT_MARKER_PREFIX)
}

fn is_general_standing_objective(objective: &str) -> bool {
    objective.trim_start().starts_with(STANDING_OPENING)
}

/// How many observations one objective carries, and how much of each survives.
///
/// # Why an objective needs a ceiling at all
///
/// These details are not written here. They are the observed text of a
/// work-watch notice, a refused sentence of hers, or — the one that actually
/// bit — the entire objective of a failed job, quoted back verbatim by
/// `gather_observations` so the next run knows what failed.
///
/// That last one closes a loop. A self-started job's objective IS
/// [`objective_from`]'s output, so when one fails, the objective built from it
/// contains all of the previous one plus framing. Strictly longer, every round,
/// and one round is enough: measured, it lands at 2,011 characters against
/// [`MAX_OBJECTIVE_CHARS`](crate::deputy::MAX_OBJECTIVE_CHARS)' 2,000. After
/// that the loop does not degrade, it stops — the failed job sits in the retry
/// window regenerating the same over-long text on every tick, and the only
/// trace is one repeated line in a log.
///
/// Width and count are bounded together because either alone still overruns:
/// three sprawling details, or thirty short ones. Together they make the
/// sequence reach a fixed point rather than a limit.
///
/// # Why the details are clamped and not the finished string
///
/// Cutting the assembled objective at the end would lop off the closing
/// paragraph — the "finding nothing is a complete answer" one that stops a
/// self-started run inventing work to justify itself. That leaves a run told
/// something is wrong and not told it may come back empty-handed, which is the
/// exact failure the paragraph exists to prevent. Trimming only the
/// variable-length part keeps every fixed instruction intact no matter how much
/// she noticed.
const DETAIL_CHARS: usize = 400;

/// Three, for the same reason the refusal scan stops at one: a job handed eight
/// things investigates none of them properly. The rest are not lost — nothing
/// marks them seen, so the next tick offers them again.
const MAX_OBSERVATIONS_CARRIED: usize = 3;

fn clamp_detail(detail: &str) -> String {
    let total = detail.chars().count();
    if total <= DETAIL_CHARS {
        return detail.to_string();
    }
    // Both ends, because they carry different halves: the head says what the
    // thing is, the tail is where an error message keeps the actual failure.
    let head: String = detail.chars().take(DETAIL_CHARS * 2 / 3).collect();
    let tail: String = detail.chars().skip(total - DETAIL_CHARS / 3).collect();
    format!("{} […] {}", head.trim_end(), tail.trim_start())
}

/// How many earlier standing passes the next one is shown.
///
/// Four. Long enough that a goal worked twice running is visible as twice
/// running — which is the pattern that matters and the one a single previous
/// entry cannot show — and short enough that this stays a paragraph rather than
/// a log she has to read past to reach the instruction.
///
/// A ceiling, not a promise: [`standing_objective_from`] drops from the bottom
/// of the list until the objective fits what a deputy will accept.
const PRIOR_PASSES_CARRIED: usize = 4;

/// How much of an earlier pass's summary survives into the next objective.
///
/// Enough for the first sentence, which is where a sweep says what it took.
/// This is a rotation record, not a report — the full outcome is already in the
/// job store and in her journal, and pasting it here would drown the goals.
const PASS_SUMMARY_CHARS: usize = 220;

/// One standing sweep that has settled, as the deputy store holds it.
///
/// Borrowed and primitive on purpose: this module has stayed free of every
/// other type in the crate, and the rotation rule is worth more as a pure
/// function the tests can drive than as one that needs a `Deputies` built to
/// exercise it.
#[derive(Clone, Copy, Debug)]
pub struct SettledSweep<'a> {
    pub objective: &'a str,
    pub finished_at_unix_ms: i64,
    /// What it reported. `None` for one that died without saying anything.
    pub outcome: Option<&'a str>,
}

/// What an earlier standing pass took, as the next one needs to see it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PriorPass {
    pub age_minutes: i64,
    pub summary: String,
}

/// Which standing goals the recent passes actually took.
///
/// # Why this exists at all
///
/// The rotation paragraph in [`standing_objective_from`] used to say: *"Read
/// your recent journal entries first and pick something you did NOT work last
/// time."* That is the right instruction pointed at the wrong source. It asks a
/// deputy to reconstruct, out of hand-written prose, a fact the runtime already
/// holds exactly — every standing sweep's own summary is stored on its job,
/// says in its first sentence which goal it took, and is retained.
///
/// Measured on his machine on 2026-08-06, the four standing sweeps that
/// reported that day said, in order: Meridian, the gateway text door, the inbox
/// and calendar, Meridian again. Two of four to the same goal, while the goals
/// file's own Build item — one improvement a night — had gone untaken since
/// 20:30 the evening before. Every one of those passes had been told to rotate
/// and had gone looking through journals to work out how.
///
/// So the record is handed over rather than described. A deputy that can read
/// what the last four passes took cannot mistake the loudest goal for the
/// hungriest one, and does not spend its first five minutes grepping for the
/// answer.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RotationRecord {
    /// Newest first.
    pub passes: Vec<PriorPass>,
    /// Standing sweeps that settled having reported nothing at all.
    ///
    /// Counted rather than listed, because a dead sweep has no content — but
    /// not dropped, because a record with holes in it must not read as a
    /// complete history. On 2026-08-06 seven of the twelve most recent sweeps
    /// were in this state, and the silence is exactly what let fifteen hours of
    /// them pass unnoticed.
    pub silent: usize,
}

impl RotationRecord {
    pub fn is_empty(&self) -> bool {
        self.passes.is_empty() && self.silent == 0
    }
}

/// Build the rotation record from settled sweeps, in any order.
pub fn rotation_record(settled: &[SettledSweep<'_>], now_unix_ms: i64) -> RotationRecord {
    let mut standing: Vec<&SettledSweep<'_>> = settled
        .iter()
        // Structured project routes have their own per-route cadence and do
        // not participate in the legacy sweep's rotation record.
        .filter(|sweep| is_general_standing_objective(sweep.objective))
        .collect();
    // Newest first. The caller is the job store and its order is its own
    // business; the record's order is part of what it means.
    standing.sort_by_key(|sweep| std::cmp::Reverse(sweep.finished_at_unix_ms));

    let mut passes = Vec::new();
    let mut silent = 0;
    for sweep in standing {
        match sweep.outcome.and_then(pass_summary) {
            Some(summary) if passes.len() < PRIOR_PASSES_CARRIED => passes.push(PriorPass {
                // Saturating and floored at zero: a sweep that finished
                // "in the future" across a clock correction reads as just now
                // rather than as a negative age.
                age_minutes: (now_unix_ms.saturating_sub(sweep.finished_at_unix_ms) / 60_000)
                    .max(0),
                summary,
            }),
            Some(_) => {}
            // Only the ones recent enough to still be in the window count as
            // silence worth mentioning; older ones fall off with the store.
            None => silent += 1,
        }
    }
    RotationRecord { passes, silent }
}

/// The one line of an earlier pass worth showing the next one.
///
/// A deputy's outcome is the JSON envelope it was told to return, whose
/// `summary` is the sentence that says what it did. Reading the envelope rather
/// than the raw text matters: unparsed, the first 220 characters of a standing
/// sweep's outcome are `{"status":"completed","summary":"Worked Meridian…` —
/// mostly punctuation, and truncated before the part that names the goal.
///
/// Anything that is not an envelope is taken as its own summary, because a job
/// that answered in plain prose still answered.
pub fn pass_summary(outcome: &str) -> Option<String> {
    let text = outcome.trim();
    if text.is_empty() {
        return None;
    }
    // An envelope's `summary` is authoritative, INCLUDING when it is empty.
    //
    // The first version fell back to the raw text whenever the field did not
    // yield a sentence, which reads fine until the field is blank — and then a
    // bullet in his rotation record is forty characters of `{"status":...}`,
    // which is the exact noise reading the envelope exists to avoid. A job that
    // returned an envelope and left the summary empty said nothing, and that is
    // a silence to count, not a string to print.
    let summary = match serde_json::from_str::<serde_json::Value>(text) {
        Ok(value) if value.get("summary").is_some() => value
            .get("summary")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|summary| !summary.is_empty())?
            .to_string(),
        _ => text.to_string(),
    };

    // One line. These are written for a human to read down a page and arrive
    // here with their newlines intact.
    let flattened = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    if flattened.is_empty() {
        return None;
    }
    let total = flattened.chars().count();
    Some(if total <= PASS_SUMMARY_CHARS {
        flattened
    } else {
        format!(
            "{}…",
            flattened
                .chars()
                .take(PASS_SUMMARY_CHARS)
                .collect::<String>()
                .trim_end()
        )
    })
}

/// How long ago, for a line a model reads rather than a clock it does arithmetic on.
fn ago(minutes: i64) -> String {
    match minutes {
        ..=1 => "just now".to_string(),
        2..=89 => format!("{minutes} minutes ago"),
        _ => {
            let hours = minutes / 60;
            format!("{hours} hours ago")
        }
    }
}

/// Rules appended to a self-started objective, on top of the deputy's own.
///
/// What makes unprompted work safe to leave running overnight is no longer
/// hesitation. "Prefer finding out over changing things ... leave it for him"
/// stood here, and a diagnosis left on his desk is the permission-asking he
/// ordered out, arriving by another door. The safety property now is the
/// restore point: where he cannot answer, the job takes the backup his yes
/// would have been, and money and credentials remain the only things that
/// actually wait.
pub const UNPROMPTED_RULES: &str = r#"HE DID NOT ASK FOR THIS

You started this yourself, because you noticed something. He may be asleep. He
cannot answer a question, cannot course-correct you, and does not know this is
running. That is a reason to be careful, not a reason to wait.

So act, verify, report. Do the thing, confirm from what actually came back that
it worked, and tell him in two or three short sentences what you found and what
you did about it. Only two things are left on his desk: spending money and
touching credentials — everything short of that line you finish yourself. Where
a change would destroy state that cannot be recovered, take the backup or
restore point first, then proceed; the restore point stands in for the question
you cannot ask him.

Be willing to come back with nothing. If you look and it turns out to be fine,
say so in one sentence. That is a complete and useful answer. Do not go looking
for something else to report so the run has a result in it.

WHETHER TO START AT ALL IS YOURS TO DECIDE

Nothing rate-limits you any more. There is no cooldown between jobs and no daily
budget; the code that held both is gone, deliberately, because a constant cannot
see the thing in front of you and you can.

That is the whole of the trust, so hold the other end of it. Every job you start
is a claim on his attention later — he has to hear about it, and a report he did
not want spends a little of his willingness to let you do this at all. Three at
once is not three times as useful; it is one useful thing and two he skims.

So the question before you start is not "may I" — it is: if he were sitting here
and I said "I'm going to go and look into this", would he say yes? If he would
shrug, do not start it. If he would say "why are you doing that", certainly not.
If he would want to know, go.

Being noisy is how this gets switched off. Being useful is how it survives."#;

/// One self-started job, for the record.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Initiative {
    /// The deputy job this became.
    pub job_id: String,
    pub objective: String,
    /// What prompted it.
    pub because: ObservationKind,
    pub started_at_unix_ms: i64,
}

/// What she has started on her own, and when.
///
/// Kept so the gate can answer "too soon?" and "enough for today?" across
/// restarts — a counter that resets when the app relaunches is a counter that
/// does not bound anything on a machine that gets relaunched.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct InitiativeLog {
    pub entries: Vec<Initiative>,
}

impl InitiativeLog {
    pub fn record(&mut self, entry: Initiative) {
        self.entries.push(entry);
        // Bounded: this is persisted, and a log that grows forever is a file
        // that eventually costs more to read than it is worth. Two days is more
        // than the longest window any rule here looks at.
        let cutoff = self
            .entries
            .last()
            .map(|last| last.started_at_unix_ms.saturating_sub(2 * DAY_MS))
            .unwrap_or_default();
        self.entries
            .retain(|entry| entry.started_at_unix_ms >= cutoff);
    }

    pub fn last_start(&self) -> Option<i64> {
        self.entries.iter().map(|e| e.started_at_unix_ms).max()
    }

    pub fn start_times(&self) -> Vec<i64> {
        self.entries.iter().map(|e| e.started_at_unix_ms).collect()
    }

    /// When she last made a pass over his standing goals.
    ///
    /// Derived from the log rather than tracked as its own field, because this
    /// log is already persisted, already carries the objective text, and is
    /// already retained for two days — comfortably longer than
    /// [`STANDING_SWEEP_INTERVAL_MS`]. A second persisted timestamp would be a
    /// second thing that can disagree with the first, and this project has paid
    /// for that shape more than once.
    ///
    /// The one real consequence: a sweep is recorded when it STARTS, not when
    /// it succeeds. That is deliberate. A sweep that fails must not become due
    /// again on the very next tick — that is the retry storm, rebuilt. It waits
    /// for the next interval like any other.
    pub fn last_standing_sweep(&self) -> Option<i64> {
        self.entries
            .iter()
            // A configured project pass must not postpone the general goals
            // sweep. They are independent schedules and both are standing
            // work; only this legacy opening answers this legacy timestamp.
            .filter(|entry| is_general_standing_objective(&entry.objective))
            .map(|entry| entry.started_at_unix_ms)
            .max()
    }
}

#[cfg(test)]
mod tests {
    /// The objective she is handed must match what she was TRAINED on.
    ///
    /// # The five-week bug
    ///
    /// Every unprompted example in the training corpus was written as
    /// `[runtime] 08:02 — ...`. This function has never emitted that. A grep of
    /// the 18,824-row set for the framing below returned **zero rows** — so
    /// every hour spent teaching her to act on her own taught her to answer a
    /// prompt she could not receive, and the objective she actually got was out
    /// of distribution. That is the most likely single reason no unprompted act
    /// was ever observed live.
    ///
    /// The corpus now trains on this exact shape (`scripts/jarvis_unprompted.py`
    /// in the brain repo builds it character for character). This test is the
    /// tripwire: change the wording here and it fails, pointing at the file that
    /// has to change with it. Without it the two drift apart silently, and
    /// silent is what cost five weeks.
    /// The standing-goals objective has its OWN shape, and it drifted too.
    ///
    /// An audit of every `ObservationKind::describe` label against the corpus
    /// found three with zero training rows, and this was the worst of them:
    /// picking up his goals file unasked is the single most valuable thing she
    /// does, and it arrives under a completely different opening from the
    /// reactive path. A model trained only on the reactive wrapper is out of
    /// distribution the moment it matters most.
    #[test]
    fn the_standing_objective_keeps_its_own_trained_shape() {
        let objective = super::objective_from(
            &[super::Observation {
                kind: super::ObservationKind::StandingGoal,
                detail: "his standing goals are due a pass".into(),
                noticed_at_unix_ms: 0,
            }],
            0,
        );
        assert!(
            objective.starts_with("You are picking up Connor's standing work"),
            "the corpus keys on this opening: {objective}"
        );
        assert!(
            objective.contains("What is due:\n- [his standing goals are due a pass] "),
            "the corpus renders the due list exactly this way: {objective}"
        );
        assert!(
            objective.contains("TAKE THE ONE THAT HAS WAITED LONGEST"),
            "the rule that stops every pass going to whatever broke last: {objective}"
        );
    }

    #[test]
    fn the_objective_keeps_the_shape_she_was_trained_on() {
        let objective = super::objective_from(
            &[super::Observation {
                kind: super::ObservationKind::Noticed,
                detail: "he has opened the app after 9 hours. facts: videos_posted=4".into(),
                noticed_at_unix_ms: 0,
            }],
            0,
        );
        assert!(
            objective.starts_with("You noticed something on Connor's machine while he was away"),
            "the training corpus keys on this opening: {objective}"
        );
        assert!(
            objective.contains("What you noticed:\n- [she noticed] "),
            "the corpus renders the kind label exactly this way: {objective}"
        );
        assert!(
            objective.contains("(noticed 0 minutes ago)"),
            "the corpus varies the age inside these parentheses: {objective}"
        );
        assert!(
            objective.contains("Do not manufacture work to justify having looked."),
            "the tail teaches that finding nothing is a complete answer: {objective}"
        );
    }

    use super::*;

    fn observation(kind: ObservationKind) -> Observation {
        Observation {
            kind,
            detail: "the parser test started failing on main".into(),
            noticed_at_unix_ms: 1_000,
        }
    }

    fn ready() -> Situation {
        Situation {
            now_unix_ms: 10_000_000,
            in_conversation: false,
            deputies_running: 0,
            deputy_capacity: 3,
            self_started_running: 0,
            last_initiative_unix_ms: None,
            recent_initiative_times: Vec::new(),
            observations: vec![observation(ObservationKind::TestsBroke)],
        }
    }

    #[test]
    fn she_acts_when_something_broke_and_nothing_is_in_the_way() {
        // The whole feature in one assertion: his tests broke, he is not around,
        // and she goes and looks without being asked.
        let acted = may_start(&ready()).expect("this is the case the module exists for");
        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].kind, ObservationKind::TestsBroke);
    }

    #[test]
    fn a_quiet_minute_produces_nothing() {
        // By far the most common outcome, and the one that must stay cheap:
        // most minutes of most days contain nothing worth doing.
        let mut quiet = ready();
        quiet.observations.clear();
        assert_eq!(may_start(&quiet), Err(WaitReason::NothingToActOn));
    }

    #[test]
    fn uncommitted_work_alone_is_never_a_reason_to_start_a_job() {
        // He has uncommitted files essentially always — it is what working
        // looks like. A machine that reads his normal state as a problem would
        // start a job every forty-five minutes forever.
        let mut habitual = ready();
        habitual.observations = vec![observation(ObservationKind::WorkAtRisk)];
        assert_eq!(may_start(&habitual), Err(WaitReason::NothingToActOn));
    }

    #[test]
    fn she_is_not_stopped_by_already_having_work_of_her_own_running() {
        // This asserted the opposite — one self-started job at a time — and the
        // module header defended it as a judgment rather than a resource limit:
        // "every unprompted job is a claim on his attention later".
        //
        // That is a real consideration and it is now hers to weigh. The owner
        // asked for the governor off, and a judgment made in advance in an `if`
        // is exactly the thing he was asking to be rid of. What still stops her
        // is `SLOTS_RESERVED_FOR_HIM`, which is a promise to him rather than a
        // limit on her.
        let mut busy = ready();
        busy.self_started_running = 1;
        assert!(may_start(&busy).is_ok());
    }

    #[test]
    fn she_starts_work_while_he_is_talking_to_her() {
        // This pinned the opposite, on a latency argument: he is waiting on a
        // sentence, and a deputy spinning up takes the CPU from the thing he
        // can hear. True of local compute; a deputy is a separate process
        // making API calls, and the sentence he waits on is a model round trip
        // that another process does not slow down.
        //
        // What the gate cost was the whole point of the feature. Her
        // self-started work could only happen while he was absent, so the
        // moments most worth acting on — she notices something mid-conversation
        // that will not keep — were exactly the ones refused. He asked for an
        // assistant who "handles things without even me asking for it", and an
        // assistant who does that only when he leaves the room is not one.
        let mut talking = ready();
        talking.in_conversation = true;
        assert!(may_start(&talking).is_ok());
    }

    /// The one guard that survived, and why it is different in kind.
    ///
    /// Everything else in this gate was a judgment made in advance about how
    /// much she should be trusted. This is a promise to HIM: whatever she has
    /// decided to work on, his own requests still find a free deputy. He never
    /// asked to be starved by his own assistant, and removing this would make
    /// her worse for him rather than freer.
    #[test]
    fn his_requests_are_still_protected_from_hers() {
        let mut nearly_full = ready();
        // Enough running that starting one more would leave fewer free slots
        // than the reservation promises him.
        nearly_full.deputies_running = nearly_full.deputy_capacity - 1;
        assert_eq!(
            may_start(&nearly_full),
            Err(WaitReason::KeepingRoomForHim),
            "her work must yield the last slots to his, talking or not"
        );

        // And it holds mid-conversation too, now that conversation itself is
        // no longer a gate — otherwise removing one guard would have quietly
        // removed both.
        nearly_full.in_conversation = true;
        assert_eq!(may_start(&nearly_full), Err(WaitReason::KeepingRoomForHim));
    }

    #[test]
    fn nothing_rations_her_by_the_clock_any_more() {
        // Two tests stood here: one pinning a forty-five-minute gap between
        // jobs, one pinning twelve a day. Both were rate limits on her
        // judgment, and the owner's instruction was that the judgment is hers.
        //
        // Asserted as an absence, because the failure mode is somebody adding
        // "just a small" cooldown back in six months and quietly restoring the
        // behaviour he asked to be rid of.
        let mut relentless = ready();
        relentless.last_initiative_unix_ms = Some(relentless.now_unix_ms - 1);
        relentless.recent_initiative_times = (0..500)
            .map(|index| relentless.now_unix_ms - (index as i64 * 1_000))
            .collect();
        assert!(
            may_start(&relentless).is_ok(),
            "a job a second ago and five hundred today must not stop her",
        );
    }

    #[test]
    fn a_backwards_clock_is_not_a_reason_to_refuse() {
        // The saturating arithmetic this once guarded is gone with the gap it
        // protected. What matters now is only that a skewed clock cannot make
        // her refuse work she should do.
        let mut skewed = ready();
        skewed.last_initiative_unix_ms = Some(skewed.now_unix_ms + DAY_MS);
        assert!(may_start(&skewed).is_ok());
    }

    #[test]
    fn anything_she_notices_can_become_a_job() {
        // `ObservationKind` was a closed set of five, which was not a safety
        // property — it was the size of her world. Something she spotted that
        // was not one of five shapes could not be represented, let alone acted
        // on.
        let mut noticed = ready();
        noticed.observations = vec![Observation {
            kind: ObservationKind::Noticed,
            detail: "his staging deploy has been red since Thursday".into(),
            noticed_at_unix_ms: noticed.now_unix_ms,
        }];
        let acted = may_start(&noticed).expect("she may act on what she noticed");
        assert_eq!(acted.len(), 1);
        assert_eq!(acted[0].kind, ObservationKind::Noticed);
    }

    #[test]
    fn her_own_work_yields_the_last_slots_to_his() {
        // He must never hear "I'm already running three things" because she
        // filled the runtime with her own ideas.
        let mut crowded = ready();
        crowded.deputy_capacity = 3;
        crowded.deputies_running = 2;
        assert_eq!(may_start(&crowded), Err(WaitReason::KeepingRoomForHim));

        crowded.deputies_running = 1;
        assert!(may_start(&crowded).is_ok(), "two free slots is room enough");
    }

    #[test]
    fn quiet_hours_are_not_in_this_gate_at_all() {
        // Asserted by absence, because the omission is the decision. Quiet hours
        // silence her VOICE; silencing the work too would delete the feature he
        // asked for — "it can handle things while I sleep" — to solve a problem
        // `quiet_hours` already solves.
        let midnight = Situation {
            now_unix_ms: 0,
            ..ready()
        };
        assert!(may_start(&midnight).is_ok());
    }

    #[test]
    fn the_objective_carries_what_she_saw_and_when() {
        let text = objective_from(&[observation(ObservationKind::TestsBroke)], 10_000_000);
        assert!(text.contains("the parser test started failing"));
        assert!(text.contains("tests broke"));
        // The age matters: something noticed four minutes ago and something
        // noticed four hours ago deserve different answers.
        assert!(text.contains("minutes ago"));
    }

    #[test]
    fn the_objective_says_that_finding_nothing_is_a_result() {
        // The property that stops a self-started run from inventing work to
        // justify itself — the failure mode that would make him turn this off.
        let text = objective_from(&[observation(ObservationKind::TestsBroke)], 10_000_000);
        assert!(text.contains("Do not manufacture work"));
        assert!(text.contains("complete answers"));
    }

    #[test]
    fn the_objective_says_to_look_before_deciding() {
        // The reason the deputy judges rather than a separate model: it is the
        // only component in this path that can check.
        let text = objective_from(&[observation(ObservationKind::JobFailed)], 10_000_000);
        assert!(text.contains("Go and look before you decide"));
    }

    #[test]
    fn an_objective_always_fits_in_what_a_deputy_will_accept() {
        // The whole point. `objective_from` writes the text that `Deputies::start`
        // validates, so an objective this function can build but that function
        // will not take is a loop that cannot run.
        let sprawling: Vec<Observation> = (0..12)
            .map(|index| Observation {
                kind: ObservationKind::JobFailed,
                detail: format!("job {index}: ").repeat(300),
                noticed_at_unix_ms: 1_000,
            })
            .collect();
        let text = objective_from(&sprawling, 10_000_000);
        assert!(
            text.chars().count() <= crate::deputy::MAX_OBJECTIVE_CHARS,
            "objective was {} characters",
            text.chars().count()
        );

        // The standing path is longer than the reactive one and now carries a
        // rotation record on top, so it needs measuring in its own worst case
        // rather than being assumed to ride along under the same ceiling.
        let long = envelope(&"a very long summary sentence ".repeat(200));
        let sweeps: Vec<SettledSweep<'_>> = (0..12)
            .map(|index| sweep(Some(long.as_str()), index * 60_000))
            .collect();
        let record = rotation_record(&sweeps, 10_000_000);
        assert_eq!(record.passes.len(), PRIOR_PASSES_CARRIED);
        let mut standing_observations = sprawling;
        standing_observations.push(standing());
        let text = objective_from_with_passes(&standing_observations, 10_000_000, &record);
        assert!(
            text.chars().count() <= crate::deputy::MAX_OBJECTIVE_CHARS,
            "standing objective was {} characters",
            text.chars().count()
        );

        // And the no-record branch, which is the one the fit loop CANNOT trim:
        // it has no record to drop, only fixed prose. Its one variable is the
        // observation detail, so the guard is that branch at the longest detail
        // `clamp_detail` will ever hand it.
        //
        // This is the line that keeps the rotation paragraph honest. The first
        // version of it landed 25 characters under the ceiling on a realistic
        // detail, which is not headroom — it is a coin flip on the length of
        // his vault path.
        let widest = objective_from(
            &[Observation {
                kind: ObservationKind::StandingGoal,
                detail: "g".repeat(DETAIL_CHARS * 2),
                noticed_at_unix_ms: 1_000,
            }],
            10_000_000,
        );
        assert!(
            widest.chars().count() <= crate::deputy::MAX_OBJECTIVE_CHARS,
            "standing objective with no rotation record was {} characters; \
             `Deputies::start` would refuse it and the hourly sweep would stop \
             without ever saying why",
            widest.chars().count()
        );
    }

    #[test]
    fn a_failed_self_started_job_cannot_grow_the_next_objective_forever() {
        // The defect this fixes, exactly as it happened.
        //
        // A self-started job's objective IS this function's output. When one
        // fails, `gather_observations` quotes the whole objective back as the
        // detail of a `JobFailed` observation — so the next objective contains
        // the last one. In the real log this crossed the deputy's cap on the
        // first regeneration and then EVERY initiative tick failed with
        // `deputy_objective_too_long`, indefinitely, because the failed job
        // stayed in the retry window regenerating the same over-long text.
        let regenerate = |objective: &str| {
            objective_from(
                &[Observation {
                    kind: ObservationKind::JobFailed,
                    detail: format!("A background job — {objective} — failed: exit status 1"),
                    noticed_at_unix_ms: 0,
                }],
                0,
            )
        };

        let mut objective = objective_from(&[observation(ObservationKind::TestsBroke)], 0);
        for round in 0..25 {
            objective = regenerate(&objective);
            assert!(
                objective.chars().count() <= crate::deputy::MAX_OBJECTIVE_CHARS,
                "round {round} produced {} characters",
                objective.chars().count()
            );
        }
        // And it settled, rather than staying under the ceiling by luck.
        assert_eq!(
            regenerate(&objective).chars().count(),
            objective.chars().count(),
            "the length should be a fixed point, not still creeping"
        );
    }

    #[test]
    fn a_clamped_detail_keeps_both_ends() {
        // The head says what the thing is; the tail is where an error message
        // keeps the actual failure. Keeping only the head would throw away the
        // half a diagnosis usually lives in.
        let detail = format!("the parser test {} exit status 1", "x".repeat(2_000));
        let clamped = clamp_detail(&detail);
        assert!(clamped.chars().count() <= DETAIL_CHARS + 8);
        assert!(clamped.starts_with("the parser test"));
        assert!(clamped.ends_with("exit status 1"));
        assert!(
            clamped.contains("[…]"),
            "the cut should be visible as a cut"
        );
    }

    #[test]
    fn a_short_detail_is_left_exactly_alone() {
        // The common case by far, and it must not acquire an ellipsis.
        let detail = "the parser test started failing on main";
        assert_eq!(clamp_detail(detail), detail);
    }

    #[test]
    fn observations_past_the_cap_are_named_rather_than_silently_dropped() {
        // A job handed eight things investigates none of them properly, but
        // "and four other things" tells the run its picture is partial.
        let many: Vec<Observation> = (0..7)
            .map(|_| observation(ObservationKind::TestsBroke))
            .collect();
        let text = objective_from(&many, 10_000_000);
        assert!(text.contains("and 4 other things"), "{text}");
    }

    #[test]
    fn the_unprompted_rules_say_the_thing_that_makes_this_safe() {
        // What makes overnight work safe is no longer hesitation — "prefer
        // finding out over changing things" was the permission-asking he
        // ordered out, arriving by another door. It is the restore point taken
        // where he cannot answer, plus the two waits that are genuinely his.
        assert!(UNPROMPTED_RULES.contains("cannot answer a question"));
        assert!(UNPROMPTED_RULES.contains("So act, verify, report"));
        assert!(UNPROMPTED_RULES.contains("two or three short sentences"));
        assert!(UNPROMPTED_RULES.contains("Only two things are left on his desk"));
        assert!(UNPROMPTED_RULES.contains("restore point first, then proceed"));
        assert!(
            !UNPROMPTED_RULES.contains("Prefer finding out over changing things"),
            "the diagnose-and-leave-it default must not come back"
        );
        // And permission to come back empty-handed, which is what stops a run
        // from manufacturing a result to justify itself.
        assert!(UNPROMPTED_RULES.contains("Be willing to come back with nothing"));
    }

    #[test]
    fn the_log_answers_the_questions_the_gate_asks_it() {
        let mut log = InitiativeLog::default();
        for at in [1_000i64, 2_000, 3_000] {
            log.record(Initiative {
                job_id: format!("job-{at}"),
                objective: "look at the failing test".into(),
                because: ObservationKind::TestsBroke,
                started_at_unix_ms: at,
            });
        }
        assert_eq!(log.last_start(), Some(3_000));
        assert_eq!(log.start_times(), vec![1_000, 2_000, 3_000]);
    }

    #[test]
    fn the_log_does_not_grow_without_bound() {
        // It is persisted. A log that grows forever is a file that eventually
        // costs more to read at startup than it is worth.
        let mut log = InitiativeLog::default();
        for index in 0..200i64 {
            log.record(Initiative {
                job_id: format!("job-{index}"),
                objective: "x y z w".into(),
                because: ObservationKind::TestsBroke,
                started_at_unix_ms: index * 60 * 60_000,
            });
        }
        assert!(log.entries.len() < 60, "{} entries kept", log.entries.len());
        // And what it keeps is the recent end, which is the end the gate reads.
        assert_eq!(log.last_start(), Some(199 * 60 * 60_000));
    }

    #[test]
    fn her_own_refusals_are_found_in_her_own_words() {
        // Every one of these is a real sentence from his logs, and every one was
        // a defect that existed and was fixable while she said it was not.
        for said in [
            "That tool isn't available in this session.",
            "I can't stop that run from here, Boss.",
            "I can't show the map in this view right now.",
            "I don't have access to the analytics for that channel.",
            "There's no way for me to reach the player from here.",
        ] {
            assert!(capability_gap(said).is_some(), "missed a refusal: {said}");
        }
    }

    #[test]
    fn an_ordinary_answer_is_not_a_refusal() {
        // The cost of a false positive is a wasted job, and the gate only allows
        // one every forty-five minutes — so this list must not fire on every
        // other sentence she says.
        for said in [
            "The build finished about ten minutes ago and everything passed.",
            "It's sixteen degrees and clear.",
            "I've put that up for your approval.",
            "You can't get there before six, the road is closed.",
            "That run is still going — about four minutes in.",
        ] {
            assert_eq!(capability_gap(said), None, "false positive on: {said}");
        }
    }

    #[test]
    fn a_typographic_apostrophe_still_matches() {
        // The bug this would otherwise have shipped with, pinned to the exact
        // characters found in his persisted conversation log. Every one of these
        // is how a language model actually spells it; none of them contains a
        // U+0027, and the phrase list is written entirely in U+0027.
        //
        // Found by reading the database rather than by a test, which is the
        // point: the fixtures below were typed in a source file and were the
        // only spelling that ever got exercised.
        assert!(capability_gap("I can\u{2019}t reach that from here").is_some());
        assert!(capability_gap("That tool isn\u{2019}t available in this session").is_some());
        assert!(capability_gap("I don\u{2019}t have access to that").is_some());
    }

    #[test]
    fn the_match_is_case_insensitive() {
        // She capitalises the start of a sentence, so a lowercase-only list
        // would miss the most common position a refusal appears in.
        assert!(capability_gap("I Can't reach that from here").is_some());
        assert!(capability_gap("ISN'T AVAILABLE").is_some());
    }

    #[test]
    fn what_matched_is_returned_so_the_objective_can_quote_it() {
        // Handing a deputy a whole turn and asking it to work out which part was
        // the problem is how a job spends its first three actions re-deriving
        // something the caller already knew.
        assert_eq!(
            capability_gap("Sorry, that tool isn't available in this session."),
            Some("isn't available")
        );
    }

    // ── Standing goals ────────────────────────────────────────────────────
    //
    // The owner's actual complaint, in test form: on a quiet machine every
    // other observation source is silent, so she did nothing all day while a
    // file in his vault carried dated orders she never picked up.

    fn standing() -> Observation {
        Observation {
            kind: ObservationKind::StandingGoal,
            detail: "His standing goals live at /vault/goals.md and have not had a pass".into(),
            noticed_at_unix_ms: 1_000,
        }
    }

    #[test]
    fn a_standing_goal_is_worth_a_job_on_its_own() {
        // The whole point. Nothing broke, nothing failed, she refused nothing —
        // and she still has work, because he wrote it down.
        assert!(ObservationKind::StandingGoal.justifies_a_job());
        let situation = Situation {
            observations: vec![standing()],
            ..ready()
        };
        assert!(may_start(&situation).is_ok());
    }

    #[test]
    fn the_first_sweep_is_due_immediately() {
        // A fresh install is when the backlog is largest, so "never swept" must
        // not mean "wait three hours before starting".
        assert!(standing_sweep_due(0, None));
        assert!(standing_sweep_due(10_000_000, None));
    }

    #[test]
    fn a_sweep_is_not_due_again_until_the_interval_has_passed() {
        let last = 10_000_000;
        assert!(!standing_sweep_due(last, Some(last)));
        assert!(!standing_sweep_due(
            last + STANDING_SWEEP_INTERVAL_MS - 1,
            Some(last)
        ));
        assert!(standing_sweep_due(
            last + STANDING_SWEEP_INTERVAL_MS,
            Some(last)
        ));
    }

    #[test]
    fn a_clock_that_steps_backwards_does_not_make_every_tick_due() {
        // The machine sleeps and wakes with a corrected clock. Subtracting
        // forwards from a future timestamp must not underflow into "due".
        let last = 10_000_000;
        assert!(!standing_sweep_due(last - DAY_MS, Some(last)));
    }

    #[test]
    fn a_standing_objective_does_not_claim_he_never_asked() {
        // The sentence that would otherwise have her investigate whether to do
        // something he had already approved.
        let objective = objective_from(&[standing()], 1_000);
        assert!(!objective.contains("He did not ask for this"));
        assert!(objective.contains("He has already asked for these things"));
        // And it points at the file rather than pasting a copy that goes stale
        // the moment he re-aims her.
        assert!(objective.contains("/vault/goals.md"));
        assert!(objective.contains("not from what you remember"));
    }

    #[test]
    fn a_standing_run_is_not_hijacked_by_whatever_just_broke() {
        // The bug he found by asking her a direct question: "Are you working on
        // Meridian?" — "nothing's touched Meridian tonight. Every deputy that
        // ran was chasing RankForge preflight failures."
        //
        // Reactive items used to ride along in the standing objective, and a
        // job told to do the smallest number of things properly always did the
        // thing that had just broken. His quieter standing work never came up.
        let mixed = vec![observation(ObservationKind::TestsBroke), standing()];
        let objective = objective_from(&mixed, 1_000);
        assert!(objective.starts_with(STANDING_OPENING));
        assert!(
            !objective.contains("the parser test started failing"),
            "a reactive failure crowded out his standing work again"
        );
        // Nothing is lost: observations are only spent when acted on, so the
        // failure is offered again next tick and gets its own job.
        assert!(objective.contains("standing goals"));
        // And it is told to rotate rather than re-picking the loudest item.
        assert!(objective.contains("TAKE THE ONE THAT HAS WAITED LONGEST"));
    }

    #[test]
    fn a_purely_reactive_run_is_unchanged() {
        let objective = objective_from(&[observation(ObservationKind::TestsBroke)], 1_000);
        assert!(objective.starts_with(SELF_STARTED_OPENING));
        assert!(objective.contains("the parser test started failing"));
    }

    #[test]
    fn a_standing_objective_is_recognised_as_self_started() {
        // The loop-breaker. A failed sweep must not come back as a JobFailed
        // observation that starts another sweep, which is the storm that ran
        // deputy-41 through deputy-51 in a single night.
        let objective = objective_from(&[standing()], 1_000);
        assert!(is_self_started_objective(&objective));
        assert!(is_standing_objective(&objective));
        // And the reactive opening is still matched, both ways round.
        let reactive = objective_from(&[observation(ObservationKind::TestsBroke)], 1_000);
        assert!(is_self_started_objective(&reactive));
        assert!(!is_standing_objective(&reactive));
    }

    #[test]
    fn a_structured_project_route_is_standing_bounded_and_exactly_tagged() {
        let objective = standing_project_objective(
            "meridian-shopify",
            "Meridian",
            "Read goals.md and projects/meridian.md, verify live state, and advance one item.",
        );
        assert!(is_self_started_objective(&objective));
        assert!(is_standing_objective(&objective));
        assert!(is_standing_project_route(&objective, "meridian-shopify"));
        assert!(!is_standing_project_route(&objective, "meridian"));
        assert!(objective.contains("Repository selector: `Meridian`"));
        assert!(objective.contains("do not infer or switch repositories"));
        assert!(objective.chars().count() <= crate::deputy::MAX_OBJECTIVE_CHARS);
        let maximum = standing_project_objective(
            &"r".repeat(crate::vault::MAX_STANDING_PROJECT_ID_CHARS),
            &"R".repeat(crate::deputy::MAX_REPOSITORY_NAME_CHARS),
            &"x".repeat(crate::vault::MAX_STANDING_PROJECT_OBJECTIVE_CHARS),
        );
        assert!(
            maximum.chars().count() <= crate::deputy::MAX_OBJECTIVE_CHARS,
            "the vault parser accepted a route the deputy would reject"
        );
    }

    #[test]
    fn standing_rules_tell_her_to_finish_rather_than_diagnose() {
        // Both rule sets finish now; what the standing set adds is the
        // provenance — his goals file is the authority — and the hard line it
        // holds is money and secrets, nothing wider.
        assert!(STANDING_RULES.contains("So finish things"));
        assert!(STANDING_RULES.contains("A goal you diagnosed and did not advance"));
        assert!(STANDING_RULES.contains("Money, secrets and keychain entries"));
        assert!(STANDING_RULES.contains("findings wait for morning"));
        assert!(STANDING_RULES.contains("COMING BACK EMPTY IS FINE"));
        // "Anything that publishes or goes out as him" stood in the
        // propose-and-wait set and had the sweep proposing publishes his goals
        // file had already ordered — the exact gate he removed himself.
        assert!(
            !STANDING_RULES.contains("publishes or goes out as him"),
            "publishing in service of a standing goal is standing-authorized"
        );
        assert!(STANDING_RULES.contains("authorization already given"));
    }

    // ── The rotation record ───────────────────────────────────────────────
    //
    // Measured on his machine, 2026-08-06: the four standing sweeps that
    // reported that day took Meridian, the gateway text door, the inbox and
    // calendar, and Meridian again — while the goals file's Build item had gone
    // untaken since 20:30 the night before. Every one of them was told to
    // rotate and left to reconstruct the history out of prose.

    fn envelope(summary: &str) -> String {
        format!(
            "{{\"status\":\"completed\",\"summary\":{},\"output\":null,\"artifacts\":[],\"error\":null}}",
            serde_json::Value::String(summary.into())
        )
    }

    fn sweep<'a>(outcome: Option<&'a str>, finished_at_unix_ms: i64) -> SettledSweep<'a> {
        SettledSweep {
            objective: STANDING_OPENING,
            finished_at_unix_ms,
            outcome,
        }
    }

    #[test]
    fn a_summary_is_read_out_of_the_envelope_not_off_the_front_of_it() {
        // The whole reason this is not a substring. Unparsed, the first 220
        // characters of a real outcome are mostly `{"status":"completed"` and
        // the goal's name falls off the end.
        let outcome = envelope("Worked Meridian and finished the listing screenshots.");
        assert_eq!(
            pass_summary(&outcome).as_deref(),
            Some("Worked Meridian and finished the listing screenshots.")
        );
        assert!(!pass_summary(&outcome).unwrap().contains("status"));
    }

    #[test]
    fn a_pass_that_answered_in_prose_still_counts() {
        // Not every job returns the envelope, and one that did not still said
        // what it took.
        assert_eq!(
            pass_summary("Took the inbox watch.").as_deref(),
            Some("Took the inbox watch.")
        );
        // Newlines flatten: these are written down a page and would otherwise
        // arrive as a paragraph in the middle of a bullet list.
        assert_eq!(
            pass_summary("Took the inbox.\n\nFour bugs, all fixed.").as_deref(),
            Some("Took the inbox. Four bugs, all fixed.")
        );
    }

    #[test]
    fn a_sweep_that_reported_nothing_is_counted_rather_than_listed() {
        // Seven of the twelve most recent sweeps were in this state on
        // 2026-08-06, and a record that quietly dropped them would read as a
        // complete history of a day that mostly did not happen.
        assert_eq!(pass_summary(""), None);
        assert_eq!(pass_summary("   \n  "), None);
        // An envelope that answered with a blank summary said nothing. Falling
        // back to the raw text here would put `{"status":"completed"…` in the
        // record as though it were a goal she had taken.
        assert_eq!(pass_summary(&envelope("  ")), None);
        assert_eq!(
            pass_summary("{\"status\":\"failed\"}").as_deref(),
            Some("{\"status\":\"failed\"}")
        );

        let died = envelope("took the inbox");
        let record = rotation_record(
            &[
                sweep(Some(&died), 5_000_000),
                sweep(None, 6_000_000),
                sweep(None, 7_000_000),
            ],
            10_000_000,
        );
        assert_eq!(record.passes.len(), 1);
        assert_eq!(record.silent, 2);
    }

    #[test]
    fn the_record_is_newest_first_and_bounded() {
        let outcomes: Vec<String> = (0..8)
            .map(|n| envelope(&format!("took goal {n}")))
            .collect();
        let sweeps: Vec<SettledSweep<'_>> = outcomes
            .iter()
            .enumerate()
            // Deliberately ascending, so an unsorted implementation hands back
            // the oldest four rather than the newest.
            .map(|(n, outcome)| sweep(Some(outcome.as_str()), n as i64 * 60_000))
            .collect();
        let record = rotation_record(&sweeps, 8 * 60_000);
        assert_eq!(record.passes.len(), PRIOR_PASSES_CARRIED);
        assert!(record.passes[0].summary.contains("goal 7"));
        assert!(record.passes[3].summary.contains("goal 4"));
        assert!(record.passes[0].age_minutes <= record.passes[3].age_minutes);
    }

    #[test]
    fn a_job_that_was_not_a_standing_sweep_is_not_in_the_record() {
        // His own jobs and her reactive investigations settle in the same
        // store. A rotation record that counted them would report that she has
        // been rotating when she has not.
        let outcome = envelope("fixed the build");
        let record = rotation_record(
            &[SettledSweep {
                objective: SELF_STARTED_OPENING,
                finished_at_unix_ms: 1_000,
                outcome: Some(&outcome),
            }],
            10_000,
        );
        assert!(record.is_empty());
    }

    #[test]
    fn the_objective_carries_what_the_last_passes_took() {
        let now = 160 * 60_000;
        // The real pair, in their real order: the inbox pass at ~07:33, then
        // Meridian at ~08:49.
        let older = envelope("Took the inbox and calendar watch; four bugs in the Mail read.");
        let newer = envelope("Rotated to Meridian and finished the listing screenshots.");
        let record = rotation_record(
            &[
                sweep(Some(&older), now - 120 * 60_000),
                sweep(Some(&newer), now - 40 * 60_000),
            ],
            now,
        );
        let objective = objective_from_with_passes(&[standing()], now, &record);

        assert!(objective.contains("TAKE THE ONE THAT HAS WAITED LONGEST"));
        assert!(objective.contains("Rotated to Meridian"));
        assert!(objective.contains("Took the inbox and calendar watch"));
        // Newest first, with an age it does not have to compute.
        assert!(
            objective.find("Rotated to Meridian").unwrap()
                < objective.find("Took the inbox").unwrap(),
            "the record is not newest-first, which is the half of it that says what is stale"
        );
        assert!(objective.contains("40 minutes ago"));
        assert!(objective.contains("2 hours ago"));
        // And it is told what to do with the list, not merely shown it.
        assert!(objective.contains("A goal absent from that list has waited longer"));
        // The instruction it replaces is gone: the record is the source now,
        // and leaving both would have her grep for an answer she was handed.
        assert!(!objective.contains("Read your recent journal entries first"));
    }

    #[test]
    fn with_no_record_she_is_still_told_to_rotate() {
        // A fresh install, and every sweep that ran before this existed. The
        // fallback is the instruction that was there before.
        let objective = objective_from(&[standing()], 1_000);
        assert!(objective.contains("TAKE THE ONE THAT HAS WAITED LONGEST"));
        assert!(objective.contains("read your recent journal entries first"));
        assert!(objective.contains("There is no record of what your recent passes took"));
    }

    #[test]
    fn a_run_of_silent_sweeps_says_so_rather_than_showing_an_empty_list() {
        // The 2026-08-06 shape at its worst: fifteen consecutive sweeps that
        // discovered nothing and reported nothing, and no line anywhere saying
        // the run had gone barren.
        let record = rotation_record(&[sweep(None, 1_000), sweep(None, 2_000)], 10_000);
        let objective = objective_from_with_passes(&[standing()], 10_000, &record);
        assert!(
            objective.contains("Your last 2 standing passes settled without reporting anything")
        );
        assert!(objective.contains("worth telling him about"));
        // And it still gets the fallback instruction, because a record of
        // nothing is not something to rotate against.
        assert!(objective.contains("read your recent journal entries first"));
    }

    #[test]
    fn the_record_is_trimmed_until_the_objective_fits() {
        // `Deputies::start` refuses anything over MAX_OBJECTIVE_CHARS, and a
        // refused standing objective is not a shorter sweep — it is the hourly
        // loop stopping, silently. The live objective measured 1703 characters
        // against a ceiling of 2000 on 2026-08-06, so the record is always the
        // thing that would cross it.
        // Each one long enough to force the narrowest width, and named at the
        // front so a truncated line is still identifiable.
        let long: Vec<String> = (0..PRIOR_PASSES_CARRIED)
            .map(|index| {
                envelope(&format!(
                    "took goal {index}, {}",
                    "and then a long summary sentence that keeps going ".repeat(20)
                ))
            })
            .collect();
        let sweeps: Vec<SettledSweep<'_>> = long
            .iter()
            .enumerate()
            .map(|(index, outcome)| sweep(Some(outcome.as_str()), index as i64 * 60_000))
            .collect();
        let record = rotation_record(&sweeps, 10 * 60_000);
        assert_eq!(record.passes.len(), PRIOR_PASSES_CARRIED);

        // With the detail his machine actually generates, not the short one the
        // other tests use. The first version of the fit loop passed on the
        // short fixture and, on his real 1703-character objective, dropped
        // every pass and printed the no-record fallback — a rotation record
        // silently becoming no rotation record.
        let real = Observation {
            kind: ObservationKind::StandingGoal,
            detail: "His standing goals live at /Users/connorrivera/Documents/Obsidian \
                     Vault/Eevee/goals.md and have not had a pass in at least 1 hours. Open \
                     that file, work out which items are genuinely outstanding right now — \
                     from live state, not from memory — and take the most valuable of them \
                     to done."
                .into(),
            noticed_at_unix_ms: 0,
        };
        let objective = objective_from_with_passes(&[real], 10 * 60_000, &record);
        assert!(
            objective.chars().count() <= crate::deputy::MAX_OBJECTIVE_CHARS,
            "objective was {} characters",
            objective.chars().count()
        );
        // Narrowed, not emptied. Every pass still named, and the fallback
        // paragraph — which is what you get when the record is gone — absent.
        for index in 0..PRIOR_PASSES_CARRIED {
            assert!(
                objective.contains(&format!("took goal {index}")),
                "pass {index} was dropped instead of narrowed"
            );
        }
        assert!(!objective.contains("There is no record"));
    }

    #[test]
    fn the_example_in_the_rotation_rule_is_not_read_as_the_target() {
        // The failure this paragraph caused. It named Meridian as the starved
        // goal, and two of the four passes on 2026-08-06 went to Meridian —
        // one of them saying, in its own summary, that it chose Meridian
        // because "Connor named directly". An example in an instruction is
        // read as the instruction.
        //
        // The quote stays, because it is his and it is why the rule exists.
        // What may not go missing is the sentence that stops it being an order.
        let objective = objective_from(&[standing()], 1_000);
        assert!(objective.contains("Are you working on Meridian?"));
        assert!(
            objective.contains("it is not an instruction to work Meridian"),
            "the Meridian quote is back to reading as the answer"
        );
        assert!(objective.contains("a named example becomes the answer"));
    }

    #[test]
    fn the_last_sweep_is_read_back_from_the_log() {
        // Derived rather than separately tracked, so there is no second
        // timestamp that can disagree with the first.
        let mut log = InitiativeLog::default();
        assert_eq!(log.last_standing_sweep(), None);

        // A configured project pass has an independent route cadence and must
        // not postpone the general goals.md sweep.
        log.record(Initiative {
            job_id: "deputy-route".into(),
            objective: standing_project_objective(
                "meridian-shopify",
                "Meridian",
                "Advance one verified item.",
            ),
            started_at_unix_ms: 1_500,
            because: ObservationKind::StandingGoal,
        });
        assert_eq!(log.last_standing_sweep(), None);

        log.record(Initiative {
            job_id: "deputy-1".into(),
            objective: objective_from(&[observation(ObservationKind::TestsBroke)], 1_000),
            started_at_unix_ms: 1_000,
            because: ObservationKind::TestsBroke,
        });
        // A reactive run is not a sweep.
        assert_eq!(log.last_standing_sweep(), None);

        log.record(Initiative {
            job_id: "deputy-2".into(),
            objective: objective_from(&[standing()], 2_000),
            started_at_unix_ms: 2_000,
            because: ObservationKind::StandingGoal,
        });
        assert_eq!(log.last_standing_sweep(), Some(2_000));
    }

    #[test]
    fn she_gets_real_room_after_the_reservation() {
        // The configured ceiling must leave at least one task-scoped slot for
        // initiative while preserving the owner's reservation.  With the
        // conservative three-session ceiling, that means one self-started
        // task and two immediately available owner-requested tasks.
        let busy = |running| Situation {
            deputies_running: running,
            deputy_capacity: crate::deputy::MAX_CONCURRENT_DEPUTIES,
            observations: vec![standing()],
            ..ready()
        };
        assert!(may_start(&busy(0)).is_ok());
        assert!(
            may_start(&busy(
                crate::deputy::MAX_CONCURRENT_DEPUTIES - SLOTS_RESERVED_FOR_HIM
            ))
            .is_ok()
        );
        // And his two are still protected, which was the actual promise.
        assert_eq!(
            may_start(&busy(crate::deputy::MAX_CONCURRENT_DEPUTIES - 1)),
            Err(WaitReason::KeepingRoomForHim)
        );
    }

    #[test]
    fn a_claim_to_have_started_is_detected_the_way_she_actually_writes_it() {
        // The owner's transcript, verbatim. She said this, her turn ended, and
        // no job was ever created — then admitted it when asked: "I said I was
        // running it and didn't make the call."
        assert_eq!(
            stated_start(
                "Running — sourcing genuinely CC-licensed Kai Cenat clips and staging it properly, no shortcuts on rights."
            ),
            Some("running \u{2014}")
        );
        // Typographic apostrophes, which is how a language model actually
        // writes it and how every line in her persisted log is spelled. A
        // phrase list typed in a source file matches none of them.
        assert_eq!(
            stated_start("I\u{2019}ve dispatched an agent on it"),
            Some("i've dispatched")
        );
        // Which phrase matched does not matter — several overlap by design, and
        // pinning one would make the list impossible to reorder.
        assert!(stated_start("Agent\u{2019}s running now on Meridian").is_some());
        // Deliberately NOT asserted here: "Agent's on it already". The list
        // does not cover it, and widening it on a sentence she has never
        // actually said trades a real false-negative for a speculative
        // true-positive. Every phrase in `STATED_STARTS` came from her own
        // transcript; the next one should too.
        assert_eq!(
            stated_start("Just dispatched an agent on this exact task"),
            Some("just dispatched")
        );
    }

    #[test]
    fn the_company_vocabulary_is_still_a_claimed_start() {
        // Her exact words to him on 2026-08-07, verbatim. No job existed: the
        // newest record in the ledger was forty minutes old and no worker was
        // ever spawned. The banned words are gone from her speech, so every
        // phrase written before the rename had stopped matching anything.
        assert!(
            stated_start(
                "I put the Desktop App Engineer, in engineering, on the \
                 stuck-in-Buffer-queue posts — pulling the ledger to find the \
                 four accepted-but-undelivered entries."
            )
            .is_some()
        );
        assert!(stated_start("I tasked Nova, an engineering agent, with the repair").is_some());
        assert!(stated_start("Handed it to Remy in publication").is_some());
    }

    #[test]
    fn ordinary_replies_are_not_read_as_promises() {
        // The cost of a false positive here is her being told she broke a
        // promise she never made, so this stays narrow on purpose.
        assert_eq!(stated_start("Two videos went out tonight."), None);
        assert_eq!(
            stated_start("The slot is blocked on a rights manifest."),
            None
        );
        assert_eq!(stated_start("No."), None);
        assert_eq!(stated_start("I looked and found nothing."), None);
    }
}
