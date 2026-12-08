//! Append-only record of every machine-access tool invocation.
//!
//! # Why this is not the approval gate, and must never become one
//!
//! The read tier is ungated on purpose: a diagnosis that stops six times to ask
//! permission is not a diagnosis. What replaces the prompt is *accountability
//! after the fact* — an unbroken record of what Eevee looked at. So this log
//! has one hard property beyond durability: it can never block, never prompt,
//! and never fail an invocation. A tool that could be stopped by its own audit
//! trail would have turned the trail into a gate through the back door, and the
//! first time the disk was full Eevee would silently lose the ability to read
//! a file.
//!
//! That is why writes go through a dedicated thread behind an unbounded
//! channel, exactly like [`crate::audit`]: `record` enqueues and returns. A dead
//! writer thread is reported on stderr and nothing else happens, matching the
//! failure manifesto's rule that degraded observability must not take the
//! runtime down with it.
//!
//! # What is written, and what deliberately is not
//!
//! Tool id, invocation id, timestamp, redacted arguments, outcome, failure code
//! and **byte count**. Never the bytes themselves. The whole hazard the read
//! tier introduces is secret material reaching somewhere it should not, and a
//! log that stored file contents would be a second copy of exactly that, on
//! disk, forever. Argument redaction happens before the entry is built, in
//! `eevee_runtime::machine_access::redact_machine_access_arguments`; this
//! module stores what it is handed.
//!
//! Refusals are logged as loudly as successes. An attempt to read `~/.ssh/id_rsa`
//! that the hygiene rule stopped is the single most interesting row this table
//! can hold — it is how an induced read would first become visible — so the
//! outcome is `refused` and the failure code names the rule.
//!
//! # The mutation tier's rows
//!
//! The gated half of machine access writes here too, and carries one extra
//! column: `approval_id`, the owner decision that permitted it. So the table
//! answers two different questions with the same shape. `WHERE outcome =
//! 'refused'` is where an induced read or an unapproved change shows up;
//! `WHERE approval_id IS NOT NULL` is everything Eevee changed, next to the
//! decision that let her.
//!
//! Note the property above is unchanged by this: the log still cannot stop an
//! invocation. For the read tier that is because the tier is ungated and the
//! record stands where a prompt would. For the mutation tier it is because the
//! approval is the gate, and a mutation the owner has already approved must not
//! then fail on a full disk.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::JoinHandle;

use rusqlite::{Connection, params};

use crate::audit::run_migrations;
use crate::database_error;

/// How an invocation ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MachineAccessOutcome {
    Succeeded,
    /// A policy decision: the kill switch, credential hygiene, a binary file.
    Refused,
    /// Something went wrong that was not a decision.
    Failed,
}

impl MachineAccessOutcome {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Refused => "refused",
            Self::Failed => "failed",
        }
    }
}

/// One invocation, as it is written down.
#[derive(Clone, Debug, PartialEq)]
pub struct MachineAccessLogEntry {
    pub tool_id: String,
    pub invocation_id: String,
    pub invoked_at_unix_ms: i64,
    /// Already redacted by the caller. This module does not inspect it.
    pub arguments_json: String,
    pub outcome: MachineAccessOutcome,
    pub failure_code: Option<String>,
    /// Bytes of tool output handed back to the model — the size of the read,
    /// never its content.
    pub bytes_returned: i64,
    pub detail: Option<String>,
    /// The owner approval this invocation ran under. `Some` for every mutation
    /// and `None` for every read — which is what makes "everything Eevee
    /// changed, and the decision that let her" a query rather than a
    /// reconstruction from timestamps.
    pub approval_id: Option<String>,
}

/// One persisted row, with the sequence number that gives arrival order.
#[derive(Clone, Debug, PartialEq)]
pub struct MachineAccessLogRow {
    pub seq: i64,
    pub tool_id: String,
    pub invocation_id: String,
    pub invoked_at_unix_ms: i64,
    pub arguments_json: String,
    pub outcome: String,
    pub failure_code: Option<String>,
    pub bytes_returned: i64,
    pub detail: Option<String>,
    pub approval_id: Option<String>,
}

fn insert_entry(connection: &Connection, entry: &MachineAccessLogEntry) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO machine_access_log (
                tool_id, invocation_id, invoked_at_unix_ms, arguments_json,
                outcome, failure_code, bytes_returned, detail, approval_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                entry.tool_id,
                entry.invocation_id,
                entry.invoked_at_unix_ms,
                entry.arguments_json,
                entry.outcome.label(),
                entry.failure_code,
                entry.bytes_returned,
                entry.detail,
                entry.approval_id,
            ],
        )
        .map(|_| ())
        .map_err(database_error)
}

/// Cloneable, cheap, and non-blocking. `record` returns as soon as the entry is
/// on the queue.
#[derive(Clone, Debug)]
pub struct MachineAccessLogHandle {
    sender: mpsc::Sender<MachineAccessLogEntry>,
}

impl MachineAccessLogHandle {
    pub fn record(&self, entry: MachineAccessLogEntry) {
        // Fail-open, loudly. See the module docs: an audit trail that can stop
        // a read has become a gate, and this tier is deliberately ungated.
        if self.sender.send(entry).is_err() {
            eprintln!("[machine-access] writer thread is down; invocation not recorded");
        }
    }
}

/// Spawn the writer thread. It owns its connection and drains until every
/// handle is dropped.
pub fn spawn_machine_access_log_writer(
    path: PathBuf,
) -> Result<(MachineAccessLogHandle, JoinHandle<()>), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut connection = Connection::open(&path).map_err(database_error)?;
    run_migrations(&mut connection)?;

    let (sender, receiver) = mpsc::channel::<MachineAccessLogEntry>();
    let join = std::thread::Builder::new()
        .name("eevee-machine-access-log".into())
        .spawn(move || {
            while let Ok(entry) = receiver.recv() {
                if let Err(error) = insert_entry(&connection, &entry) {
                    eprintln!("[machine-access] failed to persist invocation: {error}");
                }
            }
        })
        .map_err(|error| error.to_string())?;

    Ok((MachineAccessLogHandle { sender }, join))
}

/// Read side, connection-per-query like the rest of the store.
pub struct MachineAccessLog {
    path: PathBuf,
}

impl MachineAccessLog {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn query(
        &self,
        where_clause: &str,
        param: Option<&str>,
        limit: u32,
    ) -> Result<Vec<MachineAccessLogRow>, String> {
        let mut connection = Connection::open(&self.path).map_err(database_error)?;
        run_migrations(&mut connection)?;
        let sql = format!(
            "SELECT seq, tool_id, invocation_id, invoked_at_unix_ms, arguments_json,
                    outcome, failure_code, bytes_returned, detail, approval_id
             FROM machine_access_log {where_clause}
             ORDER BY seq DESC LIMIT {limit}"
        );
        let mut statement = connection.prepare(&sql).map_err(database_error)?;
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<MachineAccessLogRow> {
            Ok(MachineAccessLogRow {
                seq: row.get(0)?,
                tool_id: row.get(1)?,
                invocation_id: row.get(2)?,
                invoked_at_unix_ms: row.get(3)?,
                arguments_json: row.get(4)?,
                outcome: row.get(5)?,
                failure_code: row.get(6)?,
                bytes_returned: row.get(7)?,
                detail: row.get(8)?,
                approval_id: row.get(9)?,
            })
        };
        let rows = match param {
            Some(value) => statement
                .query_map(params![value], map_row)
                .map_err(database_error)?
                .collect::<Result<Vec<_>, _>>(),
            None => statement
                .query_map([], map_row)
                .map_err(database_error)?
                .collect::<Result<Vec<_>, _>>(),
        };
        rows.map_err(database_error)
    }

    pub fn recent(&self, limit: u32) -> Result<Vec<MachineAccessLogRow>, String> {
        self.query("", None, limit)
    }

    /// How many heartbeat rows the newest `limit` would have contained.
    ///
    /// The count `recent_excluding` leaves out, so the panel can still say "N
    /// held back" rather than silently shrinking.
    pub fn count_ambient_within(
        &self,
        excluded_tool_ids: &[&str],
        limit: u32,
    ) -> Result<usize, String> {
        if excluded_tool_ids.is_empty() {
            return Ok(0);
        }
        let list = excluded_tool_ids
            .iter()
            .map(|id| format!("'{}'", id.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(", ");
        let mut connection = Connection::open(&self.path).map_err(database_error)?;
        run_migrations(&mut connection)?;
        let sql = format!(
            "SELECT COUNT(*) FROM (
                 SELECT tool_id, outcome, approval_id FROM machine_access_log
                 ORDER BY seq DESC LIMIT {limit}
             ) WHERE tool_id IN ({list}) AND outcome = 'succeeded' AND approval_id IS NULL"
        );
        let count: i64 = connection
            .query_row(&sql, [], |row| row.get(0))
            .map_err(database_error)?;
        Ok(count.max(0) as usize)
    }

    /// The newest rows, skipping the heartbeat samplers.
    ///
    /// # Why the filter has to be in the query
    ///
    /// `trail::read` scans `limit * OVERSAMPLE` rows and then discards the
    /// Routine ones. That works when routine rows are rare and fails exactly
    /// when they are not: the ambient samplers write once a minute forever, so
    /// after a few hours every row in the scan window is a heartbeat, all of
    /// them are discarded, and the page comes back empty — every file Eevee
    /// read and every command she ran having fallen off the end of the window
    /// before the filter ever looked at them.
    ///
    /// Classifying them Routine fixed what the panel SAYS about each row.
    /// Only this fixes which rows it can still see.
    pub fn recent_excluding(
        &self,
        excluded_tool_ids: &[&str],
        limit: u32,
    ) -> Result<Vec<MachineAccessLogRow>, String> {
        if excluded_tool_ids.is_empty() {
            return self.recent(limit);
        }
        // Built rather than bound, because the list is a compile-time constant
        // of this crate's own ids and rusqlite cannot bind a variable-length
        // IN-list. Each id is quoted defensively all the same.
        let list = excluded_tool_ids
            .iter()
            .map(|id| format!("'{}'", id.replace('\'', "''")))
            .collect::<Vec<_>>()
            .join(", ");
        // Only the rows the trail would classify Routine anyway: an ambient
        // tool that SUCCEEDED and carried no approval. A refusal from the same
        // tool is the kill switch firing, and a refusal is exactly what he
        // needs to see — `a_refusal_is_always_shown_even_from_an_ambient_tool`
        // pins that, and the first version of this filter broke it by excluding
        // the tool wholesale.
        self.query(
            &format!(
                "WHERE NOT (tool_id IN ({list}) AND outcome = 'succeeded' AND approval_id IS NULL)"
            ),
            None,
            limit,
        )
    }

    pub fn for_tool(&self, tool_id: &str, limit: u32) -> Result<Vec<MachineAccessLogRow>, String> {
        self.query("WHERE tool_id = ?1", Some(tool_id), limit)
    }

    pub fn refusals(&self, limit: u32) -> Result<Vec<MachineAccessLogRow>, String> {
        self.query("WHERE outcome = 'refused'", None, limit)
    }

    /// Every invocation that changed the machine, newest first. The mutation
    /// tier's counterpart to [`Self::refusals`]: one is where an induced read
    /// shows up, this is where an unintended change does.
    pub fn mutations(&self, limit: u32) -> Result<Vec<MachineAccessLogRow>, String> {
        self.query("WHERE approval_id IS NOT NULL", None, limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "eevee-machine-access-test-{}-{}.sqlite3",
            std::process::id(),
            tag
        ))
    }

    fn entry(tool_id: &str, outcome: MachineAccessOutcome) -> MachineAccessLogEntry {
        MachineAccessLogEntry {
            tool_id: tool_id.into(),
            invocation_id: "invocation-1".into(),
            invoked_at_unix_ms: 1_700_000_000_000,
            arguments_json: r#"{"path":"/tmp/app.log"}"#.into(),
            outcome,
            failure_code: (outcome != MachineAccessOutcome::Succeeded)
                .then(|| "machine_secret_refused".to_string()),
            bytes_returned: 128,
            detail: None,
            approval_id: None,
        }
    }

    fn mutation(tool_id: &str, approval_id: &str) -> MachineAccessLogEntry {
        MachineAccessLogEntry {
            approval_id: Some(approval_id.into()),
            ..entry(tool_id, MachineAccessOutcome::Succeeded)
        }
    }

    #[test]
    fn every_invocation_is_appended_and_readable_newest_first() {
        let path = temp_db("append");
        let _ = std::fs::remove_file(&path);
        let (handle, join) = spawn_machine_access_log_writer(path.clone()).unwrap();
        handle.record(entry(
            "eevee.machine.read_file",
            MachineAccessOutcome::Succeeded,
        ));
        handle.record(entry(
            "eevee.machine.read_file",
            MachineAccessOutcome::Refused,
        ));
        handle.record(entry(
            "eevee.machine.list_processes",
            MachineAccessOutcome::Succeeded,
        ));
        drop(handle);
        join.join().unwrap();

        let log = MachineAccessLog::new(&path);
        let rows = log.recent(10).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].tool_id, "eevee.machine.list_processes");
        assert_eq!(rows[0].seq, 3);
        assert_eq!(rows[0].bytes_returned, 128);

        assert_eq!(
            log.for_tool("eevee.machine.read_file", 10).unwrap().len(),
            2
        );
        let refusals = log.refusals(10).unwrap();
        assert_eq!(refusals.len(), 1, "a refusal is the most interesting row");
        assert_eq!(
            refusals[0].failure_code.as_deref(),
            Some("machine_secret_refused")
        );
        let _ = std::fs::remove_file(&path);
    }

    /// Append-only in the sense that matters: a second run of the writer adds
    /// to what a previous process left behind rather than replacing it.
    #[test]
    fn a_restart_appends_rather_than_replacing() {
        let path = temp_db("restart");
        let _ = std::fs::remove_file(&path);
        let (handle, join) = spawn_machine_access_log_writer(path.clone()).unwrap();
        handle.record(entry(
            "eevee.machine.read_file",
            MachineAccessOutcome::Succeeded,
        ));
        drop(handle);
        join.join().unwrap();

        let (handle, join) = spawn_machine_access_log_writer(path.clone()).unwrap();
        handle.record(entry(
            "eevee.machine.git_history",
            MachineAccessOutcome::Failed,
        ));
        drop(handle);
        join.join().unwrap();

        let rows = MachineAccessLog::new(&path).recent(10).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].tool_id, "eevee.machine.read_file");
        let _ = std::fs::remove_file(&path);
    }

    /// The mutation tier's row carries the approval that permitted it, and the
    /// read tier's does not. That difference is the query.
    #[test]
    fn a_mutation_is_recorded_with_the_approval_that_permitted_it() {
        let path = temp_db("mutations");
        let _ = std::fs::remove_file(&path);
        let (handle, join) = spawn_machine_access_log_writer(path.clone()).unwrap();
        handle.record(entry(
            "eevee.machine.read_file",
            MachineAccessOutcome::Succeeded,
        ));
        handle.record(mutation("eevee.machine.run_shell", "approval-7"));
        handle.record(mutation("eevee.machine.git_push", "approval-8"));
        drop(handle);
        join.join().unwrap();

        let log = MachineAccessLog::new(&path);
        let mutations = log.mutations(10).unwrap();
        assert_eq!(mutations.len(), 2, "a read must not look like a change");
        assert_eq!(mutations[0].tool_id, "eevee.machine.git_push");
        assert_eq!(mutations[0].approval_id.as_deref(), Some("approval-8"));
        assert!(
            log.recent(10)
                .unwrap()
                .iter()
                .any(|row| row.tool_id == "eevee.machine.read_file" && row.approval_id.is_none())
        );
        let _ = std::fs::remove_file(&path);
    }

    /// The property the module exists to guarantee: recording never blocks and
    /// never fails the caller, even when the writer is gone entirely. If this
    /// ever became a `Result` the caller had to handle, the audit trail would
    /// have turned into the gate this tier deliberately does not have.
    #[test]
    fn recording_with_no_writer_is_a_no_op_not_a_failure() {
        let (sender, receiver) = mpsc::channel();
        drop(receiver);
        let orphan = MachineAccessLogHandle { sender };
        orphan.record(entry(
            "eevee.machine.read_file",
            MachineAccessOutcome::Succeeded,
        ));
    }
}
