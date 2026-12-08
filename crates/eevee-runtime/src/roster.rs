//! Picking a specialist, or refusing to invent one.
//!
//! # The bug this closes
//!
//! Every standing pass and every unprompted job ran under one fixed identity —
//! `AgentId("deputy")` — no matter what the work actually was. RankForge
//! preflight, a Meridian test failure and inbox triage are three different
//! specialisms, and the roster at
//! `~/Library/Application Support/com.eevee.desktop/agents/ROSTER.json` names
//! roughly three hundred of them, each with a soul file the engine already
//! knows how to load (`agents/<id>.soul.md`, via `EEVEE_AGENT_ID` — see
//! `crates/eevee-agents/src/hermes.rs`). Nothing ever read the roster to
//! decide which one fit the job in front of her, so it did not matter how good
//! any individual persona was: none of them ever ran.
//!
//! # Why keyword matching and not a model call
//!
//! The alternative is asking a cheap model "which of these three hundred
//! descriptions fits this goal", which costs a round trip, costs money, and
//! can hallucinate a plausible-sounding department that has nothing to do with
//! the actual work. A description in the roster is already a bag of the
//! domain's own vocabulary — "PostgreSQL", "OAuth", "ffmpeg", "RAG pipeline" —
//! written by whoever built that persona specifically so it would be
//! recognisable. Matching the goal's own words against that vocabulary is
//! cheap, deterministic, testable without a network, and wrong in a way that
//! is easy to see and tune, rather than wrong in a way that sounds confident.
//!
//! # Why "no match" is a real outcome and not an error path with a default
//!
//! The owner's instruction was explicit: when nothing genuinely fits, say so
//! and refuse — do not silently hand the job to a generic identity, because
//! that generic handoff is the exact bug this module exists to end. So
//! [`classify`] returns [`RosterDecision::NoMatch`] rather than reaching for a
//! fallback id, and the caller is expected to say so out loud rather than
//! paper over it.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use eevee_actions::AgentId;
use serde::{Deserialize, Serialize};

/// One entry from `ROSTER.json`, as the file actually stores it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Persona {
    pub id: String,
    pub name: String,
    pub department: String,
    pub description: String,
}

/// The exact specialist identity attached to a durable deputy record.
///
/// This is deliberately a snapshot rather than an id that is looked up again
/// while the worker is running. A live roster edit may decide whether a new
/// job can start, but it must never silently change the identity of a job that
/// already has lineage on disk.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SpecialistAssignment {
    pub agent: AgentId,
    pub name: String,
    /// The department that specialist works in, snapshotted with the rest of
    /// the identity.
    ///
    /// Snapshotted rather than looked up later for the reason this whole struct
    /// is a snapshot: a live roster edit must never change the identity of a job
    /// that already has lineage on disk, and "which department did that come
    /// from" is part of the identity he is told.
    ///
    /// `default` because records written before this field existed are still on
    /// his machine. They deserialize with an empty department, and every
    /// owner-facing renderer treats empty as "do not claim one".
    #[serde(default)]
    pub department: String,
    pub reason: String,
    /// Whether the owner/host selected an exact roster id or free-form prose
    /// was classified lexically. Structured host routes must never be
    /// reclassified from their boilerplate on retry.
    #[serde(default)]
    pub source: SpecialistAssignmentSource,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecialistAssignmentSource {
    #[default]
    Lexical,
    HostConfigured,
    /// The conversational model selected an exact id returned by the bounded
    /// live-roster discovery tool. Unlike lexical routing, retries preserve
    /// this identity; unlike a standing host route, the choice is visible in
    /// the conversation tool receipt.
    ModelSelected,
}

/// A routing explanation is useful evidence, not an unbounded copy of the
/// objective or roster file.
pub const MAX_ROUTING_REASON_CHARS: usize = 400;

/// Bounds for the conversational roster-discovery surface. The complete
/// roster remains on disk; a model gets only the few candidates relevant to
/// its query, never a 270-person prompt dump.
pub const DEFAULT_SPECIALIST_SEARCH_LIMIT: usize = 5;
pub const MAX_SPECIALIST_SEARCH_LIMIT: usize = 8;
pub const MAX_SPECIALIST_SEARCH_QUERY_CHARS: usize = 240;
pub const MAX_SPECIALIST_MATCHED_TERMS: usize = 12;
pub const MAX_SPECIALIST_DESCRIPTION_CHARS: usize = 320;
pub const MAX_SPECIALIST_ID_CHARS: usize = 160;

/// Long enough for every shipped display name while preventing a malformed
/// runtime roster from inflating every deputy record.
const MAX_PERSONA_NAME_CHARS: usize = 160;

impl SpecialistAssignment {
    /// Convert a considered match into the bounded snapshot persisted with a
    /// deputy. A refusal has no assignment by construction.
    pub fn from_decision(decision: &RosterDecision) -> Option<Self> {
        let RosterDecision::Matched {
            agent,
            name,
            department,
            reason,
        } = decision
        else {
            return None;
        };
        Some(Self {
            agent: agent.clone(),
            name: name.clone(),
            department: department.clone(),
            reason: bound_routing_reason(reason),
            source: SpecialistAssignmentSource::Lexical,
        })
    }

    /// Resolve an exact host-configured id against the roster used for this
    /// dispatch. This is deliberately not a fallback: an absent id refuses.
    pub fn from_configured_id(
        agent_id: &str,
        reason: &str,
        roster: &[Persona],
    ) -> Result<Self, String> {
        let persona = roster
            .iter()
            .find(|persona| persona.id == agent_id)
            .ok_or_else(|| {
                format!("configured specialist {agent_id:?} is absent from the live roster")
            })?;
        Ok(Self {
            agent: AgentId(persona.id.clone()),
            name: persona.name.clone(),
            department: persona.department.clone(),
            reason: bound_routing_reason(reason),
            source: SpecialistAssignmentSource::HostConfigured,
        })
    }

    /// Resolve an exact id chosen from `agent__find_specialists` against the
    /// roster that is live at dispatch time. The display name is copied from
    /// that same record, so an id/name pair can never be invented by the
    /// caller or carried over from a stale discovery result.
    pub fn from_model_selected_id(agent_id: &str, roster: &[Persona]) -> Result<Self, String> {
        validate_specialist_id(agent_id)?;
        let persona = roster
            .iter()
            .find(|persona| persona.id == agent_id)
            .ok_or_else(|| {
                format!("selected specialist {agent_id:?} is absent from the live roster")
            })?;
        Ok(Self {
            agent: AgentId(persona.id.clone()),
            name: persona.name.clone(),
            department: persona.department.clone(),
            reason: bound_routing_reason(&format!(
                "the conversational dispatcher selected exact live roster id {} ({})",
                persona.id, persona.name
            )),
            source: SpecialistAssignmentSource::ModelSelected,
        })
    }

    /// How she names this specialist to the owner.
    ///
    /// "the Paid Media Auditor in paid media" — his instruction was "she needs
    /// to tell me the name of the agent she dispatched and the department the
    /// agent is in", and before this the only word any owner-facing sentence
    /// had for a dispatched specialist was "a deputy".
    ///
    /// Departments are stored as roster slugs (`paid-media`,
    /// `game-development`, `project-management`) because that is what
    /// `ROSTER.json` keys them by. Said aloud, a hyphen is a stumble, so it is
    /// spoken as a space here rather than corrected in the data — the slug is
    /// the identity and stays the identity.
    ///
    /// Falls back to the bare name when the department is empty, which is how
    /// records written before the field existed deserialize. A missing
    /// department is not worth inventing a placeholder for; the name alone is
    /// still a real answer to "who is on it".
    pub fn spoken(&self) -> String {
        let department = self.department.trim();
        if department.is_empty() {
            return self.name.clone();
        }
        format!("the {} in {}", self.name, department.replace('-', " "))
    }

    /// Prove that the same persisted specialist still genuinely matches the
    /// original objective in the live roster. Retries and restart recovery use
    /// this instead of re-routing to a different persona mid-lineage.
    pub fn remains_live_match(&self, goal_text: &str, roster: &[Persona]) -> Result<(), String> {
        if matches!(
            self.source,
            SpecialistAssignmentSource::HostConfigured | SpecialistAssignmentSource::ModelSelected
        ) {
            return match roster
                .iter()
                .find(|persona| persona.id == self.agent.as_str())
            {
                Some(persona) if persona.name == self.name => Ok(()),
                Some(persona) => Err(format!(
                    "the configured specialist {} changed identity from {:?} to {:?}",
                    self.agent, self.name, persona.name
                )),
                None => Err(format!(
                    "the configured specialist {} ({}) is no longer in the live roster",
                    self.agent, self.name
                )),
            };
        }
        match classify(goal_text, roster) {
            RosterDecision::Matched { agent, name, .. }
                if agent == self.agent && name == self.name =>
            {
                Ok(())
            }
            decision => Err(format!(
                "the durable specialist {} ({}) is no longer the live roster match: {}",
                self.agent,
                self.name,
                decision.describe()
            )),
        }
    }
}

/// Validate the canonical string form accepted at the conversational tool
/// boundary. Live membership is a separate check performed at dispatch.
pub fn validate_specialist_id(agent_id: &str) -> Result<(), String> {
    if agent_id.is_empty()
        || agent_id.chars().count() > MAX_SPECIALIST_ID_CHARS
        || !agent_id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || agent_id.starts_with('-')
        || agent_id.ends_with('-')
    {
        return Err(format!(
            "must be an exact 1-{MAX_SPECIALIST_ID_CHARS} character lowercase roster slug without surrounding hyphens"
        ));
    }
    Ok(())
}

pub fn bound_routing_reason(text: &str) -> String {
    bound_text(text, MAX_ROUTING_REASON_CHARS)
}

fn bound_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(4);
    format!("{} […]", text.chars().take(keep).collect::<String>())
}

/// Read the roster from the agents directory.
///
/// The file is not part of this repository — it lives under the app's
/// Application Support directory as a runtime data file the desktop app
/// writes, the same directory `agents/<id>.soul.md` and `ROSTER.md` live in.
/// So this has to be a runtime load, not a compile-time asset: a matcher that
/// assumed a shape it cannot see at build time would break the moment the
/// roster is regenerated with one more department.
///
/// Returns an empty roster rather than an error when the file is simply
/// missing — a machine that has never been given a roster should refuse every
/// classification for lack of a candidate, not crash the standing sweep that
/// was trying to use one. A malformed file (present but not valid JSON in the
/// expected shape) is still reported, because that is a real defect worth
/// seeing rather than a normal "not installed yet" state.
pub fn load_roster(agents_dir: &Path) -> Result<Vec<Persona>, String> {
    let path = agents_dir.join("ROSTER.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(format!("could not read {}: {error}", path.display()));
        }
    };
    let roster = serde_json::from_str::<Vec<Persona>>(&text)
        .map_err(|error| format!("{} did not parse as a roster: {error}", path.display()))?;
    validate_roster(&roster)
        .map_err(|error| format!("{} is not a valid roster: {error}", path.display()))?;
    Ok(roster)
}

fn validate_roster(roster: &[Persona]) -> Result<(), String> {
    let mut ids = HashSet::new();
    for persona in roster {
        let id = persona.id.trim();
        let name = persona.name.trim();
        let description = persona.description.trim();
        if id != persona.id || validate_specialist_id(id).is_err() {
            return Err(format!(
                "persona id {:?} is empty or not a canonical slug",
                persona.id
            ));
        }
        if !ids.insert(id) {
            return Err(format!("persona id {id:?} appears more than once"));
        }
        if name.is_empty() || name != persona.name || name.chars().count() > MAX_PERSONA_NAME_CHARS
        {
            return Err(format!("persona {id:?} has an invalid display name"));
        }
        // Several entries in the shipped roster have a trailing space after a
        // truncated prose description. Tokenization ignores it, so rejecting
        // the live roster over that cosmetic generator artifact would turn a
        // harmless byte into a total routing outage.
        if description.is_empty() {
            return Err(format!("persona {id:?} has an invalid description"));
        }
    }
    Ok(())
}

/// The default location `load_roster` reads from — the same
/// `~/Library/Application Support/com.eevee.desktop/agents` directory every
/// soul file and `.progress` record already lives in.
///
/// A thin wrapper rather than inlining `home_dir().join(...)` at every call
/// site, following the pattern this codebase already uses for the runtime
/// database path (`apps/desktop/src/scheduler_process.rs::default_runtime_database_path`).
pub fn default_agents_dir() -> Result<std::path::PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or_else(|| "HOME is not set".to_string())?;
    Ok(std::path::PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("com.eevee.desktop")
        .join("agents"))
}

/// Classify against the roster that exists on disk at this exact dispatch.
///
/// Callers deliberately do not cache this result: editing `ROSTER.json` must
/// affect the next job, while a job already on disk keeps its persisted
/// [`SpecialistAssignment`].
pub fn classify_live(goal_text: &str) -> Result<RosterDecision, String> {
    let agents_dir = default_agents_dir()?;
    let roster = load_roster(&agents_dir)?;
    Ok(classify(goal_text, &roster))
}

/// The outcome of trying to route one piece of work to a specialist.
///
/// Both branches carry a reason in plain prose, because both get written into
/// the durable dispatch record — a matched decision is not self-explanatory
/// either. "engineering-database-optimizer, because the goal mentions
/// PostgreSQL and query plans" is worth exactly as much on the record as the
/// refusal is.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RosterDecision {
    /// A specialist whose description genuinely matches the work.
    Matched {
        agent: AgentId,
        /// The persona's display name, carried so a reader of the durable
        /// record does not have to cross-reference the id against the
        /// roster file to know what "engineering-database-optimizer" is.
        name: String,
        /// Which department that persona belongs to, carried for exactly the
        /// same reason as `name` and added when the owner asked to be told it:
        /// "she needs to tell me the name of the agent she dispatched and the
        /// department the agent is in". Two hundred and seventy specialists
        /// across eighteen departments is a company, and "a deputy" is not an
        /// answer to "who is on it".
        department: String,
        /// Which words matched and against what description, in plain
        /// language — the part that is likely to need tuning later, so it
        /// has to be legible to a human reading the job record, not just to
        /// this module's own tests.
        reason: String,
    },
    /// Nothing in the roster genuinely fits. Not an error — a considered
    /// answer that must not be papered over with a generic identity.
    NoMatch { reason: String },
}

impl RosterDecision {
    /// The `AgentId` to dispatch under, when there is one.
    pub fn agent(&self) -> Option<&AgentId> {
        match self {
            Self::Matched { agent, .. } => Some(agent),
            Self::NoMatch { .. } => None,
        }
    }

    /// One line for a log or an objective: what was decided and why.
    pub fn describe(&self) -> String {
        match self {
            Self::Matched {
                agent,
                name,
                department,
                reason,
            } => {
                format!(
                    "routed to {} ({name}, {department}) — {reason}",
                    agent.as_str()
                )
            }
            Self::NoMatch { reason } => format!("no specialist fits — {reason}"),
        }
    }
}

/// How much weighted word overlap a persona's description needs, against one
/// goal, before that persona is considered a real match rather than noise.
///
/// Calibrated against the real roster (~270 entries as shipped) rather than
/// picked in the abstract: a goal that plainly names its domain — "PostgreSQL
/// query plan", "CI/CD pipeline automation" — clears this with room to
/// spare, while goals sharing only incidental vocabulary with the nearest
/// candidate do not. See [`classify`]'s doc comment for the worked examples
/// this was tuned against.
const MIN_SCORE_TO_MATCH: f64 = 2.2;

/// The fewest DISTINCT words a match may rest on.
///
/// Document-frequency weighting alone is not enough: a word that is rare
/// across the roster is not necessarily meaningful in the goal that used it.
/// "right now", "clear the backlog" and "auth" (as in "before the scheduled
/// slot, checking spacing, sources and channel auth") each contain one word
/// that happens to be rare in the shipped roster's vocabulary — RAG Pipeline
/// Engineer's "right", UX Architect's "clear", API Platform Engineer's
/// "auth" — and none of the three goals were actually about that persona's
/// specialism. A real match names its domain in more than one word; nobody
/// writes a goal about database indexing and uses exactly one word an
/// optimizer's description also happens to contain.
const MIN_DISTINCT_WORDS_TO_MATCH: usize = 2;

/// How much a department's own vocabulary adds on top of its best seat.
const OWNED_VOCABULARY_WEIGHT: f64 = 0.4;

/// The ceiling on that bonus, so breadth can never overrule a clear match.
const MAX_OWNED_VOCABULARY: f64 = 6.0;

/// Words too common in both goals and descriptions to mean anything on their
/// own. Matching on these alone is how a matcher convinces itself that
/// "fix the build" routes to whichever persona happens to say "build" in an
/// unrelated sense.
///
/// This list is a second line of defence, not the primary one — the primary
/// defence is [`word_weight`], which discounts any word in proportion to how
/// many roster descriptions already contain it, so a common word is weak
/// evidence even if it slips past this filter. What earns a place here
/// specifically is filler that is common in *goal prose* (task-planning
/// verbs, pronouns, connective tissue) rather than in the roster itself, so
/// document-frequency weighting alone would not discount it — "anything",
/// for instance, is rare across roster descriptions (so IDF alone would call
/// it distinctive) but carries no domain meaning at all.
const STOP_WORDS: &[&str] = &[
    "a",
    "an",
    "the",
    "and",
    "or",
    "but",
    "for",
    "with",
    "without",
    "from",
    "into",
    "onto",
    "this",
    "that",
    "these",
    "those",
    "it",
    "its",
    "his",
    "her",
    "he",
    "she",
    "you",
    "your",
    "of",
    "in",
    "on",
    "to",
    "is",
    "are",
    "be",
    "been",
    "being",
    "do",
    "does",
    "did",
    "not",
    "no",
    "any",
    "all",
    "one",
    "two",
    "some",
    "own",
    "than",
    "then",
    "so",
    "as",
    "at",
    "by",
    "up",
    "out",
    "about",
    "over",
    "after",
    "before",
    "again",
    "once",
    "there",
    "here",
    "when",
    "where",
    "why",
    "how",
    "what",
    "which",
    "who",
    "whom",
    "will",
    "would",
    "should",
    "could",
    "can",
    "may",
    "might",
    "must",
    "goal",
    "goals",
    "work",
    "working",
    "worked",
    "task",
    "tasks",
    "job",
    "jobs",
    "item",
    "items",
    "thing",
    "things",
    "anything",
    "everything",
    "something",
    "nothing",
    "check",
    "handle",
    "look",
    "find",
    "make",
    "get",
    "go",
    "run",
    "take",
    "advance",
    "verify",
    "verified",
    "read",
    "open",
    "write",
    "done",
    "outstanding",
    "genuinely",
    "actually",
    "still",
    "already",
    "real",
    "time",
    "ask",
    "asking",
    "wait",
    "waiting",
    "connor",
    "his",
];

/// Split into lowercase word tokens, dropping punctuation and stop words.
fn tokenize(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| word.len() >= 3)
        .filter(|word| !STOP_WORDS.contains(word))
        .map(str::to_string)
        .collect()
}

/// How many roster descriptions contain each word, once per description.
///
/// This is the whole fix for the failure length-based weighting had: a long
/// word is not automatically a rare one. "anything" is nine characters and
/// appears in exactly one description in the shipped roster; "integration"
/// is twelve characters and appears in dozens. A matcher that scored both as
/// "long, therefore specific" would treat them the same. Document frequency
/// does not — the rarer word across the roster genuinely is the more
/// specific one, which is the actual property this module wants to reward.
fn document_frequencies(roster: &[Persona]) -> HashMap<String, usize> {
    let mut frequencies: HashMap<String, usize> = HashMap::new();
    for persona in roster {
        let mut seen = std::collections::HashSet::new();
        for word in tokenize(&persona.description) {
            if seen.insert(word.clone()) {
                *frequencies.entry(word).or_insert(0) += 1;
            }
        }
    }
    frequencies
}

/// How much one shared word is worth, given how many roster descriptions
/// contain it.
///
/// A word that appears in one description out of two hundred and seventy is
/// almost certainly the reason that description was written — a domain term
/// like "PostgreSQL" or "OAuth". A word in fifty of them ("system",
/// "specialist", "expert") describes the roster in general and says nothing
/// about which entry fits this particular goal. The floor of `1.0` at the
/// most common end keeps a word that appears everywhere from ever counting
/// as negative evidence; it simply contributes almost nothing.
fn word_weight(word: &str, document_count: usize, roster_size: usize) -> f64 {
    if roster_size == 0 {
        return 0.0;
    }
    let frequency = document_count.max(1) as f64 / roster_size as f64;
    // log2(1/frequency), floored at 1.0. A word in every description scores
    // ~1.0; a word in 1 of 270 scores ~8.1; the length-based floor below
    // keeps very short words (which collide across unrelated domains more
    // often, "api", "app", "sql") from being over-trusted purely because
    // they happen to be rare in this particular roster snapshot.
    let rarity = (1.0 / frequency).log2().max(1.0);
    if word.chars().count() <= 3 {
        rarity.min(2.0)
    } else {
        rarity
    }
}

/// Words that name a SYSTEM rather than a skill, and the team that owns it.
///
/// # Why a declared table beats inference here
///
/// The scorer below already tries to work ownership out on its own, by asking
/// which department uses a word most exclusively. That is the right instinct
/// and it keeps losing to a specific failure: a word that names one team's
/// machinery is also ordinary English that other teams say in passing.
///
/// It cost a live slot on 2026-08-10. He asked for the 13:20 publishing slot to
/// be swapped from KSI to CoryxKenshin. "Swap", "rotation" and "schedule" are
/// Analytics vocabulary as much as anyone's, so the job went to an Analytics
/// seat, which had no business touching the publication state files, could not
/// write them, and reported back that macOS had blocked it. He watched her do
/// it twice: "It just keeps dispatching the wrong team, this cannot happen."
///
/// The words below are different in kind from the ones the scorer weighs. A
/// slot, a cadence, an upload, Buffer — these do not describe an activity that
/// several teams might perform. They name one pipeline, and whoever owns that
/// pipeline owns any job that mentions it, however the request is phrased.
///
/// Kept deliberately short. Every entry is a place inference has actually
/// failed, not a guess at where it might; a long table would quietly become the
/// router and the roster would stop mattering.
const SYSTEM_OWNERS: &[(&str, &str)] = &[
    // The publishing pipeline. All of these name state files and a schedule
    // that exactly one team maintains.
    ("slot", "Publication"),
    ("slots", "Publication"),
    ("cadence", "Publication"),
    ("publish", "Publication"),
    ("publishing", "Publication"),
    ("publication", "Publication"),
    ("upload", "Publication"),
    ("uploads", "Publication"),
    ("buffer", "Publication"),
    ("tiktok", "Publication"),
    ("youtube", "Publication"),
    ("caption", "Publication"),
    ("rankforge", "Publication"),
];

/// The department that owns the system this goal is about, if any.
///
/// Returns `None` for the ordinary case — a goal that names no particular
/// pipeline — and the lexical scorer then decides exactly as before.
fn system_owner(goal_words: &HashSet<String>) -> Option<&'static str> {
    SYSTEM_OWNERS
        .iter()
        .find(|(term, _)| goal_words.contains(*term))
        .map(|(_, department)| *department)
}

/// Pick the roster entry whose description best matches this goal text, or
/// decide that nothing genuinely does.
///
/// # What "genuinely fits" means here
///
/// The candidate with the highest weighted word overlap wins, provided that
/// overlap clears [`MIN_SCORE_TO_MATCH`] — a floor meant to separate "this
/// goal is plainly about the thing this persona is expert in" from "one
/// common word happened to appear in both". Below the floor, the honest
/// answer is that nothing in the roster was written with this goal in mind,
/// and [`RosterDecision::NoMatch`] says exactly that rather than reaching for
/// whichever candidate scored highest among a field of irrelevant ones.
///
/// Ties are broken by roster order, which is alphabetical by id — arbitrary,
/// but stable, which matters more here: the same goal text should route the
/// same way on every pass rather than depending on hash iteration order.
///
/// # Worked examples this was tuned against
///
/// - "The RankForge PostgreSQL query plan for listings is slow, investigate
///   the schema and indexing strategy" → `engineering-database-optimizer`,
///   on "postgresql", "query", "schema", "indexing".
/// - "Triage the inbox and calendar for anything overdue" → refused. The
///   only prior overlap this produced before `anything` was added to
///   [`STOP_WORDS`] was a false match on that one filler word; with it
///   removed there is no real candidate.
/// - "Water the plants and check the mail" → refused. Nothing in the roster
///   is about gardening or the postal service.
pub fn classify(goal_text: &str, roster: &[Persona]) -> RosterDecision {
    if roster.is_empty() {
        return RosterDecision::NoMatch {
            reason: "the roster is empty or has not been loaded, so there is nothing to route to"
                .to_string(),
        };
    }
    let goal_words: HashSet<String> = tokenize(goal_text).into_iter().collect();
    if goal_words.is_empty() {
        return RosterDecision::NoMatch {
            reason: "the goal text carried no words specific enough to match against a persona"
                .to_string(),
        };
    }

    // A goal that names a pipeline goes to the team that owns the pipeline,
    // and the scoring below then only chooses WHICH of them — never whether.
    //
    // Narrowed rather than forced: if that department has nobody on the live
    // roster the field opens back up, because refusing to route at all would
    // be worse than routing imperfectly, and a department can be empty while
    // the roster is being regenerated.
    let owning = system_owner(&goal_words);
    let owned_seats: Vec<Persona>;
    let mut narrowed_to_owner = false;
    let roster = match owning {
        Some(department) => {
            owned_seats = roster
                .iter()
                .filter(|persona| persona.department.eq_ignore_ascii_case(department))
                .cloned()
                .collect();
            if owned_seats.is_empty() {
                roster
            } else {
                narrowed_to_owner = true;
                owned_seats.as_slice()
            }
        }
        None => roster,
    };

    let frequencies = document_frequencies(roster);
    let roster_size = roster.len();

    // Score every seat, then let the DEPARTMENT settle it before the person.
    //
    // Reading one description at a time lets a single incidental word decide
    // the route: an Ads seat that content-hash caches rendered text outscored
    // the Meridian seat that owns the analytics cache on the word "cache",
    // and the job left the right team entirely.
    let mut scored: Vec<(f64, &Persona, Vec<&str>)> = Vec::new();
    for persona in roster {
        let description_words: HashSet<String> =
            tokenize(&persona.description).into_iter().collect();
        let mut score = 0.0;
        let mut matched: Vec<&str> = Vec::new();
        for goal_word in &goal_words {
            if description_words.contains(goal_word) {
                let document_count = frequencies.get(goal_word).copied().unwrap_or(1);
                score += word_weight(goal_word, document_count, roster_size);
                matched.push(goal_word.as_str());
            }
        }
        if score > 0.0 {
            scored.push((score, persona, matched));
        }
    }

    let mut departments_per_word: HashMap<&str, HashSet<&str>> = HashMap::new();
    let mut department_words: HashMap<&str, HashSet<&str>> = HashMap::new();
    let mut best_in_department: HashMap<&str, f64> = HashMap::new();
    for (score, persona, matched) in &scored {
        let department = persona.department.as_str();
        let best = best_in_department.entry(department).or_insert(0.0);
        *best = best.max(*score);
        for word in matched {
            departments_per_word
                .entry(word)
                .or_default()
                .insert(department);
            department_words.entry(department).or_default().insert(word);
        }
    }
    // Magnitude decides, owned vocabulary breaks ties: a word every team says
    // argues softly, one only this team says argues loudly.
    let leading_department = department_words
        .iter()
        .map(|(department, words)| {
            let owned: f64 = words
                .iter()
                .map(|word| {
                    let document_count = frequencies.get(*word).copied().unwrap_or(1);
                    let spread = departments_per_word
                        .get(*word)
                        .map_or(1, |departments| departments.len().max(1));
                    word_weight(word, document_count, roster_size) / spread as f64
                })
                .sum();
            let best = best_in_department.get(*department).copied().unwrap_or(0.0);
            (
                *department,
                best + OWNED_VOCABULARY_WEIGHT * owned.min(MAX_OWNED_VOCABULARY),
            )
        })
        .max_by(|left, right| {
            left.1
                .partial_cmp(&right.1)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(department, _)| department);

    let best = scored
        .into_iter()
        .filter(|(_, persona, _)| {
            leading_department.is_none_or(|department| persona.department == department)
        })
        .max_by(|left, right| {
            left.0
                .partial_cmp(&right.0)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

    // Two distinct terms, unless the department was already established.
    //
    // The two-term rule exists to stop her guessing a SPECIALISM from one
    // incidental word. When a pipeline term narrowed the field, the department
    // is not a guess any more — it was named — and the only remaining question
    // is which seat on that team takes it. Holding the full bar there turns a
    // known-correct department into `NoMatch`, which is how "swap the 13:20
    // slot" ended up routed by whatever else the sentence happened to say.
    //
    // One term is still required. Zero would route on the pipeline word alone
    // and pick an arbitrary seat.
    let distinct_needed = if narrowed_to_owner {
        1
    } else {
        MIN_DISTINCT_WORDS_TO_MATCH
    };
    match best {
        Some((score, persona, matched))
            if score >= MIN_SCORE_TO_MATCH
                && matched.iter().copied().collect::<HashSet<_>>().len() >= distinct_needed =>
        {
            let mut words = matched;
            words.sort_unstable();
            words.dedup();
            RosterDecision::Matched {
                agent: AgentId(persona.id.clone()),
                name: persona.name.clone(),
                department: persona.department.clone(),
                reason: format!(
                    "the goal shares {} with {}'s description: {}",
                    if words.len() == 1 {
                        "this word"
                    } else {
                        "these words"
                    },
                    persona.name,
                    words.join(", ")
                ),
            }
        }
        Some((score, persona, matched)) => RosterDecision::NoMatch {
            reason: format!(
                "the closest candidate was {} ({}), but the overlap was too thin to call it a \
                 genuine match (score {score:.1}, {} distinct meaningful term{}, required \
                 {distinct_needed}) — routing to it would be guessing a specialism \
                 the goal never actually named",
                persona.id,
                persona.name,
                matched.iter().copied().collect::<HashSet<_>>().len(),
                if matched.iter().copied().collect::<HashSet<_>>().len() == 1 {
                    ""
                } else {
                    "s"
                },
            ),
        },
        None => RosterDecision::NoMatch {
            reason: "no persona in the roster shares any specific vocabulary with this goal"
                .to_string(),
        },
    }
}

/// Build a lookup from id to persona, for callers that already have a
/// [`RosterDecision`] and want the full record back (e.g. to show the
/// description in a log line rather than just the id).
pub fn index_by_id(roster: &[Persona]) -> HashMap<&str, &Persona> {
    roster
        .iter()
        .map(|persona| (persona.id.as_str(), persona))
        .collect()
}

/// One bounded live-roster candidate exposed to the conversational model.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SpecialistCandidate {
    pub specialist_id: String,
    pub name: String,
    pub department: String,
    pub description: String,
    pub matched_terms: Vec<String>,
}

fn persona_search_text(persona: &Persona) -> String {
    format!(
        "{} {} {} {}",
        persona.id.replace('-', " "),
        persona.name,
        persona.department,
        persona.description
    )
}

/// Return only the best few roster records related to a bounded natural
/// language query. Discovery deliberately has no match threshold: it offers
/// candidates for the model to judge, while dispatch still refuses unless the
/// caller either chooses one exact returned id or the lexical classifier finds
/// a genuine two-term match.
pub fn find_specialists(
    query: &str,
    roster: &[Persona],
    limit: usize,
) -> Result<Vec<SpecialistCandidate>, String> {
    let query = query.trim();
    if query.is_empty() || query.chars().count() > MAX_SPECIALIST_SEARCH_QUERY_CHARS {
        return Err(format!(
            "query must contain 1-{MAX_SPECIALIST_SEARCH_QUERY_CHARS} characters"
        ));
    }
    if !(1..=MAX_SPECIALIST_SEARCH_LIMIT).contains(&limit) {
        return Err(format!(
            "limit must be between 1 and {MAX_SPECIALIST_SEARCH_LIMIT}"
        ));
    }
    let query_words: HashSet<String> = tokenize(query).into_iter().collect();
    if query_words.is_empty() {
        return Err("query must contain at least one meaningful search term".to_string());
    }

    let mut frequencies: HashMap<String, usize> = HashMap::new();
    let searchable_words: Vec<HashSet<String>> = roster
        .iter()
        .map(|persona| {
            let words: HashSet<String> = tokenize(&persona_search_text(persona))
                .into_iter()
                .collect();
            for word in &words {
                *frequencies.entry(word.clone()).or_insert(0) += 1;
            }
            words
        })
        .collect();

    let roster_size = roster.len();
    let mut ranked: Vec<(f64, &Persona, Vec<String>)> = roster
        .iter()
        .zip(searchable_words)
        .filter_map(|(persona, words)| {
            let mut matched: Vec<String> = query_words
                .iter()
                .filter(|word| words.contains(*word))
                .cloned()
                .collect();
            if matched.is_empty() {
                return None;
            }
            matched.sort_unstable();
            matched.dedup();
            let score = matched
                .iter()
                .map(|word| {
                    word_weight(
                        word,
                        frequencies.get(word).copied().unwrap_or(1),
                        roster_size,
                    )
                })
                .sum::<f64>();
            Some((score, persona, matched))
        })
        .collect();
    ranked.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.1.id.cmp(&right.1.id))
    });

    Ok(ranked
        .into_iter()
        .take(limit)
        .map(|(_, persona, mut matched_terms)| {
            matched_terms.truncate(MAX_SPECIALIST_MATCHED_TERMS);
            SpecialistCandidate {
                specialist_id: persona.id.clone(),
                name: persona.name.clone(),
                department: persona.department.clone(),
                description: bound_text(
                    persona.description.trim(),
                    MAX_SPECIALIST_DESCRIPTION_CHARS,
                ),
                matched_terms,
            }
        })
        .collect())
}

/// Search the roster that is live for this exact tool call.
pub fn find_specialists_live(
    query: &str,
    limit: usize,
) -> Result<Vec<SpecialistCandidate>, String> {
    let agents_dir = default_agents_dir()?;
    let roster = load_roster(&agents_dir)?;
    find_specialists(query, &roster, limit)
}

/// One department of the live roster, summarised. The full roster runs to
/// hundreds of personas, so "show me the team" can never be a search result —
/// it is this: every department, its head-count, and a few real names.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DepartmentOverview {
    pub department: String,
    pub specialists: usize,
    pub examples: Vec<String>,
}

pub const MAX_OVERVIEW_EXAMPLE_NAMES: usize = 3;

/// The whole company at a glance, largest department first.
///
/// This exists because an empty `find_specialists` query used to be an error,
/// and the one time the model reached for it bare was precisely when she was
/// asked about her team as a whole — the failure surfaced to the owner as
/// "there was an issue with our agents". An unfiltered look at the roster is a
/// legitimate question with a bounded answer, so it gets one.
pub fn roster_overview(roster: &[Persona]) -> Vec<DepartmentOverview> {
    let mut departments: Vec<DepartmentOverview> = Vec::new();
    for persona in roster {
        match departments
            .iter_mut()
            .find(|entry| entry.department == persona.department)
        {
            Some(entry) => {
                entry.specialists += 1;
                if entry.examples.len() < MAX_OVERVIEW_EXAMPLE_NAMES {
                    entry
                        .examples
                        .push(bound_text(persona.name.trim(), MAX_PERSONA_NAME_CHARS));
                }
            }
            None => departments.push(DepartmentOverview {
                department: persona.department.clone(),
                specialists: 1,
                examples: vec![bound_text(persona.name.trim(), MAX_PERSONA_NAME_CHARS)],
            }),
        }
    }
    departments.sort_by(|left, right| {
        right
            .specialists
            .cmp(&left.specialists)
            .then_with(|| left.department.cmp(&right.department))
    });
    departments
}

/// The overview of the roster that is live for this exact tool call.
pub fn roster_overview_live() -> Result<Vec<DepartmentOverview>, String> {
    let agents_dir = default_agents_dir()?;
    let roster = load_roster(&agents_dir)?;
    Ok(roster_overview(&roster))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roster() -> Vec<Persona> {
        vec![
            Persona {
                id: "engineering-database-optimizer".to_string(),
                name: "Database Optimizer".to_string(),
                department: "engineering".to_string(),
                description: "Expert database specialist focusing on schema design, query \
                    optimization, indexing strategies, and performance tuning for PostgreSQL, \
                    MySQL, and modern databases."
                    .to_string(),
            },
            Persona {
                id: "engineering-code-reviewer".to_string(),
                name: "Code Reviewer".to_string(),
                department: "engineering".to_string(),
                description: "Expert code reviewer who provides constructive, actionable \
                    feedback focused on correctness, maintainability, security, and \
                    performance."
                    .to_string(),
            },
            Persona {
                id: "engineering-devops-automator".to_string(),
                name: "DevOps Automator".to_string(),
                department: "engineering".to_string(),
                description: "Expert DevOps engineer specializing in infrastructure \
                    automation, CI/CD pipeline development, and cloud operations."
                    .to_string(),
            },
        ]
    }

    #[test]
    fn the_overview_groups_by_department_largest_first_with_bounded_examples() {
        let mut personas = roster();
        personas.push(Persona {
            id: "design-ui-designer".to_string(),
            name: "UI Designer".to_string(),
            department: "design".to_string(),
            description: "Interfaces.".to_string(),
        });
        personas.push(Persona {
            id: "engineering-backend-architect".to_string(),
            name: "Backend Architect".to_string(),
            department: "engineering".to_string(),
            description: "Services.".to_string(),
        });

        let overview = roster_overview(&personas);
        assert_eq!(overview.len(), 2);
        assert_eq!(overview[0].department, "engineering");
        assert_eq!(overview[0].specialists, 4);
        // Four engineers, but the examples stay a taste rather than a dump.
        assert_eq!(overview[0].examples.len(), MAX_OVERVIEW_EXAMPLE_NAMES);
        assert_eq!(overview[1].department, "design");
        assert_eq!(overview[1].specialists, 1);
        assert_eq!(overview[1].examples, vec!["UI Designer".to_string()]);
    }

    #[test]
    fn an_empty_roster_overview_is_empty_not_an_error() {
        assert!(roster_overview(&[]).is_empty());
    }

    #[test]
    fn an_empty_owning_department_reopens_the_field_rather_than_refusing() {
        // A department can be empty while the roster regenerates. Refusing to
        // route at all would be worse than routing imperfectly.
        let roster = vec![Persona {
            id: "runtime-1".into(),
            name: "Atlas".into(),
            department: "Runtime".into(),
            description: "Slot execution, upload plumbing and the publishing \
                          worker on this machine."
                .into(),
        }];
        assert!(
            matches!(
                classify("check the slot upload plumbing", &roster),
                RosterDecision::Matched { .. }
            ),
            "with no Publication seat it must still route"
        );
    }

    #[test]
    fn a_goal_that_clearly_matches_a_persona_routes_to_it() {
        let decision = classify(
            "The RankForge PostgreSQL query plan for the listings table is slow again — \
             investigate the indexing strategy and fix the schema.",
            &roster(),
        );
        match decision {
            RosterDecision::Matched { agent, .. } => {
                assert_eq!(agent.as_str(), "engineering-database-optimizer");
            }
            other => panic!("expected a match, got {other:?}"),
        }
    }

    #[test]
    fn a_goal_that_matches_nothing_is_refused_not_defaulted() {
        // Deliberately outside every persona's vocabulary in this fixture
        // roster — no database, review, or CI/CD words at all.
        let decision = classify(
            "Water the plants and check whether the mail arrived today.",
            &roster(),
        );
        assert!(
            matches!(decision, RosterDecision::NoMatch { .. }),
            "a goal with no real vocabulary overlap must not be routed anywhere: {decision:?}"
        );
    }

    #[test]
    fn weak_overlap_on_generic_words_alone_is_still_a_refusal() {
        // Shares only very common short words with the CI/CD description
        // ("and", "for" are stop words; "the" too) — nothing specific enough
        // to justify a route.
        let decision = classify("Do the thing for him.", &roster());
        assert!(matches!(decision, RosterDecision::NoMatch { .. }));
    }

    #[test]
    fn repeating_one_rare_word_does_not_turn_it_into_two_terms() {
        let decision = classify("PostgreSQL PostgreSQL PostgreSQL PostgreSQL", &roster());
        assert!(
            matches!(decision, RosterDecision::NoMatch { .. }),
            "one distinct word must remain one piece of evidence: {decision:?}"
        );
    }

    #[test]
    fn an_empty_roster_refuses_rather_than_panicking() {
        let decision = classify("fix the postgresql indexing", &[]);
        assert!(matches!(decision, RosterDecision::NoMatch { .. }));
    }

    #[test]
    fn the_reason_names_the_agent_and_the_matched_words() {
        let decision = classify(
            "CI/CD pipeline automation is broken, the cloud infrastructure deploy failed.",
            &roster(),
        );
        match &decision {
            RosterDecision::Matched { reason, name, .. } => {
                assert_eq!(name, "DevOps Automator");
                assert!(reason.contains("infrastructure") || reason.contains("automation"));
            }
            other => panic!("expected a match, got {other:?}"),
        }
    }

    #[test]
    fn a_specialist_is_named_to_him_with_its_department() {
        // His instruction: "she needs to tell me the name of the agent she
        // dispatched and the department the agent is in". Before this the only
        // word any owner-facing sentence had was "a deputy", for a company of
        // 270 specialists across 18 departments.
        let assignment = SpecialistAssignment {
            agent: AgentId("paid-media-auditor".into()),
            name: "Paid Media Auditor".into(),
            department: "paid-media".into(),
            reason: "r".into(),
            source: SpecialistAssignmentSource::Lexical,
        };
        // The slug is the identity and stays the identity; the hyphen is only
        // a stumble when it is said out loud.
        assert_eq!(assignment.spoken(), "the Paid Media Auditor in paid media");
        assert_eq!(assignment.department, "paid-media");
    }

    #[test]
    fn a_record_written_before_departments_still_names_its_agent() {
        // Records already on his machine deserialize with an empty department.
        // The name alone is still a real answer to "who is on it" — better than
        // inventing a placeholder department, and far better than "a deputy".
        let stored = r#"{"agent":"engineering-ai-engineer","name":"AI Engineer","reason":"r","source":"lexical"}"#;
        let assignment: SpecialistAssignment = serde_json::from_str(stored).unwrap();
        assert_eq!(assignment.department, "");
        assert_eq!(assignment.spoken(), "AI Engineer");
    }

    #[test]
    fn describe_reads_as_one_line_for_a_log() {
        let matched = RosterDecision::Matched {
            agent: AgentId("engineering-code-reviewer".to_string()),
            name: "Code Reviewer".to_string(),
            department: "engineering".to_string(),
            reason: "the goal shares these words with Code Reviewer's description: review, \
                security"
                .to_string(),
        };
        assert!(
            matched
                .describe()
                .starts_with("routed to engineering-code-reviewer")
        );

        let refused = RosterDecision::NoMatch {
            reason: "nothing fits".to_string(),
        };
        assert_eq!(refused.describe(), "no specialist fits — nothing fits");
    }

    #[test]
    fn load_roster_on_a_missing_file_is_an_empty_roster_not_an_error() {
        let directory =
            std::env::temp_dir().join(format!("eevee-roster-test-missing-{}", std::process::id()));
        let roster = load_roster(&directory).expect("a missing roster is not an error");
        assert!(roster.is_empty());
    }

    #[test]
    fn load_roster_reads_the_real_shape_the_app_writes() {
        let directory =
            std::env::temp_dir().join(format!("eevee-roster-test-real-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("ROSTER.json"),
            r#"[{"id":"academic-historian","name":"Historian","department":"academic","description":"Expert in historical analysis."}]"#,
        )
        .unwrap();
        let roster = load_roster(&directory).expect("valid roster JSON parses");
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].id, "academic-historian");
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn load_roster_on_malformed_json_is_a_reported_error() {
        let directory = std::env::temp_dir().join(format!(
            "eevee-roster-test-malformed-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("ROSTER.json"), "not json").unwrap();
        let result = load_roster(&directory);
        assert!(
            result.is_err(),
            "malformed roster data must not be silently empty"
        );
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn malformed_roster_records_and_duplicate_ids_are_rejected() {
        let directory = std::env::temp_dir().join(format!(
            "eevee-roster-test-invalid-records-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("ROSTER.json"),
            r#"[
              {"id":"engineering-one","name":"One","department":"engineering","description":"first valid description"},
              {"id":"engineering-one","name":"Two","department":"engineering","description":"second valid description"}
            ]"#,
        )
        .unwrap();
        assert!(load_roster(&directory).is_err());

        std::fs::write(
            directory.join("ROSTER.json"),
            r#"[{"id":"../escape","name":"Bad","department":"engineering","description":"not a canonical id"}]"#,
        )
        .unwrap();
        assert!(load_roster(&directory).is_err());
        std::fs::remove_dir_all(&directory).ok();
    }

    fn live_shipped_roster() -> Vec<Persona> {
        // Was `load_roster(default_agents_dir())`: the roster INSTALLED on
        // whatever machine ran the suite. That made these regressions depend
        // on real state and pinned the imported personas that are no longer
        // his company.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/ui/src/company.json");
        let text = std::fs::read_to_string(&path).expect("the company file ships with the build");
        let company: Company = serde_json::from_str(&text).expect("the company parses");
        let roster = personas_from_company(&company);
        assert_eq!(
            roster.len(),
            144,
            "142 named seats plus the two cross-cutting roles; a regression must see the whole company"
        );
        roster
    }

    #[test]
    fn live_roster_refuses_the_observed_one_word_false_routes() {
        let roster = live_shipped_roster();
        for goal in [
            "His standing goals live in the vault and have not had a pass. Work out which items are genuinely outstanding right now.",
            "Write a blog post about the history of jazz.",
            "Fix the flaky CI pipeline that keeps failing on the deploy step.",
        ] {
            let decision = classify(goal, &roster);
            assert!(
                matches!(decision, RosterDecision::NoMatch { .. }),
                "generic standing work must refuse instead of routing on right, clear, or auth: {decision:?}"
            );
        }
    }

    #[test]
    fn live_roster_routes_named_tauri_ipc_and_ffmpeg_video_specialisms() {
        let roster = live_shipped_roster();
        let desktop = classify(
            "Investigate why the Tauri desktop app IPC layer drops events between the frontend and backend.",
            &roster,
        );
        // Pinned `engineering-desktop-app-engineer` when the matcher routed
        // against the imported personas. His company owns this surface now, so
        // the contract is the team rather than an id that no longer exists.
        assert!(matches!(
            desktop,
            RosterDecision::Matched { ref department, .. } if department == "Engineering"
        ));

        let delivery = classify(
            "RankForge's ledger has posts Buffer accepted and never delivered; reconcile them.",
            &roster,
        );
        assert!(
            matches!(
                delivery,
                RosterDecision::Matched { ref department, .. } if department == "Publication"
            ),
            "{delivery:?}"
        );
    }

    #[test]
    fn durable_assignment_is_bounded_and_must_remain_the_same_live_match() {
        let decision = RosterDecision::Matched {
            agent: AgentId("engineering-database-optimizer".into()),
            name: "Database Optimizer".into(),
            department: "engineering".into(),
            reason: "x".repeat(MAX_ROUTING_REASON_CHARS + 50),
        };
        let assignment = SpecialistAssignment::from_decision(&decision).unwrap();
        assert!(assignment.reason.chars().count() <= MAX_ROUTING_REASON_CHARS);
        assignment
            .remains_live_match("PostgreSQL query indexing schema optimization", &roster())
            .expect("the persisted specialist is still the live match");
        assert!(
            assignment
                .remains_live_match("CI CD pipeline cloud automation", &roster())
                .is_err()
        );
    }

    #[test]
    fn configured_assignment_uses_the_exact_id_not_objective_vocabulary() {
        let roster = live_shipped_roster();
        let assignment = SpecialistAssignment::from_configured_id(
            "agents-orchestrator",
            "standing route meridian-shopify-readiness explicitly selects this specialist",
            &roster,
        )
        .expect("the configured specialist exists");
        assert_eq!(assignment.agent.as_str(), "agents-orchestrator");
        assert_eq!(assignment.name, "Agents Orchestrator");
        assert_eq!(
            assignment.source,
            SpecialistAssignmentSource::HostConfigured
        );
        assignment
            .remains_live_match(
                "action decisions notes structured current real state",
                &roster,
            )
            .expect("generic objective words cannot reroute a configured id");
    }

    #[test]
    fn model_selected_assignment_requires_an_exact_live_id_and_copies_its_name() {
        let roster = roster();
        let assignment =
            SpecialistAssignment::from_model_selected_id("engineering-code-reviewer", &roster)
                .expect("the exact fixture id exists");
        assert_eq!(assignment.agent.as_str(), "engineering-code-reviewer");
        assert_eq!(assignment.name, "Code Reviewer");
        assert_eq!(assignment.source, SpecialistAssignmentSource::ModelSelected);
        assignment
            .remains_live_match("words do not reclassify an exact model selection", &roster)
            .expect("an exact selection is stable while its id and name remain live");

        assert!(
            SpecialistAssignment::from_model_selected_id("engineering-not-real", &roster).is_err(),
            "a plausible but nonexistent slug must not become a specialist"
        );
        assert!(
            SpecialistAssignment::from_model_selected_id("../code-reviewer", &roster).is_err(),
            "malformed ids must fail before roster lookup"
        );
    }

    #[test]
    fn specialist_discovery_is_ranked_and_hard_bounded() {
        let results = find_specialists("PostgreSQL schema indexing performance", &roster(), 1)
            .expect("the bounded search succeeds");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].specialist_id, "engineering-database-optimizer");
        assert_eq!(results[0].name, "Database Optimizer");
        assert!(results[0].description.chars().count() <= MAX_SPECIALIST_DESCRIPTION_CHARS);
        assert!(find_specialists("database", &roster(), 0).is_err());
        assert!(find_specialists("database", &roster(), MAX_SPECIALIST_SEARCH_LIMIT + 1).is_err());
    }

    #[test]
    fn live_discovery_handles_the_users_meridian_shopify_and_buffer_wording() {
        let roster = live_shipped_roster();
        let meridian = find_specialists(
            "Handle the Meridian app and prepare every Shopify compliance and security issue without waiting for me",
            &roster,
            MAX_SPECIALIST_SEARCH_LIMIT,
        )
        .expect("Meridian discovery succeeds");
        // Pinned `security-compliance-auditor`, one of the imported personas.
        // Meridian owns its own Shopify compliance webhooks now, so what has
        // to keep working is that his wording surfaces the right team.
        assert!(
            meridian
                .iter()
                .any(|candidate| candidate.department == "Meridian"),
            "the owner's wording surfaced nobody from Meridian: {meridian:?}"
        );

        let buffer = find_specialists(
            "Handle the Buffer MCP YouTube and TikTok automations in real time without asking",
            &roster,
            MAX_SPECIALIST_SEARCH_LIMIT,
        )
        .expect("Buffer discovery succeeds");
        // Pinned `marketing-tiktok-strategist` and
        // `marketing-video-optimization-specialist`. Publication owns the
        // Buffer and upload surface now, and Analytics owns how those uploads
        // perform; his one sentence should reach both.
        for department in ["Publication", "Analytics"] {
            assert!(
                buffer
                    .iter()
                    .any(|candidate| candidate.department == department),
                "the owner's wording surfaced nobody from {department}: {buffer:?}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// The company, and how it becomes the roster.
//
// Until 2026-08-07 there were three rosters and they did not agree. The CREW
// tab drew 142 named people from a hand-written list in the desktop UI; the
// matcher below routed against 270 imported personas — Anthropologist,
// Geographer, Blockchain Security Auditor — that came from somewhere else
// entirely; and every self-started job bypassed both, pinned in code to a
// single `agents-orchestrator`. The overlap between the tab and the matcher
// was zero names, so asking her to task anyone the owner could actually see
// routed to nothing and settled as a refusal. Thirty-three of her last fifty
// jobs went to the one hardcoded id.
//
// So the company is now defined once, in `company.json`, and everything else
// is derived from it: the tab reads it, and the roster the matcher loads is
// generated from it.

/// One named seat: a person, their job, and what they actually own.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CompanySeat {
    pub name: String,
    pub role: String,
    /// The routing surface. Concrete nouns only — the matcher scores rare word
    /// overlap, so "Buffer create_post acceptance versus real delivery" finds
    /// its owner and "drives excellence in publishing" finds nobody.
    pub description: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CompanyTeam {
    pub id: String,
    pub name: String,
    pub charter: String,
    pub seats: Vec<CompanySeat>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Company {
    pub teams: Vec<CompanyTeam>,
}

/// What a roster sync actually changed on disk.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CompanySync {
    pub personas: usize,
    pub souls_written: usize,
    pub personas_archived: usize,
}

/// The id the initiative loop falls back to when no seat fits the work.
pub const EEVEE_ORCHESTRATOR_ID: &str = "agents-orchestrator";

/// The id the structured day-plan route dispatches under.
pub const EEVEE_CHIEF_OF_STAFF_ID: &str = "specialized-chief-of-staff";

/// The roster slug for one seat: `<team>-<person>`, lowercased and hyphenated.
///
/// Names carry apostrophes and hyphens in the real list (`Ivy-Rose`), and the
/// id alphabet is lowercase letters, digits and hyphens only.
fn seat_slug(team: &str, name: &str) -> String {
    let mut slug = String::new();
    for source in [team, name] {
        for character in source.chars() {
            if character.is_ascii_alphanumeric() {
                slug.push(character.to_ascii_lowercase());
            } else if !slug.ends_with('-') {
                slug.push('-');
            }
        }
        if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').to_string()
}

/// Turn the company into the personas the matcher routes against.
pub fn personas_from_company(company: &Company) -> Vec<Persona> {
    // Infrastructure rather than a person: no seat on any team, never on the
    // CREW tab. The initiative loop names it as its floor, and a roster
    // without this id turns that floor back into a refusal.
    let mut personas = vec![
        Persona {
            id: EEVEE_ORCHESTRATOR_ID.to_string(),
            name: "Agents Orchestrator".to_string(),
            department: "Runtime".to_string(),
            description: "Takes self-started work that matches no single seat, splits it, and \
                 routes the pieces to the people who own them."
                .to_string(),
        },
        Persona {
            id: EEVEE_CHIEF_OF_STAFF_ID.to_string(),
            name: "Chief of Staff".to_string(),
            department: "Runtime".to_string(),
            description: "Drafts the owner's day from his calendar, inbox and standing goals: \
                 what is due, what slipped, and the one thing worth doing first."
                .to_string(),
        },
    ];
    for team in &company.teams {
        for seat in &team.seats {
            let mut description = format!("{}. {}", seat.role.trim(), seat.description.trim());
            if description.chars().count() > MAX_SPECIALIST_DESCRIPTION_CHARS {
                description = description
                    .chars()
                    .take(MAX_SPECIALIST_DESCRIPTION_CHARS)
                    .collect();
            }
            personas.push(Persona {
                id: seat_slug(&team.id, &seat.name),
                name: seat.name.trim().to_string(),
                department: team.name.trim().to_string(),
                description,
            });
        }
    }
    personas
}

/// The soul a seat starts with, when it does not already have one.
///
/// Never overwrites: a soul on disk may have been edited by the owner or
/// rewritten by Eevee herself, and regenerating it on every launch would undo
/// that silently.
fn starter_soul(team: &CompanyTeam, seat: &CompanySeat) -> String {
    format!(
        "# {name}\n\n\
         You are {name}, the {role} on {team_name}.\n\n\
         ## Your team\n\n{charter}\n\n\
         ## What you own\n\n{description}\n\n\
         ## How you work\n\n\
         Report only what you verified in this run. Your final message is two or three short \
         sentences: what you did or found, and the one fact that changes what happens next.\n",
        name = seat.name.trim(),
        role = seat.role.trim(),
        team_name = team.name.trim(),
        charter = team.charter.trim(),
        description = seat.description.trim(),
    )
}

fn write_atomic(path: &Path, body: &str) -> Result<(), String> {
    let temporary = path.with_extension("tmp-company");
    std::fs::write(&temporary, body)
        .map_err(|error| format!("could not stage {}: {error}", path.display()))?;
    std::fs::rename(&temporary, path)
        .map_err(|error| format!("could not place {}: {error}", path.display()))
}

/// Make the roster on disk match the company, and give every seat a soul.
///
/// Idempotent by design: it runs on every launch, rewrites the derived roster,
/// and only creates soul files that are missing. The one destructive-looking
/// step — moving personas that are not in the company aside — happens exactly
/// once, behind a marker, and moves rather than deletes, because the imported
/// 270 are somebody's work even if they were never the owner's company.
pub fn ensure_company_roster(agents_dir: &Path, company: &Company) -> Result<CompanySync, String> {
    let personas = personas_from_company(company);
    validate_roster(&personas)
        .map_err(|error| format!("the company is not a valid roster: {error}"))?;
    std::fs::create_dir_all(agents_dir)
        .map_err(|error| format!("could not open {}: {error}", agents_dir.display()))?;

    let mut sync = CompanySync {
        personas: personas.len(),
        ..CompanySync::default()
    };

    let marker = agents_dir.join(".company-is-the-roster");
    if !marker.exists() {
        let keep: HashSet<&str> = personas.iter().map(|persona| persona.id.as_str()).collect();
        let archive = agents_dir.join("archived-imported-personas");
        if let Ok(entries) = std::fs::read_dir(agents_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                let Some(id) = file_name.strip_suffix(".soul.md") else {
                    continue;
                };
                if keep.contains(id) {
                    continue;
                }
                if std::fs::create_dir_all(&archive).is_err() {
                    break;
                }
                if std::fs::rename(&path, archive.join(file_name)).is_ok() {
                    sync.personas_archived += 1;
                }
            }
        }
        let _ = std::fs::write(&marker, "the roster is generated from company.json\n");
    }

    for team in &company.teams {
        for seat in &team.seats {
            let soul = agents_dir.join(format!("{}.soul.md", seat_slug(&team.id, &seat.name)));
            if soul.exists() {
                continue;
            }
            if write_atomic(&soul, &starter_soul(team, seat)).is_ok() {
                sync.souls_written += 1;
            }
        }
    }

    let body = serde_json::to_string_pretty(&personas)
        .map_err(|error| format!("the company would not serialize: {error}"))?;
    write_atomic(&agents_dir.join("ROSTER.json"), &body)?;
    Ok(sync)
}

#[cfg(test)]
mod company_tests {
    use super::*;

    fn shipped_company() -> Company {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/ui/src/company.json");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{} is the roster now: {error}", path.display()));
        serde_json::from_str(&text).expect("the company file must parse")
    }

    /// His exact case, 2026-08-10 12:27, against the shipped company.
    ///
    /// He asked for the 13:20 publishing slot to be swapped from KSI to
    /// CoryxKenshin. It went to an Analytics seat, which had no business in
    /// the publication state files and could not write them — she reported
    /// "macOS blocked the write to live state" — and minutes later she made
    /// the same misroute again: "It just keeps dispatching the wrong team,
    /// this cannot happen."
    ///
    /// The scorer was not wrong about the words. "Swap", "rotation" and
    /// "schedule" genuinely are Analytics vocabulary. It was wrong about which
    /// word mattered: "slot" names one pipeline, and the team that owns the
    /// pipeline owns the job however the request is phrased.
    #[test]
    fn a_publishing_slot_swap_reaches_publication_and_not_analytics() {
        let personas = personas_from_company(&shipped_company());
        for asked in [
            "swap the 13:20 slot from KSI to CoryxKenshin in the publishing rotation",
            "change the rotation so the 13:20 slot is CoryxKenshin instead of KSI",
            "the 1:20 slot needs a different creator, swap it",
        ] {
            match classify(asked, &personas) {
                RosterDecision::Matched { department, .. } => assert_eq!(
                    department, "Publication",
                    "a slot swap is publication work however it is worded: {asked}"
                ),
                other => panic!("{asked} routed nowhere: {other:?}"),
            }
        }
    }

    /// The other half of the same incident.
    ///
    /// She also sent "check whether the KSI clip source has enough clips" to a
    /// Runtime seat. Sources and slots are the publishing pipeline's own state.
    #[test]
    fn a_clip_source_check_for_a_slot_reaches_publication() {
        let personas = personas_from_company(&shipped_company());
        match classify(
            "check the clip source pool for the 13:20 KSI slot before it publishes",
            &personas,
        ) {
            RosterDecision::Matched { department, .. } => assert_eq!(department, "Publication"),
            other => panic!("{other:?}"),
        }
    }

    /// The table must not become the router.
    #[test]
    fn work_that_names_no_pipeline_still_routes_on_its_own_words() {
        let personas = personas_from_company(&shipped_company());
        match classify(
            "model the retention curves and cohort analysis for last month",
            &personas,
        ) {
            RosterDecision::Matched { department, .. } => assert_ne!(
                department, "Publication",
                "analytics work must still reach analytics"
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_company_is_a_roster_the_matcher_will_accept() {
        let personas = personas_from_company(&shipped_company());
        assert_eq!(
            personas.len(),
            144,
            "142 named seats, the orchestrator floor and the chief of staff"
        );
        validate_roster(&personas).expect("every generated persona must be routable");
    }

    #[test]
    fn the_people_on_the_crew_tab_are_the_people_she_can_task() {
        // The whole defect, as a test. Before this the tab drew 142 names and
        // the matcher routed against 270 imported personas that shared none of
        // them, so asking for anyone he could see matched nothing.
        let personas = personas_from_company(&shipped_company());
        for wanted in ["Priya", "Grace", "Atlas", "Ava"] {
            assert!(
                personas.iter().any(|persona| persona.name == wanted),
                "{wanted} is on the CREW tab and must be routable"
            );
        }
        assert!(
            !personas
                .iter()
                .any(|persona| persona.name == "Anthropologist"),
            "the imported personas are not the owner's company"
        );
    }

    #[test]
    fn every_real_observation_reaches_somebody() {
        // The failure this replaces: routing is fail-closed with no generic
        // fallback, so an objective matching nobody became a terminal refusal
        // rather than a job. Against 270 imported personas that happened
        // constantly. The contract is that her ordinary observations all land
        // on a real person.
        //
        // Deliberately NOT asserted: which person. Two distinct shared words
        // clears the bar, so a long description that happens to say "cache"
        // can outscore the seat that owns the cache. Pinning a name here would
        // freeze that argument into the suite instead of the contract.
        let personas = personas_from_company(&shipped_company());
        for objective in [
            "RankForge's publish ledger has four posts Buffer accepted but never delivered to the channel",
            "The headless eevee-scheduler launchd tick is aborting every run while loading the runtime state",
            "recomputeShopProfitability is not invalidating the analytics cache, so the dashboard serves stale profit",
            "The Rust workspace will not compile: apps/desktop fails with a non-exhaustive match",
            "A merchant wrote in asking why every product shows a hundred percent margin",
        ] {
            let decision = classify(objective, &personas);
            assert!(
                matches!(decision, RosterDecision::Matched { .. }),
                "{objective:?} reached nobody: {}",
                decision.describe()
            );
        }
    }

    #[test]
    fn an_investigation_and_a_repair_both_reach_a_named_person() {
        // Both had their own way around the roster. `engineer.investigate`
        // built its request against one fixed `eevee-engineer` id and executed
        // it straight on the agent runtime, and every self-repair went to one
        // hardcoded engineer. So the owner watched her "do a general dispatch"
        // with twenty named engineers sitting unused, and she admitted it:
        // "it went through a raw subagent, not the roster at all."
        //
        // These are the two vocabularies those paths actually classify on: a
        // symptom with its scope, and a failing tool id.
        let personas = personas_from_company(&shipped_company());
        for text in [
            "the screen driver's look step returns a malformed response so a keystroke lands nowhere",
            "eevee.machine.run_shell registry_input_rejected input.working_directory is required",
        ] {
            let decision = classify(text, &personas);
            let RosterDecision::Matched { name, .. } = &decision else {
                panic!(
                    "{text:?} would still take a nameless subagent: {}",
                    decision.describe()
                );
            };
            assert!(!name.is_empty());
        }
    }

    #[test]
    fn the_pipeline_belongs_to_publication() {
        // The one ownership call with no argument in it: a post Buffer took
        // and never delivered is the Publication team's job, and it is the
        // exact objective that was live on 2026-08-07.
        let personas = personas_from_company(&shipped_company());
        let decision = classify(
            "RankForge's publish ledger has four posts Buffer accepted but never delivered to the channel",
            &personas,
        );
        let RosterDecision::Matched {
            name, department, ..
        } = &decision
        else {
            panic!("matched nobody: {}", decision.describe());
        };
        assert_eq!(
            department, "Publication",
            "it went to {name} in {department}"
        );
    }
}
