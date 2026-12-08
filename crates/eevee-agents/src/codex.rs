//! Provider-neutral execution through the owner's authenticated Codex CLI.
//!
//! One persistent E.E.V.E.E. owns cognition, memory, permissions, priorities,
//! and communication. This adapter supplies temporary task-scoped compute; it
//! is not a fleet, department, personality, or owner-facing assistant.
//!
//! # Why the CLI and not the API
//!
//! The same reason the conversation gateway shells out to `claude`: the API
//! bills per token and the subscription does not. The cost is that a CLI is a
//! worse interface than an HTTP endpoint — it has opinions about sandboxing,
//! it loads skills and plugins on every start, and its output is a JSONL event
//! stream rather than a response body. All three are handled below.
//!
//! # The fixed overhead is real, and it is not tunable
//!
//! Measured on his machine 2026-08-08: `codex exec` answering the single word
//! "pong" reported 16,914 input tokens. None of that was the question.
//!
//! The first guess was that skills and plugins were loading on every start,
//! since the CLI prints a warning saying exactly that. They are not the cause.
//! Clearing all three loader tables — `-c skills={} -c plugins={} -c
//! mcp_servers={}` — produced *the same 16,914 tokens to the digit*. The
//! preamble is Codex's own harness prompt and tool schema, and there is no
//! configuration that removes it.
//!
//! That is an escalation fact rather than a bug to fix. A Codex call has a floor
//! of roughly seventeen thousand input tokens no matter how small the job, so
//! it should be reserved for genuinely difficult work rather than routine
//! conversation or tiny reads.
//!
//! The overrides in [`quiet_config_args`] therefore claim nothing about cost.
//! They suppress an unstable-feature banner that would otherwise be parsed as
//! an error item on every single run.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use async_trait::async_trait;
use eevee_actions::{AgentId, AgentTaskRequest, AgentTaskResult, AgentTaskStatus};
use eevee_models::{Effort, ModelChoice};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::Mutex;

use crate::runtime::{AgentRuntime, AgentRuntimeAvailability, AgentRuntimeError};

/// Ceiling on a single worker's stdout, in bytes.
///
/// The event stream is unbounded in principle — a model in a tool loop can
/// emit events until something stops it. Matches the limit the other runtimes
/// impose for the same reason.
const MAX_STDOUT_BYTES: usize = 4 * 1024 * 1024;

/// How long one task may run before it is killed, when the request does not
/// say. Deliberately finite: a wedged worker on a shared five-hour window
/// spends the owner's allowance doing nothing.
const DEFAULT_TIMEOUT_SECONDS: u64 = 900;
const COMPLETED_GROUP_TERM_POLLS: usize = 10;
const COMPLETED_GROUP_KILL_POLLS: usize = 20;
const COMPLETED_GROUP_POLL_MS: u64 = 25;

/// What one Codex-backed agent is.
#[derive(Clone, Debug)]
pub struct CodexAgent {
    pub id: AgentId,
    /// The standards this agent works to, handed over as the first turn.
    pub soul: String,
    /// Which model and how hard it thinks. Chosen by [`eevee_models::route`].
    pub choice: ModelChoice,
    /// Whether the agent may write to the workspace. Read-only is the default
    /// everywhere it is survivable, because a sandbox that is wide open by
    /// habit is not a sandbox.
    pub may_write: bool,
}

/// Config overrides that keep the event stream clean.
///
/// These do not save tokens — see the module note; the preamble is not
/// configurable. They exist because Codex emits its under-development banner
/// as an `error` item, and an error item on every run trains whoever reads the
/// receipts to ignore the error channel.
///
/// Both keys were verified against `--strict-config` on 2026-08-08. Guessed
/// keys are not harmless here: an unrecognised `-c` aborts the run before the
/// model is reached, so `skills.enabled=false` — which looks obvious and does
/// not exist — would have failed every task.
fn quiet_config_args() -> Vec<String> {
    [
        "features.chronicle=false",
        "suppress_unstable_features_warning=true",
    ]
    .iter()
    .flat_map(|kv| ["-c".to_string(), (*kv).to_string()])
    .collect()
}

/// Extra Git metadata directories a host-created linked worktree must write.
///
/// Codex already admits the task checkout itself in `workspace-write` mode,
/// but a linked worktree keeps its index, object database, ref and reflog in
/// the owner's common `.git` directory. Granting all of `.git` would let a
/// task alter owner branches or repository configuration. The host-created
/// `refs/heads/eevee/tasks/<scope>/worker` namespace lets us admit only this
/// task's metadata plus the content-addressed object store.
fn linked_worktree_writable_roots(workspace: &Path) -> Vec<PathBuf> {
    let Ok(workspace) = workspace.canonicalize() else {
        return Vec::new();
    };
    let Some(admin_dir) = git_path(&workspace, &["rev-parse", "--absolute-git-dir"])
        .and_then(|path| path.canonicalize().ok())
    else {
        return Vec::new();
    };
    let Some(common_dir) = git_path(
        &workspace,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .and_then(|path| path.canonicalize().ok()) else {
        return Vec::new();
    };
    if admin_dir == common_dir || !admin_dir.starts_with(common_dir.join("worktrees")) {
        return Vec::new();
    }
    let Some(reference) = git_text(&workspace, &["symbolic-ref", "--quiet", "HEAD"]) else {
        return Vec::new();
    };
    let components: Vec<&str> = reference.split('/').collect();
    if components.len() != 6
        || components[..4] != ["refs", "heads", "eevee", "tasks"]
        || components[5] != "worker"
        || !safe_ref_component(components[4])
    {
        return Vec::new();
    }
    let task_scope = components[4];
    let candidates = [
        admin_dir,
        common_dir.join("objects"),
        common_dir.join("refs/heads/eevee/tasks").join(task_scope),
        common_dir
            .join("logs/refs/heads/eevee/tasks")
            .join(task_scope),
    ];
    let mut roots = Vec::new();
    for candidate in candidates {
        let Ok(candidate) = candidate.canonicalize() else {
            return Vec::new();
        };
        if !candidate.starts_with(&common_dir) {
            return Vec::new();
        }
        roots.push(candidate);
    }
    roots.sort();
    roots.dedup();
    roots
}

fn safe_ref_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 160
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn git_text(workspace: &Path, arguments: &[&str]) -> Option<String> {
    let output = Command::new("/usr/bin/git")
        .arg("-C")
        .arg(workspace)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.len() > 16 * 1024 {
        return None;
    }
    let value = String::from_utf8(output.stdout).ok()?;
    let value = value.trim();
    if value.is_empty() || value.contains(['\n', '\r', '\0']) {
        None
    } else {
        Some(value.to_string())
    }
}

fn git_path(workspace: &Path, arguments: &[&str]) -> Option<PathBuf> {
    git_text(workspace, arguments).map(PathBuf::from)
}

fn writable_roots_override(agent: &CodexAgent, request: &AgentTaskRequest) -> String {
    let roots = if agent.may_write {
        request
            .workspace
            .as_deref()
            .map(Path::new)
            .map(linked_worktree_writable_roots)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let roots: Vec<String> = roots
        .iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect();
    let encoded = serde_json::to_string(&roots).unwrap_or_else(|_| "[]".into());
    format!("sandbox_workspace_write.writable_roots={encoded}")
}

/// Executes agent tasks by driving `codex exec`.
pub struct CodexAgentRuntime {
    executable: PathBuf,
    agents: HashMap<String, CodexAgent>,
    /// The template used for any agent id not in `agents`.
    ///
    /// Her roster names roughly three hundred specialists and she mints more,
    /// so a closed map here would mean every seat that is not one of the three
    /// founding ids reports "not in the Codex roster" and silently falls
    /// through to Claude. That is not a fallback, it is the routing never
    /// happening — and it would look exactly like it was working.
    default_agent: Option<CodexAgent>,
    active: Arc<Mutex<HashMap<String, ActiveTask>>>,
    /// Exact child identities remain queryable after a fast task exits so the
    /// host can durably authenticate and reconcile its isolated worktree.
    worker_processes: Arc<Mutex<HashMap<String, u32>>>,
    /// Provider sessions also outlive fast child exits. The host persists this
    /// identity asynchronously, so removing it with the active task creates a
    /// race where a successful short task can no longer be resumed.
    provider_sessions: Arc<Mutex<HashMap<String, String>>>,
    completed: Arc<Mutex<HashMap<String, AgentTaskResult>>>,
}

#[derive(Clone, Debug)]
struct ActiveTask {
    pid: Option<u32>,
    cancelled: bool,
    session_id: Option<String>,
}

impl CodexAgentRuntime {
    pub fn new(executable: impl Into<PathBuf>, agents: Vec<CodexAgent>) -> Self {
        let agents = agents
            .into_iter()
            .map(|agent| (agent.id.0.clone(), agent))
            .collect();
        Self {
            executable: executable.into(),
            agents,
            default_agent: None,
            active: Arc::new(Mutex::new(HashMap::new())),
            worker_processes: Arc::new(Mutex::new(HashMap::new())),
            provider_sessions: Arc::new(Mutex::new(HashMap::new())),
            completed: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Serve unregistered agent ids from this template.
    ///
    /// The id is substituted so the soul and the receipt still name the seat
    /// that was dispatched, rather than reporting every job as the template.
    pub fn with_default_agent(mut self, agent: CodexAgent) -> Self {
        self.default_agent = Some(agent);
        self
    }

    fn agent_for(&self, id: &AgentId) -> Option<CodexAgent> {
        if let Some(agent) = self.agents.get(&id.0) {
            return Some(agent.clone());
        }
        self.default_agent.as_ref().map(|template| CodexAgent {
            id: id.clone(),
            ..template.clone()
        })
    }

    /// Locate `codex` in the interactive PATH or the standard per-user paths.
    ///
    /// Finder and Login Item launches receive a much smaller PATH than a shell.
    /// The explicit user-local candidates keep the installed desktop app on the
    /// same authenticated CLI without hard-coding one account's home directory.
    pub fn discover() -> Option<PathBuf> {
        Self::discover_in(
            std::env::var_os("PATH").as_deref(),
            std::env::var_os("HOME").as_deref().map(Path::new),
        )
    }

    fn discover_in(path: Option<&std::ffi::OsStr>, home: Option<&Path>) -> Option<PathBuf> {
        let path_candidates = path
            .into_iter()
            .flat_map(std::env::split_paths)
            .map(|directory| directory.join("codex"));
        let home_candidates = home.into_iter().flat_map(|home| {
            [
                home.join(".local/bin/codex"),
                home.join(".cargo/bin/codex"),
                home.join(".bun/bin/codex"),
                home.join("Library/pnpm/codex"),
            ]
        });
        path_candidates
            .chain(home_candidates)
            .chain([
                PathBuf::from("/opt/homebrew/bin/codex"),
                PathBuf::from("/usr/local/bin/codex"),
                PathBuf::from("/usr/bin/codex"),
            ])
            .find(|candidate| candidate.is_file())
    }

    fn argv(&self, agent: &CodexAgent, request: &AgentTaskRequest) -> Vec<String> {
        let mut args = vec![
            "exec".to_string(),
            "--json".to_string(),
            // The worktree a job runs in is not always a repo, and being told
            // so is not a reason to refuse the work.
            "--skip-git-repo-check".to_string(),
            "--model".to_string(),
            agent.choice.model.to_string(),
            "--sandbox".to_string(),
            if agent.may_write {
                "workspace-write".to_string()
            } else {
                "read-only".to_string()
            },
        ];

        if let Some(effort) = agent.choice.effort {
            args.push("-c".to_string());
            args.push(format!("model_reasoning_effort=\"{}\"", effort.as_str()));
        }
        args.extend(quiet_config_args());

        if let Some(workspace) = request.workspace.as_deref() {
            args.push("--cd".to_string());
            args.push(workspace.to_string());
        }

        // Keep writes inside one task-scoped checkout. The host chooses the
        // workspace and Codex may inspect the wider repository, but a task
        // cannot silently mutate another checkout through the sandbox.
        args.push("-c".to_string());
        args.push(writable_roots_override(agent, request));

        args
    }

    fn resume_argv(
        &self,
        agent: &CodexAgent,
        request: &AgentTaskRequest,
        provider_session_id: &str,
    ) -> Vec<String> {
        let mut args = vec![
            "exec".to_string(),
            "--json".to_string(),
            "--skip-git-repo-check".to_string(),
            "--model".to_string(),
            agent.choice.model.to_string(),
            "--sandbox".to_string(),
            if agent.may_write {
                "workspace-write".to_string()
            } else {
                "read-only".to_string()
            },
        ];
        if let Some(effort) = agent.choice.effort {
            args.push("-c".to_string());
            args.push(format!("model_reasoning_effort=\"{}\"", effort.as_str()));
        }
        args.extend(quiet_config_args());
        if let Some(workspace) = request.workspace.as_deref() {
            args.push("--cd".to_string());
            args.push(workspace.to_string());
        }
        args.push("-c".to_string());
        args.push(writable_roots_override(agent, request));
        args.push("resume".to_string());
        args.push(provider_session_id.to_string());
        args
    }

    /// The first and only turn: standards, then the job.
    fn prompt(agent: &CodexAgent, request: &AgentTaskRequest) -> String {
        let mut prompt = String::with_capacity(agent.soul.len() + request.objective.len() + 64);
        prompt.push_str(&agent.soul);
        prompt.push_str("\n\n---\n\n");
        if let Some(context) = request.context.as_deref().filter(|c| !c.trim().is_empty()) {
            prompt.push_str("Context you were given:\n");
            prompt.push_str(context);
            prompt.push_str("\n\n");
        }
        prompt.push_str("Your task:\n");
        prompt.push_str(&request.objective);
        prompt
    }

    fn continuation_prompt(request: &AgentTaskRequest) -> String {
        let mut prompt = String::new();
        if let Some(context) = request.context.as_deref().filter(|c| !c.trim().is_empty()) {
            prompt.push_str("Updated E.E.V.E.E. context:\n");
            prompt.push_str(context);
            prompt.push_str("\n\n");
        }
        prompt.push_str("Continue the task with this objective:\n");
        prompt.push_str(&request.objective);
        prompt
    }

    async fn execute_request(
        &self,
        request: AgentTaskRequest,
        provider_session_id: Option<&str>,
    ) -> Result<AgentTaskResult, AgentRuntimeError> {
        if request.task_id.trim().is_empty() {
            return Err(AgentRuntimeError::EmptyTaskId);
        }
        if request.objective.trim().is_empty() {
            return Err(AgentRuntimeError::EmptyObjective);
        }
        if request.requires_approval {
            return Err(AgentRuntimeError::ApprovalRequired(request.task_id.clone()));
        }
        if !request.delegation_is_allowed() {
            return Err(AgentRuntimeError::RecursiveDelegation {
                depth: request.delegation_depth,
                max_delegation_depth: request.max_delegation_depth,
            });
        }
        if let Some(session_id) = provider_session_id
            && !valid_provider_session_id(session_id)
        {
            return Err(AgentRuntimeError::InvalidProviderSessionId(
                session_id.to_string(),
            ));
        }
        let agent = self
            .agent_for(&request.agent)
            .ok_or_else(|| AgentRuntimeError::AgentNotConfigured(request.agent.0.clone()))?;
        if let Some(workspace) = request.workspace.as_deref()
            && !std::path::Path::new(workspace).is_dir()
        {
            return Err(AgentRuntimeError::InvalidWorkspace(workspace.to_string()));
        }

        {
            let mut active = self.active.lock().await;
            if active.contains_key(&request.task_id) {
                return Err(AgentRuntimeError::DuplicateTask(request.task_id.clone()));
            }
            active.insert(
                request.task_id.clone(),
                ActiveTask {
                    pid: None,
                    cancelled: false,
                    session_id: provider_session_id.map(str::to_string),
                },
            );
        }
        if let Some(session_id) = provider_session_id {
            self.provider_sessions
                .lock()
                .await
                .insert(request.task_id.clone(), session_id.to_string());
        }

        let started_at_unix_ms = now_ms();
        let result = self
            .run(&agent, &request, started_at_unix_ms, provider_session_id)
            .await;
        let cancelled = {
            let mut active = self.active.lock().await;
            active
                .remove(&request.task_id)
                .map(|task| task.cancelled)
                .unwrap_or(false)
        };

        match result {
            Ok(mut done) => {
                if cancelled {
                    done.status = AgentTaskStatus::Cancelled;
                    done.error = None;
                }
                self.completed
                    .lock()
                    .await
                    .insert(request.task_id.clone(), done.clone());
                Ok(done)
            }
            Err(error) => Err(error),
        }
    }
}

/// What a finished event stream amounted to.
#[derive(Debug, Default, PartialEq)]
struct StreamOutcome {
    /// Durable Codex thread identifier emitted before substantive work starts.
    thread_id: Option<String>,
    /// The model's last spoken message — the actual answer.
    message: Option<String>,
    /// Errors the CLI reported as items. Warnings arrive on this channel too,
    /// which is why they are collected rather than treated as fatal.
    errors: Vec<String>,
    /// Whether a `turn.completed` was ever seen. Its absence means the worker
    /// died mid-turn, which is a failure even if a message was emitted first.
    completed: bool,
    output_tokens: u64,
    input_tokens: u64,
}

/// Reads Codex's JSONL event stream.
///
/// Written against the real protocol, captured from the CLI on 2026-08-08:
///
/// ```text
/// {"type":"thread.started","thread_id":"..."}
/// {"type":"item.completed","item":{"type":"error","message":"..."}}
/// {"type":"item.completed","item":{"type":"agent_message","text":"pong"}}
/// {"type":"turn.completed","usage":{"input_tokens":20606,"output_tokens":5,...}}
/// ```
///
/// Unknown event types are ignored rather than rejected. A CLI that adds an
/// event in a point release must not turn every agent task into a failure.
fn absorb_event(line: &str, outcome: &mut StreamOutcome) {
    let line = line.trim();
    if !line.starts_with('{') {
        // The CLI prints human-facing banners alongside the stream.
        return;
    }
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        return;
    };
    match event.get("type").and_then(Value::as_str) {
        Some("thread.started") => {
            if let Some(thread_id) = event.get("thread_id").and_then(Value::as_str)
                && valid_provider_session_id(thread_id)
            {
                outcome.thread_id = Some(thread_id.to_string());
            }
        }
        Some("item.completed") => {
            let Some(item) = event.get("item") else {
                return;
            };
            match item.get("type").and_then(Value::as_str) {
                Some("agent_message") => {
                    if let Some(text) = item.get("text").and_then(Value::as_str) {
                        // Later messages supersede earlier ones: the last
                        // thing the model said is its answer.
                        outcome.message = Some(text.to_string());
                    }
                }
                Some("error") => {
                    if let Some(message) = item.get("message").and_then(Value::as_str) {
                        outcome.errors.push(message.to_string());
                    }
                }
                _ => {}
            }
        }
        Some("turn.completed") => {
            outcome.completed = true;
            if let Some(usage) = event.get("usage") {
                outcome.output_tokens = usage
                    .get("output_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                outcome.input_tokens = usage
                    .get("input_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
            }
        }
        Some("turn.failed") => {
            let detail = event
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("the turn failed without a reason");
            outcome.errors.push(detail.to_string());
        }
        _ => {}
    }
}

#[async_trait]
impl AgentRuntime for CodexAgentRuntime {
    fn requires_host_managed_worktree(&self) -> bool {
        true
    }

    fn supports_resume(&self) -> bool {
        true
    }

    async fn availability(&self, agent: &AgentId) -> AgentRuntimeAvailability {
        let Some(configured) = self.agent_for(agent) else {
            return AgentRuntimeAvailability::unavailable(
                None,
                format!("`{}` is not in the Codex roster", agent.0),
            );
        };
        if !self.executable.is_file() {
            return AgentRuntimeAvailability::unavailable(
                Some(self.executable.clone()),
                format!("no codex executable at {}", self.executable.display()),
            );
        }
        AgentRuntimeAvailability {
            available: true,
            executable: Some(self.executable.clone()),
            version: Some(configured.choice.label()),
            error: None,
        }
    }

    async fn execute(
        &self,
        request: AgentTaskRequest,
    ) -> Result<AgentTaskResult, AgentRuntimeError> {
        self.execute_request(request, None).await
    }

    async fn resume(
        &self,
        request: AgentTaskRequest,
        provider_session_id: &str,
    ) -> Result<AgentTaskResult, AgentRuntimeError> {
        self.execute_request(request, Some(provider_session_id))
            .await
    }

    async fn cancel(&self, task_id: &str) -> Result<bool, AgentRuntimeError> {
        let mut active = self.active.lock().await;
        let Some(task) = active.get_mut(task_id) else {
            return Ok(false);
        };
        task.cancelled = true;
        if let Some(pid) = task.pid {
            // SAFETY: `pid` came from a child this runtime spawned, and the
            // signal is the same one a terminal sends on Ctrl-C.
            unsafe {
                libc::kill(-(pid as libc::pid_t), libc::SIGTERM);
            }
        }
        Ok(true)
    }

    async fn worker_process_id(&self, task_id: &str) -> Option<u32> {
        if let Some(pid) = self
            .active
            .lock()
            .await
            .get(task_id)
            .and_then(|task| task.pid)
        {
            return Some(pid);
        }
        self.worker_processes.lock().await.get(task_id).copied()
    }

    async fn provider_session_id(&self, task_id: &str) -> Option<String> {
        if let Some(session_id) = self
            .active
            .lock()
            .await
            .get(task_id)
            .and_then(|task| task.session_id.clone())
        {
            return Some(session_id);
        }
        self.provider_sessions.lock().await.get(task_id).cloned()
    }

    async fn collect(&self, task_id: &str) -> Option<AgentTaskResult> {
        self.completed.lock().await.get(task_id).cloned()
    }
}

impl CodexAgentRuntime {
    async fn run(
        &self,
        agent: &CodexAgent,
        request: &AgentTaskRequest,
        started_at_unix_ms: u128,
        provider_session_id: Option<&str>,
    ) -> Result<AgentTaskResult, AgentRuntimeError> {
        let mut command = tokio::process::Command::new(&self.executable);
        let (args, prompt) = match provider_session_id {
            Some(session_id) => (
                self.resume_argv(agent, request, session_id),
                Self::continuation_prompt(request),
            ),
            None => (self.argv(agent, request), Self::prompt(agent, request)),
        };
        command
            .args(args)
            .arg(prompt)
            // A task commit must not depend on the owner's global identity,
            // signing, hooks, or automatic maintenance. These values exist
            // only in the worker process tree and change no repository config.
            .env("GIT_AUTHOR_NAME", "Eevee")
            .env("GIT_AUTHOR_EMAIL", "eevee@localhost")
            .env("GIT_COMMITTER_NAME", "Eevee")
            .env("GIT_COMMITTER_EMAIL", "eevee@localhost")
            .env("GIT_CONFIG_COUNT", "2")
            .env("GIT_CONFIG_KEY_0", "maintenance.auto")
            .env("GIT_CONFIG_VALUE_0", "false")
            .env("GIT_CONFIG_KEY_1", "gc.auto")
            .env("GIT_CONFIG_VALUE_1", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // A task owns one process group. Cancellation and restart cleanup can
        // therefore address the whole capability session without guessing at
        // descendant PIDs or signalling an unrelated reused PID.
        #[cfg(unix)]
        unsafe {
            command.pre_exec(|| {
                if libc::setpgid(0, 0) == 0 {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }

        let mut child = command
            .spawn()
            .map_err(|error| AgentRuntimeError::Spawn(error.to_string()))?;
        let process_group = child.id();

        if let Some(pid) = child.id() {
            self.worker_processes
                .lock()
                .await
                .insert(request.task_id.clone(), pid);
            let mut active = self.active.lock().await;
            if let Some(task) = active.get_mut(&request.task_id) {
                task.pid = Some(pid);
                // Cancelled between the admission check and the spawn: kill it
                // now rather than letting it run to completion unwatched.
                if task.cancelled {
                    unsafe {
                        libc::kill(-(pid as libc::pid_t), libc::SIGTERM);
                    }
                }
            }
        }

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AgentRuntimeError::Spawn("child produced no stdout".into()))?;

        let mut outcome = StreamOutcome::default();
        let mut read_bytes = 0usize;
        let mut lines = BufReader::new(stdout).lines();

        let timeout = std::time::Duration::from_secs(
            request.timeout_seconds.unwrap_or(DEFAULT_TIMEOUT_SECONDS),
        );
        let drained = tokio::time::timeout(timeout, async {
            while let Some(line) =
                lines
                    .next_line()
                    .await
                    .map_err(|error| AgentRuntimeError::ReadOutput {
                        stream: "stdout",
                        message: error.to_string(),
                    })?
            {
                read_bytes = read_bytes.saturating_add(line.len());
                if read_bytes > MAX_STDOUT_BYTES {
                    return Err(AgentRuntimeError::StdoutLimitExceeded {
                        max_bytes: MAX_STDOUT_BYTES,
                    });
                }
                let prior_thread = outcome.thread_id.clone();
                absorb_event(&line, &mut outcome);
                if outcome.thread_id != prior_thread
                    && let Some(session_id) = outcome.thread_id.clone()
                {
                    {
                        let mut active = self.active.lock().await;
                        if let Some(task) = active.get_mut(&request.task_id) {
                            task.session_id = Some(session_id.clone());
                        }
                    }
                    self.provider_sessions
                        .lock()
                        .await
                        .insert(request.task_id.clone(), session_id);
                }
            }
            Ok(())
        })
        .await;

        let timed_out = drained.is_err();
        if timed_out {
            if let Some(pid) = child.id() {
                unsafe {
                    libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
                }
            } else {
                let _ = child.start_kill();
            }
        } else {
            drained.expect("checked")?;
        }

        let status = child
            .wait()
            .await
            .map_err(|error| AgentRuntimeError::Wait(error.to_string()))?;
        if let Some(process_group) = process_group {
            retire_completed_process_group(process_group)
                .await
                .map_err(AgentRuntimeError::Wait)?;
        }

        let completed_at_unix_ms = Some(now_ms());
        let exit_code = status.code();

        if timed_out {
            return Ok(AgentTaskResult {
                task_id: request.task_id.clone(),
                agent: request.agent.clone(),
                status: AgentTaskStatus::TimedOut,
                summary: None,
                output: outcome.message.clone(),
                artifacts: session_artifacts(&outcome),
                error: Some(format!("no answer within {}s", timeout.as_secs())),
                started_at_unix_ms,
                completed_at_unix_ms,
                exit_code,
            });
        }

        // A message without a `turn.completed` means the worker died holding
        // a partial answer. Reporting that as success is the confident-wrong
        // completion claim he has been burned by; it is a failure that happens
        // to carry text.
        let succeeded = status.success() && outcome.completed && outcome.message.is_some();
        let error = if succeeded {
            None
        } else if !outcome.errors.is_empty() {
            Some(outcome.errors.join("; "))
        } else if !outcome.completed {
            Some("the worker exited before finishing its turn".to_string())
        } else {
            Some(format!("codex exited with {exit_code:?} and said nothing"))
        };

        Ok(AgentTaskResult {
            task_id: request.task_id.clone(),
            agent: request.agent.clone(),
            status: if succeeded {
                AgentTaskStatus::Completed
            } else {
                AgentTaskStatus::Failed
            },
            summary: Some(format!(
                "{} · {} output tokens over {} input",
                agent.choice.label(),
                outcome.output_tokens,
                outcome.input_tokens
            )),
            output: outcome.message.clone(),
            artifacts: session_artifacts(&outcome),
            error,
            started_at_unix_ms,
            completed_at_unix_ms,
            exit_code,
        })
    }
}

#[cfg(unix)]
async fn retire_completed_process_group(process_group: u32) -> Result<(), String> {
    let process_group = i32::try_from(process_group)
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| "completed Codex process-group id is out of range".to_string())?;
    signal_process_group(process_group, libc::SIGTERM)?;
    if wait_for_process_group_gone(process_group, COMPLETED_GROUP_TERM_POLLS).await? {
        return Ok(());
    }
    signal_process_group(process_group, libc::SIGKILL)?;
    if wait_for_process_group_gone(process_group, COMPLETED_GROUP_KILL_POLLS).await? {
        Ok(())
    } else {
        Err("completed Codex process group did not exit after SIGKILL".into())
    }
}

#[cfg(not(unix))]
async fn retire_completed_process_group(_process_group: u32) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn signal_process_group(process_group: i32, signal: i32) -> Result<(), String> {
    let result = unsafe { libc::kill(-process_group, signal) };
    if result == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(format!(
            "could not retire completed Codex process group: {error}"
        ))
    }
}

#[cfg(unix)]
async fn wait_for_process_group_gone(process_group: i32, max_polls: usize) -> Result<bool, String> {
    for poll in 0..max_polls {
        let result = unsafe { libc::kill(-process_group, 0) };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            return match error.raw_os_error() {
                Some(libc::ESRCH) => Ok(true),
                Some(libc::EPERM) => Ok(false),
                _ => Err(format!(
                    "could not inspect completed Codex process group: {error}"
                )),
            };
        }
        if poll + 1 < max_polls {
            tokio::time::sleep(std::time::Duration::from_millis(COMPLETED_GROUP_POLL_MS)).await;
        }
    }
    Ok(false)
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis())
        .unwrap_or(0)
}

fn valid_provider_session_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && [8, 13, 18, 23]
            .into_iter()
            .all(|index| bytes[index] == b'-')
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| [8, 13, 18, 23].contains(&index) || byte.is_ascii_hexdigit())
}

fn session_artifacts(outcome: &StreamOutcome) -> Vec<String> {
    outcome
        .thread_id
        .as_ref()
        .map(|id| vec![format!("codex-session:{id}")])
        .unwrap_or_default()
}

/// A description of an effort value the CLI will accept, for callers building
/// their own overrides.
pub const fn effort_flag(effort: Effort) -> &'static str {
    effort.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_models::Backend;

    fn agent(may_write: bool) -> CodexAgent {
        CodexAgent {
            id: AgentId("scout".into()),
            soul: "You find things.".into(),
            choice: ModelChoice {
                backend: Backend::Codex,
                model: "gpt-5.6-luna",
                effort: Some(Effort::Low),
            },
            may_write,
        }
    }

    fn request() -> AgentTaskRequest {
        AgentTaskRequest {
            task_id: "t1".into(),
            agent: AgentId("scout".into()),
            objective: "find the config".into(),
            context: None,
            workspace: None,
            timeout_seconds: Some(30),
            requires_approval: false,
            correlation_id: "c1".into(),
            idempotency_key: "k1".into(),
            parent_task_id: None,
            delegation_depth: 0,
            max_delegation_depth: 2,
        }
    }

    /// A fake `codex` that replays a captured event stream, so the parser is
    /// tested without a network call or a token of his allowance.
    ///
    /// `exec` matters in the bodies below: without it the signal a cancel
    /// sends lands on this wrapper shell and the real child keeps running, so
    /// `wait` blocks for the child's full duration. That is why the suite used
    /// to take exactly thirty seconds, and why a neighbouring test could time
    /// out under load.
    fn fake_codex(dir: &std::path::Path, body: &str) -> PathBuf {
        let path = dir.join("codex");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    async fn wait_for_provider_session(runtime: &CodexAgentRuntime, task_id: &str) -> String {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let Some(session_id) = runtime.provider_session_id(task_id).await {
                    return session_id;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("provider session for {task_id} was not published"))
    }

    #[test]
    fn the_real_event_stream_parses() {
        // Captured verbatim from `codex exec --json` on 2026-08-08.
        let stream = r#"{"type":"thread.started","thread_id":"019fdf1d-1111-4222-8333-0123456789ab"}
{"type":"item.completed","item":{"id":"item_1","type":"error","message":"Skill descriptions were shortened"}}
{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"pong"}}
{"type":"turn.completed","usage":{"input_tokens":20606,"cached_input_tokens":9984,"output_tokens":5}}"#;
        let mut outcome = StreamOutcome::default();
        for line in stream.lines() {
            absorb_event(line, &mut outcome);
        }
        assert_eq!(outcome.message.as_deref(), Some("pong"));
        assert!(outcome.completed);
        assert_eq!(outcome.output_tokens, 5);
        assert_eq!(outcome.input_tokens, 20_606);
        assert_eq!(
            outcome.thread_id.as_deref(),
            Some("019fdf1d-1111-4222-8333-0123456789ab")
        );
        // The warning arrived on the error channel and must not be fatal.
        assert_eq!(outcome.errors.len(), 1);
    }

    #[test]
    fn unknown_events_and_banners_are_ignored() {
        let mut outcome = StreamOutcome::default();
        absorb_event("OpenAI Codex v0.147.0", &mut outcome);
        absorb_event(r#"{"type":"turn.something.new"}"#, &mut outcome);
        absorb_event("not json at all {", &mut outcome);
        assert_eq!(outcome, StreamOutcome::default());
    }

    #[tokio::test]
    async fn a_completed_turn_is_a_success() {
        let dir = tempfile::tempdir().unwrap();
        let exe = fake_codex(
            dir.path(),
            r#"printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"found it at src/lib.rs"}}' '{"type":"turn.completed","usage":{"output_tokens":9,"input_tokens":100}}'"#,
        );
        let runtime = CodexAgentRuntime::new(exe, vec![agent(false)]);
        let result = runtime.execute(request()).await.unwrap();
        assert_eq!(result.status, AgentTaskStatus::Completed);
        assert_eq!(result.output.as_deref(), Some("found it at src/lib.rs"));
        assert!(result.error.is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_completed_turn_retires_detached_process_group_helpers() {
        let dir = tempfile::tempdir().unwrap();
        let pid_path = dir.path().join("detached.pid");
        let exe = fake_codex(
            dir.path(),
            &format!(
                r#"(trap '' TERM; while :; do sleep 60; done) </dev/null >/dev/null 2>&1 &
printf '%s\n' "$!" > '{}'
printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"done"}}}}' '{{"type":"turn.completed","usage":{{"output_tokens":1,"input_tokens":1}}}}'"#,
                pid_path.display()
            ),
        );
        let runtime = CodexAgentRuntime::new(exe, vec![agent(false)]);
        let result = runtime.execute(request()).await.unwrap();
        assert_eq!(result.status, AgentTaskStatus::Completed);

        let detached_pid: i32 = std::fs::read_to_string(&pid_path)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let present = unsafe { libc::kill(detached_pid, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH);
        assert!(!present, "detached helper survived completed task cleanup");
    }

    /// The failure mode this guards is the one he has been burned by: a
    /// half-finished job reported as done because it produced text.
    #[tokio::test]
    async fn a_message_without_a_completed_turn_is_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let exe = fake_codex(
            dir.path(),
            r#"printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"I was part way through"}}'"#,
        );
        let runtime = CodexAgentRuntime::new(exe, vec![agent(false)]);
        let result = runtime.execute(request()).await.unwrap();
        assert_eq!(result.status, AgentTaskStatus::Failed);
        assert!(
            result.error.unwrap().contains("before finishing"),
            "the partial answer must be reported as unfinished"
        );
        // The text is still returned, because it is evidence.
        assert_eq!(result.output.as_deref(), Some("I was part way through"));
    }

    #[tokio::test]
    async fn a_turn_failure_carries_its_reason() {
        let dir = tempfile::tempdir().unwrap();
        let exe = fake_codex(
            dir.path(),
            r#"printf '%s\n' '{"type":"turn.failed","error":{"message":"rate limit reached"}}'; exit 1"#,
        );
        let runtime = CodexAgentRuntime::new(exe, vec![agent(false)]);
        let result = runtime.execute(request()).await.unwrap();
        assert_eq!(result.status, AgentTaskStatus::Failed);
        assert!(result.error.unwrap().contains("rate limit"));
    }

    #[tokio::test]
    async fn read_only_is_the_default_sandbox() {
        let runtime = CodexAgentRuntime::new("/nonexistent/codex", vec![agent(false)]);
        let args = runtime.argv(&agent(false), &request());
        let sandbox = args.iter().position(|a| a == "--sandbox").unwrap();
        assert_eq!(args[sandbox + 1], "read-only");

        let writer = runtime.argv(&agent(true), &request());
        let sandbox = writer.iter().position(|a| a == "--sandbox").unwrap();
        assert_eq!(writer[sandbox + 1], "workspace-write");
        assert!(
            writer
                .windows(2)
                .any(|pair| { pair == ["-c", "sandbox_workspace_write.writable_roots=[]"] })
        );
    }

    #[test]
    fn separate_tasks_are_bound_to_separate_explicit_workspaces() {
        let runtime = CodexAgentRuntime::new("/nonexistent/codex", vec![agent(true)]);
        let first_dir = tempfile::tempdir().unwrap();
        let second_dir = tempfile::tempdir().unwrap();
        let mut first = request();
        first.task_id = "checkout".into();
        first.workspace = Some(first_dir.path().display().to_string());
        let mut second = request();
        second.task_id = "onboarding".into();
        second.workspace = Some(second_dir.path().display().to_string());
        let first_args = runtime.argv(&agent(true), &first);
        let second_args = runtime.argv(&agent(true), &second);
        let first_cd = first_args.iter().position(|arg| arg == "--cd").unwrap();
        let second_cd = second_args.iter().position(|arg| arg == "--cd").unwrap();
        assert_eq!(
            first_args[first_cd + 1],
            first_dir.path().display().to_string()
        );
        assert_eq!(
            second_args[second_cd + 1],
            second_dir.path().display().to_string()
        );
        assert_ne!(first_args[first_cd + 1], second_args[second_cd + 1]);
    }

    #[test]
    fn workspace_write_is_confined_to_the_host_selected_task_root() {
        let runtime = CodexAgentRuntime::new("/nonexistent/codex", vec![agent(true)]);
        let workspace = tempfile::tempdir().unwrap();
        let mut scoped = request();
        scoped.workspace = Some(workspace.path().display().to_string());
        let args = runtime.argv(&agent(true), &scoped);
        let sandbox = args.iter().position(|arg| arg == "--sandbox").unwrap();
        let cwd = args.iter().position(|arg| arg == "--cd").unwrap();
        assert_eq!(args[sandbox + 1], "workspace-write");
        assert_eq!(args[cwd + 1], workspace.path().display().to_string());
        assert!(
            args.windows(2)
                .any(|pair| { pair == ["-c", "sandbox_workspace_write.writable_roots=[]"] })
        );
        assert!(!args.iter().any(|arg| arg == "--add-dir"));
    }

    #[test]
    fn linked_task_worktree_can_write_only_its_git_metadata_namespace() {
        let root = tempfile::tempdir().unwrap();
        let repository = root.path().join("repository");
        let worktree = root.path().join("worktree");
        assert!(
            Command::new("/usr/bin/git")
                .args(["init", "--quiet"])
                .arg(&repository)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("/usr/bin/git")
                .arg("-C")
                .arg(&repository)
                .args([
                    "-c",
                    "user.name=Eevee",
                    "-c",
                    "user.email=eevee@localhost",
                    "commit",
                    "--allow-empty",
                    "--quiet",
                    "-m",
                    "base",
                ])
                .status()
                .unwrap()
                .success()
        );
        let task_scope = "deadbeef-01234567-a1";
        let branch = format!("eevee/tasks/{task_scope}/worker");
        assert!(
            Command::new("/usr/bin/git")
                .arg("-C")
                .arg(&repository)
                .args(["worktree", "add", "--quiet", "-b", &branch])
                .arg(&worktree)
                .arg("HEAD")
                .status()
                .unwrap()
                .success()
        );

        let roots = linked_worktree_writable_roots(&worktree);
        assert_eq!(roots.len(), 4, "{roots:?}");
        let common = repository.join(".git").canonicalize().unwrap();
        assert!(!roots.contains(&common));
        assert!(roots.contains(&common.join("objects").canonicalize().unwrap()));
        assert!(
            roots.contains(
                &common
                    .join("refs/heads/eevee/tasks")
                    .join(task_scope)
                    .canonicalize()
                    .unwrap()
            )
        );
        assert!(
            roots.contains(
                &common
                    .join("logs/refs/heads/eevee/tasks")
                    .join(task_scope)
                    .canonicalize()
                    .unwrap()
            )
        );

        let runtime = CodexAgentRuntime::new("/nonexistent/codex", vec![agent(true)]);
        let mut scoped = request();
        scoped.workspace = Some(worktree.display().to_string());
        let args = runtime.argv(&agent(true), &scoped);
        let override_value = args
            .windows(2)
            .find_map(|pair| {
                (pair[0] == "-c" && pair[1].starts_with("sandbox_workspace_write.writable_roots="))
                    .then(|| pair[1].clone())
            })
            .unwrap();
        for root in roots {
            assert!(
                override_value.contains(root.to_str().unwrap()),
                "{override_value}"
            );
        }
        assert!(
            !override_value.contains(&format!("\"{}\"", common.display())),
            "the common Git directory itself must never be writable"
        );
    }

    #[test]
    fn arbitrary_git_branch_does_not_receive_common_git_write_access() {
        let root = tempfile::tempdir().unwrap();
        let repository = root.path().join("repository");
        assert!(
            Command::new("/usr/bin/git")
                .args(["init", "--quiet"])
                .arg(&repository)
                .status()
                .unwrap()
                .success()
        );
        assert!(linked_worktree_writable_roots(&repository).is_empty());
    }

    #[test]
    fn resume_uses_the_exact_session_without_restarting_a_new_thread() {
        let runtime = CodexAgentRuntime::new("/nonexistent/codex", vec![agent(true)]);
        let session = "019fdf1d-1111-4222-8333-0123456789ab";
        let workspace = tempfile::tempdir().unwrap();
        let mut resumed = request();
        resumed.workspace = Some(workspace.path().display().to_string());
        let args = runtime.resume_argv(&agent(true), &resumed, session);
        assert_eq!(args.first().map(String::as_str), Some("exec"));
        assert!(args.iter().any(|value| value == "resume"));
        assert!(args.iter().any(|value| value == "--json"));
        assert!(args.iter().any(|value| value == "gpt-5.6-luna"));
        assert_eq!(args.last().map(String::as_str), Some(session));
        let cwd = args.iter().position(|value| value == "--cd").unwrap();
        let sandbox = args.iter().position(|value| value == "--sandbox").unwrap();
        let resume = args.iter().position(|value| value == "resume").unwrap();
        assert_eq!(args[cwd + 1], workspace.path().display().to_string());
        assert_eq!(args[sandbox + 1], "workspace-write");
        assert!(cwd < resume && sandbox < resume);
        assert!(!args.iter().any(|value| value == "--add-dir"));
    }

    #[tokio::test]
    async fn provider_session_is_visible_while_the_task_is_running_and_collectable_afterward() {
        let dir = tempfile::tempdir().unwrap();
        let release = dir.path().join("release");
        let exe = fake_codex(
            dir.path(),
            r#"printf '%s\n' '{"type":"thread.started","thread_id":"019fdf1d-1111-4222-8333-0123456789ab"}'
while [ ! -f "$(dirname "$0")/release" ]; do sleep 1; done
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"done"}}' '{"type":"turn.completed","usage":{"output_tokens":1,"input_tokens":1}}'"#,
        );
        let runtime = Arc::new(CodexAgentRuntime::new(exe, vec![agent(false)]));
        let running = {
            let runtime = Arc::clone(&runtime);
            tokio::spawn(async move { runtime.start(request()).await })
        };

        let observed = wait_for_provider_session(&runtime, "t1").await;
        assert_eq!(observed, "019fdf1d-1111-4222-8333-0123456789ab");
        assert!(
            !running.is_finished(),
            "the provider session was not observed live"
        );
        std::fs::write(release, b"release").unwrap();

        let result = running.await.unwrap().unwrap();
        assert_eq!(result.status, AgentTaskStatus::Completed);
        assert!(
            runtime.worker_process_id("t1").await.is_some(),
            "a fast completion must retain its exact child identity for host reconciliation"
        );
        assert_eq!(
            result.artifacts,
            vec!["codex-session:019fdf1d-1111-4222-8333-0123456789ab"]
        );
        assert_eq!(
            runtime.provider_session_id("t1").await.as_deref(),
            Some("019fdf1d-1111-4222-8333-0123456789ab"),
            "a fast completion must retain its provider session until the host persists it"
        );
        assert_eq!(runtime.collect("t1").await, Some(result));
    }

    #[tokio::test]
    async fn simultaneous_tasks_receive_distinct_persisted_codex_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let release = dir.path().join("release");
        let exe = fake_codex(
            dir.path(),
            r#"case "$*" in
  *checkout*) session='019fdf1d-1111-4222-8333-0123456789ab' ;;
  *) session='019fdf1d-1111-4222-8333-0123456789ac' ;;
esac
printf '%s\n' "{\"type\":\"thread.started\",\"thread_id\":\"$session\"}"
while [ ! -f "$(dirname "$0")/release" ]; do sleep 1; done
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"done"}}' '{"type":"turn.completed","usage":{"output_tokens":1,"input_tokens":1}}'"#,
        );
        let runtime = Arc::new(CodexAgentRuntime::new(exe, vec![agent(false)]));
        let mut checkout = request();
        checkout.task_id = "checkout-task".into();
        checkout.objective = "inspect checkout".into();
        let mut onboarding = request();
        onboarding.task_id = "onboarding-task".into();
        onboarding.objective = "inspect onboarding".into();
        let first = {
            let runtime = Arc::clone(&runtime);
            tokio::spawn(async move { runtime.start(checkout).await })
        };
        let second = {
            let runtime = Arc::clone(&runtime);
            tokio::spawn(async move { runtime.start(onboarding).await })
        };
        let sessions = tokio::join!(
            wait_for_provider_session(&runtime, "checkout-task"),
            wait_for_provider_session(&runtime, "onboarding-task"),
        );
        assert_eq!(sessions.0, "019fdf1d-1111-4222-8333-0123456789ab");
        assert_eq!(sessions.1, "019fdf1d-1111-4222-8333-0123456789ac");
        assert_ne!(sessions.0, sessions.1);
        assert!(!first.is_finished() && !second.is_finished());
        std::fs::write(release, b"release").unwrap();
        assert!(first.await.unwrap().unwrap().status.is_success());
        assert!(second.await.unwrap().unwrap().status.is_success());
    }

    #[tokio::test]
    async fn resume_rejects_an_untrusted_session_identifier_before_spawn() {
        let runtime = CodexAgentRuntime::new("/nonexistent/codex", vec![agent(false)]);
        let error = runtime
            .resume(request(), "--last")
            .await
            .expect_err("an option-like session id must be refused");
        assert!(matches!(
            error,
            AgentRuntimeError::InvalidProviderSessionId(value) if value == "--last"
        ));
    }

    /// Every `-c` key must be one the CLI actually accepts.
    ///
    /// This is pinned because an unrecognised override is not ignored — it
    /// aborts the run before the model is reached. The first draft of this
    /// file passed `skills.enabled=false`, which reads as obvious and does not
    /// exist, and it would have failed every task on this backend.
    #[tokio::test]
    async fn only_verified_config_keys_are_passed() {
        // Verified against `codex exec --strict-config` on 2026-08-08.
        const VERIFIED: &[&str] = &["features.chronicle", "suppress_unstable_features_warning"];
        for arg in quiet_config_args().iter().filter(|a| a.contains('=')) {
            let key = arg.split('=').next().unwrap();
            assert!(
                VERIFIED.contains(&key),
                "`{key}` was never checked against the CLI"
            );
        }
    }

    #[tokio::test]
    async fn a_missing_executable_is_unavailable_not_an_error() {
        let runtime = CodexAgentRuntime::new("/nonexistent/codex", vec![agent(false)]);
        let availability = runtime.availability(&AgentId("scout".into())).await;
        assert!(!availability.available);
        // Unavailability is what lets the caller fall back to Claude; it must
        // not be reported as a task failure.
        assert!(availability.error.unwrap().contains("no codex executable"));
    }

    #[test]
    fn discovery_uses_user_local_bin_when_finder_path_omits_it() {
        let directory = tempfile::tempdir().unwrap();
        let bin = directory.path().join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("codex"), "test").unwrap();
        let discovered = CodexAgentRuntime::discover_in(
            Some(std::ffi::OsStr::new("/usr/bin:/bin")),
            Some(directory.path()),
        );
        assert_eq!(discovered, Some(bin.join("codex")));
    }

    #[tokio::test]
    async fn a_duplicate_task_id_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        // Sleeps so the first task is still active when the second arrives.
        let exe = fake_codex(dir.path(), "exec sleep 5");
        let runtime = Arc::new(CodexAgentRuntime::new(exe, vec![agent(false)]));

        let first = {
            let runtime = Arc::clone(&runtime);
            tokio::spawn(async move { runtime.execute(request()).await })
        };
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let second = runtime.execute(request()).await;
        assert!(matches!(
            second,
            Err(AgentRuntimeError::DuplicateTask(id)) if id == "t1"
        ));
        let _ = first.await;
    }

    #[tokio::test]
    async fn a_slow_worker_times_out_rather_than_hanging() {
        let dir = tempfile::tempdir().unwrap();
        let exe = fake_codex(dir.path(), "exec sleep 5");
        let runtime = CodexAgentRuntime::new(exe, vec![agent(false)]);
        let mut slow = request();
        slow.timeout_seconds = Some(1);
        let result = runtime.execute(slow).await.unwrap();
        assert_eq!(result.status, AgentTaskStatus::TimedOut);
    }

    /// Drives the real `codex` binary against his real Pro plan.
    ///
    /// Ignored by default because it costs allowance and needs a login, but it
    /// is the only test that proves the argv is one the CLI accepts — the fake
    /// binary above would happily ignore a flag that does not exist. Run with
    /// `cargo test -p eevee-agents -- --ignored live_codex`.
    #[tokio::test]
    #[ignore = "spends the owner's Codex allowance; run deliberately"]
    async fn live_codex_answers_a_real_task() {
        let Some(exe) = CodexAgentRuntime::discover() else {
            panic!("no codex on PATH");
        };
        let runtime = CodexAgentRuntime::new(exe, vec![agent(false)]);
        let mut task = request();
        task.objective = "Reply with exactly the word: pong".into();
        task.timeout_seconds = Some(120);

        let result = runtime.execute(task).await.expect("the task ran");
        assert_eq!(
            result.status,
            AgentTaskStatus::Completed,
            "error: {:?}, output: {:?}",
            result.error,
            result.output
        );
        assert!(
            result
                .output
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .contains("pong"),
            "unexpected answer: {:?}",
            result.output
        );
    }

    #[tokio::test]
    async fn cancelling_an_unknown_task_is_false_not_an_error() {
        let runtime = CodexAgentRuntime::new("/nonexistent/codex", vec![agent(false)]);
        assert!(!runtime.cancel("never-started").await.unwrap());
    }

    #[tokio::test]
    async fn a_cancelled_task_reports_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let exe = fake_codex(dir.path(), "exec sleep 5");
        let runtime = Arc::new(CodexAgentRuntime::new(exe, vec![agent(false)]));
        let task = {
            let runtime = Arc::clone(&runtime);
            tokio::spawn(async move { runtime.execute(request()).await })
        };
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(runtime.cancel("t1").await.unwrap());
        let result = task.await.unwrap().unwrap();
        assert_eq!(result.status, AgentTaskStatus::Cancelled);
        assert!(result.error.is_none());
    }
}
