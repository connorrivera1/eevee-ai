//! One reverse-chronological stream of what Eevee actually did.
//!
//! # Why this exists
//!
//! Eevee records a great deal and shows almost none of it. At the time this
//! was written the owner's database held 1,779 audit rows and 66 machine-access
//! entries, and the only way to read any of it was to open the file with
//! `sqlite3`. A record the owner cannot look at is not accountability; it is
//! just storage.
//!
//! The two logs are separate on purpose and stay that way — `audit_log` is the
//! domain event stream, `machine_access_log` is the tool-invocation ledger, and
//! neither should learn about the other. This module is a *reader* that merges
//! them for one purpose: presenting a single honest answer to "what has she
//! been doing".
//!
//! # Significance, and why a full trail is a useless one
//!
//! Of those 1,779 rows, 415 were recommendation evaluations, 219 were "a
//! command arrived", and 160 were scheduler heartbeats. That is 45% of the log
//! carrying no information the owner would ever want to read, and it is exactly
//! how a log becomes something nobody opens twice.
//!
//! So every entry is classified [`Significance::Consequential`] or
//! [`Significance::Routine`], and the routine ones are withheld by default
//! rather than deleted. Withheld rather than deleted matters: when he is
//! debugging why she spoke at 2am, the heartbeats are the whole answer.
//!
//! The classification always fails toward *showing* things. An event this
//! module does not recognise is consequential, because the failure mode of
//! guessing wrong in that direction is a noisier list, and the failure mode of
//! guessing wrong in the other is Eevee doing something the owner never saw.

use crate::machine_access_log::MachineAccessLog;
use rusqlite::Connection;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Machine tools that run on a timer as background awareness rather than as
/// something Eevee chose to do.
///
/// Deliberately a short, explicit list of *ambient samplers*. Every other
/// machine tool — reading a file, running a command, listing processes — is
/// something she decided to do to his computer, and he sees it.
const AMBIENT_TOOLS: [&str; 5] = [
    "eevee.machine.activity_sampler",
    "eevee.machine.screen_context_sampler",
    "eevee.machine.current_activity",
    "eevee.machine.activity_summary",
    // The once-a-minute self-care evaluation. It reads his activity spans and
    // his care record and almost always concludes there is nothing to say —
    // heartbeat, not history. Recorded under the real `eevee.care.nudge` id it
    // filled the whole bounded trail window in about three hours and pushed
    // every file read and every command run out of it.
    "eevee.care.ambient_nudge_check",
];

/// Whether a tool id is heartbeat rather than history.
///
/// Public so an ambient writer can assert it is using an id this module will
/// classify as ambient, rather than discovering months later that it has been
/// crowding the owner's trail.
pub fn is_ambient_tool(tool_id: &str) -> bool {
    AMBIENT_TOOLS.contains(&tool_id)
}

/// Domain events that are heartbeat rather than history.
///
/// `KernelStarted` and `RuntimeBootRecorded` are the internal twins of
/// `RuntimeStarted` — three rows saying the same thing on every launch, and the
/// owner launched the app fifteen times in one afternoon. One of the three
/// stays consequential, because a trail without session boundaries is a wall of
/// undifferentiated events.
const ROUTINE_EVENTS: [&str; 5] = [
    "SchedulerTickCompleted",
    "RecommendationEvaluated",
    "LocalCommandReceived",
    "KernelStarted",
    "RuntimeBootRecorded",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Significance {
    Consequential,
    Routine,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrailOutcome {
    Succeeded,
    Refused,
    Failed,
    /// Something happened; there is no success or failure to report about it.
    Noted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrailKind {
    /// She touched the machine: a file, a process, a command.
    Machine,
    /// A goal was created, advanced, finished or cancelled.
    Goal,
    /// A worker ran.
    Agent,
    /// She decided whether to say something unprompted.
    Recommendation,
    /// A scheduled tick.
    Scheduler,
    /// A command reached her.
    Heard,
    /// Eevee started. The boundary between one stretch of trail and the next.
    Session,
    Other,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct TrailEntry {
    pub id: String,
    pub at_unix_ms: i64,
    pub kind: TrailKind,
    pub actor: String,
    /// One line, written to be read at a glance.
    pub headline: String,
    /// The specifics, when there are any worth the space.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub outcome: TrailOutcome,
    pub significance: Significance,
    /// How many identical events this row stands for, counting itself.
    ///
    /// The owner relaunched the app fifteen times in one afternoon, and the
    /// honest rendering of that was fifteen consecutive rows reading "Runtime
    /// started" — accurate, and the reason nobody reads logs. One row saying
    /// "×15" carries the same fact in a line he will actually take in.
    pub repeated: usize,
    /// When the oldest event in a collapsed run happened.
    ///
    /// Equal to `at_unix_ms` for a row standing for one event. Without it a
    /// collapse silently destroys the one thing a trail exists to show: those
    /// nine launches were spread over three hours, and a bare "×9" reads like
    /// they happened at once.
    pub earliest_at_unix_ms: i64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct Trail {
    pub entries: Vec<TrailEntry>,
    /// Routine entries withheld from this page, so the interface can offer them
    /// rather than pretending they do not exist.
    pub routine_withheld: usize,
    /// Total rows across both logs, so the owner can see the trail is deeper
    /// than the page he is looking at.
    pub total_recorded: usize,
}

/// How many raw rows to pull per merged entry requested.
///
/// The filter runs *after* the read, so asking the database for exactly `limit`
/// rows and then discarding the routine ones returns a nearly empty page. Given
/// that routine traffic has historically been about half the log, six gives
/// plenty of headroom without reading the whole table.
const OVERSAMPLE: u32 = 6;

/// The most rows this will ever read from one table in one call, whatever the
/// oversample works out to. A trail view is a window, not an export.
const MAX_SCAN: u32 = 2_000;

pub struct TrailReader {
    path: PathBuf,
}

impl TrailReader {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read the newest `limit` entries, merged across both logs.
    ///
    /// `include_routine` false — the default for the owner's view — keeps
    /// heartbeats and recommendation evaluations out of the list and reports
    /// how many were held back.
    pub fn read(&self, limit: u32, include_routine: bool) -> Result<Trail, String> {
        let scan = (limit.saturating_mul(OVERSAMPLE)).min(MAX_SCAN).max(limit);

        let mut entries = Vec::new();
        let mut withheld = 0usize;

        let machine = MachineAccessLog::new(self.path.clone());
        // The heartbeats are excluded in the QUERY when he is not asking for
        // them, not merely discarded after. They are written once a minute
        // forever, so within a few hours they are the entire scan window and
        // everything worth showing him has already fallen off the end of it.
        let rows = if include_routine {
            machine.recent(scan)?
        } else {
            // Counted before they are excluded, so "N held back" stays true.
            withheld += machine.count_ambient_within(&AMBIENT_TOOLS, scan)?;
            machine.recent_excluding(&AMBIENT_TOOLS, scan)?
        };
        for row in rows {
            let entry = machine_entry(&row);
            if entry.significance == Significance::Routine && !include_routine {
                withheld += 1;
                continue;
            }
            entries.push(entry);
        }

        for entry in self.read_audit(scan)? {
            if entry.significance == Significance::Routine && !include_routine {
                withheld += 1;
                continue;
            }
            entries.push(entry);
        }

        // Newest first, and stable on ties so two events sharing a millisecond
        // keep the order they were read in rather than shuffling between calls.
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.at_unix_ms));
        // Collapse before truncating, so the page carries `limit` distinct
        // things rather than `limit` copies of one thing.
        let entries = collapse_runs(entries);
        let mut entries = entries;
        entries.truncate(limit as usize);

        Ok(Trail {
            entries,
            routine_withheld: withheld,
            total_recorded: self.total()?,
        })
    }

    fn total(&self) -> Result<usize, String> {
        let connection = Connection::open(&self.path).map_err(|error| error.to_string())?;
        let count = |table: &str| -> Result<i64, String> {
            connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .map_err(|error| error.to_string())
        };
        // A missing table is zero rather than an error: the trail is a view, and
        // refusing to render it because one log has not been created yet would
        // be the interface breaking over its own emptiness.
        let audit = count("audit_log").unwrap_or(0);
        let machine = count("machine_access_log").unwrap_or(0);
        Ok((audit + machine).max(0) as usize)
    }

    fn read_audit(&self, limit: u32) -> Result<Vec<TrailEntry>, String> {
        let connection = Connection::open(&self.path).map_err(|error| error.to_string())?;
        let sql = format!(
            "SELECT seq, occurred_at_unix_ms, class, actor, source, agent_id, payload_json
             FROM audit_log ORDER BY seq DESC LIMIT {limit}"
        );
        let mut statement = match connection.prepare(&sql) {
            Ok(statement) => statement,
            // The table does not exist yet. Not an error worth surfacing.
            Err(_) => return Ok(Vec::new()),
        };
        let rows = statement
            .query_map([], |row| {
                Ok(AuditRow {
                    seq: row.get(0)?,
                    occurred_at_unix_ms: row.get(1)?,
                    class: row.get(2)?,
                    actor: row.get(3)?,
                    source: row.get(4)?,
                    agent_id: row.get(5)?,
                    payload_json: row.get(6)?,
                })
            })
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;

        Ok(rows.iter().map(audit_entry).collect())
    }
}

/// Fold adjacent identical events into one row carrying a count.
///
/// Only *adjacent* ones. A run broken by something else is two runs, because
/// the point of the trail is sequence — collapsing across a gap would tell the
/// owner the same thing happened nine times in a row when it did not.
///
/// Identity is kind, headline, outcome and detail together. Two refusals of
/// different paths are different events however alike their headlines look.
fn collapse_runs(entries: Vec<TrailEntry>) -> Vec<TrailEntry> {
    let mut out: Vec<TrailEntry> = Vec::with_capacity(entries.len());
    for entry in entries {
        match out.last_mut() {
            Some(previous)
                if previous.kind == entry.kind
                    && previous.headline == entry.headline
                    && previous.outcome == entry.outcome
                    && previous.detail == entry.detail =>
            {
                previous.repeated += 1;
                previous.earliest_at_unix_ms = entry.at_unix_ms;
            }
            _ => out.push(entry),
        }
    }
    out
}

struct AuditRow {
    seq: i64,
    occurred_at_unix_ms: i64,
    class: String,
    actor: String,
    source: String,
    agent_id: Option<String>,
    payload_json: String,
}

fn machine_entry(row: &crate::machine_access_log::MachineAccessLogRow) -> TrailEntry {
    let outcome = match row.outcome.as_str() {
        "succeeded" => TrailOutcome::Succeeded,
        "refused" => TrailOutcome::Refused,
        _ => TrailOutcome::Failed,
    };

    // A refusal, a failure, or anything that needed approval is always shown.
    // It is the whole reason the ledger exists.
    let ambient = AMBIENT_TOOLS.contains(&row.tool_id.as_str());
    let significance =
        if outcome != TrailOutcome::Succeeded || row.approval_id.is_some() || !ambient {
            Significance::Consequential
        } else {
            Significance::Routine
        };

    let headline = match outcome {
        TrailOutcome::Refused => format!("Refused: {}", short_tool(&row.tool_id)),
        TrailOutcome::Failed => format!("Failed: {}", short_tool(&row.tool_id)),
        _ => short_tool(&row.tool_id),
    };

    let at = row.invoked_at_unix_ms;
    TrailEntry {
        id: format!("machine-{}", row.seq),
        at_unix_ms: at,
        kind: TrailKind::Machine,
        actor: "Eevee".into(),
        headline,
        detail: machine_detail(row),
        outcome,
        significance,
        repeated: 1,
        earliest_at_unix_ms: at,
    }
}

/// The arguments, the failure code, or the recorded note — whichever actually
/// says something. Bounded, because one of these is a shell command line and
/// the trail is a list, not a terminal.
fn machine_detail(row: &crate::machine_access_log::MachineAccessLogRow) -> Option<String> {
    if let Some(code) = &row.failure_code {
        return Some(code.clone());
    }
    if let Some(detail) = &row.detail
        && !detail.trim().is_empty()
    {
        return Some(bounded(detail, 200));
    }
    let arguments = row.arguments_json.trim();
    if arguments.is_empty() || arguments == "{}" {
        return None;
    }
    Some(bounded(arguments, 200))
}

/// `eevee.machine.list_processes` -> `list processes`.
fn short_tool(tool_id: &str) -> String {
    let tail = tool_id.rsplit('.').next().unwrap_or(tool_id);
    tail.replace('_', " ")
}

fn audit_entry(row: &AuditRow) -> TrailEntry {
    let (name, fields) = domain_event(&row.payload_json);
    let name = name.unwrap_or_else(|| row.class.clone());

    let kind = match name.as_str() {
        n if n.starts_with("Goal") => TrailKind::Goal,
        n if n.starts_with("Agent") => TrailKind::Agent,
        n if n.starts_with("Recommendation") => TrailKind::Recommendation,
        "SchedulerTickCompleted" => TrailKind::Scheduler,
        "LocalCommandReceived" => TrailKind::Heard,
        "RuntimeStarted" | "KernelStarted" | "RuntimeBootRecorded" => TrailKind::Session,
        _ => TrailKind::Other,
    };

    let significance = if ROUTINE_EVENTS.contains(&name.as_str()) {
        Significance::Routine
    } else {
        // Unrecognised events are shown. Guessing wrong here costs a noisier
        // list; guessing wrong the other way hides something she did.
        Significance::Consequential
    };

    let outcome = if name.ends_with("Failed") || name.ends_with("Cancelled") {
        TrailOutcome::Failed
    } else {
        TrailOutcome::Noted
    };

    let at = row.occurred_at_unix_ms;
    TrailEntry {
        id: format!("audit-{}", row.seq),
        at_unix_ms: at,
        kind,
        actor: row
            .agent_id
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| readable_actor(&row.actor, &row.source)),
        headline: spaced(&name),
        detail: fields,
        outcome,
        significance,
        repeated: 1,
        earliest_at_unix_ms: at,
    }
}

/// `mission-control` / `eevee-conversation` -> something a person reads.
fn readable_actor(actor: &str, source: &str) -> String {
    let value = if actor.trim().is_empty() {
        source
    } else {
        actor
    };
    value.replace(['-', '_'], " ")
}

/// Pull the event name and a rendered field summary out of an audit payload.
///
/// Two envelopes and two variant shapes, all four of which are live in the
/// owner's database — and only the first was obvious from reading the writer:
///
/// ```text
/// {"Domain":{"GoalCreated":{"goal_id":"g-1"}}}   struct variant
/// {"Domain":"RuntimeStarted"}                    unit variant, a bare string
/// {"Audit":"RuntimeBootRecorded"}                the audit envelope
/// {"Audit":{"Name":{..}}}
/// ```
///
/// The unit-variant form is the one that mattered: reading it as an object
/// failed, and every boot event in the real trail rendered as the literal word
/// "domain" with the raw JSON as its detail. Seeded test rows never produced it
/// because the tests wrote the shape the author already had in mind.
///
/// Anything still unmatched returns `None` for the name and the raw payload as
/// detail, so an unrecognised row shows the owner *something* rather than
/// vanishing.
fn domain_event(payload_json: &str) -> (Option<String>, Option<String>) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(payload_json) else {
        return (None, Some(bounded(payload_json, 200)));
    };
    let inner = value
        .get("Domain")
        .or_else(|| value.get("Audit"))
        .unwrap_or(&value);

    // Unit variant: the whole payload is the event name.
    if let Some(name) = inner.as_str() {
        return (Some(name.to_string()), None);
    }

    let Some(object) = inner.as_object() else {
        return (None, Some(bounded(payload_json, 200)));
    };
    let Some((name, fields)) = object.iter().next() else {
        return (None, None);
    };
    (Some(name.clone()), render_fields(fields))
}

/// `{"goal_id":"g-1","status":"running"}` -> `goal id g-1 · status running`.
fn render_fields(fields: &serde_json::Value) -> Option<String> {
    let object = fields.as_object()?;
    let rendered = object
        .iter()
        .filter_map(|(key, value)| {
            let text = match value {
                serde_json::Value::String(text) => text.clone(),
                serde_json::Value::Null => return None,
                other => other.to_string(),
            };
            if text.trim().is_empty() {
                return None;
            }
            Some(format!("{} {}", key.replace('_', " "), text))
        })
        .collect::<Vec<_>>()
        .join(" · ");
    if rendered.is_empty() {
        return None;
    }
    Some(bounded(&rendered, 200))
}

/// `GoalStatusChanged` -> `Goal status changed`.
fn spaced(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (index, character) in name.chars().enumerate() {
        if index > 0 && character.is_uppercase() {
            out.push(' ');
            out.extend(character.to_lowercase());
        } else {
            out.push(character);
        }
    }
    out
}

/// Truncate on a character boundary, with a marker so a cut is visible as a cut.
fn bounded(text: &str, limit: usize) -> String {
    let text = text.trim();
    if text.len() <= limit {
        return text.to_string();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", text[..end].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine_access_log::{
        MachineAccessLogEntry, MachineAccessOutcome, spawn_machine_access_log_writer,
    };

    fn scratch(name: &str) -> PathBuf {
        // The pid keeps two concurrent test binaries out of each other's
        // fixtures. Without it the path is shared across processes, and the
        // `remove_dir_all` below deletes a database another run has open — which
        // surfaces as "disk I/O error" and "duplicate column name: payload_json"
        // in whichever test lost the race, in a file neither run touched.
        let root = std::env::temp_dir().join(format!("eevee-trail-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root.join("runtime.sqlite3")
    }

    fn seed_audit(path: &Path, rows: &[(i64, &str, &str)]) {
        let mut connection = Connection::open(path).unwrap();
        crate::audit::run_migrations(&mut connection).unwrap();
        for (at, class, payload) in rows {
            connection
                .execute(
                    "INSERT INTO audit_log
                     (event_id, occurred_at_unix_ms, class, actor, source, correlation_id, payload_json)
                     VALUES (?1, ?2, ?3, 'mission-control', 'eevee-conversation', 'c1', ?4)",
                    rusqlite::params![format!("e{at}"), at, class, payload],
                )
                .unwrap();
        }
    }

    fn write_machine(path: &Path, entries: Vec<MachineAccessLogEntry>) {
        let (handle, worker) = spawn_machine_access_log_writer(path.to_path_buf()).unwrap();
        for entry in entries {
            handle.record(entry);
        }
        drop(handle);
        worker.join().unwrap();
    }

    fn machine(tool: &str, at: i64, outcome: MachineAccessOutcome) -> MachineAccessLogEntry {
        MachineAccessLogEntry {
            tool_id: tool.into(),
            invocation_id: format!("i{at}"),
            invoked_at_unix_ms: at,
            arguments_json: "{}".into(),
            outcome,
            failure_code: None,
            bytes_returned: 0,
            detail: None,
            approval_id: None,
        }
    }

    #[test]
    fn a_filed_report_is_findable_in_the_trail() {
        // The last hop of the delegation loop. A report that reaches the read
        // model but not the trail is gone at the next restart — `note_activity`
        // keeps eight entries in memory and nothing else — so the owner would
        // still have no way to answer "what did it actually do" tomorrow.
        //
        // This pins the rendering too: he should see a sentence, not a payload.
        let path = scratch("report");
        seed_audit(
            &path,
            &[(
                4_000,
                "domain",
                r#"{"Domain":{"AgentTaskCompleted":{"agent_id":"operations","task_id":"task-1","summary":"Inspected runtime health"}}}"#,
            )],
        );

        let trail = TrailReader::new(&path).read(20, false).unwrap();
        let entry = trail
            .entries
            .iter()
            .find(|entry| entry.headline.contains("Agent task completed"))
            .expect("a filed report belongs in the trail");
        let detail = entry.detail.as_deref().unwrap_or_default();
        assert!(
            detail.contains("Inspected runtime health"),
            "the trail says what the agent did, not merely that one finished: {detail}"
        );
    }

    #[test]
    fn an_empty_database_renders_rather_than_failing() {
        // The interface breaking over its own emptiness is the one failure a
        // read-only view has no excuse for.
        let path = scratch("empty");
        let trail = TrailReader::new(&path).read(20, false).unwrap();
        assert!(trail.entries.is_empty());
        assert_eq!(trail.total_recorded, 0);
    }

    #[test]
    fn heartbeats_are_withheld_and_counted_rather_than_dropped() {
        let path = scratch("routine");
        seed_audit(
            &path,
            &[
                (
                    1_000,
                    "domain",
                    r#"{"Domain":{"SchedulerTickCompleted":{}}}"#,
                ),
                (
                    2_000,
                    "domain",
                    r#"{"Domain":{"RecommendationEvaluated":{}}}"#,
                ),
                (
                    3_000,
                    "domain",
                    r#"{"Domain":{"GoalCreated":{"goal_id":"g-1"}}}"#,
                ),
            ],
        );

        let quiet = TrailReader::new(&path).read(20, false).unwrap();
        assert_eq!(quiet.entries.len(), 1);
        assert_eq!(quiet.entries[0].headline, "Goal created");
        assert_eq!(quiet.routine_withheld, 2);

        // Withheld, never deleted: when he is asking why she spoke at 2am, the
        // heartbeats are the whole answer.
        let loud = TrailReader::new(&path).read(20, true).unwrap();
        assert_eq!(loud.entries.len(), 3);
        assert_eq!(loud.routine_withheld, 0);
    }

    #[test]
    fn both_logs_merge_into_one_stream_newest_first() {
        let path = scratch("merge");
        seed_audit(
            &path,
            &[(
                2_000,
                "domain",
                r#"{"Domain":{"GoalCreated":{"goal_id":"g"}}}"#,
            )],
        );
        write_machine(
            &path,
            vec![
                machine(
                    "eevee.machine.list_processes",
                    1_000,
                    MachineAccessOutcome::Succeeded,
                ),
                machine(
                    "eevee.machine.read_file",
                    3_000,
                    MachineAccessOutcome::Succeeded,
                ),
            ],
        );

        let trail = TrailReader::new(&path).read(20, false).unwrap();
        let times: Vec<_> = trail.entries.iter().map(|e| e.at_unix_ms).collect();
        assert_eq!(times, vec![3_000, 2_000, 1_000]);
        assert_eq!(trail.total_recorded, 3);
    }

    #[test]
    fn ambient_sampling_is_routine_but_touching_the_machine_is_not() {
        let path = scratch("ambient");
        write_machine(
            &path,
            vec![
                machine(
                    "eevee.machine.activity_sampler",
                    1_000,
                    MachineAccessOutcome::Succeeded,
                ),
                machine(
                    "eevee.machine.list_processes",
                    2_000,
                    MachineAccessOutcome::Succeeded,
                ),
            ],
        );
        let trail = TrailReader::new(&path).read(20, false).unwrap();
        assert_eq!(trail.entries.len(), 1);
        assert_eq!(trail.entries[0].headline, "list processes");
        assert_eq!(trail.routine_withheld, 1);
    }

    #[test]
    fn a_refusal_is_always_shown_even_from_an_ambient_tool() {
        // The ledger exists for refusals. One must never be classified away.
        let path = scratch("refusal");
        write_machine(
            &path,
            vec![machine(
                "eevee.machine.activity_sampler",
                1_000,
                MachineAccessOutcome::Refused,
            )],
        );
        let trail = TrailReader::new(&path).read(20, false).unwrap();
        assert_eq!(trail.entries.len(), 1);
        assert_eq!(trail.entries[0].outcome, TrailOutcome::Refused);
        assert!(trail.entries[0].headline.starts_with("Refused:"));
    }

    #[test]
    fn an_unrecognised_event_is_shown_rather_than_hidden() {
        // Failing toward showing: a noisier list is a cheaper mistake than
        // Eevee doing something the owner never saw.
        let path = scratch("unknown");
        seed_audit(
            &path,
            &[(
                1_000,
                "domain",
                r#"{"Domain":{"SomethingBrandNew":{"x":"1"}}}"#,
            )],
        );
        let trail = TrailReader::new(&path).read(20, false).unwrap();
        assert_eq!(trail.entries.len(), 1);
        assert_eq!(trail.entries[0].headline, "Something brand new");
        assert_eq!(trail.entries[0].significance, Significance::Consequential);
    }

    #[test]
    fn unit_variant_events_are_named_rather_than_dumped_as_json() {
        // Found by running the reader against the owner's real database, not by
        // reasoning about the writer. Every boot event rendered as the literal
        // word "domain" with `{"Domain":"RuntimeStarted"}` as its detail,
        // because the payload is a bare string where an object was expected —
        // and no seeded test row produced that shape, since the tests were
        // written from the same wrong mental model as the code.
        let path = scratch("unit-variant");
        seed_audit(
            &path,
            &[
                (3_000, "domain", r#"{"Domain":"RuntimeStarted"}"#),
                (2_000, "domain", r#"{"Domain":"KernelStarted"}"#),
                (1_000, "audit", r#"{"Audit":"RuntimeBootRecorded"}"#),
            ],
        );

        let trail = TrailReader::new(&path).read(20, false).unwrap();
        assert_eq!(trail.entries.len(), 1, "one launch reads as one event");
        assert_eq!(trail.entries[0].headline, "Runtime started");
        assert_eq!(trail.entries[0].kind, TrailKind::Session);
        assert!(trail.entries[0].detail.is_none(), "no JSON in the detail");
        assert_eq!(trail.routine_withheld, 2, "the two internal twins");
    }

    #[test]
    fn the_audit_envelope_is_unwrapped_like_the_domain_one() {
        let path = scratch("audit-envelope");
        seed_audit(
            &path,
            &[(
                1_000,
                "audit",
                r#"{"Audit":{"ApprovalGranted":{"id":"a-1"}}}"#,
            )],
        );
        let trail = TrailReader::new(&path).read(20, false).unwrap();
        assert_eq!(trail.entries[0].headline, "Approval granted");
        assert_eq!(trail.entries[0].detail.as_deref(), Some("id a-1"));
    }

    #[test]
    fn a_malformed_payload_still_shows_the_owner_something() {
        let path = scratch("malformed");
        seed_audit(&path, &[(1_000, "domain", "not json at all")]);
        let trail = TrailReader::new(&path).read(20, false).unwrap();
        assert_eq!(trail.entries.len(), 1);
        assert_eq!(trail.entries[0].detail.as_deref(), Some("not json at all"));
    }

    #[test]
    fn fields_render_as_prose_rather_than_json() {
        let path = scratch("fields");
        seed_audit(
            &path,
            &[(
                1_000,
                "domain",
                r#"{"Domain":{"GoalStatusChanged":{"goal_id":"g-7","status":"running","note":null}}}"#,
            )],
        );
        let trail = TrailReader::new(&path).read(20, false).unwrap();
        let detail = trail.entries[0].detail.as_deref().unwrap();
        assert!(detail.contains("goal id g-7"));
        assert!(detail.contains("status running"));
        assert!(!detail.contains("null"), "empty fields are not shown");
    }

    #[test]
    fn the_page_is_bounded_but_the_total_is_honest() {
        // He should be able to see the trail is deeper than the window.
        let path = scratch("bounded");
        // Distinct goal ids, or collapse_runs would fold all forty into one row
        // and the bound would never be exercised.
        let payloads: Vec<String> = (1..=40)
            .map(|n| format!(r#"{{"Domain":{{"GoalCreated":{{"goal_id":"g-{n}"}}}}}}"#))
            .collect();
        let rows: Vec<_> = payloads
            .iter()
            .enumerate()
            .map(|(index, payload)| ((index as i64 + 1) * 1_000, "domain", payload.as_str()))
            .collect();
        seed_audit(&path, &rows);

        let trail = TrailReader::new(&path).read(10, false).unwrap();
        assert_eq!(trail.entries.len(), 10);
        assert_eq!(trail.total_recorded, 40);
        assert_eq!(trail.entries[0].at_unix_ms, 40_000, "newest first");
    }

    #[test]
    fn a_run_collapses_but_keeps_the_span_it_covered() {
        // Nine relaunches across three hours read as nine identical rows, which
        // is accurate and unreadable. Collapsed they read as one — and without
        // the span that one row would claim they happened at the same moment.
        let path = scratch("collapse");
        let rows: Vec<_> = (1..=9)
            .map(|n| {
                (
                    n as i64 * 1_000_000,
                    "domain",
                    r#"{"Domain":"RuntimeStarted"}"#,
                )
            })
            .collect();
        seed_audit(&path, &rows);

        let trail = TrailReader::new(&path).read(20, false).unwrap();
        assert_eq!(trail.entries.len(), 1);
        let entry = &trail.entries[0];
        assert_eq!(entry.repeated, 9);
        assert_eq!(entry.at_unix_ms, 9_000_000, "newest");
        assert_eq!(entry.earliest_at_unix_ms, 1_000_000, "oldest of the run");
    }

    #[test]
    fn a_run_broken_by_something_else_is_two_runs() {
        // Sequence is the point of a trail. Collapsing across a gap would tell
        // him the same thing happened twice in a row when it did not.
        let path = scratch("gap");
        seed_audit(
            &path,
            &[
                (1_000, "domain", r#"{"Domain":"RuntimeStarted"}"#),
                (
                    2_000,
                    "domain",
                    r#"{"Domain":{"GoalCreated":{"goal_id":"g"}}}"#,
                ),
                (3_000, "domain", r#"{"Domain":"RuntimeStarted"}"#),
            ],
        );
        let trail = TrailReader::new(&path).read(20, false).unwrap();
        assert_eq!(trail.entries.len(), 3);
        assert!(trail.entries.iter().all(|entry| entry.repeated == 1));
    }

    #[test]
    fn a_single_event_reports_itself_as_its_own_span() {
        let path = scratch("single");
        seed_audit(
            &path,
            &[(5_000, "domain", r#"{"Domain":"RuntimeStarted"}"#)],
        );
        let entry = TrailReader::new(&path)
            .read(5, false)
            .unwrap()
            .entries
            .remove(0);
        assert_eq!(entry.repeated, 1);
        assert_eq!(entry.earliest_at_unix_ms, entry.at_unix_ms);
    }

    #[test]
    fn long_detail_is_cut_visibly() {
        let path = scratch("long");
        let long = "x".repeat(400);
        seed_audit(
            &path,
            &[(
                1_000,
                "domain",
                &format!(r#"{{"Domain":{{"GoalCreated":{{"note":"{long}"}}}}}}"#),
            )],
        );
        let detail = TrailReader::new(&path).read(5, false).unwrap().entries[0]
            .detail
            .clone()
            .unwrap();
        assert!(detail.len() <= 210);
        assert!(detail.ends_with('…'), "a cut must look like a cut");
    }

    #[test]
    fn heartbeats_cannot_crowd_the_owner_out_of_his_own_trail() {
        // Classifying the ambient samplers Routine fixed what the panel says
        // about each row. It did not fix which rows the panel can still see:
        // `read` scans `limit * OVERSAMPLE` and discards Routine afterwards, so
        // once the once-a-minute writers fill that window — a few hours — every
        // scanned row is a heartbeat, all are discarded, and the page is empty.
        let path = scratch("heartbeat-crowding");

        // One real thing he did, then far more heartbeats than the scan window.
        let mut entries = vec![machine(
            "eevee.machine.read_file",
            1_000,
            MachineAccessOutcome::Succeeded,
        )];
        for index in 0..400 {
            entries.push(machine(
                "eevee.care.ambient_nudge_check",
                2_000 + index,
                MachineAccessOutcome::Succeeded,
            ));
        }
        write_machine(&path, entries);

        let trail = TrailReader::new(&path)
            .read(30, false)
            .expect("a readable trail");
        assert!(
            trail
                .entries
                .iter()
                // The headline is humanised — "read file", not the tool id.
                .any(|entry| entry.headline.contains("read file")),
            "the one thing he actually did must still be visible behind 400 heartbeats; got {:?}",
            trail.entries.iter().take(3).collect::<Vec<_>>()
        );
    }
}
