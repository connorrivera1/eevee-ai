pub mod audit;
pub mod machine_access_log;
pub mod night_log;
pub mod screen_activity;
pub mod self_care;
pub mod trail;

use eevee_actions::GOAL_EXECUTION_SCHEMA_VERSION;
use eevee_kernel::ApprovalStatus;
use eevee_runtime::{
    AGENT_EXECUTION_COORDINATOR_SCHEMA_VERSION, ANALYTICS_SERVICE_SCHEMA_VERSION, ActiveTask,
    ActivityEntry, AgentExecutionCoordinator, AnalyticsService, ArchivedExchange,
    ConversationArchiveWrite, ConversationEntry, EeveeApplicationState, GoalExecutionService,
    MEMORY_SERVICE_SCHEMA_VERSION, MemoryService, PersistedRuntimeState,
    RECOMMENDATION_SERVICE_SCHEMA_VERSION, RecommendationService, RuntimeSession,
    SCHEDULING_SERVICE_SCHEMA_VERSION, SchedulingService, SessionReportSummary, Supervisor,
    TaskStatus,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};

pub use audit::{
    AuditLog, AuditRow, AuditWindowAggregate, AuditWriterHandle, run_migrations, spawn_audit_writer,
};
pub use machine_access_log::{
    MachineAccessLog, MachineAccessLogEntry, MachineAccessLogHandle, MachineAccessLogRow,
    MachineAccessOutcome, spawn_machine_access_log_writer,
};
pub use night_log::{
    DeferredNightItem, DeferredNightItemInput, MAX_DEFERRED_ITEMS, NightDisposition, NightLog,
    NightLogStore, NightTrust,
};
pub use screen_activity::ActivityStore;
pub use self_care::{CARE_NUDGE_RETENTION_MS, CareStore};

pub struct SqliteRuntimeStore {
    path: PathBuf,
}

impl SqliteRuntimeStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Option<PersistedRuntimeState>, String> {
        if !self.path.exists() {
            return Ok(None);
        }

        let mut connection = Connection::open(&self.path).map_err(database_error)?;
        audit::run_migrations(&mut connection)?;
        ensure_scheduling_state_table(&connection)?;
        ensure_agent_execution_state_table(&connection)?;

        Ok(Some(PersistedRuntimeState {
            goal_execution: load_goal_execution(&connection)?,
            recommendations: load_recommendations(&connection)?,
            analytics: load_analytics(&connection)?,
            scheduling: load_scheduling(&connection)?,
            agent_execution: load_agent_execution(&connection)?,
            snapshot_revision: load_metadata(&connection, "snapshot_revision")?
                .map(|value| {
                    value
                        .parse::<u64>()
                        .map_err(|error| format!("Invalid persisted snapshot revision: {error}"))
                })
                .transpose()?
                .unwrap_or_default(),
            supervision: load_metadata(&connection, "supervision")?
                .map(|value| decode_json::<Supervisor>(&value))
                .transpose()?
                .unwrap_or_default(),
            memory: load_memory(&connection)?,
            application_state: load_metadata(&connection, "application_state")?
                .map(|value| decode_json::<EeveeApplicationState>(&value))
                .transpose()?,
            owner_location: load_metadata(&connection, "owner_location")?,
            // Stored as JSON in metadata, like `supervision`: one small
            // structure the owner dictated, not a table anything queries.
            reminders: load_metadata(&connection, "reminders")?
                .map(|value| decode_json::<eevee_runtime::reminders::Reminders>(&value))
                .transpose()?
                .unwrap_or_default(),
            deputies: load_metadata(&connection, "deputies")?
                .map(|value| decode_json::<eevee_runtime::deputy::Deputies>(&value))
                .transpose()?
                .unwrap_or_default(),
            initiative: load_metadata(&connection, "initiative")?
                .map(|value| decode_json::<eevee_runtime::initiative::InitiativeLog>(&value))
                .transpose()?
                .unwrap_or_default(),
            // Which build wrote this database. Absent on a database written
            // before Eevee recorded it, and absence means "unknown", never
            // "changed" — see `PersistedRuntimeState::last_build`.
            last_build: load_metadata(&connection, "last_build")?
                .map(|value| decode_json::<eevee_runtime::relaunch::BuildIdentity>(&value))
                .transpose()?,
            current_project_id: load_metadata(&connection, "current_project_id")?,
            core_registry: load_core_registry(&connection)?,
            domain_state: load_domain_state(&connection)?,
            projects: load_json_rows(&connection, "projects")?,
            agent_reports: load_json_rows(&connection, "agent_reports")?,
            conversation_log: load_conversation_log(&connection)?,
            recent_activity: load_recent_activity(&connection)?,
            task_history: load_task_history(&connection)?,
            approval_history: load_approval_history(&connection)?,
            session_reports: load_session_reports(&connection)?,
            sessions: load_sessions(&connection)?,
            latest_event_summary: load_metadata(&connection, "latest_event_summary")?,
        }))
    }

    /// Past conversation still inside the retention window, oldest first.
    pub fn load_conversation_archive(
        &self,
        retention_floor_unix_ms: u64,
    ) -> Result<Vec<ArchivedExchange>, String> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let connection = Connection::open(&self.path).map_err(database_error)?;
        ensure_conversation_archive_table(&connection)?;
        let mut statement = connection
            .prepare(
                "SELECT id, occurred_at_unix_ms, owner_said, eevee_said, responded_at_unix_ms
                 FROM conversation_archive
                 WHERE occurred_at_unix_ms >= ?1
                 ORDER BY occurred_at_unix_ms ASC",
            )
            .map_err(database_error)?;
        let rows = statement
            .query_map([retention_floor_unix_ms as i64], |row| {
                Ok(ArchivedExchange {
                    id: row.get(0)?,
                    occurred_at_unix_ms: row.get::<_, i64>(1)? as u64,
                    owner_said: row.get(2)?,
                    eevee_said: row.get(3)?,
                    responded_at_unix_ms: row.get::<_, Option<i64>>(4)?.map(|at| at as u64),
                })
            })
            .map_err(database_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(database_error)
    }

    /// Apply whatever the runtime says durable storage still owes it.
    ///
    /// Also drops anything past the retention floor, so the table cannot grow
    /// without bound — the runtime forgets on the same schedule, and a store
    /// that kept more would answer questions the runtime has already agreed not
    /// to answer.
    pub fn apply_conversation_archive_write(
        &self,
        write: &ConversationArchiveWrite,
        retention_floor_unix_ms: u64,
    ) -> Result<(), String> {
        let mut connection = Connection::open(&self.path).map_err(database_error)?;
        ensure_conversation_archive_table(&connection)?;
        let transaction = connection.transaction().map_err(database_error)?;
        let exchanges = match write {
            ConversationArchiveWrite::Append(exchanges) => exchanges,
            ConversationArchiveWrite::Replace(exchanges) => {
                // A clear that left the durable copy behind would make the
                // control a lie.
                transaction
                    .execute("DELETE FROM conversation_archive", [])
                    .map_err(database_error)?;
                exchanges
            }
        };
        for exchange in exchanges {
            transaction
                .execute(
                    "INSERT INTO conversation_archive
                       (id, occurred_at_unix_ms, owner_said, eevee_said, responded_at_unix_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(id) DO UPDATE SET
                       eevee_said = excluded.eevee_said,
                       responded_at_unix_ms = excluded.responded_at_unix_ms",
                    params![
                        exchange.id,
                        exchange.occurred_at_unix_ms as i64,
                        exchange.owner_said,
                        exchange.eevee_said,
                        exchange.responded_at_unix_ms.map(|at| at as i64),
                    ],
                )
                .map_err(database_error)?;
        }
        transaction
            .execute(
                "DELETE FROM conversation_archive WHERE occurred_at_unix_ms < ?1",
                [retention_floor_unix_ms as i64],
            )
            .map_err(database_error)?;
        transaction.commit().map_err(database_error)
    }

    pub fn save(&self, state: &PersistedRuntimeState) -> Result<(), String> {
        state
            .goal_execution
            .validate_durable_state()
            .map_err(|error| format!("Invalid goal execution state: {error}"))?;
        state
            .recommendations
            .validate_durable_state()
            .map_err(|error| format!("Invalid recommendation state: {error}"))?;
        state
            .analytics
            .validate_durable_state()
            .map_err(|error| format!("Invalid analytics state: {error}"))?;
        state
            .memory
            .validate_durable_state()
            .map_err(|error| format!("Invalid memory state: {error}"))?;
        state
            .scheduling
            .validate()
            .map_err(|error| format!("Invalid scheduling state: {error}"))?;
        state
            .agent_execution
            .validate()
            .map_err(|error| format!("Invalid agent execution state: {error}"))?;
        state
            .core_registry
            .validate()
            .map_err(|error| format!("Invalid Core registry state: {error}"))?;
        state
            .domain_state
            .validate()
            .map_err(|error| format!("Invalid domain state: {error}"))?;

        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }

        let mut connection = Connection::open(&self.path).map_err(database_error)?;
        audit::run_migrations(&mut connection)?;
        ensure_scheduling_state_table(&connection)?;
        ensure_agent_execution_state_table(&connection)?;
        let transaction = connection.transaction().map_err(database_error)?;

        transaction
            .execute_batch(
                "
                DELETE FROM runtime_metadata;
                DELETE FROM projects;
                DELETE FROM agent_reports;
                DELETE FROM conversation_log;
                DELETE FROM recent_activity;
                DELETE FROM task_history;
                DELETE FROM approval_history;
                DELETE FROM session_reports;
                DELETE FROM sessions;
                DELETE FROM memory_state;
                DELETE FROM goal_execution_state;
                DELETE FROM recommendation_state;
                DELETE FROM analytics_state;
                DELETE FROM scheduling_state;
                DELETE FROM agent_execution_state;
                DELETE FROM core_registry_state;
                DELETE FROM domain_state;
                ",
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "
                INSERT INTO domain_state
                    (singleton_id, schema_version, payload_json, updated_at_unix_ms)
                VALUES (1, ?1, ?2, ?3)
                ",
                params![
                    i64::from(eevee_runtime::eevee_domains::DOMAIN_STATE_SCHEMA_VERSION),
                    state.domain_state.to_durable_json()?,
                    state.domain_state.updated_at_unix_ms.min(i64::MAX as u64) as i64
                ],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "
                INSERT INTO core_registry_state
                    (singleton_id, schema_version, payload_json, updated_at_unix_ms)
                VALUES (1, ?1, ?2, ?3)
                ",
                params![
                    i64::from(eevee_runtime::core_registry::CORE_REGISTRY_SCHEMA_VERSION),
                    state.core_registry.to_durable_json()?,
                    state.core_registry.updated_at_unix_ms.min(i64::MAX as u64) as i64
                ],
            )
            .map_err(database_error)?;

        save_json_rows(&transaction, "projects", &state.projects, |item| &item.id)?;
        save_json_rows(
            &transaction,
            "agent_reports",
            &state.agent_reports,
            |item| &item.id,
        )?;

        if let Some(summary) = &state.latest_event_summary {
            transaction
                .execute(
                    "INSERT INTO runtime_metadata (key, value) VALUES (?1, ?2)",
                    params!["latest_event_summary", summary],
                )
                .map_err(database_error)?;
        }
        transaction
            .execute(
                "INSERT INTO runtime_metadata (key, value) VALUES (?1, ?2)",
                params!["snapshot_revision", state.snapshot_revision.to_string()],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "
                INSERT INTO analytics_state
                    (singleton_id, schema_version, payload_json, updated_at_unix_ms)
                VALUES (1, ?1, ?2, ?3)
                ",
                params![
                    i64::from(ANALYTICS_SERVICE_SCHEMA_VERSION),
                    state.analytics.to_durable_json()?,
                    state
                        .analytics
                        .snapshots()
                        .iter()
                        .map(|snapshot| snapshot.captured_at_unix_ms)
                        .chain(
                            state
                                .analytics
                                .evaluations()
                                .iter()
                                .map(|evaluation| evaluation.evaluated_at_unix_ms)
                        )
                        .max()
                        .unwrap_or_default()
                        .min(i64::MAX as u64) as i64
                ],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "
                INSERT INTO scheduling_state
                    (singleton_id, schema_version, payload_json, updated_at_unix_ms)
                VALUES (1, ?1, ?2, ?3)
                ",
                params![
                    i64::from(SCHEDULING_SERVICE_SCHEMA_VERSION),
                    state
                        .scheduling
                        .to_durable_json()
                        .map_err(|error| error.to_string())?,
                    state
                        .scheduling
                        .schedules()
                        .map(|schedule| schedule.updated_at_unix_ms)
                        .chain(state.scheduling.jobs().map(|job| job.updated_at_unix_ms))
                        .chain(state.scheduling.supervisor().last_tick_at_unix_ms)
                        .max()
                        .unwrap_or_default()
                        .min(i64::MAX as u64) as i64
                ],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "
                INSERT INTO agent_execution_state
                    (singleton_id, schema_version, payload_json, updated_at_unix_ms)
                VALUES (1, ?1, ?2, ?3)
                ",
                params![
                    i64::from(AGENT_EXECUTION_COORDINATOR_SCHEMA_VERSION),
                    state
                        .agent_execution
                        .to_durable_json()
                        .map_err(|error| error.to_string())?,
                    state
                        .agent_execution
                        .service()
                        .executions()
                        .map(|execution| execution.updated_at_unix_ms)
                        .max()
                        .unwrap_or_default()
                        .min(i64::MAX as u64) as i64
                ],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "
                INSERT INTO recommendation_state
                    (singleton_id, schema_version, payload_json, updated_at_unix_ms)
                VALUES (1, ?1, ?2, ?3)
                ",
                params![
                    i64::from(RECOMMENDATION_SERVICE_SCHEMA_VERSION),
                    state.recommendations.to_durable_json()?,
                    state
                        .recommendations
                        .recommendations()
                        .map(|recommendation| recommendation.updated_at_unix_ms)
                        .chain(
                            state
                                .recommendations
                                .evaluations()
                                .iter()
                                .map(|evaluation| evaluation.evaluated_at_unix_ms)
                        )
                        .max()
                        .unwrap_or_default()
                        .min(i64::MAX as u64) as i64
                ],
            )
            .map_err(database_error)?;
        if let Some(application_state) = &state.application_state {
            transaction
                .execute(
                    "INSERT INTO runtime_metadata (key, value) VALUES (?1, ?2)",
                    params!["application_state", encode_json(application_state)?],
                )
                .map_err(database_error)?;
        }
        if let Some(location) = &state.owner_location {
            transaction
                .execute(
                    "INSERT INTO runtime_metadata (key, value) VALUES (?1, ?2)",
                    params!["owner_location", location],
                )
                .map_err(database_error)?;
        }
        if let Some(project_id) = &state.current_project_id {
            transaction
                .execute(
                    "INSERT INTO runtime_metadata (key, value) VALUES (?1, ?2)",
                    params!["current_project_id", project_id],
                )
                .map_err(database_error)?;
        }
        transaction
            .execute(
                "INSERT INTO runtime_metadata (key, value) VALUES (?1, ?2)",
                params!["supervision", encode_json(&state.supervision)?],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "INSERT INTO runtime_metadata (key, value) VALUES (?1, ?2)",
                params!["reminders", encode_json(&state.reminders)?],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "INSERT INTO runtime_metadata (key, value) VALUES (?1, ?2)",
                params!["deputies", encode_json(&state.deputies)?],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "INSERT INTO runtime_metadata (key, value) VALUES (?1, ?2)",
                params!["initiative", encode_json(&state.initiative)?],
            )
            .map_err(database_error)?;
        if let Some(build) = &state.last_build {
            transaction
                .execute(
                    "INSERT INTO runtime_metadata (key, value) VALUES (?1, ?2)",
                    params!["last_build", encode_json(build)?],
                )
                .map_err(database_error)?;
        }
        transaction
            .execute(
                "
                INSERT INTO memory_state
                    (singleton_id, payload_json, schema_version, updated_at_unix_ms)
                VALUES (1, ?1, ?2, ?3)
                ",
                params![
                    state.memory.to_durable_json()?,
                    i64::from(MEMORY_SERVICE_SCHEMA_VERSION),
                    state
                        .memory
                        .inspect_memories(true)
                        .iter()
                        .map(|entry| entry.updated_at_unix_ms)
                        .max()
                        .unwrap_or_default()
                        .min(i64::MAX as u64) as i64
                ],
            )
            .map_err(database_error)?;
        transaction
            .execute(
                "
                INSERT INTO goal_execution_state
                    (singleton_id, schema_version, payload_json, updated_at_unix_ms)
                VALUES (1, ?1, ?2, ?3)
                ",
                params![
                    i64::from(GOAL_EXECUTION_SCHEMA_VERSION),
                    encode_json(&state.goal_execution)?,
                    state
                        .goal_execution
                        .goals()
                        .map(|goal| goal.updated_at_unix_ms)
                        .max()
                        .unwrap_or_default()
                        .min(i64::MAX as u64) as i64
                ],
            )
            .map_err(database_error)?;

        for (position, entry) in state.conversation_log.iter().enumerate() {
            transaction
                .execute(
                    "
                    INSERT INTO conversation_log
                        (id, speaker, message, entry_type, position)
                    VALUES (?1, ?2, ?3, ?4, ?5)
                    ",
                    params![
                        entry.id,
                        entry.speaker,
                        entry.message,
                        encode_json(&entry.entry_type)?,
                        position as i64
                    ],
                )
                .map_err(database_error)?;
        }

        for (position, entry) in state.recent_activity.iter().enumerate() {
            transaction
                .execute(
                    "
                    INSERT INTO recent_activity
                        (id, title, detail, position)
                    VALUES (?1, ?2, ?3, ?4)
                    ",
                    params![entry.id, entry.title, entry.detail, position as i64],
                )
                .map_err(database_error)?;
        }

        for (position, task) in state.task_history.iter().enumerate() {
            transaction
                .execute(
                    "
                    INSERT INTO task_history
                        (id, title, status, current_step, position)
                    VALUES (?1, ?2, ?3, ?4, ?5)
                    ",
                    params![
                        task.id,
                        task.title,
                        encode_json(&task.status)?,
                        task.current_step,
                        position as i64
                    ],
                )
                .map_err(database_error)?;
        }

        for (position, approval) in state.approval_history.iter().enumerate() {
            transaction
                .execute(
                    "
                    INSERT INTO approval_history
                        (id, actor, capability, scope, reason, status, position, payload_json)
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                    ",
                    params![
                        approval.id,
                        approval.actor,
                        approval.capability,
                        approval.scope,
                        approval.reason,
                        encode_json(&approval.status)?,
                        position as i64,
                        encode_json(approval)?
                    ],
                )
                .map_err(database_error)?;
        }

        for (position, report) in state.session_reports.iter().enumerate() {
            transaction
                .execute(
                    "
                    INSERT INTO session_reports
                        (id, title, status, position)
                    VALUES (?1, ?2, ?3, ?4)
                    ",
                    params![report.id, report.title, report.status, position as i64],
                )
                .map_err(database_error)?;
        }

        for (position, session) in state.sessions.iter().enumerate() {
            transaction
                .execute(
                    "
                    INSERT INTO sessions
                        (
                            session_id,
                            started_at_unix_ms,
                            ended_at_unix_ms,
                            duration_ms,
                            tasks_created,
                            tasks_completed,
                            approvals_requested,
                            approvals_resolved,
                            planner_requests,
                            runtime_events,
                            position
                        )
                    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                    ",
                    params![
                        session.session_id,
                        session.started_at_unix_ms as i64,
                        optional_u64_to_i64(session.ended_at_unix_ms),
                        optional_u64_to_i64(session.duration_ms),
                        session.tasks_created as i64,
                        session.tasks_completed as i64,
                        session.approvals_requested as i64,
                        session.approvals_resolved as i64,
                        session.planner_requests as i64,
                        session.runtime_events as i64,
                        position as i64
                    ],
                )
                .map_err(database_error)?;
        }

        transaction.commit().map_err(database_error)
    }
}

fn load_goal_execution(connection: &Connection) -> Result<GoalExecutionService, String> {
    let persisted = connection
        .query_row(
            "
            SELECT schema_version, payload_json
            FROM goal_execution_state
            WHERE singleton_id = 1
            ",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(database_error)?;
    let Some((schema_version, payload_json)) = persisted else {
        return Ok(GoalExecutionService::default());
    };
    if schema_version != i64::from(GOAL_EXECUTION_SCHEMA_VERSION) {
        return Err(format!(
            "Unsupported persisted goal execution schema version: {schema_version}"
        ));
    }
    let goal_execution = decode_json::<GoalExecutionService>(&payload_json)?;
    goal_execution
        .validate_durable_state()
        .map_err(|error| format!("Invalid persisted goal execution state: {error}"))?;
    Ok(goal_execution)
}

fn load_core_registry(
    connection: &Connection,
) -> Result<eevee_runtime::core_registry::CoreRegistryState, String> {
    let persisted = connection
        .query_row(
            "
            SELECT schema_version, payload_json
            FROM core_registry_state
            WHERE singleton_id = 1
            ",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(database_error)?;
    let Some((schema_version, payload_json)) = persisted else {
        return Ok(eevee_runtime::core_registry::CoreRegistryState::default());
    };
    if schema_version != 1
        && schema_version != i64::from(eevee_runtime::core_registry::CORE_REGISTRY_SCHEMA_VERSION)
    {
        return Err(format!(
            "Unsupported persisted Core registry schema version: {schema_version}"
        ));
    }
    eevee_runtime::core_registry::CoreRegistryState::from_durable_json(&payload_json)
        .map_err(|error| format!("Invalid persisted Core registry state: {error}"))
}

fn load_domain_state(
    connection: &Connection,
) -> Result<eevee_runtime::eevee_domains::DomainState, String> {
    let persisted = connection
        .query_row(
            "
            SELECT schema_version, payload_json
            FROM domain_state
            WHERE singleton_id = 1
            ",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(database_error)?;
    let Some((schema_version, payload_json)) = persisted else {
        return Ok(eevee_runtime::eevee_domains::DomainState::default());
    };
    if schema_version != i64::from(eevee_runtime::eevee_domains::DOMAIN_STATE_SCHEMA_VERSION) {
        return Err(format!(
            "Unsupported persisted domain-state schema version: {schema_version}"
        ));
    }
    eevee_runtime::eevee_domains::DomainState::from_durable_json(&payload_json)
        .map_err(|error| format!("Invalid persisted domain state: {error}"))
}

fn load_recommendations(connection: &Connection) -> Result<RecommendationService, String> {
    let persisted = connection
        .query_row(
            "
            SELECT schema_version, payload_json
            FROM recommendation_state
            WHERE singleton_id = 1
            ",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(database_error)?;
    let Some((schema_version, payload_json)) = persisted else {
        return Ok(RecommendationService::default());
    };
    if schema_version != i64::from(RECOMMENDATION_SERVICE_SCHEMA_VERSION) {
        return Err(format!(
            "Unsupported persisted recommendation schema version: {schema_version}"
        ));
    }
    RecommendationService::from_durable_json(&payload_json)
        .map_err(|error| format!("Invalid persisted recommendation state: {error}"))
}

fn load_memory(connection: &Connection) -> Result<MemoryService, String> {
    let persisted = connection
        .query_row(
            "
            SELECT schema_version, payload_json
            FROM memory_state
            WHERE singleton_id = 1
            ",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(database_error)?;
    let Some((schema_version, payload_json)) = persisted else {
        return Ok(MemoryService::default());
    };
    if schema_version < 0 || schema_version > i64::from(MEMORY_SERVICE_SCHEMA_VERSION) {
        return Err(format!(
            "Unsupported persisted memory schema version: {schema_version}"
        ));
    }
    MemoryService::from_durable_json(&payload_json)
        .map_err(|error| format!("Invalid persisted memory state: {error}"))
}

fn load_analytics(connection: &Connection) -> Result<AnalyticsService, String> {
    let persisted = connection
        .query_row(
            "
            SELECT schema_version, payload_json
            FROM analytics_state
            WHERE singleton_id = 1
            ",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(database_error)?;
    let Some((schema_version, payload_json)) = persisted else {
        return Ok(AnalyticsService::default());
    };
    if schema_version != i64::from(ANALYTICS_SERVICE_SCHEMA_VERSION) {
        return Err(format!(
            "Unsupported persisted analytics schema version: {schema_version}"
        ));
    }
    AnalyticsService::from_durable_json(&payload_json)
        .map_err(|error| format!("Invalid persisted analytics state: {error}"))
}

/// Where past conversation lives between launches.
///
/// # Why this is its own table and its own call
///
/// The archive was built with a complete durable-storage API —
/// `take_conversation_archive_write` and `restore_conversation_archive` — and
/// nothing in the app ever called either. It filled during a session, answered
/// "what did I say about the roof last Tuesday" perfectly, and was gone the
/// next time he opened her.
///
/// It is deliberately NOT part of `PersistedRuntimeState`. That struct is
/// rewritten in full on every save, roughly once a minute, and the archive is
/// append-only with a 180-day retention — rewriting it each time would make
/// every write grow with the length of their history. Appends go in as appends.
fn ensure_conversation_archive_table(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "
            CREATE TABLE IF NOT EXISTS conversation_archive (
                id TEXT PRIMARY KEY,
                occurred_at_unix_ms INTEGER NOT NULL,
                owner_said TEXT NOT NULL,
                eevee_said TEXT,
                responded_at_unix_ms INTEGER
            );
            CREATE INDEX IF NOT EXISTS conversation_archive_when
                ON conversation_archive (occurred_at_unix_ms);
            ",
        )
        .map_err(database_error)?;
    rename_legacy_archive_column(connection)
}

/// Carry the archive's reply column across the rename.
///
/// # Why `CREATE TABLE IF NOT EXISTS` is not enough
///
/// The statement above creates the table with an `eevee_said` column — on a
/// database that does not have the table yet. Every owner who has ever run her
/// already does, so for them it is a no-op and the column keeps the name it was
/// created with. The queries were renamed by a search-and-replace; the bytes on
/// disk were not, and SQLite is perfectly happy to report the mismatch one row
/// at a time:
///
/// ```text
/// [archive] could not restore: no such column: eevee_said
/// [archive] could not persist, will retry: table conversation_archive has no
///           column named eevee_said
/// ```
///
/// Which is the whole conversation history unreadable and every new exchange
/// dropped — silently, because both paths are written to degrade rather than
/// crash. Caught by launching the app, not by any test: the suite builds its
/// databases from the current schema, so it never sees a table made by an
/// older one. That is worth remembering the next time a rename looks safe
/// because the tests are green.
fn rename_legacy_archive_column(connection: &Connection) -> Result<(), String> {
    let legacy: bool = connection
        .prepare("SELECT COUNT(*) FROM pragma_table_info('conversation_archive') WHERE name = 'friday_said'")
        .and_then(|mut statement| statement.query_row([], |row| row.get::<_, i64>(0)))
        .map_err(database_error)?
        > 0;
    if !legacy {
        return Ok(());
    }
    // `RENAME COLUMN` keeps every row in place — this is a catalogue edit, not
    // a copy — so the history survives exactly as it was written.
    connection
        .execute_batch("ALTER TABLE conversation_archive RENAME COLUMN friday_said TO eevee_said;")
        .map_err(database_error)
}

fn ensure_scheduling_state_table(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "
            CREATE TABLE IF NOT EXISTS scheduling_state (
                singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
                schema_version INTEGER NOT NULL,
                payload_json TEXT NOT NULL,
                updated_at_unix_ms INTEGER NOT NULL
            );
            ",
        )
        .map_err(database_error)
}

fn load_scheduling(connection: &Connection) -> Result<SchedulingService, String> {
    let persisted = connection
        .query_row(
            "
            SELECT schema_version, payload_json
            FROM scheduling_state
            WHERE singleton_id = 1
            ",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(database_error)?;
    let Some((schema_version, payload_json)) = persisted else {
        return Ok(SchedulingService::default());
    };
    if schema_version != i64::from(SCHEDULING_SERVICE_SCHEMA_VERSION) {
        return Err(format!(
            "Unsupported persisted scheduling schema version: {schema_version}"
        ));
    }
    SchedulingService::from_durable_json(&payload_json)
        .map_err(|error| format!("Invalid persisted scheduling state: {error}"))
}

fn ensure_agent_execution_state_table(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "
            CREATE TABLE IF NOT EXISTS agent_execution_state (
                singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
                schema_version INTEGER NOT NULL,
                payload_json TEXT NOT NULL,
                updated_at_unix_ms INTEGER NOT NULL
            );
            ",
        )
        .map_err(database_error)
}

fn load_agent_execution(connection: &Connection) -> Result<AgentExecutionCoordinator, String> {
    let persisted = connection
        .query_row(
            "
            SELECT schema_version, payload_json
            FROM agent_execution_state
            WHERE singleton_id = 1
            ",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(database_error)?;
    let Some((schema_version, payload_json)) = persisted else {
        return Ok(AgentExecutionCoordinator::default());
    };
    if schema_version != i64::from(AGENT_EXECUTION_COORDINATOR_SCHEMA_VERSION) {
        return Err(format!(
            "Unsupported persisted agent execution schema version: {schema_version}"
        ));
    }
    AgentExecutionCoordinator::from_durable_json(&migrate_legacy_agent_namespace(&payload_json))
        .map_err(|error| format!("Invalid persisted agent execution state: {error}"))
}

/// Carry pre-rename agent execution state across the Friday -> Eevee rename.
///
/// The worker registry is persisted inside this payload and restored verbatim,
/// so a database written before commit a7f0c68 comes back holding
/// `friday.worker.*` descriptors while every task the current code builds asks
/// for `eevee.worker.*`. The lookup misses and the delegation fails with
/// "Worker 'eevee.worker.registered-tool-executor' was not found" — which is
/// what `eevee.runtime.inspect` and every other canonical delegation hit.
///
/// These identifiers are always whole JSON string values, so anchoring the
/// match to the opening quote renames the ids and capabilities without
/// touching prose that happens to mention the old name.
fn migrate_legacy_agent_namespace(payload_json: &str) -> String {
    payload_json.replace("\"friday.", "\"eevee.")
}

fn save_json_rows<T: serde::Serialize>(
    transaction: &rusqlite::Transaction<'_>,
    table: &str,
    values: &[T],
    id: impl Fn(&T) -> &str,
) -> Result<(), String> {
    let sql = format!("INSERT INTO {table} (id, payload_json, position) VALUES (?1, ?2, ?3)");
    for (position, value) in values.iter().enumerate() {
        transaction
            .execute(
                &sql,
                params![id(value), encode_json(value)?, position as i64],
            )
            .map_err(database_error)?;
    }
    Ok(())
}

fn load_json_rows<T: serde::de::DeserializeOwned>(
    connection: &Connection,
    table: &str,
) -> Result<Vec<T>, String> {
    let sql = format!("SELECT payload_json FROM {table} ORDER BY position ASC");
    let mut statement = connection.prepare(&sql).map_err(database_error)?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(database_error)?;
    let mut values = Vec::new();
    for row in rows {
        values.push(decode_json(&row.map_err(database_error)?)?);
    }
    Ok(values)
}

fn load_metadata(connection: &Connection, key: &str) -> Result<Option<String>, String> {
    let mut statement = connection
        .prepare("SELECT value FROM runtime_metadata WHERE key = ?1")
        .map_err(database_error)?;
    let result = statement.query_row(params![key], |row| row.get::<_, String>(0));

    match result {
        Ok(value) => Ok(Some(value)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(error) => Err(database_error(error)),
    }
}

fn load_conversation_log(connection: &Connection) -> Result<Vec<ConversationEntry>, String> {
    let mut statement = connection
        .prepare(
            "
            SELECT id, speaker, message, entry_type
            FROM conversation_log
            ORDER BY position ASC
            ",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(database_error)?;

    let mut entries = Vec::new();
    for row in rows {
        let (id, speaker, message, entry_type) = row.map_err(database_error)?;
        entries.push(ConversationEntry {
            id,
            speaker,
            message,
            entry_type: decode_json(&entry_type)?,
        });
    }
    Ok(entries)
}

fn load_recent_activity(connection: &Connection) -> Result<Vec<ActivityEntry>, String> {
    let mut statement = connection
        .prepare(
            "
            SELECT id, title, detail
            FROM recent_activity
            ORDER BY position ASC
            ",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok(ActivityEntry {
                id: row.get(0)?,
                title: row.get(1)?,
                detail: row.get(2)?,
            })
        })
        .map_err(database_error)?;

    collect_rows(rows)
}

fn load_task_history(connection: &Connection) -> Result<Vec<ActiveTask>, String> {
    let mut statement = connection
        .prepare(
            "
            SELECT id, title, status, current_step
            FROM task_history
            ORDER BY position ASC
            ",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(database_error)?;

    let mut tasks = Vec::new();
    for row in rows {
        let (id, title, status, current_step) = row.map_err(database_error)?;
        tasks.push(ActiveTask {
            id,
            title,
            status: decode_json::<TaskStatus>(&status)?,
            current_step,
        });
    }
    Ok(tasks)
}

fn load_approval_history(
    connection: &Connection,
) -> Result<Vec<eevee_kernel::PendingApproval>, String> {
    let mut statement = connection
        .prepare(
            "
            SELECT id, actor, capability, scope, reason, status, payload_json
            FROM approval_history
            ORDER BY position ASC
            ",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })
        .map_err(database_error)?;

    let mut approvals = Vec::new();
    for row in rows {
        let (id, actor, capability, scope, reason, status, payload_json) =
            row.map_err(database_error)?;
        approvals.push(if let Some(payload_json) = payload_json {
            decode_json::<eevee_kernel::PendingApproval>(&payload_json)?
        } else {
            eevee_kernel::PendingApproval {
                id,
                actor,
                capability,
                scope,
                reason,
                status: decode_json::<ApprovalStatus>(&status)?,
                binding: None,
                approving_party: None,
                resolved_at_unix_ms: None,
                revoked_at_unix_ms: None,
                execution_results: Vec::new(),
                audit_trail: Vec::new(),
            }
        });
    }
    Ok(approvals)
}

fn load_session_reports(connection: &Connection) -> Result<Vec<SessionReportSummary>, String> {
    let mut statement = connection
        .prepare(
            "
            SELECT id, title, status
            FROM session_reports
            ORDER BY position ASC
            ",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok(SessionReportSummary {
                id: row.get(0)?,
                title: row.get(1)?,
                status: row.get(2)?,
            })
        })
        .map_err(database_error)?;

    collect_rows(rows)
}

fn load_sessions(connection: &Connection) -> Result<Vec<RuntimeSession>, String> {
    let mut statement = connection
        .prepare(
            "
            SELECT
                session_id,
                started_at_unix_ms,
                ended_at_unix_ms,
                duration_ms,
                tasks_created,
                tasks_completed,
                approvals_requested,
                approvals_resolved,
                planner_requests,
                runtime_events
            FROM sessions
            ORDER BY position ASC
            ",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok(RuntimeSession {
                session_id: row.get(0)?,
                started_at_unix_ms: i64_to_u64(row.get::<_, i64>(1)?),
                ended_at_unix_ms: optional_i64_to_u64(row.get::<_, Option<i64>>(2)?),
                duration_ms: optional_i64_to_u64(row.get::<_, Option<i64>>(3)?),
                tasks_created: i64_to_u64(row.get::<_, i64>(4)?),
                tasks_completed: i64_to_u64(row.get::<_, i64>(5)?),
                approvals_requested: i64_to_u64(row.get::<_, i64>(6)?),
                approvals_resolved: i64_to_u64(row.get::<_, i64>(7)?),
                planner_requests: i64_to_u64(row.get::<_, i64>(8)?),
                runtime_events: i64_to_u64(row.get::<_, i64>(9)?),
            })
        })
        .map_err(database_error)?;

    collect_rows(rows)
}

fn collect_rows<T>(
    rows: rusqlite::MappedRows<'_, impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>>,
) -> Result<Vec<T>, String> {
    let mut values = Vec::new();
    for row in rows {
        values.push(row.map_err(database_error)?);
    }
    Ok(values)
}

fn encode_json<T: serde::Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

fn decode_json<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, String> {
    serde_json::from_str(value).map_err(|error| error.to_string())
}

pub(crate) fn database_error(error: rusqlite::Error) -> String {
    error.to_string()
}

fn optional_u64_to_i64(value: Option<u64>) -> Option<i64> {
    value.map(|value| value.min(i64::MAX as u64) as i64)
}

fn optional_i64_to_u64(value: Option<i64>) -> Option<u64> {
    value.map(i64_to_u64)
}

fn i64_to_u64(value: i64) -> u64 {
    value.max(0) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        ANALYTICS_SCHEMA_VERSION, AgentReport, AgentReportStatus, AnalyticsQuery, AnalyticsQueryId,
        BaselineStrategy, CriterionId, EvidenceBasis, EvidenceConfidence, EvidenceExpectation,
        EvidenceId, EvidenceKind, EvidenceReference, EvidenceSource, EvidenceVerdict,
        ExactTimeWindow, GoalDefinition, GoalId, MetricAggregation, MetricDefinition,
        MetricDirection, MetricId, MetricObservation, MetricUnit, MetricValue,
        RecommendationActionIntent, RecommendationCandidate, RecommendationCategory,
        RecommendationClaimBasis, RecommendationConfidence, RecommendationDomain,
        RecommendationEvidence, RecommendationId, RecommendationRankingSignals,
        RecommendationUrgency, SuccessCriterion, VerifierReference,
    };
    use eevee_kernel::PendingApproval;
    use eevee_runtime::{
        AgentIdentity, ConversationEntryType, ExperienceInput, JobStatus, MemoryCategory,
        MemoryQuery, MemoryVerification, RecoveryAction, YouTubeAnalyticsFixture,
        YouTubeAnalyticsRequest,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_DATABASE_ID: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn past_conversation_survives_a_restart() {
        // The whole point, and the thing that was missing: the archive had a
        // complete durable API — `take_conversation_archive_write` and
        // `restore_conversation_archive` — that NOTHING in the app called. So
        // "what did I say about the roof last Tuesday" answered perfectly
        // inside a session and knew nothing after a restart.
        let path = test_database_path();
        let store = SqliteRuntimeStore::new(&path);
        let floor = 0u64;

        store
            .apply_conversation_archive_write(
                &ConversationArchiveWrite::Append(vec![ArchivedExchange {
                    id: "x-1".into(),
                    occurred_at_unix_ms: 5_000,
                    owner_said: "the roof guy is coming Tuesday".into(),
                    eevee_said: Some("Noted.".into()),
                    responded_at_unix_ms: Some(5_100),
                }]),
                floor,
            )
            .unwrap();

        let read = store.load_conversation_archive(floor).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].owner_said, "the roof guy is coming Tuesday");
        assert_eq!(read[0].eevee_said.as_deref(), Some("Noted."));
    }

    #[test]
    fn a_reply_that_arrives_after_the_question_updates_the_same_exchange() {
        // The archive notes what he said and what she answered as two separate
        // events against one id. Inserting rather than upserting would either
        // fail or leave a duplicate with half the exchange in it.
        let path = test_database_path();
        let store = SqliteRuntimeStore::new(&path);
        for write in [
            ConversationArchiveWrite::Append(vec![ArchivedExchange {
                id: "x-1".into(),
                occurred_at_unix_ms: 5_000,
                owner_said: "did the build pass".into(),
                eevee_said: None,
                responded_at_unix_ms: None,
            }]),
            ConversationArchiveWrite::Append(vec![ArchivedExchange {
                id: "x-1".into(),
                occurred_at_unix_ms: 5_000,
                owner_said: "did the build pass".into(),
                eevee_said: Some("It did.".into()),
                responded_at_unix_ms: Some(5_200),
            }]),
        ] {
            store.apply_conversation_archive_write(&write, 0).unwrap();
        }
        let read = store.load_conversation_archive(0).unwrap();
        assert_eq!(read.len(), 1, "the same exchange must not duplicate");
        assert_eq!(read[0].eevee_said.as_deref(), Some("It did."));
    }

    #[test]
    fn clearing_his_history_clears_the_durable_copy_too() {
        // A control that left the stored copy behind would be a lie, and it is
        // the one control where being lied to matters most.
        let path = test_database_path();
        let store = SqliteRuntimeStore::new(&path);
        store
            .apply_conversation_archive_write(
                &ConversationArchiveWrite::Append(vec![ArchivedExchange {
                    id: "x-1".into(),
                    occurred_at_unix_ms: 5_000,
                    owner_said: "something private".into(),
                    eevee_said: None,
                    responded_at_unix_ms: None,
                }]),
                0,
            )
            .unwrap();
        store
            .apply_conversation_archive_write(&ConversationArchiveWrite::Replace(Vec::new()), 0)
            .unwrap();
        assert!(store.load_conversation_archive(0).unwrap().is_empty());
    }

    #[test]
    fn the_table_forgets_on_the_same_schedule_the_runtime_does() {
        // A store that kept more than the retention window would answer
        // questions the runtime has already agreed to forget.
        let path = test_database_path();
        let store = SqliteRuntimeStore::new(&path);
        store
            .apply_conversation_archive_write(
                &ConversationArchiveWrite::Append(vec![
                    ArchivedExchange {
                        id: "old".into(),
                        occurred_at_unix_ms: 1_000,
                        owner_said: "ancient".into(),
                        eevee_said: None,
                        responded_at_unix_ms: None,
                    },
                    ArchivedExchange {
                        id: "new".into(),
                        occurred_at_unix_ms: 9_000,
                        owner_said: "recent".into(),
                        eevee_said: None,
                        responded_at_unix_ms: None,
                    },
                ]),
                5_000,
            )
            .unwrap();
        let read = store.load_conversation_archive(0).unwrap();
        assert_eq!(read.len(), 1, "the old exchange should have been dropped");
        assert_eq!(read[0].id, "new");
    }

    #[test]
    fn round_trips_runtime_state() {
        let path = test_database_path();
        let store = SqliteRuntimeStore::new(&path);
        let mut supervision = Supervisor::default();
        supervision.configure_agents([("operations".into(), "Operations".into())]);
        supervision
            .register_job(
                "job-1",
                "operations",
                "Operations",
                "safe check",
                "corr-1",
                1000,
            )
            .unwrap();
        let mut memory = MemoryService::default();
        memory
            .remember_preference(
                "communication style".into(),
                Some("Eevee".into()),
                "Use concise plain-English reports".into(),
                "owner".into(),
                1000,
            )
            .unwrap();
        let goal_execution = test_goal_execution("goal-round-trip", 1_001);
        let state = PersistedRuntimeState {
            goal_execution,
            recommendations: RecommendationService::default(),
            analytics: AnalyticsService::default(),
            scheduling: SchedulingService::default(),
            agent_execution: AgentExecutionCoordinator::default(),
            snapshot_revision: 7,
            supervision,
            reminders: Default::default(),
            deputies: Default::default(),
            initiative: Default::default(),
            // The build that wrote the database. Without it on disk, Eevee
            // cannot tell his reinstall from a crash on the next start, and the
            // deputies it killed are never started again.
            last_build: Some(eevee_runtime::relaunch::BuildIdentity {
                version: "0.1.0".into(),
                executable_bytes: 41_000_000,
                built_at_unix_ms: 1_700_000_000_000,
            }),
            memory,
            application_state: Some(EeveeApplicationState::Monitoring),
            owner_location: Some("Raleigh, North Carolina".into()),
            current_project_id: None,
            core_registry: Default::default(),
            domain_state: Default::default(),
            projects: Vec::new(),
            agent_reports: vec![AgentReport {
                id: "report-1".into(),
                agent_id: "operations".into(),
                status: AgentReportStatus::Completed,
                task: "Verify the operations queue".into(),
                outcome: Some("Queue verified".into()),
                issue: None,
                duration_ms: Some(25),
                artifacts: Vec::new(),
                verification_evidence: vec!["queue snapshot".into()],
                remaining_risks: Vec::new(),
                approval: None,
                role_output: serde_json::json!({
                    "plan": [],
                    "jobs": [],
                    "dependencies": [],
                    "priorities": [],
                    "assignments": [],
                    "blockers": [],
                    "escalations": []
                }),
                created_at_unix_ms: 999,
            }],
            conversation_log: vec![ConversationEntry {
                id: "conversation-1".to_string(),
                speaker: "EEVEE".to_string(),
                message: "Persisted hello".to_string(),
                entry_type: ConversationEntryType::AdvisoryResponse,
            }],
            recent_activity: vec![ActivityEntry {
                id: "activity-1".to_string(),
                title: "Saved".to_string(),
                detail: "Runtime snapshot persisted".to_string(),
            }],
            task_history: vec![ActiveTask {
                id: "task-1".to_string(),
                title: "Persist task".to_string(),
                status: TaskStatus::Completed,
                current_step: "Done".to_string(),
            }],
            approval_history: vec![PendingApproval {
                id: "approval-1".to_string(),
                actor: "mission-control".to_string(),
                capability: "demo".to_string(),
                scope: "local".to_string(),
                reason: "test".to_string(),
                status: ApprovalStatus::Approved,
                binding: None,
                approving_party: Some("owner".into()),
                resolved_at_unix_ms: Some(1),
                revoked_at_unix_ms: None,
                execution_results: Vec::new(),
                audit_trail: Vec::new(),
            }],
            session_reports: vec![SessionReportSummary {
                id: "session-report-1".to_string(),
                title: "Restored".to_string(),
                status: "ok".to_string(),
            }],
            sessions: vec![RuntimeSession {
                session_id: "session-1".to_string(),
                started_at_unix_ms: 1000,
                ended_at_unix_ms: Some(2000),
                duration_ms: Some(1000),
                tasks_created: 2,
                tasks_completed: 1,
                approvals_requested: 1,
                approvals_resolved: 1,
                planner_requests: 3,
                runtime_events: 9,
            }],
            latest_event_summary: Some("Saved state".to_string()),
        };
        store.save(&state).unwrap();

        assert_eq!(store.load().unwrap(), Some(state));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn core_registry_and_typed_project_survive_store_reconstruction() {
        use eevee_runtime::core_registry::{
            ProjectDefinition, ProjectId, ProjectStatus, ProjectType, RepositoryBinding,
            WorkspaceDefinition, WorkspaceId,
        };

        let path = test_database_path();
        let store = SqliteRuntimeStore::new(&path);
        let mut runtime = eevee_runtime::EeveeRuntime::start();
        runtime
            .register_workspace(
                WorkspaceDefinition {
                    id: WorkspaceId::new("workspace.eevee").unwrap(),
                    name: "Eevee".into(),
                    description: "Persistent personal intelligence".into(),
                    supported_project_types: vec![ProjectType::Application],
                    root_paths: vec!["/work/Eevee".into()],
                    capability_prefixes: vec!["project.".into()],
                },
                100,
            )
            .unwrap();
        runtime
            .register_project(
                ProjectDefinition {
                    id: ProjectId::new("project.eevee").unwrap(),
                    workspace_id: WorkspaceId::new("workspace.eevee").unwrap(),
                    name: "Eevee".into(),
                    project_type: ProjectType::Application,
                    status: ProjectStatus::Active,
                    local_root: Some("/work/Eevee".into()),
                    repository: RepositoryBinding::LocalGit,
                    capability_ids: BTreeSet::new(),
                    metadata: BTreeMap::from([(
                        "summary".into(),
                        "Persistent personal intelligence".into(),
                    )]),
                    created_at_unix_ms: 100,
                    updated_at_unix_ms: 100,
                },
                100,
            )
            .unwrap();
        runtime
            .set_current_project(Some("project.eevee".into()))
            .unwrap();

        let state = runtime.persisted_state();
        store.save(&state).unwrap();
        let restored = store.load().unwrap().unwrap();
        assert_eq!(restored.core_registry, state.core_registry);
        assert_eq!(
            restored
                .core_registry
                .workspaces
                .active_project_id()
                .unwrap()
                .as_str(),
            "project.eevee"
        );
        assert_eq!(restored.core_registry.workspaces.projects().count(), 1);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn domain_workspaces_and_selected_surface_context_survive_store_reconstruction() {
        use eevee_runtime::eevee_domains::{
            ResearchCase, ResearchMode, SurfaceActionKind, SurfaceCommand,
        };

        let path = test_database_path();
        let mut state = eevee_runtime::EeveeRuntime::start().persisted_state();
        state
            .domain_state
            .research
            .add_case(
                ResearchCase::new(
                    "research-db-restart",
                    "Trace the contradictory timestamps",
                    ResearchMode::Detective,
                    Some("workspace.research".into()),
                    100,
                )
                .unwrap(),
            )
            .unwrap();
        state
            .domain_state
            .surfaces
            .handle(SurfaceCommand {
                command_id: "surface-command-db-restart".into(),
                surface_id: "surface.research".into(),
                action: SurfaceActionKind::Select,
                object_ids: vec!["research-db-restart".into()],
                payload: serde_json::json!({}),
                issued_at_unix_ms: 101,
            })
            .unwrap();
        state.domain_state.refresh_updated_at();

        SqliteRuntimeStore::new(&path).save(&state).unwrap();
        let restored = SqliteRuntimeStore::new(&path).load().unwrap().unwrap();

        assert_eq!(restored.domain_state, state.domain_state);
        assert!(
            restored
                .domain_state
                .research
                .cases
                .contains_key("research-db-restart")
        );
        assert_eq!(
            restored
                .domain_state
                .surfaces
                .state("surface.research")
                .unwrap()
                .selected_object_ids,
            BTreeSet::from(["research-db-restart".into()])
        );
        restored.domain_state.validate().unwrap();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unspoken_worker_thought_survives_sqlite_restart_and_reaches_conversation_context() {
        use eevee_runtime::eevee_domains::{ThoughtOrigin, ThoughtRecord};

        let path = test_database_path();
        let mut runtime = eevee_runtime::EeveeRuntime::start();
        let mut thought = ThoughtRecord::new(
            "thought-db-restart",
            ThoughtOrigin::BackgroundReasoning,
            "Meridian caching architecture",
            "Webhook invalidation should retain a TTL fallback.",
            "worker:research-1",
            100,
        )
        .unwrap();
        thought.confidence_basis_points = 8_400;
        runtime.record_thought(thought).unwrap();

        let store = SqliteRuntimeStore::new(&path);
        store.save(&runtime.persisted_state()).unwrap();
        let state = store.load().unwrap().unwrap();
        let restored = eevee_runtime::EeveeRuntime::start_with_persisted_state(Some(state));
        let context = restored.conversation_context_for("Eevee, what do you think?");

        assert_eq!(context.thoughts.len(), 1);
        assert_eq!(context.thoughts[0].id, "thought-db-restart");
        assert!(context.thoughts[0].content.contains("TTL fallback"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn cognitive_demand_survives_sqlite_restart_and_reassigns_without_losing_evidence() {
        use eevee_actions::{
            CriterionId, EvidenceExpectation, EvidenceKind, GoalDefinition, GoalId,
            SuccessCriterion, VerifierReference,
        };
        use eevee_runtime::core_registry::{
            AuthorizationEnvelope, AuthorizationEnvelopeId, AuthorizationScope, AuthorizedEffect,
            CapabilityId, CognitiveDemand, CognitiveDemandId, CognitiveDemandStatus, CognitiveNeed,
            DemandEvidence, WorkerTier,
        };

        let path = test_database_path();
        let mut runtime = eevee_runtime::EeveeRuntime::start();
        let goal_id = GoalId::new("goal.cognitive.restart").unwrap();
        let capability_id = CapabilityId::new("research.deep_investigation").unwrap();
        let authorization_id = AuthorizationEnvelopeId::new("auth.cognitive.restart").unwrap();
        runtime
            .create_goal_with_authorization(
                GoalDefinition {
                    id: goal_id.clone(),
                    owner_request: "Figure out what happened".into(),
                    objective: "Establish the cause from evidence".into(),
                    owner: "Connor".into(),
                    correlation_id: "correlation.cognitive.restart".into(),
                    max_attempts: 3,
                    success_criteria: vec![SuccessCriterion {
                        id: CriterionId::new("criterion.cognitive.restart").unwrap(),
                        description: "The cause is independently supported".into(),
                        evidence_kind: EvidenceKind::RuntimeState,
                        verifier: VerifierReference {
                            id: "verifier.research.independent_evidence".into(),
                            version: "1".into(),
                        },
                        expectation: EvidenceExpectation::PredicatePassed {
                            check_id: "cause_supported".into(),
                        },
                    }],
                },
                AuthorizationEnvelope {
                    id: authorization_id.clone(),
                    goal_id: goal_id.to_string(),
                    scope: AuthorizationScope {
                        capability_ids: BTreeSet::from([capability_id]),
                        tool_ids: BTreeSet::new(),
                        workspace_id: None,
                        project_id: None,
                        allowed_local_roots: BTreeSet::new(),
                        allowed_network_domains: BTreeSet::new(),
                        allowed_effects: BTreeSet::from([AuthorizedEffect::Read]),
                        approval_required_effects: BTreeSet::new(),
                        forbidden_effects: BTreeSet::from([AuthorizedEffect::SpendMoney]),
                    },
                    rationale: "Read-only investigation requested by the owner".into(),
                    created_at_unix_ms: 100,
                    expires_at_unix_ms: 100_000,
                    revoked: false,
                    revoked_at_unix_ms: None,
                },
                100,
            )
            .unwrap();
        let demand_id = CognitiveDemandId::new("demand.cognitive.restart").unwrap();
        runtime
            .create_cognitive_demand(CognitiveDemand {
                id: demand_id.clone(),
                goal_id: goal_id.to_string(),
                execution_id: None,
                workspace_id: None,
                project_id: None,
                need: CognitiveNeed::InvestigateAnomaly,
                objective: "Establish the cause from evidence".into(),
                success_criteria: vec!["The cause is independently supported".into()],
                known_evidence: Vec::new(),
                thought_ids: BTreeSet::new(),
                artifacts: Vec::new(),
                authorization_id,
                minimum_tier: WorkerTier::Luna,
                preferred_tier: WorkerTier::Terra,
                assigned_tier: None,
                assigned_worker_session_id: None,
                status: CognitiveDemandStatus::Open,
                attempts: Vec::new(),
                blocker: None,
                verification_id: None,
                created_at_unix_ms: 100,
                updated_at_unix_ms: 100,
            })
            .unwrap();
        runtime
            .add_cognitive_evidence(
                &demand_id,
                DemandEvidence {
                    reference: "screen:error-4".into(),
                    summary: "The same callback error occurred four times".into(),
                    observed_at_unix_ms: 101,
                },
                101,
            )
            .unwrap();
        runtime
            .assign_cognitive_demand(
                &demand_id,
                WorkerTier::Luna,
                "worker.luna.before-restart".into(),
                102,
            )
            .unwrap();
        runtime.release_cognitive_worker(&demand_id, 103).unwrap();

        let store = SqliteRuntimeStore::new(&path);
        store.save(&runtime.persisted_state()).unwrap();
        let state = store.load().unwrap().unwrap();
        let mut restored = eevee_runtime::EeveeRuntime::start_with_persisted_state(Some(state));
        let demand = restored
            .core_registry_state()
            .demands
            .get(&demand_id)
            .unwrap();
        assert_eq!(demand.status, CognitiveDemandStatus::Open);
        assert_eq!(demand.known_evidence.len(), 1);
        assert_eq!(demand.objective, "Establish the cause from evidence");

        restored
            .assign_cognitive_demand(
                &demand_id,
                WorkerTier::Terra,
                "worker.terra.after-restart".into(),
                104,
            )
            .unwrap();
        assert_eq!(
            restored
                .core_registry_state()
                .demands
                .get(&demand_id)
                .unwrap()
                .known_evidence[0]
                .reference,
            "screen:error-4"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn goal_execution_survives_store_reconstruction() {
        let path = test_database_path();
        let mut state = eevee_runtime::EeveeRuntime::start().persisted_state();
        state.goal_execution = test_goal_execution("goal-restart", 4_200);

        SqliteRuntimeStore::new(&path).save(&state).unwrap();
        let restored = SqliteRuntimeStore::new(&path).load().unwrap().unwrap();

        assert_eq!(restored.goal_execution, state.goal_execution);
        restored.goal_execution.validate_durable_state().unwrap();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn recommendation_state_and_supporting_evidence_survive_store_reconstruction() {
        let path = test_database_path();
        let mut runtime = eevee_runtime::EeveeRuntime::start();
        let expected_revision = runtime.snapshot().snapshot_revision;
        runtime
            .evaluate_recommendation_candidates_at(
                vec![test_recommendation_candidate("recommendation-db-restart")],
                expected_revision,
                4_400,
            )
            .unwrap();
        let state = runtime.persisted_state();

        SqliteRuntimeStore::new(&path).save(&state).unwrap();
        let restored = SqliteRuntimeStore::new(&path).load().unwrap().unwrap();

        assert_eq!(restored.recommendations, state.recommendations);
        let recommendation = restored
            .recommendations
            .recommendation("recommendation-db-restart")
            .unwrap();
        assert_eq!(recommendation.evidence.len(), 1);
        assert_eq!(
            recommendation.evidence[0].verdict,
            EvidenceVerdict::Verified
        );
        assert_eq!(recommendation.evidence[0].basis, EvidenceBasis::Direct);
        restored.recommendations.validate_durable_state().unwrap();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn analytics_receipts_and_exact_periods_survive_store_reconstruction() {
        let path = test_database_path();
        let mut runtime = eevee_runtime::EeveeRuntime::start();
        let query = test_youtube_query("analytics-db-restart", 10_000, 20_000);
        let expected_revision = runtime.snapshot().snapshot_revision;
        runtime
            .evaluate_youtube_analytics_fixture_at(
                YouTubeAnalyticsRequest {
                    query: query.clone(),
                    credential_reference: "youtube-oauth".into(),
                },
                true,
                Some(test_youtube_fixture(&query, 120)),
                eevee_actions::AnomalyThreshold {
                    relative_delta_basis_points: 2_000,
                    robust_z_milli: 3_500,
                    noise_floor_scaled: 5,
                    minimum_sample_size: 10,
                },
                expected_revision,
                20_100,
            )
            .unwrap();
        let state = runtime.persisted_state();

        SqliteRuntimeStore::new(&path).save(&state).unwrap();
        let restored = SqliteRuntimeStore::new(&path).load().unwrap().unwrap();

        assert_eq!(restored.analytics, state.analytics);
        assert_eq!(restored.analytics.receipts().len(), 1);
        assert_eq!(
            restored.analytics.snapshots()[0].query.window,
            ExactTimeWindow::new(10_000, 20_000).unwrap()
        );
        restored.analytics.validate_durable_state().unwrap();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn scheduling_state_survives_store_reconstruction() {
        let path = test_database_path();
        let mut runtime = eevee_runtime::EeveeRuntime::start();
        runtime
            .create_schedule_at(test_schedule_request("schedule-db-restart", 60_000), 50_000)
            .unwrap();
        let state = runtime.persisted_state();

        SqliteRuntimeStore::new(&path).save(&state).unwrap();
        let restored = SqliteRuntimeStore::new(&path).load().unwrap().unwrap();

        assert_eq!(restored.scheduling, state.scheduling);
        restored.scheduling.validate().unwrap();
        let schedule = restored
            .scheduling
            .schedule(&eevee_actions::ScheduleId::new("schedule-db-restart").unwrap())
            .unwrap();
        assert_eq!(schedule.next_run_unix_ms, Some(60_000));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn agent_execution_state_survives_store_and_recovers_without_false_completion() {
        let path = test_database_path();
        let now = test_now_unix_ms();
        let execution_id = eevee_actions::AgentExecutionId::new("execution-db-restart").unwrap();
        let mut runtime = eevee_runtime::EeveeRuntime::start();
        runtime
            .enqueue_agent_execution(
                execution_id.clone(),
                test_agent_execution_task("db-restart", now),
                now,
            )
            .unwrap();
        runtime
            .start_agent_execution(
                &execution_id,
                eevee_actions::AgentExecutionAttemptId::new("attempt-db-restart").unwrap(),
                None,
                now + 1,
            )
            .unwrap();
        let state = runtime.persisted_state();
        let store = SqliteRuntimeStore::new(&path);
        store.save(&state).unwrap();

        let restored = store.load().unwrap().unwrap();
        assert_eq!(restored.agent_execution, state.agent_execution);
        assert_eq!(
            restored
                .agent_execution
                .service()
                .execution(&execution_id)
                .unwrap()
                .status,
            eevee_actions::AgentExecutionStatus::Running
        );

        let restarted = eevee_runtime::EeveeRuntime::start_with_persisted_state(Some(restored));
        let recovered = restarted
            .agent_execution_coordinator()
            .service()
            .execution(&execution_id)
            .unwrap();
        assert_eq!(
            recovered.status,
            eevee_actions::AgentExecutionStatus::Verifying
        );
        assert!(recovered.completed_at_unix_ms.is_none());
        assert!(recovered.evidence.is_empty());
        let _ = std::fs::remove_file(path);
    }

    /// A database written before the Friday -> Eevee rename still delegates.
    ///
    /// The worker registry rides inside the persisted payload, so a pre-rename
    /// database restores `friday.worker.*` descriptors while every task the
    /// current code builds asks for `eevee.worker.*`. Without the load-time
    /// migration this enqueue fails with "Worker
    /// 'eevee.worker.registered-tool-executor' was not found", which is what
    /// took `eevee.runtime.inspect` down on the owner's own machine.
    #[test]
    fn pre_rename_agent_execution_state_still_finds_its_workers() {
        let path = test_database_path();
        let now = test_now_unix_ms();
        let store = SqliteRuntimeStore::new(&path);
        store
            .save(&eevee_runtime::EeveeRuntime::start().persisted_state())
            .unwrap();

        let connection = Connection::open(&path).unwrap();
        let current: String = connection
            .query_row(
                "SELECT payload_json FROM agent_execution_state WHERE singleton_id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let pre_rename = current.replace("\"eevee.", "\"friday.");
        assert!(pre_rename.contains("\"friday.worker.registered-tool-executor\""));
        connection
            .execute(
                "UPDATE agent_execution_state SET payload_json = ?1 WHERE singleton_id = 1",
                params![pre_rename],
            )
            .unwrap();
        drop(connection);

        let restored = store.load().unwrap().unwrap();
        let mut coordinator = restored.agent_execution;
        coordinator
            .service_mut()
            .enqueue(
                eevee_actions::AgentExecutionId::new("execution-pre-rename").unwrap(),
                test_agent_execution_task("pre-rename", now),
                now,
            )
            .expect("the renamed registry still resolves the registered-tool worker");
        coordinator.to_durable_json().unwrap();
        let _ = std::fs::remove_file(path);
    }

    /// Only whole identifiers are renamed, never prose that says the old name.
    #[test]
    fn legacy_namespace_migration_leaves_prose_alone() {
        let migrated = migrate_legacy_agent_namespace(
            "{\"worker_id\":\"friday.worker.hermes-planner\",\"objective\":\"Ask friday.worker for a plan\"}",
        );
        assert!(migrated.contains("\"eevee.worker.hermes-planner\""));
        assert!(migrated.contains("Ask friday.worker for a plan"));
    }

    #[test]
    fn agent_execution_store_is_singleton_and_future_versions_fail_closed() {
        let path = test_database_path();
        let state = eevee_runtime::EeveeRuntime::start().persisted_state();
        let store = SqliteRuntimeStore::new(&path);
        store.save(&state).unwrap();

        let connection = Connection::open(&path).unwrap();
        let singleton_error = connection
            .execute(
                "
                INSERT INTO agent_execution_state
                    (singleton_id, schema_version, payload_json, updated_at_unix_ms)
                VALUES (2, ?1, '{}', 0)
                ",
                params![i64::from(AGENT_EXECUTION_COORDINATOR_SCHEMA_VERSION)],
            )
            .unwrap_err();
        assert!(singleton_error.to_string().contains("CHECK constraint"));
        connection
            .execute(
                "UPDATE agent_execution_state SET schema_version = ?1 WHERE singleton_id = 1",
                params![i64::from(AGENT_EXECUTION_COORDINATOR_SCHEMA_VERSION) + 1],
            )
            .unwrap();
        drop(connection);

        let error = store.load().unwrap_err();
        assert!(error.contains("Unsupported persisted agent execution schema version"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unsupported_goal_execution_schema_version_fails_closed() {
        let path = test_database_path();
        let mut state = eevee_runtime::EeveeRuntime::start().persisted_state();
        state.goal_execution = test_goal_execution("goal-version", 4_300);
        let store = SqliteRuntimeStore::new(&path);
        store.save(&state).unwrap();

        let connection = Connection::open(&path).unwrap();
        connection
            .execute(
                "UPDATE goal_execution_state SET schema_version = ?1 WHERE singleton_id = 1",
                params![i64::from(GOAL_EXECUTION_SCHEMA_VERSION) + 1],
            )
            .unwrap();
        drop(connection);

        let error = store.load().unwrap_err();
        assert!(error.contains("Unsupported persisted goal execution schema version"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unsupported_recommendation_schema_version_fails_closed() {
        let path = test_database_path();
        let state = eevee_runtime::EeveeRuntime::start().persisted_state();
        let store = SqliteRuntimeStore::new(&path);
        store.save(&state).unwrap();

        let connection = Connection::open(&path).unwrap();
        connection
            .execute(
                "UPDATE recommendation_state SET schema_version = ?1 WHERE singleton_id = 1",
                params![i64::from(RECOMMENDATION_SERVICE_SCHEMA_VERSION) + 1],
            )
            .unwrap();
        drop(connection);

        let error = store.load().unwrap_err();
        assert!(error.contains("Unsupported persisted recommendation schema version"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unsupported_analytics_schema_version_fails_closed() {
        let path = test_database_path();
        let state = eevee_runtime::EeveeRuntime::start().persisted_state();
        let store = SqliteRuntimeStore::new(&path);
        store.save(&state).unwrap();

        let connection = Connection::open(&path).unwrap();
        connection
            .execute(
                "UPDATE analytics_state SET schema_version = ?1 WHERE singleton_id = 1",
                params![i64::from(ANALYTICS_SERVICE_SCHEMA_VERSION) + 1],
            )
            .unwrap();
        drop(connection);

        let error = store.load().unwrap_err();
        assert!(error.contains("Unsupported persisted analytics schema version"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unsupported_scheduling_schema_version_fails_closed() {
        let path = test_database_path();
        let state = eevee_runtime::EeveeRuntime::start().persisted_state();
        let store = SqliteRuntimeStore::new(&path);
        store.save(&state).unwrap();

        let connection = Connection::open(&path).unwrap();
        connection
            .execute(
                "UPDATE scheduling_state SET schema_version = ?1 WHERE singleton_id = 1",
                params![i64::from(SCHEDULING_SERVICE_SCHEMA_VERSION) + 1],
            )
            .unwrap();
        drop(connection);
        let error = store.load().unwrap_err();
        assert!(error.contains("Unsupported persisted scheduling schema version"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unsupported_memory_schema_version_fails_closed() {
        let path = test_database_path();
        let state = eevee_runtime::EeveeRuntime::start().persisted_state();
        let store = SqliteRuntimeStore::new(&path);
        store.save(&state).unwrap();

        let connection = Connection::open(&path).unwrap();
        connection
            .execute(
                "UPDATE memory_state SET schema_version = ?1 WHERE singleton_id = 1",
                params![i64::from(MEMORY_SERVICE_SCHEMA_VERSION) + 1],
            )
            .unwrap();
        drop(connection);

        let error = store.load().unwrap_err();
        assert!(error.contains("Unsupported persisted memory schema version"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn corrected_recovery_memory_and_report_tracking_survive_restart() {
        let path = test_database_path();
        let store = SqliteRuntimeStore::new(&path);
        let mut state = eevee_runtime::EeveeRuntime::start().persisted_state();
        state.memory.configure_identities([AgentIdentity {
            technical_id: "engineer".into(),
            display_name: "Tom".into(),
            role: "Engineer & Recovery Agent".into(),
            responsibility: "Diagnoses and recovers Eevee systems".into(),
            personality_descriptor: Some("methodical and resilient".into()),
        }]);

        let failed = recovery_experience("retry the same connection", false, false, None);
        state.memory.record_experience(failed, 1_000).unwrap();
        let correction = state
            .memory
            .record_correction(
                "publisher recovery".into(),
                Some("Eevee".into()),
                "restart the worker with a fresh connection".into(),
                None,
                1_001,
            )
            .unwrap();
        let corrected = recovery_experience(
            "restart the worker with a fresh connection",
            true,
            true,
            Some("restart the worker with a fresh connection"),
        );
        state.memory.record_experience(corrected, 1_002).unwrap();

        state
            .supervision
            .configure_agents([("engineer".into(), "Recovery".into())]);
        state
            .supervision
            .register_job(
                "job-recovery",
                "engineer",
                "Recovery",
                "repair the publisher worker",
                "corr-recovery",
                1_010,
            )
            .unwrap();
        state
            .supervision
            .transition("job-recovery", JobStatus::Starting, "starting", 1_011)
            .unwrap();
        state
            .supervision
            .transition("job-recovery", JobStatus::Running, "checking", 1_012)
            .unwrap();
        let incident_id = state
            .supervision
            .fail(
                "job-recovery",
                "connection_failure",
                "two connection attempts failed",
                eevee_runtime::IncidentSeverity::Error,
                1_013,
            )
            .unwrap();
        state
            .supervision
            .recover(
                "job-recovery",
                RecoveryAction::RetryJob,
                "worker restarted with a fresh connection",
                true,
                None,
                1_014,
            )
            .unwrap();
        state
            .supervision
            .mark_retrying("job-recovery", 1_015)
            .unwrap();
        state
            .supervision
            .transition("job-recovery", JobStatus::Running, "healthy", 1_016)
            .unwrap();
        state.supervision.evidence(
            "job-recovery",
            "fresh heartbeat and verified response",
            1_017,
        );
        state
            .supervision
            .complete_and_verify("job-recovery", "publisher worker is healthy", 1_018)
            .unwrap();

        let incident = state
            .supervision
            .incident_history()
            .into_iter()
            .find(|incident| incident.incident_id == incident_id)
            .unwrap();
        let job = state.supervision.job("job-recovery").unwrap();
        let report = state.memory.report_for_incident(&incident, Some(job));
        assert_eq!(report.agent.display_name, "Tom");
        assert_eq!(report.agent.role, "Engineer & Recovery Agent");
        assert!(!report.verification_evidence.is_empty());
        assert!(report.outcome_verified);
        state.memory.mark_reported(&report.event_id, 1_019);
        store.save(&state).unwrap();

        let restored = store.load().unwrap().unwrap();
        let procedures = restored.memory.verified_procedures(&MemoryQuery {
            query: "publisher recovery fresh connection".into(),
            project: Some("Eevee".into()),
            limit: Some(5),
            now_unix_ms: Some(1_020),
            ..MemoryQuery::default()
        });
        assert_eq!(procedures.len(), 1);
        assert!(procedures[0].content.contains("Verified procedure"));
        assert_eq!(
            restored
                .memory
                .entries()
                .into_iter()
                .find(|entry| entry.id == correction.id)
                .unwrap()
                .verification_status,
            MemoryVerification::Verified
        );
        let snapshot = restored.supervision.snapshot();
        assert!(
            restored
                .memory
                .unreported_activity(&snapshot)
                .iter()
                .all(|item| item.event_id != report.event_id)
        );
        let _ = std::fs::remove_file(path);
    }

    fn recovery_experience(
        action: &str,
        succeeded: bool,
        verified: bool,
        correction: Option<&str>,
    ) -> ExperienceInput {
        ExperienceInput {
            category: MemoryCategory::Operational,
            subject: "publisher recovery".into(),
            project: Some("Eevee".into()),
            source: "controlled_test".into(),
            goal: "restore publisher worker".into(),
            agent_id: Some("engineer".into()),
            application: Some("Eevee".into()),
            tool: Some("Hermes".into()),
            observed_state: "publisher worker connection failed".into(),
            attempted_action: action.into(),
            expected_result: "healthy publisher worker".into(),
            actual_result: if succeeded {
                "publisher worker returned a fresh verified heartbeat"
            } else {
                "connection failed again"
            }
            .into(),
            failure_category: (!succeeded).then(|| "connection_failure".into()),
            user_correction: correction.map(str::to_owned),
            successful_replacement_action: succeeded.then(|| action.into()),
            verification_evidence: verified
                .then(|| "fresh heartbeat and verified response".into())
                .into_iter()
                .collect(),
            app_or_tool_version: Some("test-version".into()),
            verified,
            succeeded,
            related_job_id: Some("job-recovery".into()),
            related_incident_id: Some("incident-recovery".into()),
        }
    }

    fn test_database_path() -> PathBuf {
        let id = NEXT_TEST_DATABASE_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "eevee-runtime-store-{}-{id}.sqlite3",
            std::process::id()
        ))
    }

    fn test_schedule_request(
        schedule_id: &str,
        run_at_unix_ms: u64,
    ) -> eevee_runtime::CreateScheduleRequest {
        let input = serde_json::json!({});
        let capability = "runtime__inspect";
        let exact_scope = "runtime:read";
        eevee_runtime::CreateScheduleRequest {
            id: eevee_actions::ScheduleId::new(schedule_id).unwrap(),
            owner_id: "owner-1".into(),
            goal_id: GoalId::new(format!("goal-{schedule_id}")).unwrap(),
            title: "Inspect runtime health".into(),
            action: eevee_actions::RegisteredScheduledAction {
                tool_id: "eevee.runtime.inspect".into(),
                tool_version: "1.0.0".into(),
                capability: capability.into(),
                exact_scope: exact_scope.into(),
                action_digest: eevee_runtime::scheduled_action_digest(
                    capability,
                    exact_scope,
                    &input,
                ),
                input,
                consequence: eevee_actions::ScheduledActionConsequence::ReadOnly,
                risk: eevee_actions::ToolRisk::ReadOnly,
                approval_requirement: eevee_actions::ApprovalRequirement::Never,
                interruption_policy: eevee_actions::InterruptionPolicy::ResumeAutomatically,
            },
            timing: eevee_actions::ScheduleTiming::OneShot { run_at_unix_ms },
            timezone: "UTC".into(),
            enabled: true,
            misfire_policy: eevee_actions::ScheduleMisfirePolicy::RunOnce,
            misfire_grace_ms: 1_000,
            max_execution_lateness_ms: 60_000,
            retry_policy: eevee_actions::ScheduleRetryPolicy {
                max_attempts: 2,
                backoff_ms: 10,
                requires_material_change: true,
                retryable_failure_codes: vec!["process_interrupted".into()],
            },
        }
    }

    fn test_now_unix_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64
    }

    fn test_agent_execution_task(id: &str, created_at_unix_ms: u64) -> eevee_actions::AgentTask {
        eevee_runtime::registered_tool_agent_task(eevee_runtime::RegisteredToolAgentTaskRequest {
            task_id: eevee_actions::AgentTaskId::new(format!("task-{id}")).unwrap(),
            goal_id: GoalId::new(format!("goal-{id}")).unwrap(),
            step_id: eevee_actions::StepId::new(format!("step-{id}")).unwrap(),
            objective: "Inspect the persisted runtime projection".into(),
            tool_id: "eevee.runtime.inspect".into(),
            tool_version: "1.0.0".into(),
            tool_arguments_digest: format!("digest-{id}"),
            approval_required: false,
            idempotency_key: format!("agent-key-{id}"),
            timeout_ms: 1_000,
            created_at_unix_ms,
        })
        .unwrap()
    }

    fn test_goal_execution(goal_id: &str, now_unix_ms: u64) -> GoalExecutionService {
        let mut service = GoalExecutionService::new();
        service
            .create_goal(
                GoalDefinition {
                    id: GoalId::new(goal_id).unwrap(),
                    owner_request: "Keep working until the durable goal is complete".into(),
                    objective: "Prove goal execution survives a process restart".into(),
                    owner: "owner".into(),
                    correlation_id: format!("corr-{goal_id}"),
                    max_attempts: 3,
                    success_criteria: vec![SuccessCriterion {
                        id: CriterionId::new("criterion-restart").unwrap(),
                        description: "The restored goal matches the saved durable state".into(),
                        evidence_kind: EvidenceKind::TestResult,
                        verifier: VerifierReference {
                            id: "eevee-db-round-trip".into(),
                            version: "1".into(),
                        },
                        expectation: EvidenceExpectation::PredicatePassed {
                            check_id: "goal-round-trip".into(),
                        },
                    }],
                },
                now_unix_ms,
            )
            .unwrap();
        service
    }

    fn test_youtube_query(id: &str, start: u64, end: u64) -> AnalyticsQuery {
        AnalyticsQuery {
            schema_version: ANALYTICS_SCHEMA_VERSION,
            id: AnalyticsQueryId::new(id).unwrap(),
            source_id: eevee_runtime::AnalyticsService::youtube_source_id(),
            metric: MetricDefinition {
                id: MetricId::new("views").unwrap(),
                name: "Video views".into(),
                unit: MetricUnit::Count,
                aggregation: MetricAggregation::Sum,
                direction: MetricDirection::HigherIsBetter,
            },
            dimensions: BTreeMap::from([("video".into(), "video-1".into())]),
            window: ExactTimeWindow::new(start, end).unwrap(),
            baseline: BaselineStrategy::AlignedPreviousWindow,
            minimum_sample_size: 10,
            issued_at_unix_ms: end + 1,
        }
    }

    fn test_youtube_fixture(query: &AnalyticsQuery, value: i64) -> YouTubeAnalyticsFixture {
        YouTubeAnalyticsFixture {
            query_fingerprint: query.fingerprint().unwrap(),
            provider_request_id: format!("request-{}", query.id),
            response_digest: format!("sha256-{}", query.id),
            data_through_unix_ms: query.window.end_unix_ms,
            observation: MetricObservation {
                value: MetricValue::integer(value),
                sample_size: 20,
                missing_samples: 0,
            },
        }
    }

    fn test_recommendation_candidate(id: &str) -> RecommendationCandidate {
        RecommendationCandidate {
            id: RecommendationId::new(id).unwrap(),
            subject_key: format!("runtime.{id}"),
            title: "Inspect Eevee runtime health".into(),
            summary: "Verify Eevee runtime health from direct current evidence.".into(),
            rationale: "A verified runtime observation reduces execution uncertainty.".into(),
            evidence: vec![RecommendationEvidence {
                id: EvidenceId::new(format!("{id}-evidence")).unwrap(),
                source: EvidenceSource::Runtime {
                    component: "eevee-runtime".into(),
                    snapshot_id: format!("{id}-snapshot"),
                },
                summary: "The runtime reported a directly observed health state.".into(),
                observed_at_unix_ms: 4_000,
                verdict: EvidenceVerdict::Verified,
                basis: EvidenceBasis::Direct,
                confidence: EvidenceConfidence {
                    basis_points: 9_500,
                    rationale: "Direct runtime state".into(),
                },
                claim_basis: RecommendationClaimBasis::Observation,
                causal_method: None,
                metric_comparison: None,
                material_fingerprint: format!("{id}-digest"),
                references: vec![EvidenceReference::Log {
                    source: "runtime".into(),
                    locator: format!("snapshot-{id}"),
                }],
            }],
            confidence: RecommendationConfidence::High,
            urgency: RecommendationUrgency::High,
            category: RecommendationCategory::NextAction,
            domain: RecommendationDomain::General,
            claim_basis: RecommendationClaimBasis::Observation,
            expected_benefit: Some("Confirms the execution substrate is ready.".into()),
            risk: Some("The inspection may reveal a blocker.".into()),
            proposed_action: Some(RecommendationActionIntent {
                tool_id: "eevee.runtime.inspect".into(),
                arguments: serde_json::json!({}),
                exact_scope: "Eevee runtime health".into(),
                consequence: "Reads current runtime state without changing it.".into(),
            }),
            ranking: RecommendationRankingSignals {
                relevance_basis_points: 9_500,
                expected_benefit_basis_points: 9_000,
                estimated_cost_basis_points: 500,
            },
            created_at_unix_ms: 4_000,
            expires_at_unix_ms: None,
        }
    }
}
