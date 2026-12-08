//! Durable deputy work owned by the one-shot scheduler process.
//!
//! This module has no Tauri, window, voice, microphone, or wake dependency.
//! A scheduler tick holds the runtime-store lease, settles ordinary durable
//! worker sidecars, reaps and retries dead work, starts at most one due
//! configured route, persists the exact worker PID, and then returns. Typed
//! worktree handoffs are deliberately left untouched for the GUI reconciler:
//! repository verification can take minutes and must not hold the global
//! runtime lease while a GUI launch silently steps aside. The worker itself is
//! a detached process-group leader whose final answer is written to the same
//! private sidecar directory before it exits.

use crate::deputy_completion;
use crate::deputy_reconciliation;
use crate::repair_orchestrator;
use crate::{
    DeputyCompletionFlightKey, DeputyTransitionError, DeputyWorkspaceError,
    StagedCompletionProcess, note, persist_deputy_transition, process_staged_deputy_completion,
};
use eevee_actions::AgentTaskRequest;
use eevee_agents::{DetachedAgentProcess, HermesAgentRuntime, HermesRuntimeConfig};
use eevee_db::SqliteRuntimeStore;
use eevee_runtime::EeveeRuntime;
use eevee_runtime::deputy::{Deputy, DeputyWorkspace};
use eevee_runtime::roster::{Persona, SpecialistAssignment};
use eevee_runtime::vault::{StandingProjectContext, StandingProjectRoute, StandingProjectsError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_RUNNING_STANDING_PROJECT_ROUTES: usize = 1;
const STANDING_PROJECT_CACHE_FOLDER: &str = "standing-project-cache";
const STANDING_PROJECT_ROUTES_CACHE: &str = "standing-projects.json";
const STANDING_PROJECT_CONTEXT_CACHE_SCHEMA: u8 = 1;
const MAX_STANDING_PROJECT_CONTEXT_CACHE_BYTES: u64 = 24 * 1024;
const CACHE_ONLY_ENVIRONMENT: &str = "EEVEE_HEADLESS_ROUTE_CACHE_ONLY";

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub(crate) struct HeadlessAutonomyReport {
    pub completions_settled: usize,
    pub completions_deferred: usize,
    pub worktree_handoffs_deferred: usize,
    pub malformed_completions: usize,
    pub workers_reaped: usize,
    pub retries_dispatched: usize,
    pub standing_route_job_id: Option<String>,
    pub standing_route_worker_pid: Option<u32>,
    pub held_failures: Vec<String>,
}

/// Process evidence captured under the scheduler's global runtime lease before
/// the persisted runtime is reconstructed.
///
/// Every running identity is protected from generic boot recovery. Only the
/// subset whose exact process group is proven gone may be reaped and retasked
/// by the headless pass; alive, ambiguous, sidecar-backed, and isolated-work
/// identities remain untouched.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct HeadlessRestartEvidence {
    pub protected_job_ids: HashSet<String>,
    verified_gone_job_ids: HashSet<String>,
    held_failures: Vec<String>,
}

pub(crate) fn classify_restart_evidence(
    restored: &eevee_runtime::PersistedRuntimeState,
    completion_dir: &Path,
    now_unix_ms: u64,
) -> HeadlessRestartEvidence {
    let scan = deputy_completion::scan(completion_dir);
    let sidecar_protected = scan.protected_job_ids;
    let mut evidence = HeadlessRestartEvidence {
        protected_job_ids: sidecar_protected.clone(),
        verified_gone_job_ids: HashSet::new(),
        held_failures: Vec::new(),
    };
    for job in restored.deputies.running() {
        // The runtime constructor must never reinterpret a headless worker on
        // its own. This evidence pass is the sole authority for the decision.
        evidence.protected_job_ids.insert(job.id.clone());
        if sidecar_protected.contains(&job.id) {
            continue;
        }
        let task_id = format!("deputy-task-{}", job.id);
        match deputy_reconciliation::orphan_locator_hold(
            completion_dir,
            &task_id,
            job.worker.map(|worker| worker.pid),
        ) {
            Ok(Some(_)) => continue,
            Ok(None) => {}
            Err(error) => {
                evidence.held_failures.push(format!(
                    "{}: locator recovery scan failed closed: {error}",
                    job.id
                ));
                continue;
            }
        }
        let Some(worker) = job.worker else {
            evidence.held_failures.push(format!(
                "{}: persisted running deputy has no verifiable worker identity",
                job.id
            ));
            continue;
        };
        match deputy_completion::inspect_worker_group(worker, now_unix_ms) {
            deputy_completion::WorkerGroupInspection::Gone => {
                evidence.verified_gone_job_ids.insert(job.id.clone());
            }
            deputy_completion::WorkerGroupInspection::Verified => {}
            deputy_completion::WorkerGroupInspection::Unverified => {
                evidence.held_failures.push(format!(
                    "{}: persisted worker identity could not be verified; duplicate dispatch was refused",
                    job.id
                ));
            }
        }
    }
    evidence
}

trait HeadlessHost {
    fn load_routes(&self) -> Result<Vec<StandingProjectRoute>, StandingProjectsError>;
    fn load_context(
        &self,
        route: &StandingProjectRoute,
    ) -> Result<StandingProjectContext, StandingProjectsError>;
    fn load_roster(&self) -> Result<Vec<Persona>, String>;
    fn resolve_workspace(
        &self,
        workspace: &DeputyWorkspace,
    ) -> Result<PathBuf, DeputyWorkspaceError>;
    fn worker_executable(&self) -> PathBuf;
    /// The vault directory a spawned worker is granted as a context read root.
    ///
    /// Production hands back the owner's live vault. Test hosts must hand back
    /// a fixture directory: until 2026-08-07 the spawn path discovered the real
    /// vault on its own, so every worker a unit test spawned carried a read
    /// grant on his live notes — his standing rule is that tests never touch
    /// real state, and a grant is a touch.
    fn context_vault_root(&self) -> Option<PathBuf>;
}

struct ProductionHeadlessHost {
    cache_dir: PathBuf,
    cache_only: bool,
}

impl ProductionHeadlessHost {
    fn new(data_dir: &Path) -> Self {
        Self {
            cache_dir: data_dir.join(STANDING_PROJECT_CACHE_FOLDER),
            cache_only: std::env::var(CACHE_ONLY_ENVIRONMENT).as_deref() == Ok("1"),
        }
    }
}

impl HeadlessHost for ProductionHeadlessHost {
    fn load_routes(&self) -> Result<Vec<StandingProjectRoute>, StandingProjectsError> {
        #[cfg(test)]
        {
            // Unit tests that exercise the ordinary schedule engine must never
            // discover the owner's real vault or start one of his live routes.
            Ok(Vec::new())
        }
        #[cfg(not(test))]
        {
            if self.cache_only {
                return load_cached_routes(&self.cache_dir);
            }
            match eevee_runtime::vault::load_standing_projects() {
                Ok(routes) => {
                    if let Err(error) = refresh_standing_project_cache(
                        &self.cache_dir,
                        &routes,
                        eevee_runtime::vault::load_standing_project_context,
                    ) {
                        note(&format!(
                            "[headless] standing route and context cache refresh failed; live routes remain usable: {error}"
                        ));
                    }
                    Ok(routes)
                }
                Err(live_error) => load_cached_routes(&self.cache_dir).map_err(|cache_error| {
                    StandingProjectsError {
                        code: live_error.code,
                        message: format!(
                            "{} The last verified route cache was also unavailable: {}",
                            live_error.message, cache_error.message
                        ),
                    }
                }),
            }
        }
    }

    fn load_context(
        &self,
        route: &StandingProjectRoute,
    ) -> Result<StandingProjectContext, StandingProjectsError> {
        if self.cache_only {
            return load_cached_context(&self.cache_dir, route);
        }
        match eevee_runtime::vault::load_standing_project_context(route) {
            Ok(context) => {
                if let Err(error) = write_cached_context(&self.cache_dir, route, &context) {
                    note(&format!(
                        "[headless] standing context cache refresh failed; live context remains usable: {error}"
                    ));
                }
                Ok(context)
            }
            Err(live_error) => load_cached_context(&self.cache_dir, route).map_err(|cache_error| {
                StandingProjectsError {
                    code: live_error.code,
                    message: format!(
                        "{} The last verified context cache was also unavailable: {}",
                        live_error.message, cache_error.message
                    ),
                }
            }),
        }
    }

    fn load_roster(&self) -> Result<Vec<Persona>, String> {
        let directory = eevee_runtime::roster::default_agents_dir()?;
        eevee_runtime::roster::load_roster(&directory)
    }

    fn resolve_workspace(
        &self,
        workspace: &DeputyWorkspace,
    ) -> Result<PathBuf, DeputyWorkspaceError> {
        crate::resolve_deputy_workspace(workspace)
    }

    fn worker_executable(&self) -> PathBuf {
        crate::configured_hermes_executable()
    }

    fn context_vault_root(&self) -> Option<PathBuf> {
        eevee_runtime::vault::folder()
    }
}

pub(crate) fn run(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    data_dir: &Path,
    now_unix_ms: u64,
    restart_evidence: HeadlessRestartEvidence,
) -> Result<HeadlessAutonomyReport, String> {
    let host = ProductionHeadlessHost::new(data_dir);
    run_with_host_and_evidence(
        runtime,
        store,
        data_dir,
        now_unix_ms,
        &host,
        restart_evidence,
    )
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CachedStandingProjectContext {
    schema_version: u8,
    route_id: String,
    repository: String,
    context: StandingProjectContext,
}

fn context_cache_filename(route: &StandingProjectRoute) -> String {
    let mut hasher = Sha256::new();
    hasher.update(route.id.as_bytes());
    hasher.update([0]);
    hasher.update(route.repository.as_bytes());
    format!("context-{:x}.json", hasher.finalize())
}

fn ensure_private_cache_directory(directory: &Path) -> Result<(), StandingProjectsError> {
    match fs::symlink_metadata(directory) {
        Ok(metadata) if !metadata.file_type().is_dir() => {
            return Err(cache_error(format!(
                "Standing project cache is not a directory: {}",
                directory.display()
            )));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(directory).map_err(|error| {
                cache_error(format!(
                    "Could not create standing project cache {}: {error}",
                    directory.display()
                ))
            })?;
        }
        Err(error) => {
            return Err(cache_error(format!(
                "Could not inspect standing project cache {}: {error}",
                directory.display()
            )));
        }
    }
    #[cfg(unix)]
    {
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).map_err(|error| {
            cache_error(format!(
                "Could not make standing project cache private {}: {error}",
                directory.display()
            ))
        })?;
        let metadata = fs::symlink_metadata(directory).map_err(|error| {
            cache_error(format!(
                "Could not verify standing project cache {}: {error}",
                directory.display()
            ))
        })?;
        if !metadata.file_type().is_dir() || metadata.mode() & 0o077 != 0 {
            return Err(cache_error(format!(
                "Standing project cache is not a private directory: {}",
                directory.display()
            )));
        }
    }
    Ok(())
}

fn write_private_cache(
    directory: &Path,
    filename: &str,
    payload: &[u8],
) -> Result<(), StandingProjectsError> {
    ensure_private_cache_directory(directory)?;
    let target = directory.join(filename);
    if fs::symlink_metadata(&target).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(cache_error(format!(
            "Refusing standing project cache symlink: {}",
            target.display()
        )));
    }
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(|error| {
        cache_error(format!(
            "Could not stage standing project cache in {}: {error}",
            directory.display()
        ))
    })?;
    #[cfg(unix)]
    temporary
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|error| cache_error(format!("Could not restrict cache staging file: {error}")))?;
    temporary
        .write_all(payload)
        .and_then(|_| temporary.as_file_mut().flush())
        .and_then(|_| temporary.as_file().sync_all())
        .map_err(|error| cache_error(format!("Could not write standing project cache: {error}")))?;
    temporary.persist(&target).map_err(|error| {
        cache_error(format!(
            "Could not publish standing project cache {}: {}",
            target.display(),
            error.error
        ))
    })?;
    Ok(())
}

fn read_private_cache(path: &Path, maximum: u64) -> Result<Vec<u8>, StandingProjectsError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        cache_error(format!(
            "Could not inspect standing project cache {}: {error}",
            path.display()
        ))
    })?;
    if !metadata.file_type().is_file() || metadata.len() > maximum {
        return Err(cache_error(format!(
            "Standing project cache is unsafe or oversized: {}",
            path.display()
        )));
    }
    #[cfg(unix)]
    if metadata.mode() & 0o077 != 0 || metadata.nlink() != 1 {
        return Err(cache_error(format!(
            "Standing project cache permissions or link count are unsafe: {}",
            path.display()
        )));
    }
    fs::read(path).map_err(|error| {
        cache_error(format!(
            "Could not read standing project cache {}: {error}",
            path.display()
        ))
    })
}

fn write_cached_routes(
    directory: &Path,
    routes: &[StandingProjectRoute],
) -> Result<(), StandingProjectsError> {
    let payload = serde_json::to_vec(&serde_json::json!({
        "version": 2,
        "routes": routes,
    }))
    .map_err(|error| cache_error(format!("Could not encode standing route cache: {error}")))?;
    if payload.len() as u64 > eevee_runtime::vault::MAX_STANDING_PROJECTS_BYTES {
        return Err(cache_error(
            "Standing route cache exceeded its source bound",
        ));
    }
    write_private_cache(directory, STANDING_PROJECT_ROUTES_CACHE, &payload)
}

fn load_cached_routes(
    directory: &Path,
) -> Result<Vec<StandingProjectRoute>, StandingProjectsError> {
    let path = directory.join(STANDING_PROJECT_ROUTES_CACHE);
    read_private_cache(&path, eevee_runtime::vault::MAX_STANDING_PROJECTS_BYTES)?;
    eevee_runtime::vault::load_standing_projects_from(directory)
}

fn refresh_standing_project_cache(
    directory: &Path,
    routes: &[StandingProjectRoute],
    mut load_context: impl FnMut(
        &StandingProjectRoute,
    ) -> Result<StandingProjectContext, StandingProjectsError>,
) -> Result<(), StandingProjectsError> {
    // Publish the route table last. A cache-only process must never discover a
    // new route before the exact bounded context for that route is available.
    for route in routes {
        let context = load_context(route)?;
        write_cached_context(directory, route, &context)?;
    }
    write_cached_routes(directory, routes)
}

fn write_cached_context(
    directory: &Path,
    route: &StandingProjectRoute,
    context: &StandingProjectContext,
) -> Result<(), StandingProjectsError> {
    validate_cached_context(route, context)?;
    let payload = serde_json::to_vec(&CachedStandingProjectContext {
        schema_version: STANDING_PROJECT_CONTEXT_CACHE_SCHEMA,
        route_id: route.id.clone(),
        repository: route.repository.clone(),
        context: context.clone(),
    })
    .map_err(|error| cache_error(format!("Could not encode standing context cache: {error}")))?;
    if payload.len() as u64 > MAX_STANDING_PROJECT_CONTEXT_CACHE_BYTES {
        return Err(cache_error("Standing context cache exceeded its bound"));
    }
    write_private_cache(directory, &context_cache_filename(route), &payload)
}

fn load_cached_context(
    directory: &Path,
    route: &StandingProjectRoute,
) -> Result<StandingProjectContext, StandingProjectsError> {
    let path = directory.join(context_cache_filename(route));
    let payload = read_private_cache(&path, MAX_STANDING_PROJECT_CONTEXT_CACHE_BYTES)?;
    let cached: CachedStandingProjectContext = serde_json::from_slice(&payload)
        .map_err(|error| cache_error(format!("Standing context cache is malformed: {error}")))?;
    if cached.schema_version != STANDING_PROJECT_CONTEXT_CACHE_SCHEMA
        || cached.route_id != route.id
        || cached.repository != route.repository
    {
        return Err(cache_error(
            "Standing context cache does not match the exact configured route",
        ));
    }
    validate_cached_context(route, &cached.context)?;
    Ok(cached.context)
}

fn validate_cached_context(
    route: &StandingProjectRoute,
    context: &StandingProjectContext,
) -> Result<(), StandingProjectsError> {
    if context.notes.len() > 2 {
        return Err(cache_error(
            "Standing context cache contains too many notes",
        ));
    }
    let project = format!("projects/{}.md", route.repository.to_lowercase());
    let mut seen = HashSet::new();
    for note in &context.notes {
        let expected_heading = match note.filename.as_str() {
            "goals.md" => "Standing goals",
            filename if filename == project => "Current project handoff",
            _ => {
                return Err(cache_error(
                    "Standing context cache contains an unrelated note",
                ));
            }
        };
        if note.heading != expected_heading || !seen.insert(note.filename.clone()) {
            return Err(cache_error(
                "Standing context cache contains mismatched or duplicate note metadata",
            ));
        }
        if note.body.len() > eevee_runtime::vault::MAX_FILE_BYTES {
            return Err(cache_error(
                "Standing context cache note exceeded its prompt bound",
            ));
        }
    }
    Ok(())
}

fn cache_error(message: impl Into<String>) -> StandingProjectsError {
    StandingProjectsError {
        code: "standing_project_cache_unavailable",
        message: message.into(),
    }
}

#[cfg(test)]
fn run_with_host(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    data_dir: &Path,
    now_unix_ms: u64,
    host: &dyn HeadlessHost,
) -> Result<HeadlessAutonomyReport, String> {
    let restored = runtime
        .lock()
        .map_err(|_| "runtime lock unavailable during restart evidence scan".to_string())?
        .persisted_state();
    let restart_evidence = classify_restart_evidence(
        &restored,
        &deputy_completion::completion_directory(data_dir),
        now_unix_ms,
    );
    run_with_host_and_evidence(
        runtime,
        store,
        data_dir,
        now_unix_ms,
        host,
        restart_evidence,
    )
}

fn run_with_host_and_evidence(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    data_dir: &Path,
    now_unix_ms: u64,
    host: &dyn HeadlessHost,
    restart_evidence: HeadlessRestartEvidence,
) -> Result<HeadlessAutonomyReport, String> {
    if now_unix_ms == 0 {
        return Err("Headless autonomy requires a non-zero timestamp".into());
    }
    let completion_dir = deputy_completion::completion_directory(data_dir);
    let repair_dir = repair_orchestrator::repair_directory(data_dir);
    let mut report = HeadlessAutonomyReport {
        held_failures: restart_evidence.held_failures,
        ..HeadlessAutonomyReport::default()
    };

    settle_pending_completions(runtime, store, &completion_dir, &repair_dir, &mut report);
    let (routes, route_table_error) = match host.load_routes() {
        Ok(routes) => (routes, None),
        Err(error) => {
            report.held_failures.push(error.to_string());
            (Vec::new(), Some(error.to_string()))
        }
    };
    let roster = host.load_roster();
    let retaskable_gone = retaskable_gone_jobs(
        runtime,
        &restart_evidence.verified_gone_job_ids,
        &roster,
        &mut report.held_failures,
    )?;
    let reaped = reap_dead_workers(
        runtime,
        store,
        &completion_dir,
        &retaskable_gone,
        now_unix_ms,
    )?;
    report.workers_reaped = reaped.len();
    let (restart_jobs, restart_refusals) =
        create_restart_retries(runtime, store, now_unix_ms, &roster, &reaped)?;
    report.held_failures.extend(restart_refusals);
    let restart_retry_created = !restart_jobs.is_empty();
    let retry_dispatcher = RetryDispatcher {
        runtime,
        store,
        completion_dir: &completion_dir,
        host,
        routes: &routes,
        route_table_error: route_table_error.as_deref(),
        now_unix_ms,
    };
    for job in restart_jobs {
        retry_dispatcher.dispatch(&job, &mut report)?;
    }
    let retry_jobs = if restart_retry_created {
        Vec::new()
    } else {
        create_goal_retries(runtime, store, now_unix_ms, &roster)?
    };
    for job in retry_jobs {
        retry_dispatcher.dispatch(&job, &mut report)?;
    }

    if let Some(route) = select_due_standing_project_route_from_runtime(
        runtime,
        &routes,
        i64::try_from(now_unix_ms).unwrap_or(i64::MAX),
    )? {
        let objective = eevee_runtime::initiative::standing_project_objective(
            &route.id,
            &route.repository,
            &route.objective,
        );
        let workspace = DeputyWorkspace::Repository {
            name: route.repository.clone(),
        };
        let context = match host.load_context(&route) {
            Ok(context) => context.render(),
            Err(error) => {
                let job_id = record_route_failure(
                    runtime,
                    store,
                    &objective,
                    workspace,
                    error.code,
                    &error.message,
                    now_unix_ms,
                )?;
                report.standing_route_job_id = Some(job_id);
                report.held_failures.push(error.to_string());
                return Ok(report);
            }
        };
        let specialist = match configured_specialist(&route, &roster) {
            Ok(specialist) => specialist,
            Err(error) => {
                let job_id = record_route_routing_refusal(
                    runtime,
                    store,
                    &objective,
                    workspace,
                    &error,
                    now_unix_ms,
                )?;
                report.standing_route_job_id = Some(job_id);
                report.held_failures.push(error);
                return Ok(report);
            }
        };
        let job = persist_standing_route_job(
            runtime,
            store,
            &route,
            &objective,
            workspace,
            specialist,
            now_unix_ms,
        )?;
        report.standing_route_job_id = Some(job.id.clone());
        match spawn_persisted_job(
            runtime,
            store,
            &completion_dir,
            host,
            &job,
            Some(context),
            now_unix_ms,
        ) {
            Ok(pid) => report.standing_route_worker_pid = Some(pid),
            Err(error) => report.held_failures.push(error),
        }
    }

    Ok(report)
}

fn settle_pending_completions(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    completion_dir: &Path,
    repair_dir: &Path,
    report: &mut HeadlessAutonomyReport,
) {
    let scan = deputy_completion::scan(completion_dir);
    report.malformed_completions = scan.malformed.len();
    for (path, error) in scan.malformed {
        report
            .held_failures
            .push(format!("{}: {error}", path.display()));
    }
    let flights = Mutex::new(HashSet::<DeputyCompletionFlightKey>::new());
    for staged in scan.valid {
        if staged.envelope.worktree_handoff.is_some() {
            report.completions_deferred = report.completions_deferred.saturating_add(1);
            report.worktree_handoffs_deferred = report.worktree_handoffs_deferred.saturating_add(1);
            continue;
        }
        match process_staged_deputy_completion(
            runtime,
            store,
            completion_dir,
            repair_dir,
            &flights,
            &staged,
        ) {
            Ok(StagedCompletionProcess::Committed) => {
                report.completions_settled = report.completions_settled.saturating_add(1);
            }
            Ok(StagedCompletionProcess::Deferred | StagedCompletionProcess::Conflict) => {
                report.completions_deferred = report.completions_deferred.saturating_add(1);
            }
            Err(error) => {
                report.completions_deferred = report.completions_deferred.saturating_add(1);
                report.held_failures.push(error);
            }
        }
    }
}

fn retaskable_gone_jobs(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    verified_gone_job_ids: &HashSet<String>,
    roster: &Result<Vec<Persona>, String>,
    held_failures: &mut Vec<String>,
) -> Result<HashSet<String>, String> {
    let runtime = runtime
        .lock()
        .map_err(|_| "runtime lock unavailable while validating restart routes".to_string())?;
    let mut retaskable = HashSet::new();
    for job in runtime.deputies().all() {
        if !verified_gone_job_ids.contains(&job.id) {
            continue;
        }
        if !job.is_running() {
            continue;
        }
        let validation = roster
            .as_ref()
            .map_err(|error| format!("the live roster could not be loaded: {error}"))
            .and_then(|roster| {
                job.specialist
                    .as_ref()
                    .ok_or_else(|| {
                        "the durable job has no selected roster specialist; generic fallback is forbidden"
                            .to_string()
                    })?
                    .remains_live_match(&job.objective, roster)
            });
        match validation {
            Ok(()) => {
                if retaskable.is_empty() {
                    retaskable.insert(job.id.clone());
                } else {
                    held_failures.push(format!(
                        "{}: verified-gone restart retry deferred to the next scheduler tick",
                        job.id
                    ));
                }
            }
            Err(error) => held_failures.push(format!(
                "{}: restart retry held before reaping: {error}",
                job.id
            )),
        }
    }
    Ok(retaskable)
}

struct RetryDispatcher<'a> {
    runtime: &'a Arc<Mutex<EeveeRuntime>>,
    store: &'a SqliteRuntimeStore,
    completion_dir: &'a Path,
    host: &'a dyn HeadlessHost,
    routes: &'a [StandingProjectRoute],
    route_table_error: Option<&'a str>,
    now_unix_ms: u64,
}

impl RetryDispatcher<'_> {
    fn dispatch(&self, job: &Deputy, report: &mut HeadlessAutonomyReport) -> Result<(), String> {
        match standing_context_for_job(self.host, self.routes, self.route_table_error, job) {
            Ok(context) => match spawn_persisted_job(
                self.runtime,
                self.store,
                self.completion_dir,
                self.host,
                job,
                context,
                self.now_unix_ms,
            ) {
                Ok(_) => report.retries_dispatched = report.retries_dispatched.saturating_add(1),
                Err(error) => report.held_failures.push(error),
            },
            Err(error) => {
                settle_running_job_failure(
                    self.runtime,
                    self.store,
                    &job.id,
                    &error,
                    self.now_unix_ms,
                )?;
                report.held_failures.push(error);
            }
        }
        Ok(())
    }
}

fn reap_dead_workers(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    completion_dir: &Path,
    verified_gone_job_ids: &HashSet<String>,
    now_unix_ms: u64,
) -> Result<Vec<Deputy>, String> {
    let mut runtime = runtime
        .lock()
        .map_err(|_| "runtime lock unavailable during dead-worker reaping".to_string())?;
    let mut protected = deputy_completion::scan(completion_dir).protected_job_ids;
    let running = runtime
        .deputies()
        .running()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    for job in running {
        if protected.contains(&job.id) {
            continue;
        }
        let task_id = format!("deputy-task-{}", job.id);
        let hold = deputy_reconciliation::orphan_locator_hold(
            completion_dir,
            &task_id,
            job.worker.map(|worker| worker.pid),
        )
        .unwrap_or_else(|error| Some(format!("locator recovery scan failed closed: {error}")));
        if hold.is_some() {
            protected.insert(job.id.clone());
            continue;
        }
        if !verified_gone_job_ids.contains(&job.id) {
            protected.insert(job.id);
        }
    }
    let reaped = persist_deputy_transition(
        &mut runtime,
        |deputies| {
            Ok::<_, eevee_runtime::deputy::DeputyError>(
                deputies.reap_dead_workers_with(now_unix_ms, &mut |job, _checked_at| {
                    protected.contains(&job.id)
                }),
            )
        },
        |persisted| store.save(persisted),
    )
    .map_err(transition_error)?;
    Ok(reaped)
}

fn create_restart_retries(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    now_unix_ms: u64,
    roster: &Result<Vec<Persona>, String>,
    reaped: &[Deputy],
) -> Result<(Vec<Deputy>, Vec<String>), String> {
    if reaped.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let roster = roster.as_ref().map(Vec::as_slice).map_err(String::as_str);
    let (attempts, refusals) = {
        let mut runtime = runtime
            .lock()
            .map_err(|_| "runtime lock unavailable during restart retry".to_string())?;
        persist_deputy_transition(
            &mut runtime,
            |deputies| {
                Ok::<_, eevee_runtime::deputy::DeputyError>(
                    deputies.redispatch_after_verified_restart_routed(reaped, now_unix_ms, roster),
                )
            },
            |persisted| store.save(persisted),
        )
        .map_err(transition_error)?
    };
    let runtime = runtime
        .lock()
        .map_err(|_| "runtime lock unavailable after restart retry".to_string())?;
    let jobs = attempts
        .into_iter()
        .filter_map(|attempt| runtime.deputies().get(&attempt.new_id).cloned())
        .collect();
    let refusals = refusals
        .into_iter()
        .map(|refusal| {
            format!(
                "{}: restart retry refused after {} attempts: {}",
                refusal.previous_id, refusal.attempts, refusal.why
            )
        })
        .collect();
    Ok((jobs, refusals))
}

fn create_goal_retries(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    now_unix_ms: u64,
    roster: &Result<Vec<Persona>, String>,
) -> Result<Vec<Deputy>, String> {
    let roster = roster.as_ref().map(Vec::as_slice).map_err(String::as_str);
    let attempts = {
        let mut runtime = runtime
            .lock()
            .map_err(|_| "runtime lock unavailable during goal retry".to_string())?;
        persist_deputy_transition(
            &mut runtime,
            |deputies| {
                Ok::<_, eevee_runtime::deputy::DeputyError>(
                    deputies.retry_toward_goal_routed(now_unix_ms, roster),
                )
            },
            |persisted| store.save(persisted),
        )
        .map_err(transition_error)?
        .0
    };
    let runtime = runtime
        .lock()
        .map_err(|_| "runtime lock unavailable after goal retry".to_string())?;
    Ok(attempts
        .into_iter()
        .filter_map(|attempt| runtime.deputies().get(&attempt.new_id).cloned())
        .collect())
}

fn configured_specialist(
    route: &StandingProjectRoute,
    roster: &Result<Vec<Persona>, String>,
) -> Result<SpecialistAssignment, String> {
    let roster = roster
        .as_ref()
        .map_err(|error| format!("deputy_roster_unavailable: {error}"))?;
    SpecialistAssignment::from_configured_id(
        &route.specialist_id,
        &format!(
            "structured standing route {:?} explicitly selects this live roster specialist",
            route.id
        ),
        roster,
    )
    .map_err(|error| format!("deputy_specialist_not_found: {error}"))
}

fn standing_context_for_job(
    host: &dyn HeadlessHost,
    routes: &[StandingProjectRoute],
    route_table_error: Option<&str>,
    job: &Deputy,
) -> Result<Option<String>, String> {
    let route = routes.iter().find(|route| {
        eevee_runtime::initiative::is_standing_project_route(&job.objective, &route.id)
    });
    if !eevee_runtime::initiative::is_standing_objective(&job.objective) {
        return Ok(None);
    }
    let route = route.ok_or_else(|| {
        route_table_error.map_or_else(
            || {
                "standing_project_route_unavailable: the retry carries a standing-project marker that is absent from the current route table"
                    .to_string()
            },
            |error| format!("standing_project_route_unavailable: {error}"),
        )
    })?;
    host.load_context(route)
        .map(|context| Some(context.render()))
        .map_err(|error| error.to_string())
}

fn persist_standing_route_job(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    route: &StandingProjectRoute,
    objective: &str,
    workspace: DeputyWorkspace,
    specialist: SpecialistAssignment,
    now_unix_ms: u64,
) -> Result<Deputy, String> {
    let job = {
        let mut runtime = runtime
            .lock()
            .map_err(|_| "runtime lock unavailable during route dispatch".to_string())?;
        persist_deputy_transition(
            &mut runtime,
            |deputies| {
                deputies.start_unprompted_routed_in_workspace(
                    objective,
                    now_unix_ms,
                    workspace,
                    specialist,
                )
            },
            |persisted| store.save(persisted),
        )
        .map_err(transition_error)?
    };
    record_initiative(runtime, store, &job, objective, now_unix_ms).map_err(|error| {
        note(&format!(
            "[initiative] configured route {:?} history save deferred; {} remains the cadence record: {error}",
            route.id, job.id
        ));
        error
    })
    .ok();
    Ok(job)
}

fn record_route_failure(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    objective: &str,
    workspace: DeputyWorkspace,
    code: &str,
    message: &str,
    now_unix_ms: u64,
) -> Result<String, String> {
    let failure = format!("{code}: {message}");
    let job = {
        let mut runtime = runtime
            .lock()
            .map_err(|_| "runtime lock unavailable while recording route failure".to_string())?;
        let before = runtime.deputies().clone();
        let job = runtime
            .deputies_mut()
            .start_unprompted_in_workspace(objective, now_unix_ms, workspace)
            .map_err(|error| error.message())?;
        runtime
            .deputies_mut()
            .finish(&job.id, None, Some(failure), now_unix_ms)
            .map_err(|error| error.message())?;
        if let Err(error) = store.save(&runtime.persisted_state()) {
            *runtime.deputies_mut() = before;
            return Err(error);
        }
        runtime
            .deputies()
            .get(&job.id)
            .cloned()
            .ok_or_else(|| "route failure vanished before persistence".to_string())?
    };
    let _ = record_initiative(runtime, store, &job, objective, now_unix_ms);
    Ok(job.id)
}

fn record_route_routing_refusal(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    objective: &str,
    workspace: DeputyWorkspace,
    error: &str,
    now_unix_ms: u64,
) -> Result<String, String> {
    let job = {
        let mut runtime = runtime
            .lock()
            .map_err(|_| "runtime lock unavailable while recording routing refusal".to_string())?;
        persist_deputy_transition(
            &mut runtime,
            |deputies| {
                deputies.record_routing_refusal_in_workspace(
                    objective,
                    now_unix_ms,
                    true,
                    workspace,
                    error,
                )
            },
            |persisted| store.save(persisted),
        )
        .map_err(transition_error)?
    };
    let _ = record_initiative(runtime, store, &job, objective, now_unix_ms);
    Ok(job.id)
}

fn record_initiative(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    job: &Deputy,
    objective: &str,
    now_unix_ms: u64,
) -> Result<(), String> {
    let mut runtime = runtime
        .lock()
        .map_err(|_| "runtime lock unavailable while recording route cadence".to_string())?;
    runtime
        .initiative_mut()
        .record(eevee_runtime::initiative::Initiative {
            job_id: job.id.clone(),
            objective: objective.to_string(),
            because: eevee_runtime::initiative::ObservationKind::StandingGoal,
            started_at_unix_ms: i64::try_from(now_unix_ms).unwrap_or(i64::MAX),
        });
    store.save(&runtime.persisted_state())
}

fn spawn_persisted_job(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    completion_dir: &Path,
    host: &dyn HeadlessHost,
    job: &Deputy,
    context: Option<String>,
    now_unix_ms: u64,
) -> Result<u32, String> {
    let workspace = match host.resolve_workspace(&job.workspace) {
        Ok(workspace) => workspace,
        Err(error) => {
            let failure = format!("{}: {}", error.code, error.message);
            settle_running_job_failure(runtime, store, &job.id, &failure, now_unix_ms)?;
            return Err(failure);
        }
    };
    let request = match crate::deputy_task_request_with_context(job, true, &workspace, context) {
        Ok(request) => request,
        Err(error) => {
            let failure = format!("{}: {}", error.code, error.message);
            settle_running_job_failure(runtime, store, &job.id, &failure, now_unix_ms)?;
            return Err(failure);
        }
    };
    let process = match spawn_detached_worker(
        host.worker_executable(),
        completion_dir,
        &request,
        host.context_vault_root(),
    ) {
        Ok(process) => process,
        Err(error) => {
            let failure = format!("deputy_spawn_failed: {error}");
            settle_running_job_failure(runtime, store, &job.id, &failure, now_unix_ms)?;
            return Err(failure);
        }
    };
    let pid = process.process_id();
    let attached = match runtime.lock() {
        Ok(mut runtime) => persist_deputy_transition(
            &mut runtime,
            |deputies| deputies.attach_worker(&job.id, pid, now_unix_ms),
            |persisted| store.save(persisted),
        ),
        Err(_) => {
            let persistence = "runtime lock unavailable while persisting worker pid";
            let termination = process.terminate().err().map(|error| error.to_string());
            return Err(match termination {
                Some(termination) => format!(
                    "deputy_worker_pid_unpersisted: {persistence}; worker termination could not be verified: {termination}"
                ),
                None => format!("deputy_worker_pid_unpersisted: {persistence}"),
            });
        }
    };
    match attached {
        Ok(()) => Ok(pid),
        Err(error) => {
            let persistence = transition_error(error);
            let termination = process.terminate().err().map(|error| error.to_string());
            let failure = match termination {
                Some(termination) => format!(
                    "deputy_worker_pid_unpersisted: {persistence}; worker termination could not be verified: {termination}"
                ),
                None => format!("deputy_worker_pid_unpersisted: {persistence}"),
            };
            let _ = settle_running_job_failure(runtime, store, &job.id, &failure, now_unix_ms);
            Err(failure)
        }
    }
}

fn spawn_detached_worker(
    executable: PathBuf,
    completion_dir: &Path,
    request: &AgentTaskRequest,
    vault_root: Option<PathBuf>,
) -> Result<DetachedAgentProcess, String> {
    let agent = request.agent.clone();
    let mut config = HermesRuntimeConfig::new(agent.clone(), executable)
        .with_durable_result_directory(completion_dir)
        .with_agent_toolsets(agent, eevee_runtime::deputy::DEPUTY_TOOLSETS);
    // Her vault, for the reason the repair path already grants it.
    //
    // f5cd69a called `with_context_read_roots` on
    // `independent_repair_agent_runtime` and nowhere else, but this is the
    // spawn every standing-goals deputy comes through. So a deputy woken
    // specifically to work `goals.md` started with no vault in its allowed
    // roots and was denied at both layers — the typed read roots and the
    // sandbox profile, which are both built from these roots downstream. Four
    // consecutive passes rediscovered the same denial instead of doing the
    // work, which is the exact repetition f5cd69a set out to stop.
    //
    // A missing OR invalid vault stays non-fatal: granting is skipped rather
    // than failing the spawn, because a machine with no vault — or a vault
    // sitting behind a symlink component that validate_explicit_read_roots
    // refuses (iCloud/Mobile Documents sync does this) — should still run
    // deputies. A deputy that can't see the vault is the known, pre-existing
    // failure mode this comment describes above; a deputy that can't spawn
    // at all would be strictly worse, so a grant failure is swallowed and the
    // spawn proceeds without the extra read root.
    //
    // The root itself now arrives from the host instead of being discovered
    // here. Production passes `eevee_runtime::vault::folder()` through
    // unchanged, so its behavior is identical; the change exists because this
    // spawn used to reach for the owner's real vault even when a unit test was
    // the caller, and every test fixture worker started life holding a read
    // grant on his live notes.
    if let Some(vault) = vault_root.filter(|vault| vault.is_dir())
        && let Ok(granted) = config.clone().with_context_read_roots([vault])
    {
        config = granted;
    }
    config.max_timeout = Duration::from_secs(eevee_runtime::deputy::DEPUTY_MAX_SECONDS);
    config.max_delegation_depth = eevee_runtime::deputy::DEPUTY_MAX_SUBAGENT_DEPTH;
    HermesAgentRuntime::new(config)
        .spawn_detached(request)
        .map_err(|error| error.to_string())
}

fn settle_running_job_failure(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    store: &SqliteRuntimeStore,
    job_id: &str,
    error: &str,
    now_unix_ms: u64,
) -> Result<(), String> {
    let mut runtime = runtime
        .lock()
        .map_err(|_| "runtime lock unavailable while settling worker failure".to_string())?;
    persist_deputy_transition(
        &mut runtime,
        |deputies| deputies.finish(job_id, None, Some(error.to_string()), now_unix_ms),
        |persisted| store.save(persisted),
    )
    .map_err(transition_error)
}

fn transition_error<E>(error: DeputyTransitionError<E>) -> String
where
    E: std::fmt::Debug,
{
    match error {
        DeputyTransitionError::Rejected(error) => format!("deputy transition rejected: {error:?}"),
        DeputyTransitionError::Persistence(error) => error,
    }
}

fn select_due_standing_project_route_from_runtime(
    runtime: &Arc<Mutex<EeveeRuntime>>,
    routes: &[StandingProjectRoute],
    now_unix_ms: i64,
) -> Result<Option<StandingProjectRoute>, String> {
    let runtime = runtime
        .lock()
        .map_err(|_| "runtime lock unavailable while selecting a standing route".to_string())?;
    Ok(select_due_standing_project_route(
        routes,
        runtime.deputies().all(),
        &runtime.initiative().entries,
        now_unix_ms,
    )
    .cloned())
}

fn standing_project_last_attempt(
    route_id: &str,
    deputies: &[Deputy],
    initiatives: &[eevee_runtime::initiative::Initiative],
) -> Option<i64> {
    let deputy_starts = deputies
        .iter()
        .filter(|job| {
            eevee_runtime::initiative::is_standing_project_route(&job.objective, route_id)
        })
        .map(|job| job.started_at_unix_ms.try_into().unwrap_or(i64::MAX));
    let initiative_starts = initiatives
        .iter()
        .filter(|entry| {
            eevee_runtime::initiative::is_standing_project_route(&entry.objective, route_id)
        })
        .map(|entry| entry.started_at_unix_ms);
    deputy_starts.chain(initiative_starts).max()
}

fn standing_project_has_unresolved_handoff(route_id: &str, deputies: &[Deputy]) -> bool {
    deputies
        .iter()
        .filter(|job| {
            eevee_runtime::initiative::is_standing_project_route(&job.objective, route_id)
        })
        .max_by_key(|job| job.started_at_unix_ms)
        .is_some_and(Deputy::requires_isolated_worktree_reconciliation)
}

pub(crate) fn select_due_standing_project_route<'a>(
    routes: &'a [StandingProjectRoute],
    deputies: &[Deputy],
    initiatives: &[eevee_runtime::initiative::Initiative],
    now_unix_ms: i64,
) -> Option<&'a StandingProjectRoute> {
    let running = deputies.iter().filter(|job| job.is_running()).count();
    let free = eevee_runtime::deputy::MAX_CONCURRENT_DEPUTIES.saturating_sub(running);
    if free <= eevee_runtime::initiative::SLOTS_RESERVED_FOR_HIM.saturating_sub(1) {
        return None;
    }
    let routed_running = deputies
        .iter()
        .filter(|job| job.is_running())
        .filter(|job| {
            job.objective
                .contains(eevee_runtime::initiative::STANDING_PROJECT_MARKER_PREFIX)
                && eevee_runtime::initiative::is_standing_objective(&job.objective)
        })
        .count();
    if routed_running >= MAX_RUNNING_STANDING_PROJECT_ROUTES {
        return None;
    }
    routes
        .iter()
        .filter(|route| !standing_project_has_unresolved_handoff(&route.id, deputies))
        .filter(|route| {
            standing_project_last_attempt(&route.id, deputies, initiatives).is_none_or(|last| {
                now_unix_ms.saturating_sub(last)
                    >= i64::from(route.interval_minutes).saturating_mul(60_000)
            })
        })
        .min_by_key(|route| {
            standing_project_last_attempt(&route.id, deputies, initiatives).unwrap_or(i64::MIN)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{AgentId, AgentTaskStatus};
    use eevee_runtime::roster::SpecialistAssignmentSource;
    use std::cell::RefCell;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TestHost {
        routes: Vec<StandingProjectRoute>,
        route_error: Option<StandingProjectsError>,
        vault: PathBuf,
        repository: PathBuf,
        roster: Vec<Persona>,
        executable: PathBuf,
    }

    impl HeadlessHost for TestHost {
        fn load_routes(&self) -> Result<Vec<StandingProjectRoute>, StandingProjectsError> {
            match &self.route_error {
                Some(error) => Err(error.clone()),
                None => Ok(self.routes.clone()),
            }
        }

        fn load_context(
            &self,
            route: &StandingProjectRoute,
        ) -> Result<StandingProjectContext, StandingProjectsError> {
            eevee_runtime::vault::load_standing_project_context_from(&self.vault, route)
        }

        fn load_roster(&self) -> Result<Vec<Persona>, String> {
            Ok(self.roster.clone())
        }

        fn resolve_workspace(
            &self,
            workspace: &DeputyWorkspace,
        ) -> Result<PathBuf, DeputyWorkspaceError> {
            match workspace {
                DeputyWorkspace::Repository { name }
                    if self.repository.file_name().and_then(|name| name.to_str())
                        == Some(name.as_str()) =>
                {
                    self.repository.canonicalize().map_err(|error| {
                        DeputyWorkspaceError::new("agent_workspace_unavailable", error.to_string())
                    })
                }
                _ => Err(DeputyWorkspaceError::new(
                    "agent_workspace_not_found",
                    "test repository did not match the exact semantic selector",
                )),
            }
        }

        fn worker_executable(&self) -> PathBuf {
            self.executable.clone()
        }

        fn context_vault_root(&self) -> Option<PathBuf> {
            Some(self.vault.clone())
        }
    }

    /// The shell fragment every fake worker uses to wait for its release file.
    /// The wait is bounded — three thousand 0.02s sleeps, about a minute — so
    /// that even if every other guard fails, no fixture shim can be immortal.
    /// The distinct exit code separates a deadman expiry from a normal exit in
    /// any postmortem `ps` or completion record.
    const BOUNDED_RELEASE_WAIT: &str = "deadman=0\nwhile [ ! -f .headless-release ]; do\n  if [ \"$deadman\" -ge 3000 ]; then exit 86; fi\n  deadman=$((deadman+1))\n  sleep 0.02\ndone";

    struct Fixture {
        _root: tempfile::TempDir,
        data_dir: PathBuf,
        database_path: PathBuf,
        repository: PathBuf,
        vault: PathBuf,
        executable: PathBuf,
        route: StandingProjectRoute,
        roster: Vec<Persona>,
        guarded_worker_groups: RefCell<Vec<u32>>,
    }

    // On 2026-08-07 this module leaked fourteen immortal fixture shims onto the
    // owner's machine, spawned between 12:06 and 14:50 and killed by hand at
    // 15:15, each burning ~50 wakes a second under PID 1. The shims go through
    // the PRODUCTION detach path — own process group, no kill_on_drop, and
    // DetachedAgentProcess::drop deliberately never terminates — so when an
    // assert panicked between spawn and release, nothing owned the process: the
    // TempDir unwound, the release file became impossible inside a deleted
    // directory, and the shim spun on its poll forever. Tests therefore
    // register every spawned pid on the fixture, and this Drop shoots the exact
    // process group the same way the success path and
    // DetachedAgentProcess::terminate do. Best-effort by necessity: Drop runs
    // during unwind, so it must never panic itself.
    impl Drop for Fixture {
        fn drop(&mut self) {
            for pid in self.guarded_worker_groups.borrow().iter() {
                let Ok(group) = i32::try_from(*pid) else {
                    continue;
                };
                // SAFETY: the worker was made leader of a fresh process group
                // before spawn, so the negative pid targets only that group.
                unsafe {
                    libc::kill(-group, libc::SIGKILL);
                }
                for _ in 0..100 {
                    let mut status = 0;
                    // SAFETY: the worker is a direct child of the test process
                    // and WNOHANG never blocks; reaping here keeps the killed
                    // child from lingering as a zombie for the binary's life.
                    let waited = unsafe { libc::waitpid(group, &mut status, libc::WNOHANG) };
                    if waited != 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }

    impl Fixture {
        fn new(name: &str, worker_body: &str) -> Self {
            let root = tempfile::Builder::new()
                .prefix(&format!("eevee-headless-{name}-"))
                .tempdir()
                .unwrap();
            let data_dir = root.path().join("app-data");
            fs::create_dir_all(&data_dir).unwrap();
            let database_path = data_dir.join("runtime.sqlite3");
            let repository = root.path().join("Meridian");
            fs::create_dir_all(repository.join(".git")).unwrap();
            let vault = root.path().join("vault");
            fs::create_dir_all(vault.join("projects")).unwrap();
            fs::write(
                vault.join("goals.md"),
                "GOALS-CONTEXT-SENTINEL: ship the compliant app",
            )
            .unwrap();
            fs::write(
                vault.join("projects/meridian.md"),
                "PROJECT-CONTEXT-SENTINEL: preserve the verified handoff",
            )
            .unwrap();
            let executable = root.path().join("fake-eevee-claude-agent");
            fs::write(&executable, format!("#!/bin/sh\nset -eu\n{worker_body}\n")).unwrap();
            let mut permissions = fs::metadata(&executable).unwrap().permissions();
            permissions.set_mode(0o700);
            fs::set_permissions(&executable, permissions).unwrap();
            Self {
                _root: root,
                data_dir,
                database_path,
                repository,
                vault,
                executable,
                route: StandingProjectRoute {
                    id: "meridian-shopify-readiness".into(),
                    repository: "Meridian".into(),
                    specialist_id: "agents-orchestrator".into(),
                    objective: "Advance the highest-value unblocked Shopify readiness item.".into(),
                    interval_minutes: 180,
                },
                roster: vec![Persona {
                    id: "agents-orchestrator".into(),
                    name: "Agent Orchestrator".into(),
                    department: "Engineering".into(),
                    description: "Coordinates exact specialist engineering work.".into(),
                }],
                guarded_worker_groups: RefCell::new(Vec::new()),
            }
        }

        /// A spawning test calls this the moment a worker pid is known, before
        /// any assert that could panic, so the fixture's Drop can terminate
        /// the whole group on the unwind path. The shim's own deadman covers
        /// the residual window between spawn and this registration.
        fn guard_worker(&self, pid: u32) {
            self.guarded_worker_groups.borrow_mut().push(pid);
        }

        fn host(&self) -> TestHost {
            TestHost {
                routes: vec![self.route.clone()],
                route_error: None,
                vault: self.vault.clone(),
                repository: self.repository.clone(),
                roster: self.roster.clone(),
                executable: self.executable.clone(),
            }
        }

        fn runtime_and_store(&self) -> (Arc<Mutex<EeveeRuntime>>, SqliteRuntimeStore) {
            let runtime = Arc::new(Mutex::new(EeveeRuntime::start()));
            let store = SqliteRuntimeStore::new(&self.database_path);
            store
                .save(&runtime.lock().unwrap().persisted_state())
                .unwrap();
            (runtime, store)
        }
    }

    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis()
            .try_into()
            .unwrap()
    }

    /// Blocks until `path` appears, so existence is the readiness signal a
    /// caller then reads content from. A fake worker must therefore publish the
    /// path atomically — write a sibling `.partial` and `mv` it into place, the
    /// same discipline `deputy_completion::stage` uses. A plain `>` redirect
    /// creates the file empty before the payload lands, and under a loaded
    /// parallel run this observes that empty window instead of the content.
    fn wait_for(path: &Path) {
        for _ in 0..200 {
            if path.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for {}", path.display());
    }

    fn completion_filename(task_id: &str) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut encoded = String::new();
        for byte in task_id.bytes() {
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0f) as usize] as char);
        }
        format!("completion-{encoded}.json")
    }

    #[test]
    fn verified_standing_routes_and_context_round_trip_through_private_cache() {
        let fixture = Fixture::new("route-cache", "exit 0");
        let cache = fixture.data_dir.join(STANDING_PROJECT_CACHE_FOLDER);
        refresh_standing_project_cache(&cache, std::slice::from_ref(&fixture.route), |route| {
            eevee_runtime::vault::load_standing_project_context_from(&fixture.vault, route)
        })
        .unwrap();
        let context = eevee_runtime::vault::load_standing_project_context_from(
            &fixture.vault,
            &fixture.route,
        )
        .unwrap();

        assert_eq!(
            load_cached_routes(&cache).unwrap(),
            vec![fixture.route.clone()]
        );
        assert_eq!(
            load_cached_context(&cache, &fixture.route).unwrap(),
            context
        );
        assert_eq!(
            fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(cache.join(STANDING_PROJECT_ROUTES_CACHE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert!(cache.join(context_cache_filename(&fixture.route)).is_file());
    }

    #[test]
    fn standing_route_cache_rejects_public_or_tampered_material() {
        let fixture = Fixture::new("route-cache-unsafe", "exit 0");
        let cache = fixture.data_dir.join(STANDING_PROJECT_CACHE_FOLDER);
        write_cached_routes(&cache, std::slice::from_ref(&fixture.route)).unwrap();
        let routes_path = cache.join(STANDING_PROJECT_ROUTES_CACHE);
        fs::set_permissions(&routes_path, fs::Permissions::from_mode(0o644)).unwrap();

        let error = load_cached_routes(&cache).unwrap_err();
        assert_eq!(error.code, "standing_project_cache_unavailable");
        assert!(
            error
                .message
                .contains("permissions or link count are unsafe")
        );

        fs::set_permissions(&routes_path, fs::Permissions::from_mode(0o600)).unwrap();
        let context = StandingProjectContext {
            notes: vec![eevee_runtime::vault::VaultNote {
                filename: "projects/other.md".into(),
                heading: "Current project handoff".into(),
                body: "unrelated".into(),
                truncated: false,
            }],
        };
        let context_error = write_cached_context(&cache, &fixture.route, &context).unwrap_err();
        assert!(context_error.message.contains("unrelated note"));
    }

    fn restart_runtime(store: &SqliteRuntimeStore, data_dir: &Path) -> Arc<Mutex<EeveeRuntime>> {
        let restored = store.load().unwrap();
        let evidence = classify_restart_evidence(
            restored.as_ref().unwrap(),
            &deputy_completion::completion_directory(data_dir),
            now(),
        );
        Arc::new(Mutex::new(
            EeveeRuntime::start_with_persisted_state_preserving_deputies(
                restored,
                evidence.protected_job_ids,
                HashSet::new(),
            ),
        ))
    }

    fn wait_for_worker_gone(worker: eevee_runtime::deputy::Worker) {
        for _ in 0..200 {
            #[cfg(unix)]
            {
                let mut status = 0;
                // SAFETY: the detached test worker is a direct child of this
                // test process, and WNOHANG never blocks the test runner.
                let waited =
                    unsafe { libc::waitpid(worker.pid as libc::pid_t, &mut status, libc::WNOHANG) };
                if waited == worker.pid as libc::pid_t {
                    return;
                }
            }
            if deputy_completion::inspect_worker_group(worker, now())
                == deputy_completion::WorkerGroupInspection::Gone
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!(
            "timed out waiting for detached worker {} to exit",
            worker.pid
        );
    }

    /// The leak sweep every spawning test runs at its terminal point: reaps
    /// the direct child, then requires the worker's entire process group to be
    /// gone within the bound. A future regression in worker lifetime fails the
    /// test red here — ten seconds, well inside the shims' one-minute deadman
    /// — and the fixture guard then terminates the group on the unwind path,
    /// so the regression can never strand an orphan.
    fn wait_for_worker_group_gone(pid: u32) {
        let group = i32::try_from(pid).unwrap();
        for _ in 0..500 {
            let mut status = 0;
            // SAFETY: the detached worker is a direct child of this test
            // process and WNOHANG never blocks; signal 0 probes the group
            // without delivering anything.
            let gone = unsafe {
                libc::waitpid(group, &mut status, libc::WNOHANG);
                libc::kill(-group, 0) == -1
                    && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
            };
            if gone {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!(
            "detached worker group {pid} outlived its terminal point; the fixture guard will terminate it"
        );
    }

    #[test]
    fn one_shot_dispatch_persists_pid_deduplicates_and_settles_the_sidecar() {
        let task_id = "agent-task-job-1";
        let sidecar = completion_filename(task_id);
        let worker = format!(
            r#"
prompt=''
while [ "$#" -gt 0 ]; do
  if [ "$1" = '--oneshot' ]; then prompt="$2"; break; fi
  shift
done
printf '%s\n' "$EEVEE_AGENT_ID" > .headless-agent
printf '%s\n' "$EEVEE_TASK_ID" > .headless-task
printf '%s\n' "$PWD" > .headless-workspace
printf '%s\n' "$prompt" > .headless-prompt.partial
mv .headless-prompt.partial .headless-prompt
{BOUNDED_RELEASE_WAIT}
printf '%s\n' '{{"schema_version":2,"task_id":"{task_id}","finished_at_unix_ms":1,"status":"completed","summary":"done","output":"detached result","artifacts":[],"error":null}}' > "$EEVEE_COMPLETION_DIR/.completion-staging.tmp"
mv "$EEVEE_COMPLETION_DIR/.completion-staging.tmp" "$EEVEE_COMPLETION_DIR/{sidecar}"
"#
        );
        let fixture = Fixture::new("route", &worker);
        let host = fixture.host();
        let (mut runtime, store) = fixture.runtime_and_store();
        let timestamp = now();

        let first = run_with_host(&runtime, &store, &fixture.data_dir, timestamp, &host).unwrap();
        // The pid is guarded before the first assert can panic, so every
        // failure below unwinds into the fixture's group-kill instead of
        // stranding the shim.
        let pid = first
            .standing_route_worker_pid
            .expect("the detached PID is persisted before return");
        fixture.guard_worker(pid);
        assert_eq!(first.standing_route_job_id.as_deref(), Some("job-1"));
        {
            let runtime = runtime.lock().unwrap();
            let job = runtime.deputies().get("job-1").unwrap();
            assert_eq!(job.worker.map(|worker| worker.pid), Some(pid));
            assert_eq!(
                job.workspace,
                DeputyWorkspace::Repository {
                    name: "Meridian".into()
                }
            );
            let specialist = job.specialist.as_ref().unwrap();
            assert_eq!(specialist.agent, AgentId("agents-orchestrator".into()));
            assert_eq!(
                specialist.source,
                SpecialistAssignmentSource::HostConfigured
            );
            assert!(job.objective.chars().count() <= eevee_runtime::deputy::MAX_OBJECTIVE_CHARS);
            assert!(!job.objective.contains("GOALS-CONTEXT-SENTINEL"));
            assert!(!job.objective.contains("PROJECT-CONTEXT-SENTINEL"));
        }
        let persisted = store.load().unwrap().unwrap();
        assert_eq!(
            persisted
                .deputies
                .get("job-1")
                .and_then(|job| job.worker)
                .map(|worker| worker.pid),
            Some(pid)
        );

        wait_for(&fixture.repository.join(".headless-prompt"));
        assert_eq!(
            fs::read_to_string(fixture.repository.join(".headless-agent"))
                .unwrap()
                .trim(),
            "eevee-deep-capability"
        );
        assert_eq!(
            fs::read_to_string(fixture.repository.join(".headless-task"))
                .unwrap()
                .trim(),
            task_id
        );
        assert_eq!(
            fs::read_to_string(fixture.repository.join(".headless-workspace"))
                .unwrap()
                .trim(),
            fixture
                .repository
                .canonicalize()
                .unwrap()
                .display()
                .to_string()
        );
        let prompt = fs::read_to_string(fixture.repository.join(".headless-prompt")).unwrap();
        assert!(prompt.contains("GOALS-CONTEXT-SENTINEL"));
        assert!(prompt.contains("PROJECT-CONTEXT-SENTINEL"));
        assert!(prompt.contains("Advance the highest-value unblocked Shopify readiness item"));

        runtime = restart_runtime(&store, &fixture.data_dir);
        let second =
            run_with_host(&runtime, &store, &fixture.data_dir, timestamp + 1, &host).unwrap();
        assert_eq!(second.standing_route_job_id, None);
        assert_eq!(runtime.lock().unwrap().deputies().all().len(), 1);

        fs::write(fixture.repository.join(".headless-release"), b"go").unwrap();
        let completion = deputy_completion::completion_directory(&fixture.data_dir).join(sidecar);
        wait_for(&completion);
        runtime = restart_runtime(&store, &fixture.data_dir);
        let third =
            run_with_host(&runtime, &store, &fixture.data_dir, timestamp + 2, &host).unwrap();
        assert_eq!(third.completions_settled, 1);
        assert!(!completion.exists());
        let runtime = runtime.lock().unwrap();
        assert_eq!(runtime.deputies().all().len(), 1);
        let finished = runtime.deputies().get("job-1").unwrap();
        assert_eq!(finished.state, eevee_runtime::deputy::DeputyState::Finished);
        assert_eq!(
            finished.outcome.as_deref(),
            Some("detached result\n\n(done)")
        );
        wait_for_worker_group_gone(pid);
    }

    #[test]
    fn unreadable_route_context_is_a_durable_named_attempt_not_a_silent_dispatch() {
        let fixture = Fixture::new("context-held", "exit 99");
        fs::remove_file(fixture.vault.join("projects/meridian.md")).unwrap();
        let outside = fixture.vault.join("outside.md");
        fs::write(&outside, "must not be followed").unwrap();
        symlink(&outside, fixture.vault.join("projects/meridian.md")).unwrap();
        let host = fixture.host();
        let (runtime, store) = fixture.runtime_and_store();
        let timestamp = now();

        let report = run_with_host(&runtime, &store, &fixture.data_dir, timestamp, &host).unwrap();
        assert_eq!(report.standing_route_job_id.as_deref(), Some("job-1"));
        assert_eq!(report.standing_route_worker_pid, None);
        let runtime_guard = runtime.lock().unwrap();
        let failed = runtime_guard.deputies().get("job-1").unwrap();
        assert_eq!(failed.state, eevee_runtime::deputy::DeputyState::Failed);
        assert!(
            failed
                .error
                .as_deref()
                .is_some_and(|error| error.starts_with("standing_project_context_unsafe:"))
        );
        drop(runtime_guard);

        let repeated =
            run_with_host(&runtime, &store, &fixture.data_dir, timestamp + 1, &host).unwrap();
        assert_eq!(repeated.standing_route_job_id, None);
        assert_eq!(runtime.lock().unwrap().deputies().all().len(), 1);
    }

    #[test]
    fn standing_retry_fails_closed_when_the_route_table_cannot_be_loaded() {
        let fixture = Fixture::new(
            "route-table-held",
            "printf invoked > .route-table-worker-invoked",
        );
        let mut host = fixture.host();
        host.route_error = Some(StandingProjectsError {
            code: "standing_projects_unreadable",
            message: "injected route table read failure".into(),
        });
        let (runtime, store) = fixture.runtime_and_store();
        let timestamp = now();
        {
            let mut runtime = runtime.lock().unwrap();
            let specialist = SpecialistAssignment::from_configured_id(
                "agents-orchestrator",
                "test standing retry",
                &fixture.roster,
            )
            .unwrap();
            let objective = eevee_runtime::initiative::standing_project_objective(
                &fixture.route.id,
                &fixture.route.repository,
                &fixture.route.objective,
            );
            let failed = runtime
                .deputies_mut()
                .start_unprompted_routed_in_workspace(
                    &objective,
                    timestamp - 2,
                    DeputyWorkspace::Repository {
                        name: "Meridian".into(),
                    },
                    specialist,
                )
                .unwrap();
            runtime
                .deputies_mut()
                .finish(
                    &failed.id,
                    None,
                    Some("the build command failed on a reproducible assertion".into()),
                    timestamp - 1,
                )
                .unwrap();
            runtime.deputies_mut().mark_reported(&failed.id).unwrap();
            store.save(&runtime.persisted_state()).unwrap();
        }

        let report = run_with_host(&runtime, &store, &fixture.data_dir, timestamp, &host).unwrap();

        assert_eq!(report.retries_dispatched, 0);
        assert!(report.held_failures.iter().any(|failure| {
            failure.contains("standing_project_route_unavailable: standing_projects_unreadable")
        }));
        let runtime = runtime.lock().unwrap();
        let retry = runtime.deputies().get("job-2").unwrap();
        assert_eq!(retry.state, eevee_runtime::deputy::DeputyState::Failed);
        assert!(retry.worker.is_none());
        assert!(retry.error.as_deref().is_some_and(|error| {
            error.contains("standing_project_route_unavailable: standing_projects_unreadable")
        }));
        assert!(
            !fixture
                .repository
                .join(".route-table-worker-invoked")
                .exists()
        );
    }

    #[test]
    fn typed_worktree_handoff_is_left_untouched_for_the_gui_reconciler() {
        let fixture = Fixture::new("typed-handoff", "printf invoked > .typed-worker-invoked");
        let mut host = fixture.host();
        host.routes.clear();
        let (runtime, store) = fixture.runtime_and_store();
        let timestamp = now();
        {
            let mut runtime = runtime.lock().unwrap();
            runtime
                .deputies_mut()
                .start_unprompted_in_workspace(
                    "preserve this typed candidate for GUI reconciliation",
                    timestamp - 1,
                    DeputyWorkspace::Repository {
                        name: "Meridian".into(),
                    },
                )
                .unwrap();
            store.save(&runtime.persisted_state()).unwrap();
        }
        let completion_dir = deputy_completion::completion_directory(&fixture.data_dir);
        let envelope = deputy_completion::CompletionEnvelope {
            schema_version: 2,
            task_id: "agent-task-job-1".into(),
            finished_at_unix_ms: timestamp,
            status: AgentTaskStatus::Blocked,
            summary: Some("candidate awaits host reconciliation".into()),
            output: None,
            artifacts: Vec::new(),
            error: Some("isolated candidate awaits reconciliation".into()),
            worktree_handoff: Some(deputy_completion::WorktreeHandoff {
                attempt: 1,
                nonce: "0123456789abcdef0123456789abcdef".into(),
                original_status: deputy_completion::OriginalWorkerStatus::Completed,
                engine_exit_code: 0,
            }),
        };
        let sidecar = deputy_completion::stage(&completion_dir, &envelope).unwrap();

        let report =
            run_with_host(&runtime, &store, &fixture.data_dir, timestamp + 1, &host).unwrap();

        assert_eq!(report.completions_settled, 0);
        assert_eq!(report.completions_deferred, 1);
        assert_eq!(report.worktree_handoffs_deferred, 1);
        assert!(sidecar.exists());
        assert_eq!(
            runtime
                .lock()
                .unwrap()
                .deputies()
                .get("job-1")
                .unwrap()
                .state,
            eevee_runtime::deputy::DeputyState::Running
        );
        assert!(!fixture.repository.join(".typed-worker-invoked").exists());
    }

    #[test]
    fn one_failed_goal_is_retried_exactly_once() {
        let fixture = Fixture::new(
            "retry",
            &format!(
                "printf '%s' \"$EEVEE_TASK_ID\" > .retry-task.partial\nmv .retry-task.partial .retry-task\n{BOUNDED_RELEASE_WAIT}"
            ),
        );
        let mut host = fixture.host();
        host.routes.clear();
        let (runtime, store) = fixture.runtime_and_store();
        let timestamp = now();
        {
            let mut runtime = runtime.lock().unwrap();
            let specialist = SpecialistAssignment::from_configured_id(
                "agents-orchestrator",
                "test retry",
                &fixture.roster,
            )
            .unwrap();
            let failed = runtime
                .deputies_mut()
                .start_unprompted_routed_in_workspace(
                    "repair the reproducible build failure",
                    timestamp - 2,
                    DeputyWorkspace::Repository {
                        name: "Meridian".into(),
                    },
                    specialist,
                )
                .unwrap();
            runtime
                .deputies_mut()
                .finish(
                    &failed.id,
                    None,
                    Some("the build command failed on a reproducible assertion".into()),
                    timestamp - 1,
                )
                .unwrap();
            runtime.deputies_mut().mark_reported(&failed.id).unwrap();
            store.save(&runtime.persisted_state()).unwrap();
        }

        let report = run_with_host(&runtime, &store, &fixture.data_dir, timestamp, &host).unwrap();
        // The pid is guarded before the first assert can panic, so every
        // failure below unwinds into the fixture's group-kill instead of
        // stranding the shim.
        if let Some(worker) = runtime
            .lock()
            .unwrap()
            .deputies()
            .get("job-2")
            .and_then(|retry| retry.worker)
        {
            fixture.guard_worker(worker.pid);
        }
        assert_eq!(report.workers_reaped, 0);
        assert_eq!(report.retries_dispatched, 1);
        let runtime_guard = runtime.lock().unwrap();
        let retry = runtime_guard.deputies().get("job-2").unwrap();
        let retry_pid = retry.worker.unwrap().pid;
        assert_eq!(retry.retry_of.as_deref(), Some("job-1"));
        assert_eq!(
            retry.workspace,
            DeputyWorkspace::Repository {
                name: "Meridian".into()
            }
        );
        assert_eq!(
            retry.specialist.as_ref().unwrap().agent,
            AgentId("agents-orchestrator".into())
        );
        drop(runtime_guard);
        wait_for(&fixture.repository.join(".retry-task"));
        assert_eq!(
            fs::read_to_string(fixture.repository.join(".retry-task")).unwrap(),
            "agent-task-job-2"
        );

        let next =
            run_with_host(&runtime, &store, &fixture.data_dir, timestamp + 1, &host).unwrap();
        assert_eq!(next.retries_dispatched, 0);
        assert_eq!(runtime.lock().unwrap().deputies().all().len(), 2);
        fs::write(fixture.repository.join(".headless-release"), b"go").unwrap();
        // The fake publishes no result sidecar by design; after the release it
        // simply exits, and the sweep proves the whole group followed it out.
        wait_for_worker_group_gone(retry_pid);
    }

    #[test]
    fn verifiably_gone_worker_is_retasked_once_across_real_runtime_boundaries() {
        let fixture = Fixture::new(
            "restart-retry",
            &format!(
                "printf '%s' \"$EEVEE_TASK_ID\" > .restart-task.partial\nmv .restart-task.partial .restart-task\n{BOUNDED_RELEASE_WAIT}"
            ),
        );
        let mut host = fixture.host();
        host.routes.clear();
        let (runtime, store) = fixture.runtime_and_store();
        let timestamp = now();
        {
            let mut runtime = runtime.lock().unwrap();
            let specialist = SpecialistAssignment::from_configured_id(
                "agents-orchestrator",
                "test process-boundary restart",
                &fixture.roster,
            )
            .unwrap();
            let dead = runtime
                .deputies_mut()
                .start_unprompted_routed_in_workspace(
                    "continue the exact durable task after a verified worker death",
                    timestamp - eevee_runtime::deputy::COMPLETION_GRACE_MS - 10,
                    DeputyWorkspace::Repository {
                        name: "Meridian".into(),
                    },
                    specialist,
                )
                .unwrap();
            runtime
                .deputies_mut()
                .attach_worker(
                    &dead.id,
                    999_999,
                    timestamp - eevee_runtime::deputy::COMPLETION_GRACE_MS - 10,
                )
                .unwrap();
            store.save(&runtime.persisted_state()).unwrap();
        }
        drop(runtime);

        let loaded = store.load().unwrap().unwrap();
        let completion_dir = deputy_completion::completion_directory(&fixture.data_dir);
        let evidence = classify_restart_evidence(&loaded, &completion_dir, timestamp);
        assert!(evidence.verified_gone_job_ids.contains("job-1"));
        assert!(evidence.protected_job_ids.contains("job-1"));
        let restarted = Arc::new(Mutex::new(
            EeveeRuntime::start_with_persisted_state_preserving_deputies(
                Some(loaded),
                evidence.protected_job_ids.clone(),
                HashSet::new(),
            ),
        ));

        let first = run_with_host_and_evidence(
            &restarted,
            &store,
            &fixture.data_dir,
            timestamp,
            &host,
            evidence,
        )
        .unwrap();
        // The pid is guarded before the first assert can panic, so every
        // failure below unwinds into the fixture's group-kill instead of
        // stranding the shim.
        if let Some(worker) = restarted
            .lock()
            .unwrap()
            .deputies()
            .get("job-2")
            .and_then(|retry| retry.worker)
        {
            fixture.guard_worker(worker.pid);
        }
        assert_eq!(first.workers_reaped, 1);
        assert_eq!(first.retries_dispatched, 1);
        wait_for(&fixture.repository.join(".restart-task"));
        let retry_worker = {
            let runtime = restarted.lock().unwrap();
            assert_eq!(
                runtime.deputies().get("job-1").unwrap().state,
                eevee_runtime::deputy::DeputyState::Failed
            );
            let retry = runtime.deputies().get("job-2").unwrap();
            assert_eq!(retry.retry_of.as_deref(), Some("job-1"));
            assert_eq!(
                retry.specialist.as_ref().unwrap().agent,
                AgentId("agents-orchestrator".into())
            );
            retry.worker.unwrap()
        };
        drop(restarted);

        let loaded = store.load().unwrap().unwrap();
        let evidence = classify_restart_evidence(&loaded, &completion_dir, timestamp + 1);
        assert!(!evidence.verified_gone_job_ids.contains("job-2"));
        assert!(evidence.protected_job_ids.contains("job-2"));
        let restarted = Arc::new(Mutex::new(
            EeveeRuntime::start_with_persisted_state_preserving_deputies(
                Some(loaded),
                evidence.protected_job_ids.clone(),
                HashSet::new(),
            ),
        ));
        let second = run_with_host_and_evidence(
            &restarted,
            &store,
            &fixture.data_dir,
            timestamp + 1,
            &host,
            evidence,
        )
        .unwrap();
        assert_eq!(second.workers_reaped, 0);
        assert_eq!(second.retries_dispatched, 0);
        assert_eq!(restarted.lock().unwrap().deputies().all().len(), 2);

        fs::write(fixture.repository.join(".headless-release"), b"go").unwrap();
        wait_for_worker_gone(retry_worker);
        wait_for_worker_group_gone(retry_worker.pid);
    }

    #[test]
    fn unverified_persisted_worker_identity_is_held_without_a_duplicate() {
        let fixture = Fixture::new(
            "unverified-worker",
            "printf invoked > .unverified-worker-invoked",
        );
        let mut host = fixture.host();
        host.routes.clear();
        let (runtime, store) = fixture.runtime_and_store();
        let timestamp = now();
        {
            let mut runtime = runtime.lock().unwrap();
            let specialist = SpecialistAssignment::from_configured_id(
                "agents-orchestrator",
                "test ambiguous process identity",
                &fixture.roster,
            )
            .unwrap();
            let job = runtime
                .deputies_mut()
                .start_unprompted_routed_in_workspace(
                    "never duplicate work behind an ambiguous process identity",
                    timestamp - eevee_runtime::deputy::COMPLETION_GRACE_MS - 10,
                    DeputyWorkspace::Repository {
                        name: "Meridian".into(),
                    },
                    specialist,
                )
                .unwrap();
            runtime
                .deputies_mut()
                .attach_worker(
                    &job.id,
                    std::process::id(),
                    timestamp - eevee_runtime::deputy::COMPLETION_GRACE_MS - 10,
                )
                .unwrap();
            store.save(&runtime.persisted_state()).unwrap();
        }
        drop(runtime);

        let loaded = store.load().unwrap().unwrap();
        let completion_dir = deputy_completion::completion_directory(&fixture.data_dir);
        let evidence = classify_restart_evidence(&loaded, &completion_dir, timestamp);
        assert!(evidence.protected_job_ids.contains("job-1"));
        assert!(!evidence.verified_gone_job_ids.contains("job-1"));
        assert!(
            evidence
                .held_failures
                .iter()
                .any(|failure| failure.contains("worker identity could not be verified"))
        );
        let restarted = Arc::new(Mutex::new(
            EeveeRuntime::start_with_persisted_state_preserving_deputies(
                Some(loaded),
                evidence.protected_job_ids.clone(),
                HashSet::new(),
            ),
        ));

        let report = run_with_host_and_evidence(
            &restarted,
            &store,
            &fixture.data_dir,
            timestamp,
            &host,
            evidence,
        )
        .unwrap();

        assert_eq!(report.workers_reaped, 0);
        assert_eq!(report.retries_dispatched, 0);
        assert_eq!(
            restarted
                .lock()
                .unwrap()
                .deputies()
                .get("job-1")
                .unwrap()
                .state,
            eevee_runtime::deputy::DeputyState::Running
        );
        assert!(
            !fixture
                .repository
                .join(".unverified-worker-invoked")
                .exists()
        );
    }

    #[test]
    fn scheduler_headless_module_has_no_gui_or_audio_call_surface() {
        let source = include_str!("headless_autonomy.rs");
        for (prefix, suffix) in [
            ("tauri", "::"),
            ("App", "Handle"),
            ("Eevee", "Voice"),
            ("start_", "wake_word"),
            ("getUser", "Media"),
            ("AV", "Audio"),
        ] {
            let forbidden = format!("{prefix}{suffix}");
            assert!(
                !source.contains(&forbidden),
                "headless scheduler source unexpectedly references {forbidden}"
            );
        }
    }
}
