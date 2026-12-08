use std::path::PathBuf;

use async_trait::async_trait;
use eevee_actions::{AgentId, AgentTaskRequest, AgentTaskResult};

/// A non-secret description of whether an agent runtime can be executed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentRuntimeAvailability {
    pub available: bool,
    pub executable: Option<PathBuf>,
    pub version: Option<String>,
    pub error: Option<String>,
}

impl AgentRuntimeAvailability {
    pub fn unavailable(executable: Option<PathBuf>, error: impl Into<String>) -> Self {
        Self {
            available: false,
            executable,
            version: None,
            error: Some(error.into()),
        }
    }
}

/// Failures at the adapter boundary. Normal cancellation and timeouts are
/// returned as terminal [`AgentTaskResult`] values instead of errors.
#[derive(Debug, thiserror::Error)]
pub enum AgentRuntimeError {
    #[error("agent `{0}` has no configured runtime executable")]
    AgentNotConfigured(String),
    #[error("task id must not be empty")]
    EmptyTaskId,
    #[error("task objective must not be empty")]
    EmptyObjective,
    #[error("task id `{0}` is already active")]
    DuplicateTask(String),
    #[error("idempotency key must not be empty")]
    EmptyIdempotencyKey,
    #[error("idempotency key `{0}` is already active")]
    DuplicateIdempotencyKey(String),
    #[error("delegation depth {depth} exceeds the request limit {max_delegation_depth}")]
    RecursiveDelegation { depth: u8, max_delegation_depth: u8 },
    #[error("delegation metadata is inconsistent: {0}")]
    InvalidDelegationMetadata(String),
    #[error("task `{0}` still requires approval")]
    ApprovalRequired(String),
    #[error("task timeout must be between 1 and {max_seconds} seconds")]
    InvalidTimeout { max_seconds: u64 },
    #[error("task prompt exceeds the {max_bytes}-byte limit")]
    PromptTooLarge { max_bytes: usize },
    #[error("workspace is not an existing directory: {0}")]
    InvalidWorkspace(String),
    #[error("runtime executable is unavailable: {0}")]
    ExecutableUnavailable(String),
    #[error("runtime CLI contract is unavailable: {0}")]
    CliContractUnavailable(String),
    #[error("explicit MCP grant is invalid: {0}")]
    InvalidMcpGrant(String),
    #[error("explicit read grant is invalid: {0}")]
    InvalidReadGrant(String),
    #[error("failed to start the worker runtime: {0}")]
    Spawn(String),
    #[error("failed while waiting for the worker runtime: {0}")]
    Wait(String),
    #[error("failed to read worker {stream}: {message}")]
    ReadOutput {
        stream: &'static str,
        message: String,
    },
    #[error("worker stdout exceeded the {max_bytes}-byte limit")]
    StdoutLimitExceeded { max_bytes: usize },
    #[error("worker exited unsuccessfully (exit code {exit_code:?}): {stderr}")]
    ProcessFailed {
        exit_code: Option<i32>,
        stderr: String,
    },
    #[error("worker wrote to stderr despite a successful exit: {0}")]
    UnexpectedStderr(String),
    #[error("worker returned an invalid structured result: {0}")]
    InvalidStructuredResult(String),
    #[error("failed to create the private usage directory: {0}")]
    UsageDirectory(String),
    #[error("detached workers require a private durable-result directory: {0}")]
    DurableResultDirectory(String),
    #[error("worker usage report was invalid: {0}")]
    InvalidUsageReport(String),
    #[error("provider session id is invalid: {0}")]
    InvalidProviderSessionId(String),
    #[error("this capability cannot resume provider session `{0}`")]
    SessionResumeUnavailable(String),
}

/// Provider-neutral state for one task-scoped deep-capability execution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeepCapabilityStatus {
    pub task_id: String,
    pub active: bool,
    pub worker_process_id: Option<u32>,
    pub provider_session_id: Option<String>,
}

#[async_trait]
pub trait AgentRuntime: Send + Sync {
    /// Whether the host must place this backend in a dedicated Git worktree
    /// before any repository task starts. Backends that already provide their
    /// own typed isolation and handoff leave this false.
    fn requires_host_managed_worktree(&self) -> bool {
        false
    }

    /// Whether this backend can continue an exact durable provider session.
    fn supports_resume(&self) -> bool {
        false
    }

    /// Verifies the configured executable for a logical agent by running only
    /// the newly installed binary's advertised `--version` and `--help`
    /// commands.
    async fn availability(&self, agent: &AgentId) -> AgentRuntimeAvailability;

    /// Executes one task. Implementations must reject duplicate active tasks
    /// and recursive delegation before starting a child process.
    async fn execute(
        &self,
        request: AgentTaskRequest,
    ) -> Result<AgentTaskResult, AgentRuntimeError>;

    /// Start a task-scoped capability execution. This is the provider-neutral
    /// name used by the unified E.E.V.E.E. architecture; `execute` remains the
    /// compatibility entry point for existing callers.
    async fn start(&self, request: AgentTaskRequest) -> Result<AgentTaskResult, AgentRuntimeError> {
        self.execute(request).await
    }

    /// Continue the exact provider session recorded for an interrupted task.
    async fn resume(
        &self,
        _request: AgentTaskRequest,
        provider_session_id: &str,
    ) -> Result<AgentTaskResult, AgentRuntimeError> {
        Err(AgentRuntimeError::SessionResumeUnavailable(
            provider_session_id.to_string(),
        ))
    }

    /// Requests cancellation of an active task. Returns false if the task is
    /// not active; cancellation is idempotent for an active task.
    async fn cancel(&self, task_id: &str) -> Result<bool, AgentRuntimeError>;

    /// The process id of the child doing this task's work, once it has one.
    ///
    /// # Why the caller needs it
    ///
    /// A worker is spawned into its own process group, so killing the app does
    /// not kill the worker. When Eevee comes back she has to be able to ask
    /// whether the process behind a job she recorded is still there — the
    /// alternative, and the behaviour this exists to retire, is assuming that
    /// everything died and condemning working agents on every start.
    ///
    /// Defaulted to `None` rather than made required: an implementation that
    /// does not run child processes has no honest answer, and `None` already
    /// means "cannot tell", which the caller must treat as dead anyway.
    async fn worker_process_id(&self, _task_id: &str) -> Option<u32> {
        None
    }

    /// The durable provider session backing a live task, once known.
    async fn provider_session_id(&self, _task_id: &str) -> Option<String> {
        None
    }

    /// Inspect a task without mutating it or waiting for it to finish.
    async fn inspect(&self, task_id: &str) -> DeepCapabilityStatus {
        let worker_process_id = self.worker_process_id(task_id).await;
        let provider_session_id = self.provider_session_id(task_id).await;
        DeepCapabilityStatus {
            task_id: task_id.to_string(),
            active: worker_process_id.is_some() || provider_session_id.is_some(),
            worker_process_id,
            provider_session_id,
        }
    }

    /// Retrieve a terminal result retained by the backend, when supported.
    async fn collect(&self, _task_id: &str) -> Option<AgentTaskResult> {
        None
    }
}

/// Marker for a provider-neutral backend that exposes the complete
/// start/resume/inspect/cancel/collect task lifecycle above.
pub trait DeepCapabilityBackend: AgentRuntime {}

impl<T: AgentRuntime + ?Sized> DeepCapabilityBackend for T {}
