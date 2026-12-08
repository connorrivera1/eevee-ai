//! Durable append-only audit log.
//!
//! Every Domain and Audit event the runtime records is tee'd here via a
//! dedicated writer thread (the runtime stays I/O-free; the sink only
//! enqueues). The log is append-only: nothing in Eevee ever updates or
//! deletes a row. Projections/Ephemeral events are recomputable and are NOT
//! persisted. See docs/architecture/event-system-specification.md.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::JoinHandle;

use eevee_events::{EventClass, EventEnvelope};
use rusqlite::{Connection, params};

use crate::database_error;

/// Schema migrations, applied in order via `PRAGMA user_version`.
/// Index N holds the SQL that upgrades a database at user_version N to N+1.
/// NEVER edit an existing entry — append new ones.
const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE IF NOT EXISTS runtime_metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS conversation_log (
        id TEXT PRIMARY KEY, speaker TEXT NOT NULL, message TEXT NOT NULL,
        entry_type TEXT NOT NULL, position INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS recent_activity (
        id TEXT PRIMARY KEY, title TEXT NOT NULL, detail TEXT NOT NULL, position INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS task_history (
        id TEXT PRIMARY KEY, title TEXT NOT NULL, status TEXT NOT NULL,
        current_step TEXT NOT NULL, position INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS approval_history (
        id TEXT PRIMARY KEY, actor TEXT NOT NULL, capability TEXT NOT NULL, scope TEXT NOT NULL,
        reason TEXT NOT NULL, status TEXT NOT NULL, position INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS session_reports (
        id TEXT PRIMARY KEY, title TEXT NOT NULL, status TEXT NOT NULL, position INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS sessions (
        session_id TEXT PRIMARY KEY, started_at_unix_ms INTEGER NOT NULL,
        ended_at_unix_ms INTEGER, duration_ms INTEGER,
        tasks_created INTEGER NOT NULL, tasks_completed INTEGER NOT NULL,
        approvals_requested INTEGER NOT NULL, approvals_resolved INTEGER NOT NULL,
        planner_requests INTEGER NOT NULL, runtime_events INTEGER NOT NULL,
        position INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, payload_json TEXT NOT NULL, position INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS agent_reports (id TEXT PRIMARY KEY, payload_json TEXT NOT NULL, position INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS memory_state (
        singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1), payload_json TEXT NOT NULL);
    ",
    "
    CREATE TABLE IF NOT EXISTS audit_log (
        seq INTEGER PRIMARY KEY AUTOINCREMENT, event_id TEXT NOT NULL,
        occurred_at_unix_ms INTEGER NOT NULL, class TEXT NOT NULL,
        actor TEXT NOT NULL, source TEXT NOT NULL, correlation_id TEXT NOT NULL,
        causation_id TEXT, agent_id TEXT, payload_json TEXT NOT NULL);
    CREATE INDEX IF NOT EXISTS idx_audit_correlation ON audit_log(correlation_id);
    CREATE INDEX IF NOT EXISTS idx_audit_agent ON audit_log(agent_id);
    ",
    "", "", "", "", "", "",
    "
    DELETE FROM task_history;
    DELETE FROM approval_history;
    DELETE FROM session_reports;
    DELETE FROM sessions;
    DELETE FROM recent_activity;
    DELETE FROM projects;
    DELETE FROM agent_reports;
    DELETE FROM memory_state;
    DELETE FROM audit_log;
    DELETE FROM runtime_metadata WHERE key IN ('supervision', 'current_project_id');
    ",
    "
    ALTER TABLE approval_history ADD COLUMN payload_json TEXT;
    CREATE TABLE IF NOT EXISTS goal_execution_state (
        singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
        schema_version INTEGER NOT NULL,
        payload_json TEXT NOT NULL,
        updated_at_unix_ms INTEGER NOT NULL
    );
    ",
    "
    CREATE TABLE IF NOT EXISTS recommendation_state (
        singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
        schema_version INTEGER NOT NULL,
        payload_json TEXT NOT NULL,
        updated_at_unix_ms INTEGER NOT NULL
    );
    ",
    "
    CREATE TABLE IF NOT EXISTS analytics_state (
        singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
        schema_version INTEGER NOT NULL,
        payload_json TEXT NOT NULL,
        updated_at_unix_ms INTEGER NOT NULL
    );
    ",
    "
    ALTER TABLE memory_state ADD COLUMN schema_version INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE memory_state ADD COLUMN updated_at_unix_ms INTEGER NOT NULL DEFAULT 0;
    ",
    // What the night silence withheld, so a 3am restart cannot quietly erase
    // the morning briefing the owner was promised. `seq` gives arrival order
    // that survives eviction; `item_id` is unique so an at-least-once caller
    // cannot turn one withheld headline into five. See night_log.rs.
    "
    CREATE TABLE IF NOT EXISTS deferred_night_item (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        item_id TEXT NOT NULL UNIQUE,
        period_start_unix_ms INTEGER NOT NULL,
        at_unix_ms INTEGER NOT NULL,
        item_text TEXT NOT NULL,
        source TEXT NOT NULL,
        trust TEXT NOT NULL,
        disposition TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_deferred_night_period
        ON deferred_night_item(period_start_unix_ms);
    CREATE TABLE IF NOT EXISTS deferred_night_period (
        period_start_unix_ms INTEGER PRIMARY KEY,
        dropped INTEGER NOT NULL
    );
    ",
    // Every machine-access read, in arrival order. Append-only like audit_log,
    // and for the same reason turned inside out: that tier is ungated, so the
    // record of what Eevee looked at is the only thing standing where an
    // approval prompt would otherwise be. `bytes_returned` is the size of the
    // read and never its content — see machine_access_log.rs.
    "
    CREATE TABLE IF NOT EXISTS machine_access_log (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        tool_id TEXT NOT NULL,
        invocation_id TEXT NOT NULL,
        invoked_at_unix_ms INTEGER NOT NULL,
        arguments_json TEXT NOT NULL,
        outcome TEXT NOT NULL,
        failure_code TEXT,
        bytes_returned INTEGER NOT NULL,
        detail TEXT
    );
    CREATE INDEX IF NOT EXISTS idx_machine_access_tool ON machine_access_log(tool_id);
    CREATE INDEX IF NOT EXISTS idx_machine_access_time ON machine_access_log(invoked_at_unix_ms);
    CREATE INDEX IF NOT EXISTS idx_machine_access_outcome ON machine_access_log(outcome);
    ",
    // The owner approval a machine mutation ran under. Nullable because the
    // read tier is ungated and has none — which is exactly what makes the
    // column worth having: `WHERE approval_id IS NOT NULL` is the list of
    // everything Eevee changed, next to the decision that permitted each one.
    // Rows written before the mutation tier existed keep NULL, which reads
    // correctly: they were reads.
    "
    ALTER TABLE machine_access_log ADD COLUMN approval_id TEXT;
    CREATE INDEX IF NOT EXISTS idx_machine_access_approval
        ON machine_access_log(approval_id);
    ",
    // Spans of attention: what was in front, from when to when, and how much of
    // that the owner was actually at the keyboard for. Keyed by the moment the
    // span began, because spans do not overlap and the pure tracker that writes
    // them holds no row ids — see screen_activity.rs.
    //
    // `active_ms` is a second, smaller number beside the wall clock on purpose.
    // Fifty-two minutes in an editor with a lunch break in it is not fifty-two
    // minutes of work, and a schema with one duration column could not tell the
    // difference. `detail_level` records whether the row names an application
    // or a window, so a span written without an Accessibility grant keeps
    // admitting what it is after one is given.
    "
    CREATE TABLE IF NOT EXISTS activity_session (
        started_at_unix_ms INTEGER PRIMARY KEY,
        application TEXT NOT NULL,
        bundle_id TEXT,
        detail_level TEXT NOT NULL,
        ended_at_unix_ms INTEGER NOT NULL,
        active_ms INTEGER NOT NULL,
        sample_count INTEGER NOT NULL,
        closed INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_activity_session_end
        ON activity_session(ended_at_unix_ms);
    CREATE INDEX IF NOT EXISTS idx_activity_session_open
        ON activity_session(closed);
    CREATE TABLE IF NOT EXISTS activity_absence (
        started_at_unix_ms INTEGER PRIMARY KEY,
        ended_at_unix_ms INTEGER,
        closed INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_activity_absence_open
        ON activity_absence(closed);
    ",
    // The two halves of self-care that cannot be recomputed. See self_care.rs.
    //
    // `care_intake` is keyed by the tool call that wrote it, because nothing on
    // a Mac can sense a meal and a retried call must therefore land on the row
    // the first attempt wrote rather than beside it — the counts derived from
    // this table are the whole point of it. `at_unix_ms` and
    // `stated_at_unix_ms` are two columns rather than one so that a lunch
    // remembered at four o'clock does not become a lunch eaten at four o'clock.
    //
    // `care_nudge` is keyed by occasion, which is what makes "stated once, then
    // never" a primary key rather than a read-then-write: two evaluations
    // racing on the same fact cannot both conclude they are first, and a
    // restart cannot turn "said" back into "not yet said".
    //
    // `care_engagement` is the durable half of `quietHoursGate.markOpened` —
    // the only thing that lets the Rust side resolve the morning hold. Presence
    // is deliberately never written here: a machine left running in an empty
    // room reads as present all night, and the hold is a consent fact.
    "
    CREATE TABLE IF NOT EXISTS care_intake (
        entry_id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        meal TEXT,
        at_unix_ms INTEGER NOT NULL,
        servings INTEGER NOT NULL,
        stated_at_unix_ms INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_care_intake_kind_at
        ON care_intake(kind, at_unix_ms);
    CREATE TABLE IF NOT EXISTS care_nudge (
        occasion TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        stated_at_unix_ms INTEGER NOT NULL,
        measurement_value INTEGER NOT NULL,
        measurement_unit TEXT NOT NULL,
        sentence TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_care_nudge_time
        ON care_nudge(stated_at_unix_ms);
    CREATE TABLE IF NOT EXISTS care_engagement (
        singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
        last_engaged_at_unix_ms INTEGER NOT NULL
    );
    ",
    // The deterministic capability/workspace/authorization/failure control
    // plane. Kept as one versioned aggregate because Core validates all
    // cross-references before either reading or replacing it.
    "
    CREATE TABLE IF NOT EXISTS core_registry_state (
        singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
        schema_version INTEGER NOT NULL,
        payload_json TEXT NOT NULL,
        updated_at_unix_ms INTEGER NOT NULL
    );
    ",
    // Versioned collaboration-domain state: registered surfaces and typed
    // architecture/research/business workspaces. One validated aggregate keeps
    // cross-domain UI references atomic.
    "
    CREATE TABLE IF NOT EXISTS domain_state (
        singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
        schema_version INTEGER NOT NULL,
        payload_json TEXT NOT NULL,
        updated_at_unix_ms INTEGER NOT NULL
    );
    ",
];
/// Bring a connection's schema up to date. Each pending migration runs in its
/// own transaction and bumps `PRAGMA user_version`.
pub fn run_migrations(connection: &mut Connection) -> Result<(), String> {
    let current: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(database_error)?;

    for (index, migration) in MIGRATIONS.iter().enumerate() {
        let target = index as i64 + 1;
        if current >= target {
            continue;
        }
        let transaction = connection.transaction().map_err(database_error)?;
        transaction
            .execute_batch(migration)
            .map_err(database_error)?;
        transaction
            .pragma_update(None, "user_version", target)
            .map_err(database_error)?;
        transaction.commit().map_err(database_error)?;
    }
    Ok(())
}

/// One persisted audit row.
#[derive(Clone, Debug, PartialEq)]
pub struct AuditRow {
    pub seq: i64,
    pub event_id: String,
    pub occurred_at_unix_ms: i64,
    pub class: String,
    pub actor: String,
    pub source: String,
    pub correlation_id: String,
    pub causation_id: Option<String>,
    pub agent_id: Option<String>,
    pub payload_json: String,
}

type AuditRowValues = (
    String,
    i64,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
);

fn event_to_row_values(event: &EventEnvelope) -> Option<AuditRowValues> {
    // Only Domain + Audit classes are durable; the rest are recomputable.
    let class = match event.class() {
        EventClass::Domain => "domain",
        EventClass::Audit => "audit",
        EventClass::Projection | EventClass::Ephemeral => return None,
    };
    let payload_json = serde_json::to_string(&event.payload).ok()?;
    // Agent runs stamp their source as "agent:{id}" so transcripts can be
    // queried per agent.
    let agent_id = event
        .metadata
        .source
        .strip_prefix("agent:")
        .map(|id| id.to_string());
    Some((
        event.id.to_string(),
        event.metadata.occurred_at_unix_ms.min(i64::MAX as u128) as i64,
        class.to_string(),
        event.metadata.actor.clone(),
        event.metadata.source.clone(),
        event.metadata.correlation_id.to_string(),
        event.metadata.causation_id.map(|id| id.to_string()),
        agent_id,
        payload_json,
    ))
}

fn insert_row(connection: &Connection, values: &AuditRowValues) -> Result<(), String> {
    connection
        .execute(
            "INSERT INTO audit_log (
                event_id, occurred_at_unix_ms, class, actor, source,
                correlation_id, causation_id, agent_id, payload_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                values.0, values.1, values.2, values.3, values.4, values.5, values.6, values.7,
                values.8
            ],
        )
        .map(|_| ())
        .map_err(database_error)
}

/// Handle for enqueueing events onto the audit writer thread. Cloneable and
/// cheap; `record` never blocks on disk I/O.
#[derive(Clone)]
pub struct AuditWriterHandle {
    sender: mpsc::Sender<EventEnvelope>,
}

impl AuditWriterHandle {
    /// Enqueue an event for durable persistence. Projection/Ephemeral events
    /// are filtered on the writer thread; sending them here is a no-op.
    pub fn record(&self, event: &EventEnvelope) {
        // A send failure means the writer thread died; the app keeps running
        // (fail-open for observability, per failure-manifesto.md the runtime
        // must not crash because auditing degraded — it logs loudly instead).
        if self.sender.send(event.clone()).is_err() {
            eprintln!("[audit] writer thread is down; event not persisted");
        }
    }
}

/// Spawn the dedicated audit writer thread. It owns its own connection and
/// drains the queue until every handle is dropped.
pub fn spawn_audit_writer(path: PathBuf) -> Result<(AuditWriterHandle, JoinHandle<()>), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut connection = Connection::open(&path).map_err(database_error)?;
    run_migrations(&mut connection)?;

    let (sender, receiver) = mpsc::channel::<EventEnvelope>();
    let join = std::thread::Builder::new()
        .name("eevee-audit-writer".into())
        .spawn(move || {
            while let Ok(event) = receiver.recv() {
                if let Some(values) = event_to_row_values(&event)
                    && let Err(error) = insert_row(&connection, &values)
                {
                    eprintln!("[audit] failed to persist event: {error}");
                }
            }
        })
        .map_err(|error| error.to_string())?;

    Ok((AuditWriterHandle { sender }, join))
}

/// Read-side of the audit log (opens a fresh connection per query, matching
/// the store's connection-per-operation pattern).
pub struct AuditLog {
    path: PathBuf,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AuditWindowAggregate {
    pub domain_event_count: u64,
    pub audit_event_count: u64,
}

impl AuditLog {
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
    ) -> Result<Vec<AuditRow>, String> {
        let mut connection = Connection::open(&self.path).map_err(database_error)?;
        run_migrations(&mut connection)?;
        let sql = format!(
            "SELECT seq, event_id, occurred_at_unix_ms, class, actor, source,
                    correlation_id, causation_id, agent_id, payload_json
             FROM audit_log {where_clause}
             ORDER BY seq DESC LIMIT {limit}"
        );
        let mut statement = connection.prepare(&sql).map_err(database_error)?;
        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<AuditRow> {
            Ok(AuditRow {
                seq: row.get(0)?,
                event_id: row.get(1)?,
                occurred_at_unix_ms: row.get(2)?,
                class: row.get(3)?,
                actor: row.get(4)?,
                source: row.get(5)?,
                correlation_id: row.get(6)?,
                causation_id: row.get(7)?,
                agent_id: row.get(8)?,
                payload_json: row.get(9)?,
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

    pub fn recent(&self, limit: u32) -> Result<Vec<AuditRow>, String> {
        self.query("", None, limit)
    }

    pub fn events_for_agent(&self, agent_id: &str, limit: u32) -> Result<Vec<AuditRow>, String> {
        self.query("WHERE agent_id = ?1", Some(agent_id), limit)
    }

    pub fn events_for_correlation(
        &self,
        correlation_id: &str,
        limit: u32,
    ) -> Result<Vec<AuditRow>, String> {
        self.query("WHERE correlation_id = ?1", Some(correlation_id), limit)
    }

    pub fn aggregate_exact_window(
        &self,
        start_unix_ms: u64,
        end_unix_ms: u64,
    ) -> Result<AuditWindowAggregate, String> {
        if start_unix_ms >= end_unix_ms {
            return Err("Audit aggregation requires a positive exact time window".into());
        }
        let mut connection = Connection::open(&self.path).map_err(database_error)?;
        run_migrations(&mut connection)?;
        let start = start_unix_ms.min(i64::MAX as u64) as i64;
        let end = end_unix_ms.min(i64::MAX as u64) as i64;
        let mut statement = connection
            .prepare(
                "
                SELECT class, COUNT(*)
                FROM audit_log
                WHERE occurred_at_unix_ms >= ?1 AND occurred_at_unix_ms < ?2
                GROUP BY class
                ",
            )
            .map_err(database_error)?;
        let rows = statement
            .query_map(params![start, end], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(database_error)?;
        let mut aggregate = AuditWindowAggregate::default();
        for row in rows {
            let (class, count) = row.map_err(database_error)?;
            let count = u64::try_from(count.max(0)).unwrap_or_default();
            match class.as_str() {
                "domain" => aggregate.domain_event_count = count,
                "audit" => aggregate.audit_event_count = count,
                _ => {}
            }
        }
        Ok(aggregate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_events::{AuditEvent, CorrelationId, DomainEvent, EphemeralEvent, EventPayload};

    fn temp_db(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "eevee-audit-test-{}-{}.sqlite3",
            std::process::id(),
            tag
        ))
    }

    #[test]
    fn migrations_are_idempotent_and_versioned() {
        let path = temp_db("migrate");
        let _ = std::fs::remove_file(&path);
        let mut connection = Connection::open(&path).unwrap();
        run_migrations(&mut connection).unwrap();
        run_migrations(&mut connection).unwrap();
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, MIGRATIONS.len() as i64);
        let memory_table: String = connection
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'memory_state'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(memory_table, "memory_state");
        let goal_table: String = connection
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'goal_execution_state'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(goal_table, "goal_execution_state");
        let recommendation_table: String = connection
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'recommendation_state'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(recommendation_table, "recommendation_state");
        let core_registry_table: String = connection
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'core_registry_state'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(core_registry_table, "core_registry_state");
        let domain_state_table: String = connection
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'domain_state'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(domain_state_table, "domain_state");
        let analytics_table: String = connection
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'analytics_state'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(analytics_table, "analytics_state");
        let memory_columns = connection
            .prepare("PRAGMA table_info(memory_state)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(
            memory_columns
                .iter()
                .any(|column| column == "schema_version")
        );
        assert!(
            memory_columns
                .iter()
                .any(|column| column == "updated_at_unix_ms")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn populated_legacy_database_migrates_without_losing_approval_rows() {
        let path = temp_db("goal-migration");
        let _ = std::fs::remove_file(&path);
        let mut connection = Connection::open(&path).unwrap();
        for (index, migration) in MIGRATIONS
            .iter()
            .take(MIGRATIONS.len().saturating_sub(1))
            .enumerate()
        {
            connection.execute_batch(migration).unwrap();
            connection
                .pragma_update(None, "user_version", index as i64 + 1)
                .unwrap();
        }
        connection
            .execute(
                "INSERT INTO approval_history
                    (id, actor, capability, scope, reason, status, position)
                 VALUES ('approval-legacy', 'owner', 'open', 'Xcode', 'test', '\"Pending\"', 0)",
                [],
            )
            .unwrap();

        run_migrations(&mut connection).unwrap();

        let row: (String, Option<String>) = connection
            .query_row(
                "SELECT id, payload_json FROM approval_history WHERE id = 'approval-legacy'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(row.0, "approval-legacy");
        assert_eq!(row.1, None);
        let goal_table: String = connection
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'goal_execution_state'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(goal_table, "goal_execution_state");
        let recommendation_table: String = connection
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'recommendation_state'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(recommendation_table, "recommendation_state");
        let analytics_table: String = connection
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'analytics_state'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(analytics_table, "analytics_state");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn writer_persists_domain_events_and_skips_ephemeral() {
        let path = temp_db("writer");
        let _ = std::fs::remove_file(&path);
        let (handle, join) = spawn_audit_writer(path.clone()).unwrap();

        handle.record(&EventEnvelope::new(
            EventPayload::Domain(DomainEvent::TaskStarted {
                task_id: "task-1".into(),
                title: "Test".into(),
            }),
            "runtime",
            "agent:sales",
            CorrelationId::new("corr-1"),
        ));
        handle.record(&EventEnvelope::new(
            EventPayload::Ephemeral(EphemeralEvent::RuntimeHeartbeat {
                status: "ok".into(),
            }),
            "runtime",
            "eevee-runtime",
            CorrelationId::new("corr-1"),
        ));

        drop(handle); // close the queue so the thread drains and exits
        join.join().unwrap();

        let log = AuditLog::new(&path);
        let rows = log.recent(10).unwrap();
        assert_eq!(rows.len(), 1, "only the Domain event should persist");
        assert_eq!(rows[0].agent_id.as_deref(), Some("sales"));
        assert_eq!(rows[0].class, "domain");
        assert!(rows[0].payload_json.contains("TaskStarted"));

        let by_agent = log.events_for_agent("sales", 10).unwrap();
        assert_eq!(by_agent.len(), 1);
        let by_corr = log.events_for_correlation("corr-1", 10).unwrap();
        assert_eq!(by_corr.len(), 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn exact_window_aggregation_counts_only_durable_event_classes() {
        let path = temp_db("window-aggregate");
        let _ = std::fs::remove_file(&path);
        let (handle, join) = spawn_audit_writer(path.clone()).unwrap();
        handle.record(&EventEnvelope::new(
            EventPayload::Domain(DomainEvent::TaskStarted {
                task_id: "task-window".into(),
                title: "Window".into(),
            }),
            "runtime",
            "eevee-runtime",
            CorrelationId::new("window"),
        ));
        handle.record(&EventEnvelope::new(
            EventPayload::Audit(AuditEvent::PrivilegedActionDenied {
                reason: "test".into(),
            }),
            "runtime",
            "eevee-runtime",
            CorrelationId::new("window"),
        ));
        handle.record(&EventEnvelope::new(
            EventPayload::Ephemeral(EphemeralEvent::RuntimeHeartbeat {
                status: "ready".into(),
            }),
            "runtime",
            "eevee-runtime",
            CorrelationId::new("window"),
        ));
        drop(handle);
        join.join().unwrap();

        let aggregate = AuditLog::new(&path)
            .aggregate_exact_window(1, i64::MAX as u64)
            .unwrap();
        assert_eq!(aggregate.domain_event_count, 1);
        assert_eq!(aggregate.audit_event_count, 1);
        assert!(
            AuditLog::new(&path)
                .aggregate_exact_window(10, 10)
                .unwrap_err()
                .contains("positive exact time window")
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn writer_persists_project_health_resource_reveal_attempts() {
        let path = temp_db("project-health-resource");
        let _ = std::fs::remove_file(&path);
        let (handle, join) = spawn_audit_writer(path.clone()).unwrap();
        let audit = handle.clone();
        let mut runtime = eevee_runtime::EeveeRuntime::start();
        runtime.set_event_sink(Box::new(move |event| audit.record(event)));

        runtime.record_project_health_resource_reveal_attempt(
            "eevee_project_health_report",
            "opened_unverified",
            false,
            "Finder could not select /Users/connorrivera/Developer/Eevee/artifacts/project-health/latest.json",
        );
        drop(runtime);
        drop(handle);
        join.join().unwrap();

        let rows = AuditLog::new(&path).recent(50).unwrap();
        let row = rows
            .iter()
            .find(|row| {
                row.payload_json
                    .contains("ProjectHealthResourceRevealAttempted")
            })
            .expect("durable project health reveal audit row");
        let payload: EventPayload = serde_json::from_str(&row.payload_json).unwrap();
        let EventPayload::Audit(AuditEvent::ProjectHealthResourceRevealAttempted {
            resource_id,
            outcome,
            exact_selection_verified,
            detail,
        }) = payload
        else {
            panic!("expected project health reveal audit payload");
        };
        assert_eq!(resource_id, "eevee_project_health_report");
        assert_eq!(outcome, "opened_unverified");
        assert!(!exact_selection_verified);
        assert_eq!(
            detail,
            "Finder reveal accepted; exact selection was not verified."
        );
        assert!(!row.payload_json.contains("/Users/connorrivera"));
        assert_eq!(row.class, "audit");
        assert_eq!(row.source, "eevee-project-briefing");
        let _ = std::fs::remove_file(&path);
    }
}
