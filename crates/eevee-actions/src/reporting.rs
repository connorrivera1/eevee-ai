//! Turning a finished execution into a report the owner can actually see.
//!
//! # The gap this closes
//!
//! `agent_reports` has held zero rows for the entire life of this database. Not
//! because delegation was never attempted — the execution machinery is complete
//! and rigorous, refusing to mark a task done until every success criterion has
//! direct verified evidence — but because nothing ever converted a finished
//! `AgentExecutionRecord` into an `AgentReport`.
//!
//! The consequence, measured on the owner's machine:
//!
//! ```text
//! agent_reports    0
//! task_history     0
//! projects         0
//! ```
//!
//! `AgentEvent::ReportRecorded` is defined, the runtime reducer handles it, the
//! database has a table for it and the UI can render it. The only code that
//! ever emitted one was a test. So the manager-and-specialists architecture the
//! whole system is built around could run a job perfectly and leave no trace
//! that it had — which is indistinguishable, from the owner's side, from never
//! having run at all.
//!
//! This module is the missing conversion, and only that. It is pure: no
//! runtime, no database, no clock beyond what it is handed, so the mapping can
//! be tested exactly as it will run.
//!
//! # Why the report is not just a status copy
//!
//! A status says whether the machine is happy. A report has to answer the
//! question the owner actually asks, which is "what did it do, and can I trust
//! it" — so the evidence that satisfied each criterion travels with it, and a
//! failure carries the reason rather than the word "failed".

use crate::agent_execution::{AgentExecutionRecord, AgentExecutionStatus};
use crate::operations::{AgentReport, AgentReportStatus};

/// The most detail worth carrying into a line the owner may hear read aloud.
const OUTCOME_LIMIT: usize = 400;
/// Evidence ids are for tracing, not for reading — a handful is orientation,
/// forty is a wall.
const MAX_EVIDENCE: usize = 6;

fn bounded(text: &str, limit: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let kept: String = text.chars().take(limit).collect();
    format!("{}…", kept.trim_end())
}

/// Map the execution's status onto the three the report knows.
///
/// Deliberately lossy in one direction only. `Cancelled` and `Interrupted`
/// report as `Blocked` rather than `Failed`, because neither is the worker
/// getting something wrong and calling them failures would teach the owner to
/// distrust a crew that behaved correctly.
fn status_of(status: AgentExecutionStatus) -> Option<AgentReportStatus> {
    match status {
        AgentExecutionStatus::Completed => Some(AgentReportStatus::Completed),
        AgentExecutionStatus::Failed => Some(AgentReportStatus::Failed),
        AgentExecutionStatus::Blocked
        | AgentExecutionStatus::Cancelled
        | AgentExecutionStatus::Interrupted => Some(AgentReportStatus::Blocked),
        // Still in flight. A report about an unfinished job would be the exact
        // thing the prompt forbids her to do out loud.
        AgentExecutionStatus::Queued
        | AgentExecutionStatus::Running
        | AgentExecutionStatus::Verifying
        | AgentExecutionStatus::AwaitingApproval => None,
    }
}

/// Build the report for a finished execution, or `None` while it is still
/// running.
///
/// Returning `None` rather than a provisional report is the whole discipline
/// here: "never claim an action, delegation, result or background process
/// without direct evidence" is a rule Eevee is held to, and a report is
/// precisely a claim.
pub fn report_from_execution(record: &AgentExecutionRecord) -> Option<AgentReport> {
    let status = status_of(record.status)?;

    let duration_ms = record
        .completed_at_unix_ms
        .and_then(|done| done.checked_sub(record.created_at_unix_ms));

    // What actually happened, in the worker's own terms where it said so.
    let outcome = match status {
        AgentReportStatus::Completed => Some(bounded(&record.task.objective, OUTCOME_LIMIT)),
        _ => None,
    };

    // Why it did not, when it did not. A failure that reports only "failed"
    // sends the owner back to the logs, which is the situation the trail
    // exists to end.
    let issue = match status {
        AgentReportStatus::Failed => record
            .failure
            .as_ref()
            .map(|failure| bounded(&failure.message, OUTCOME_LIMIT)),
        AgentReportStatus::Blocked => record.blocker.as_ref().map(|blocker| {
            // The blocker carries the one thing that actually helps: the
            // smallest action the owner could take to unblock it. Leading with
            // the message and following with that is the difference between a
            // status and something he can act on.
            let message = bounded(&blocker.message, OUTCOME_LIMIT);
            match blocker
                .smallest_owner_action
                .as_deref()
                .map(str::trim)
                .filter(|action| !action.is_empty())
            {
                Some(action) => format!("{message} — {}", bounded(action, OUTCOME_LIMIT)),
                None => message,
            }
        }),
        AgentReportStatus::Completed => None,
    };

    // The evidence that satisfied the criteria, so "can I trust it" has an
    // answer that is not "because it said so".
    let verification_evidence = record
        .evidence
        .iter()
        .take(MAX_EVIDENCE)
        .map(|evidence| evidence.id.to_string())
        .collect();

    Some(AgentReport {
        id: record.id.to_string(),
        agent_id: record.task.worker_id.to_string(),
        status,
        task: bounded(&record.task.objective, OUTCOME_LIMIT),
        outcome,
        issue,
        duration_ms,
        // Artifacts are named by the tools that produced them, not inferred
        // here — an invented path in a report is worse than an absent one.
        artifacts: Vec::new(),
        verification_evidence,
        remaining_risks: Vec::new(),
        approval: None,
        role_output: serde_json::Value::Null,
        created_at_unix_ms: u128::from(
            record
                .completed_at_unix_ms
                .unwrap_or(record.updated_at_unix_ms),
        ),
    })
}
