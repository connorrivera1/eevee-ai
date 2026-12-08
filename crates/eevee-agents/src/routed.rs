//! One agent task, tried across backends until one of them can take it.
//!
//! # What "fallback" has to mean here
//!
//! The failure this exists for is specific and he has hit it repeatedly: the
//! Nous account empties, every dispatched deputy dies on an HTTP 402 within
//! the same minute, and Eevee carries on talking because her voice rides a
//! different subscription. A fleet with one funding source does not degrade —
//! it stops.
//!
//! So a fallback that is only a comment is worthless, and so is one that
//! retries the same account. [`RoutedAgentRuntime`] holds an *ordered chain*
//! of backends that fail independently — Codex on the Pro plan, then the
//! `claude` CLI on the Max subscription, then the metered API last — and walks
//! it until one accepts the work.
//!
//! # What counts as "try the next one"
//!
//! Only conditions that another backend could plausibly survive:
//!
//!   * the backend reports itself unavailable (no CLI, no key, not rostered),
//!   * the spawn or the transport failed,
//!   * the task came back failed with an error that reads like exhaustion.
//!
//! A task that *ran* and came back with an honest answer is finished, even if
//! the answer is "I could not do this". Re-running it elsewhere would spend a
//! second account to get the same reply, and worse, a task with side effects
//! would perform them twice. Cancellation and timeouts are terminal for the
//! same reason: the owner asked for the stop, or the work genuinely took too
//! long, and neither is fixed by changing model.

use std::sync::Arc;

use async_trait::async_trait;
use eevee_actions::{AgentId, AgentTaskRequest, AgentTaskResult, AgentTaskStatus};
use tokio::sync::Mutex;

use crate::runtime::{AgentRuntime, AgentRuntimeAvailability, AgentRuntimeError};

/// One rung of the chain.
pub struct Backend {
    /// A stable name for the receipt: `codex:gpt-5.6-terra`, `claude-cli`.
    pub label: String,
    pub runtime: Arc<dyn AgentRuntime>,
}

impl Backend {
    pub fn new(label: impl Into<String>, runtime: Arc<dyn AgentRuntime>) -> Self {
        Self {
            label: label.into(),
            runtime,
        }
    }
}

/// Tries each backend in order and reports which one did the work.
pub struct RoutedAgentRuntime {
    chain: Vec<Backend>,
    /// Which backend is currently carrying each active task, so a cancel
    /// reaches the process that actually exists.
    routed: Arc<Mutex<std::collections::HashMap<String, usize>>>,
}

impl RoutedAgentRuntime {
    /// # Panics
    ///
    /// If the chain is empty. A router with nothing to route to is a silent
    /// hole in dispatch, and failing at construction is the only place it is
    /// cheap to notice.
    pub fn new(chain: Vec<Backend>) -> Self {
        assert!(
            !chain.is_empty(),
            "a routed runtime needs at least one backend"
        );
        Self {
            chain,
            routed: Arc::new(Mutex::new(std::collections::HashMap::new())),
        }
    }

    pub fn labels(&self) -> Vec<&str> {
        self.chain.iter().map(|b| b.label.as_str()).collect()
    }
}

/// Whether this error is worth trying another backend for.
pub fn is_worth_retrying(error: &AgentRuntimeError) -> bool {
    match error {
        // The backend cannot run this at all — exactly what the next rung is
        // for.
        AgentRuntimeError::AgentNotConfigured(_)
        | AgentRuntimeError::ExecutableUnavailable(_)
        | AgentRuntimeError::CliContractUnavailable(_)
        | AgentRuntimeError::Spawn(_) => true,

        // The request itself is malformed, or the caller broke a rule. Every
        // backend will reject it identically; walking the chain would just
        // produce the same refusal three times and hide the real cause behind
        // whichever one spoke last.
        _ => false,
    }
}

/// Whether a *completed* run failed because this backend could not carry it.
///
/// Deliberately conservative. A wrong guess here does not fail safe: it
/// re-runs a job that already ran, on a second subscription, and if the job
/// touched anything it touches it twice.  Account exhaustion and a client too
/// old to understand its configured model happen before a useful completion,
/// so they belong with unavailable backends rather than with a failed task.
pub fn reads_as_exhaustion(result: &AgentTaskResult) -> bool {
    if result.status != AgentTaskStatus::Failed {
        return false;
    }
    let Some(error) = result.error.as_deref() else {
        return false;
    };
    let error = error.to_ascii_lowercase();
    [
        "rate limit",
        "rate_limit",
        "quota",
        "usage limit",
        "429",
        "402",
        "insufficient credit",
        "credit balance",
        "payment required",
        "authentication",
        "not logged in",
        "unauthorized",
        "401",
        // Codex 0.142.x accepted the executable check but rejected every
        // GPT-5.6 worker with this message.  Retrying the same old binary as
        // a new goal only burns its whole retry budget; another configured
        // backend is the correct fallback while the CLI is upgraded.
        "requires a newer version of codex",
        "model metadata for",
        "configured model is unavailable",
        "model is unavailable",
        "unsupported model",
        "unknown model",
        "model_not_found",
    ]
    .iter()
    .any(|marker| error.contains(marker))
}

#[async_trait]
impl AgentRuntime for RoutedAgentRuntime {
    /// Available if *any* rung is. The chain exists so one dead account is not
    /// an outage, and reporting the fleet down because the first choice is
    /// down would reintroduce exactly that.
    async fn availability(&self, agent: &AgentId) -> AgentRuntimeAvailability {
        let mut last_error = None;
        for backend in &self.chain {
            let availability = backend.runtime.availability(agent).await;
            if availability.available {
                return AgentRuntimeAvailability {
                    version: Some(match availability.version {
                        Some(version) => format!("{} ({version})", backend.label),
                        None => backend.label.clone(),
                    }),
                    ..availability
                };
            }
            last_error = availability
                .error
                .map(|e| format!("{}: {e}", backend.label));
        }
        AgentRuntimeAvailability::unavailable(
            None,
            last_error.unwrap_or_else(|| "no backend is available".into()),
        )
    }

    async fn execute(
        &self,
        request: AgentTaskRequest,
    ) -> Result<AgentTaskResult, AgentRuntimeError> {
        let mut attempts: Vec<String> = Vec::new();
        let mut last_error: Option<AgentRuntimeError> = None;

        for (index, backend) in self.chain.iter().enumerate() {
            let availability = backend.runtime.availability(&request.agent).await;
            if !availability.available {
                attempts.push(format!(
                    "{} unavailable ({})",
                    backend.label,
                    availability.error.as_deref().unwrap_or("no reason given")
                ));
                continue;
            }

            self.routed
                .lock()
                .await
                .insert(request.task_id.clone(), index);

            match backend.runtime.execute(request.clone()).await {
                Ok(result) => {
                    let exhausted = reads_as_exhaustion(&result);
                    if !exhausted {
                        self.routed.lock().await.remove(&request.task_id);
                        return Ok(annotate(result, &backend.label, &attempts));
                    }
                    attempts.push(format!(
                        "{} exhausted ({})",
                        backend.label,
                        result.error.as_deref().unwrap_or("no reason given")
                    ));
                }
                Err(error) => {
                    if !is_worth_retrying(&error) {
                        self.routed.lock().await.remove(&request.task_id);
                        return Err(error);
                    }
                    attempts.push(format!("{} errored ({error})", backend.label));
                    last_error = Some(error);
                }
            }
        }

        self.routed.lock().await.remove(&request.task_id);

        // Nothing took it. Say so with the whole trail, because "the agent
        // failed" with one backend's message is how a billing outage gets
        // mistaken for a broken agent.
        Err(AgentRuntimeError::ExecutableUnavailable(format!(
            "no backend could run `{}`: {}{}",
            request.agent.0,
            attempts.join("; "),
            last_error
                .map(|e| format!("; last error: {e}"))
                .unwrap_or_default()
        )))
    }

    async fn cancel(&self, task_id: &str) -> Result<bool, AgentRuntimeError> {
        let index = self.routed.lock().await.get(task_id).copied();
        match index {
            Some(index) => self.chain[index].runtime.cancel(task_id).await,
            // Not routed yet, or already finished. Ask everyone rather than
            // reporting a false negative: a cancel that silently does nothing
            // leaves a worker running on his machine.
            None => {
                let mut cancelled = false;
                for backend in &self.chain {
                    cancelled |= backend.runtime.cancel(task_id).await.unwrap_or(false);
                }
                Ok(cancelled)
            }
        }
    }

    async fn worker_process_id(&self, task_id: &str) -> Option<u32> {
        let index = (*self.routed.lock().await).get(task_id).copied()?;
        self.chain[index].runtime.worker_process_id(task_id).await
    }
}

/// Records which backend ran the job, and what was tried first.
///
/// This lands in the summary rather than a log file because the owner reads
/// receipts. "Ran on the fallback" is the early warning that an account is
/// dry, and it is worthless if he has to go looking for it.
fn annotate(mut result: AgentTaskResult, label: &str, attempts: &[String]) -> AgentTaskResult {
    let note = if attempts.is_empty() {
        format!("ran on {label}")
    } else {
        format!("ran on {label} after {}", attempts.join("; "))
    };
    result.summary = Some(match result.summary {
        Some(existing) if !existing.trim().is_empty() => format!("{existing} · {note}"),
        _ => note,
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A backend that reports a fixed availability and a fixed outcome.
    struct Fake {
        available: bool,
        outcome: Mutex<Option<Result<AgentTaskResult, AgentRuntimeError>>>,
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Fake {
        fn new(
            available: bool,
            outcome: Result<AgentTaskResult, AgentRuntimeError>,
        ) -> (Arc<Self>, Arc<std::sync::atomic::AtomicUsize>) {
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            (
                Arc::new(Self {
                    available,
                    outcome: Mutex::new(Some(outcome)),
                    calls: Arc::clone(&calls),
                }),
                calls,
            )
        }
    }

    #[async_trait]
    impl AgentRuntime for Fake {
        async fn availability(&self, _agent: &AgentId) -> AgentRuntimeAvailability {
            if self.available {
                AgentRuntimeAvailability {
                    available: true,
                    executable: None,
                    version: None,
                    error: None,
                }
            } else {
                AgentRuntimeAvailability::unavailable(None, "not today")
            }
        }

        async fn execute(
            &self,
            _request: AgentTaskRequest,
        ) -> Result<AgentTaskResult, AgentRuntimeError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.outcome
                .lock()
                .await
                .take()
                .unwrap_or_else(|| Err(AgentRuntimeError::Spawn("called twice".into())))
        }

        async fn cancel(&self, _task_id: &str) -> Result<bool, AgentRuntimeError> {
            Ok(false)
        }
    }

    fn ok(status: AgentTaskStatus, error: Option<&str>) -> AgentTaskResult {
        AgentTaskResult {
            task_id: "t1".into(),
            agent: AgentId("scout".into()),
            status,
            summary: None,
            output: Some("an answer".into()),
            artifacts: Vec::new(),
            error: error.map(str::to_string),
            started_at_unix_ms: 0,
            completed_at_unix_ms: Some(1),
            exit_code: Some(0),
        }
    }

    fn request() -> AgentTaskRequest {
        AgentTaskRequest {
            task_id: "t1".into(),
            agent: AgentId("scout".into()),
            objective: "do the thing".into(),
            context: None,
            workspace: None,
            timeout_seconds: Some(5),
            requires_approval: false,
            correlation_id: "c".into(),
            idempotency_key: "k".into(),
            parent_task_id: None,
            delegation_depth: 0,
            max_delegation_depth: 2,
        }
    }

    #[tokio::test]
    async fn the_first_available_backend_does_the_work() {
        let (first, first_calls) = Fake::new(true, Ok(ok(AgentTaskStatus::Completed, None)));
        let (second, second_calls) = Fake::new(true, Ok(ok(AgentTaskStatus::Completed, None)));
        let routed = RoutedAgentRuntime::new(vec![
            Backend::new("codex", first),
            Backend::new("claude-cli", second),
        ]);

        let result = routed.execute(request()).await.unwrap();
        assert_eq!(result.status, AgentTaskStatus::Completed);
        assert_eq!(first_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(
            second_calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "the fallback ran even though the primary succeeded"
        );
        assert!(result.summary.unwrap().contains("ran on codex"));
    }

    /// The 402 that took the whole fleet down is the reason this crate exists.
    #[tokio::test]
    async fn an_exhausted_account_falls_through_to_the_next() {
        let (first, _) = Fake::new(
            true,
            Ok(ok(
                AgentTaskStatus::Failed,
                Some("HTTP 402: credit balance too low"),
            )),
        );
        let (second, second_calls) = Fake::new(true, Ok(ok(AgentTaskStatus::Completed, None)));
        let routed = RoutedAgentRuntime::new(vec![
            Backend::new("codex", first),
            Backend::new("claude-cli", second),
        ]);

        let result = routed.execute(request()).await.unwrap();
        assert_eq!(result.status, AgentTaskStatus::Completed);
        assert_eq!(second_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        // And the receipt says so, so a dry account is visible before it is a
        // mystery.
        let summary = result.summary.unwrap();
        assert!(summary.contains("ran on claude-cli"), "{summary}");
        assert!(summary.contains("codex exhausted"), "{summary}");
    }

    #[tokio::test]
    async fn an_incompatible_codex_cli_falls_through_without_repeating_the_goal() {
        // This is a backend capability failure, not evidence that the worker
        // reached the task and found a bad route.  The old behavior reported
        // it as a normal failed deputy, then the minute retry loop launched
        // the same incompatible client three more times.
        let (first, _) = Fake::new(
            true,
            Ok(ok(
                AgentTaskStatus::Failed,
                Some(
                    "The 'gpt-5.6-terra' model requires a newer version of Codex. \
                     Please upgrade to the latest app or CLI and try again.",
                ),
            )),
        );
        let (second, second_calls) = Fake::new(true, Ok(ok(AgentTaskStatus::Completed, None)));
        let routed = RoutedAgentRuntime::new(vec![
            Backend::new("codex", first),
            Backend::new("claude-cli", second),
        ]);

        let result = routed.execute(request()).await.unwrap();
        assert_eq!(result.status, AgentTaskStatus::Completed);
        assert_eq!(second_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(
            result
                .summary
                .as_deref()
                .is_some_and(|summary| summary.contains("codex exhausted")),
            "the fallback receipt must preserve why Codex was skipped"
        );
    }

    #[tokio::test]
    async fn an_unavailable_backend_is_skipped_without_being_called() {
        let (first, first_calls) = Fake::new(false, Ok(ok(AgentTaskStatus::Completed, None)));
        let (second, _) = Fake::new(true, Ok(ok(AgentTaskStatus::Completed, None)));
        let routed = RoutedAgentRuntime::new(vec![
            Backend::new("codex", first),
            Backend::new("claude-cli", second),
        ]);

        let result = routed.execute(request()).await.unwrap();
        assert_eq!(result.status, AgentTaskStatus::Completed);
        assert_eq!(first_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(result.summary.unwrap().contains("codex unavailable"));
    }

    /// The expensive mistake: re-running work that already ran.
    #[tokio::test]
    async fn an_honest_failure_is_final_and_is_not_retried_elsewhere() {
        let (first, _) = Fake::new(
            true,
            Ok(ok(
                AgentTaskStatus::Failed,
                Some("the tests still fail after my change"),
            )),
        );
        let (second, second_calls) = Fake::new(true, Ok(ok(AgentTaskStatus::Completed, None)));
        let routed = RoutedAgentRuntime::new(vec![
            Backend::new("codex", first),
            Backend::new("claude-cli", second),
        ]);

        let result = routed.execute(request()).await.unwrap();
        assert_eq!(result.status, AgentTaskStatus::Failed);
        assert_eq!(
            second_calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "a real failure was re-run on a second account"
        );
    }

    #[tokio::test]
    async fn a_cancelled_task_is_not_resurrected_on_the_fallback() {
        let (first, _) = Fake::new(true, Ok(ok(AgentTaskStatus::Cancelled, None)));
        let (second, second_calls) = Fake::new(true, Ok(ok(AgentTaskStatus::Completed, None)));
        let routed = RoutedAgentRuntime::new(vec![
            Backend::new("codex", first),
            Backend::new("claude-cli", second),
        ]);

        let result = routed.execute(request()).await.unwrap();
        assert_eq!(result.status, AgentTaskStatus::Cancelled);
        assert_eq!(second_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_malformed_request_fails_once_rather_than_three_times() {
        let (first, _) = Fake::new(true, Err(AgentRuntimeError::EmptyObjective));
        let (second, second_calls) = Fake::new(true, Ok(ok(AgentTaskStatus::Completed, None)));
        let routed = RoutedAgentRuntime::new(vec![
            Backend::new("codex", first),
            Backend::new("claude-cli", second),
        ]);

        let error = routed.execute(request()).await.unwrap_err();
        assert!(matches!(error, AgentRuntimeError::EmptyObjective));
        assert_eq!(second_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn when_everything_is_down_the_error_names_every_attempt() {
        let (first, _) = Fake::new(false, Ok(ok(AgentTaskStatus::Completed, None)));
        let (second, _) = Fake::new(false, Ok(ok(AgentTaskStatus::Completed, None)));
        let routed = RoutedAgentRuntime::new(vec![
            Backend::new("codex", first),
            Backend::new("claude-cli", second),
        ]);

        let error = routed.execute(request()).await.unwrap_err().to_string();
        assert!(error.contains("codex unavailable"), "{error}");
        assert!(error.contains("claude-cli unavailable"), "{error}");
    }

    #[tokio::test]
    async fn availability_survives_a_dead_primary() {
        let (first, _) = Fake::new(false, Ok(ok(AgentTaskStatus::Completed, None)));
        let (second, _) = Fake::new(true, Ok(ok(AgentTaskStatus::Completed, None)));
        let routed = RoutedAgentRuntime::new(vec![
            Backend::new("codex", first),
            Backend::new("claude-cli", second),
        ]);
        let availability = routed.availability(&AgentId("scout".into())).await;
        assert!(availability.available);
        assert_eq!(availability.version.as_deref(), Some("claude-cli"));
    }

    #[test]
    #[should_panic(expected = "at least one backend")]
    fn an_empty_chain_is_refused_at_construction() {
        let _ = RoutedAgentRuntime::new(Vec::new());
    }
}
