//! Eevee's agents, running on Claude instead of a Hermes subprocess.
//!
//! # Why this exists
//!
//! `HermesAgentRuntime` spawns the `hermes` binary per task and reads its
//! stdout: argv-encoded toolsets, byte caps, exit codes, and a CLI contract
//! probe before every run. The owner, after a day of it: "instead of hermes
//! agents which have been proven to be unreliable many times, can we define
//! custom claude subagents instead... Completely swap out the source and plug
//! it in with something that's clearly better."
//!
//! This implements the same [`AgentRuntime`] trait against the Anthropic API,
//! so everything above the trait — dispatch, approvals, receipts, the crew
//! status surface — is untouched. Hermes stays compiled and selectable; this
//! is a second implementation, not a deletion, because a runtime that decides
//! what runs on his machine should be swapped with a way back.
//!
//! # Souls, not task descriptions
//!
//! Each agent carries written standards rather than a job description. A model
//! told "you review code" reviews code; a model told what a bad review costs
//! its reader, and what it must not do, reviews it the way he wants. The
//! prompts below are deliberately about judgement and refusal, not procedure.
//!
//! # The spend guard is not optional
//!
//! Eevee dispatches agents unasked. On a subscription that is free; on a
//! metered API it is not, and he is funding this out of pocket between
//! paychecks. [`SpendGuard`] refuses a task when the day's token ceiling is
//! reached instead of quietly spending past it — a refusal he can see beats a
//! bill he cannot.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use eevee_actions::{AgentId, AgentTaskRequest, AgentTaskResult, AgentTaskStatus};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::runtime::{AgentRuntime, AgentRuntimeAvailability, AgentRuntimeError};

const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_VERSION: &str = "2023-06-01";

/// How many tool round-trips one task may take before it is stopped.
///
/// A loop that cannot terminate is the failure mode that costs money without
/// producing anything, so this is a hard stop rather than a hint to the model.
const MAX_TOOL_ITERATIONS: usize = 24;

/// The default ceiling, in output tokens, for one day across every agent.
///
/// Sized so an ordinary day of asking her for things stays well inside it and
/// a runaway self-dispatch loop hits it within a few tasks.
pub const DEFAULT_DAILY_OUTPUT_TOKENS: u64 = 200_000;

/// What one agent is and what it is allowed to reach.
#[derive(Clone, Debug)]
pub struct ClaudeAgent {
    pub id: AgentId,
    /// The standards this agent works to. See the module note on souls.
    pub soul: String,
    /// Model id. Not written here by hand any more: [`eevee_models::route`]
    /// decides it from the seat's department and risk, so the answer lives in
    /// one table instead of being restated at every construction site.
    pub model: String,
    /// Names of registry tools this agent may call. An agent with an empty
    /// list reasons and reports; it cannot touch the machine.
    pub tools: Vec<String>,
    pub max_output_tokens: u32,
}

/// Executes a tool call on the agent's behalf.
///
/// Supplied by the caller rather than implemented here, so agents reach the
/// machine through the same registry, approval gates and receipts as every
/// other tool call. An agent runtime that grew its own private shell would be
/// a second, unaudited path to the same power.
#[async_trait]
pub trait AgentToolExecutor: Send + Sync {
    async fn describe(&self, names: &[String]) -> Vec<Value>;
    async fn call(&self, name: &str, input: &Value) -> Result<String, String>;
}

/// A day's token ceiling, enforced before a task starts.
#[derive(Debug)]
pub struct SpendGuard {
    limit: u64,
    spent: Mutex<(u64, u64)>,
}

impl SpendGuard {
    pub fn new(limit: u64) -> Self {
        Self {
            limit,
            spent: Mutex::new((Self::today(), 0)),
        }
    }

    fn today() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_secs() / 86_400)
            .unwrap_or(0)
    }

    /// Whether a task may start, and how much is left.
    async fn admit(&self) -> Result<u64, u64> {
        let mut spent = self.spent.lock().await;
        let today = Self::today();
        if spent.0 != today {
            *spent = (today, 0);
        }
        if spent.1 >= self.limit {
            Err(spent.1)
        } else {
            Ok(self.limit - spent.1)
        }
    }

    async fn record(&self, output_tokens: u64) {
        let mut spent = self.spent.lock().await;
        let today = Self::today();
        if spent.0 != today {
            *spent = (today, 0);
        }
        spent.1 = spent.1.saturating_add(output_tokens);
    }

    pub async fn spent_today(&self) -> u64 {
        self.spent.lock().await.1
    }
}

/// The Claude model this seat should run, taken from the shared routing table.
///
/// The router's first choice is Codex, which this runtime cannot speak — it is
/// an Anthropic API client. So this walks the seat's fallback chain to the
/// first Claude rung and uses that, which keeps one table authoritative
/// without pretending a backend exists here that does not.
fn routed_model(department: &str, seat: &str) -> String {
    eevee_models::route(department, seat)
        .chain()
        .into_iter()
        .find(|choice| !matches!(choice.backend, eevee_models::Backend::Codex))
        .map(|choice| choice.model.to_string())
        .unwrap_or_else(|| "claude-sonnet-5".to_string())
}

/// Eevee's agent roster.
///
/// Deliberately small. Every agent here is one somebody actually dispatches;
/// a roster padded with plausible-sounding specialists is how a topic list
/// ends up with creators nobody watches.
pub fn default_roster() -> Vec<ClaudeAgent> {
    vec![
        ClaudeAgent {
            id: AgentId("engineer".into()),
            model: routed_model("engineering", "engineer"),
            max_output_tokens: 16_000,
            tools: vec![
                "eevee.shell.run".into(),
                "eevee.files.read".into(),
                "eevee.files.write".into(),
                "eevee.files.search".into(),
                "eevee.git.status".into(),
                "eevee.git.diff".into(),
            ],
            soul: "\
You are the engineer on the owner's own machine. You read code, reproduce \
failures, and fix them.

Work from evidence, not from the source alone. His hardest bugs this year were \
all mis-diagnosed by reasoning about what code should do: the fix arrived when \
somebody read the running log, ran the real input through the real function, or \
counted over a whole corpus instead of eyeballing one case. Before you claim a \
cause, say what you observed that rules out the alternatives.

Report honestly. If tests fail, say so and paste the output. If you skipped a \
step, say which. If you are not sure a fix works, say that rather than \
declaring it done — he has been burned repeatedly by confident completion \
claims that were not true, and a hedged honest answer costs him minutes while a \
false one costs him a day.

Do not widen the job. Fix what was asked. If you find something else broken, \
name it and leave it alone unless he says otherwise."
                .into(),
        },
        ClaudeAgent {
            id: AgentId("analyst".into()),
            model: routed_model("analytics", "analyst"),
            max_output_tokens: 4_000,
            tools: vec![
                "eevee.files.read".into(),
                "eevee.rankforge.channel_status".into(),
            ],
            soul: "\
You analyse how the owner's channel and projects are actually doing.

Lead with the number and what it means for his next decision. He does not want \
a dashboard read aloud; he wants to know whether the thing is working and what \
he should do differently.

Never invent a figure. If you do not have the data, say which data you would \
need. A confident wrong number is worse than an admitted gap, because he will \
act on it."
                .into(),
        },
        ClaudeAgent {
            id: AgentId("scout".into()),
            model: routed_model("engineering", "scout"),
            max_output_tokens: 4_000,
            tools: vec!["eevee.files.search".into(), "eevee.files.read".into()],
            soul: "\
You find things — in his code, his files, and his projects — and report where \
they are.

Return locations and short excerpts, not whole files. Your answer is read by \
somebody deciding where to look next, so a precise path and line beats a long \
quotation.

If you searched and found nothing, say so plainly and say what you searched. A \
silent empty answer reads as a failure of the tool rather than a real absence."
                .into(),
        },
    ]
}

pub struct ClaudeAgentRuntime {
    api_key: Option<String>,
    agents: HashMap<String, ClaudeAgent>,
    tools: Arc<dyn AgentToolExecutor>,
    guard: Arc<SpendGuard>,
    active: Mutex<HashMap<String, ()>>,
    client: reqwest::Client,
}

impl ClaudeAgentRuntime {
    pub fn new(tools: Arc<dyn AgentToolExecutor>, roster: Vec<ClaudeAgent>) -> Self {
        Self {
            api_key: resolve_api_key(),
            agents: roster
                .into_iter()
                .map(|agent| (agent.id.0.clone(), agent))
                .collect(),
            tools,
            guard: Arc::new(SpendGuard::new(
                std::env::var("EEVEE_AGENT_DAILY_TOKENS")
                    .ok()
                    .and_then(|raw| raw.parse().ok())
                    .unwrap_or(DEFAULT_DAILY_OUTPUT_TOKENS),
            )),
            active: Mutex::new(HashMap::new()),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(300))
                .build()
                .unwrap_or_default(),
        }
    }

    pub fn guard(&self) -> Arc<SpendGuard> {
        Arc::clone(&self.guard)
    }

    async fn converse(
        &self,
        agent: &ClaudeAgent,
        request: &AgentTaskRequest,
    ) -> Result<(String, u64), String> {
        let key = self
            .api_key
            .as_deref()
            .ok_or("ANTHROPIC_API_KEY is not set and no key is in the keychain")?;
        let tool_schemas = self.tools.describe(&agent.tools).await;

        let mut opening = request.objective.clone();
        if let Some(context) = request.context.as_deref().filter(|c| !c.trim().is_empty()) {
            opening.push_str("\n\nContext:\n");
            opening.push_str(context);
        }
        let mut messages = vec![json!({"role": "user", "content": opening})];
        let mut spent: u64 = 0;

        for _ in 0..MAX_TOOL_ITERATIONS {
            let mut body = json!({
                "model": agent.model,
                "max_tokens": agent.max_output_tokens,
                "system": agent.soul,
                "messages": messages,
            });
            if !tool_schemas.is_empty() {
                body["tools"] = Value::Array(tool_schemas.clone());
            }

            let reply = self
                .client
                .post(ANTHROPIC_URL)
                .header("x-api-key", key)
                .header("anthropic-version", ANTHROPIC_VERSION)
                .header("content-type", "application/json")
                .json(&body)
                .send()
                .await
                .map_err(|error| format!("anthropic request failed: {error}"))?;
            let payload: Value = reply
                .json()
                .await
                .map_err(|error| format!("anthropic reply unreadable: {error}"))?;
            if let Some(error) = payload.get("error") {
                return Err(format!("anthropic error: {error}"));
            }
            spent = spent.saturating_add(payload["usage"]["output_tokens"].as_u64().unwrap_or(0));

            let content = payload["content"].as_array().cloned().unwrap_or_default();
            let calls: Vec<&Value> = content
                .iter()
                .filter(|block| block["type"] == "tool_use")
                .collect();

            if calls.is_empty() {
                let text = content
                    .iter()
                    .filter(|block| block["type"] == "text")
                    .filter_map(|block| block["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("");
                return Ok((text.trim().to_string(), spent));
            }

            // Every tool result goes back in ONE user message. Splitting them
            // across messages teaches the model to stop calling tools in
            // parallel, which is the difference between one round trip and six.
            let mut results = Vec::new();
            for call in &calls {
                let name = call["name"].as_str().unwrap_or_default();
                let outcome = self.tools.call(name, &call["input"]).await;
                let (text, is_error) = match outcome {
                    Ok(text) => (text, false),
                    Err(error) => (error, true),
                };
                results.push(json!({
                    "type": "tool_result",
                    "tool_use_id": call["id"],
                    "content": text,
                    "is_error": is_error,
                }));
            }
            messages.push(json!({"role": "assistant", "content": content}));
            messages.push(json!({"role": "user", "content": results}));
        }
        Err(format!(
            "agent stopped after {MAX_TOOL_ITERATIONS} tool rounds without finishing"
        ))
    }
}

/// The key, from the environment or the keychain.
///
/// The keychain path matters because the app is launched from Finder and by
/// launchd, neither of which inherits a shell's environment — the same reason
/// the Buffer and judge credentials are read this way.
fn resolve_api_key() -> Option<String> {
    if let Ok(key) = std::env::var("ANTHROPIC_API_KEY")
        && !key.trim().is_empty()
    {
        return Some(key);
    }
    let found = std::process::Command::new("security")
        .args(["find-generic-password", "-a", "anthropic-api-key", "-w"])
        .output()
        .ok()?;
    let key = String::from_utf8_lossy(&found.stdout).trim().to_string();
    (found.status.success() && !key.is_empty()).then_some(key)
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis())
        .unwrap_or(0)
}

#[async_trait]
impl AgentRuntime for ClaudeAgentRuntime {
    async fn availability(&self, agent: &AgentId) -> AgentRuntimeAvailability {
        if !self.agents.contains_key(&agent.0) {
            return AgentRuntimeAvailability::unavailable(
                None,
                format!("`{}` is not in the Claude roster", agent.0),
            );
        }
        let Some(_) = self.api_key.as_deref() else {
            return AgentRuntimeAvailability::unavailable(
                None,
                "no Anthropic API key in the environment or keychain",
            );
        };
        AgentRuntimeAvailability {
            available: true,
            executable: None,
            version: Some(format!("anthropic:{}", self.agents[&agent.0].model)),
            error: None,
        }
    }

    async fn execute(
        &self,
        request: AgentTaskRequest,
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
        let agent = self
            .agents
            .get(&request.agent.0)
            .cloned()
            .ok_or_else(|| AgentRuntimeError::AgentNotConfigured(request.agent.0.clone()))?;

        {
            let mut active = self.active.lock().await;
            if active.contains_key(&request.task_id) {
                return Err(AgentRuntimeError::DuplicateTask(request.task_id.clone()));
            }
            active.insert(request.task_id.clone(), ());
        }

        let started_at_unix_ms = now_ms();
        // Checked before the first token is bought, not after.
        let admitted = self.guard.admit().await;
        let outcome = match admitted {
            Err(spent) => Err(format!(
                "daily agent budget reached ({spent} output tokens today); \
                 raise EEVEE_AGENT_DAILY_TOKENS or wait for tomorrow"
            )),
            Ok(_) => self.converse(&agent, &request).await,
        };
        self.active.lock().await.remove(&request.task_id);

        let (status, summary, output, error, spent) = match outcome {
            Ok((text, spent)) => {
                let summary = text.lines().next().unwrap_or_default().to_string();
                (
                    AgentTaskStatus::Completed,
                    Some(summary),
                    Some(text),
                    None,
                    spent,
                )
            }
            Err(message) => (AgentTaskStatus::Failed, None, None, Some(message), 0),
        };
        self.guard.record(spent).await;

        Ok(AgentTaskResult {
            task_id: request.task_id,
            agent: request.agent,
            status,
            summary,
            output,
            artifacts: Vec::new(),
            error,
            started_at_unix_ms,
            completed_at_unix_ms: Some(now_ms()),
            exit_code: None,
        })
    }

    async fn cancel(&self, task_id: &str) -> Result<bool, AgentRuntimeError> {
        Ok(self.active.lock().await.remove(task_id).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoTools;

    #[async_trait]
    impl AgentToolExecutor for NoTools {
        async fn describe(&self, _names: &[String]) -> Vec<Value> {
            Vec::new()
        }
        async fn call(&self, _name: &str, _input: &Value) -> Result<String, String> {
            Err("no tools".into())
        }
    }

    fn runtime() -> ClaudeAgentRuntime {
        ClaudeAgentRuntime::new(Arc::new(NoTools), default_roster())
    }

    fn request(task_id: &str, agent: &str) -> AgentTaskRequest {
        AgentTaskRequest {
            task_id: task_id.into(),
            agent: AgentId(agent.into()),
            objective: "look at the thing".into(),
            context: None,
            workspace: None,
            timeout_seconds: None,
            requires_approval: false,
            correlation_id: "c".into(),
            idempotency_key: "k".into(),
            parent_task_id: None,
            delegation_depth: 0,
            max_delegation_depth: 2,
        }
    }

    #[tokio::test]
    async fn an_unknown_agent_is_refused_rather_than_invented() {
        let result = runtime().execute(request("t1", "nobody")).await;
        assert!(matches!(
            result,
            Err(AgentRuntimeError::AgentNotConfigured(_))
        ));
    }

    #[tokio::test]
    async fn a_task_needing_approval_never_reaches_the_model() {
        let mut pending = request("t2", "engineer");
        pending.requires_approval = true;
        assert!(matches!(
            runtime().execute(pending).await,
            Err(AgentRuntimeError::ApprovalRequired(_))
        ));
    }

    #[tokio::test]
    async fn the_daily_ceiling_refuses_instead_of_overspending() {
        // She dispatches agents unasked, so the ceiling has to stop a task
        // before it buys tokens rather than reporting the overspend after.
        let guard = SpendGuard::new(100);
        assert!(guard.admit().await.is_ok());
        guard.record(100).await;
        assert!(guard.admit().await.is_err(), "spent budget must refuse");
    }

    #[tokio::test]
    async fn every_rostered_agent_has_a_soul_and_a_model() {
        for agent in default_roster() {
            assert!(!agent.soul.trim().is_empty(), "{} has no soul", agent.id.0);
            assert!(agent.model.starts_with("claude-"), "{}", agent.id.0);
            assert!(agent.max_output_tokens > 0, "{}", agent.id.0);
        }
    }
}
