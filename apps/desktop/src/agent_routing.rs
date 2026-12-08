//! Task-scoped deep capability for one persistent E.E.V.E.E.
//!
//! The active desktop path constructs one provider-neutral runtime containing
//! the three logical cognition tiers. Core selects Luna, Terra, or Sol for a
//! bounded task; none of these temporary resources is user-facing identity.
//! Stored seat-routing code remains below only so pre-migration records and
//! focused compatibility tests still deserialize.

use std::sync::Arc;

use eevee_actions::AgentId;
#[cfg(test)]
use eevee_actions::{AgentTaskRequest, AgentTaskResult};
use eevee_agents::{AgentRuntime, CodexAgent, CodexAgentRuntime};
#[cfg(test)]
use eevee_agents::{AgentRuntimeAvailability, AgentRuntimeError};
use eevee_capabilities::WorkerTier;
use eevee_intelligence::DEFAULT_DEEP_CAPABILITY_PROVIDER_MODEL;
#[cfg(test)]
use eevee_models::route;
use eevee_models::{Backend, ModelChoice};
#[cfg(test)]
use std::collections::HashMap;
#[cfg(test)]
use tokio::sync::Mutex;

/// A labelled backend to try, and the runtime that would run it.
#[cfg(test)]
type Rung = (String, Arc<dyn AgentRuntime>);

/// The standards temporary deep-capability work follows when it runs on Codex.
///
/// Deliberately short and about judgement rather than procedure — the seat's
/// own soul file is loaded by the wrapper on the Claude path, and this is the
/// equivalent floor for the Codex one. The three refusals here are the ones
/// his agents have actually cost him: widening the job, claiming success
/// without checking, and reasoning about code instead of running it.
const CODEX_SOUL: &str = "\
You are temporary task-scoped compute inside one persistent E.E.V.E.E. You are \
not another assistant, employee, department, or personality. E.E.V.E.E. owns \
the relationship, memory, priorities, permissions, decisions, and final \
communication with Connor. Return evidence and a verified result to her; never \
address Connor directly and never invent authority you were not given.

Work from evidence. Read the running log, run the real input through the real \
function, count over the whole corpus. Before you claim a cause, say what you \
observed that rules out the alternatives — his most expensive bugs this year \
were all mis-diagnosed by reasoning about what the code should do.

Report honestly. If tests fail, say so and paste the output. If you skipped a \
step, say which. If you are not sure a fix works, say that rather than \
declaring it done: a hedged honest answer costs him minutes, a false confident \
one costs him a day.

Do not widen the job. Do what was asked. If you find something else broken, \
name it and leave it alone.";

pub const LUNA_CAPABILITY_AGENT_ID: &str = "eevee-capability-luna";
pub const TERRA_CAPABILITY_AGENT_ID: &str = "eevee-capability-terra";
pub const SOL_CAPABILITY_AGENT_ID: &str = "eevee-deep-capability";
/// Legacy name retained for persisted pre-tier task records and callers that
/// deliberately request the strongest generic capability.
pub const DEEP_CAPABILITY_AGENT_ID: &str = SOL_CAPABILITY_AGENT_ID;

pub const fn capability_agent_id(tier: WorkerTier) -> &'static str {
    match tier {
        WorkerTier::Luna => LUNA_CAPABILITY_AGENT_ID,
        WorkerTier::Terra => TERRA_CAPABILITY_AGENT_ID,
        WorkerTier::Sol | WorkerTier::None | WorkerTier::Local => DEEP_CAPABILITY_AGENT_ID,
    }
}

pub const fn capability_model_choice(tier: WorkerTier) -> ModelChoice {
    match tier {
        WorkerTier::Luna => ModelChoice {
            backend: Backend::Codex,
            model: "gpt-5.6-luna",
            effort: Some(eevee_models::Effort::Low),
        },
        WorkerTier::Terra => ModelChoice {
            backend: Backend::Codex,
            model: "gpt-5.6-terra",
            effort: Some(eevee_models::Effort::Medium),
        },
        WorkerTier::Sol | WorkerTier::None | WorkerTier::Local => ModelChoice {
            backend: Backend::Codex,
            model: DEFAULT_DEEP_CAPABILITY_PROVIDER_MODEL,
            effort: Some(eevee_models::Effort::High),
        },
    }
}

fn capability_agent(tier: WorkerTier) -> CodexAgent {
    CodexAgent {
        id: AgentId(capability_agent_id(tier).into()),
        soul: CODEX_SOUL.to_string(),
        choice: capability_model_choice(tier),
        may_write: true,
    }
}

/// Build the active tiered Codex capability used by the desktop.
pub fn codex_tiered_capability(executable: &std::path::Path) -> Arc<dyn AgentRuntime> {
    let sol = capability_agent(WorkerTier::Sol);
    Arc::new(
        CodexAgentRuntime::new(
            executable,
            vec![
                capability_agent(WorkerTier::Luna),
                capability_agent(WorkerTier::Terra),
                sol.clone(),
            ],
        )
        .with_default_agent(sol),
    )
}

/// Build the active Codex/Sol capability used by the desktop.
///
/// The older seat router remains below as migration compatibility for stored
/// receipts, but the installed runtime no longer activates departments or a
/// permanent worker roster. Every request is a bounded task performed for the
/// same E.E.V.E.E. identity.
pub fn codex_sol_capability(executable: &std::path::Path) -> Arc<dyn AgentRuntime> {
    let template = capability_agent(WorkerTier::Sol);
    Arc::new(CodexAgentRuntime::new(executable, Vec::new()).with_default_agent(template))
}

/// Builds the runtimes for one backend chain and picks between them per task.
#[cfg(test)]
pub struct SeatRoutedRuntime {
    /// Claude models, keyed by model id. Each is a fully configured wrapper
    /// runtime differing only in the model it hands the CLI.
    claude: HashMap<&'static str, Arc<dyn AgentRuntime>>,
    /// Codex tiers, keyed by model id.
    codex: HashMap<&'static str, Arc<dyn AgentRuntime>>,
    /// Seat id to department, read from `ROSTER.json` once.
    departments: HashMap<String, String>,
    /// Which runtime is carrying each live task, so a cancel reaches the
    /// process that exists rather than the one that was first tried.
    live: Arc<Mutex<HashMap<String, Arc<dyn AgentRuntime>>>>,
}

#[cfg(test)]
impl SeatRoutedRuntime {
    pub fn new(
        claude: HashMap<&'static str, Arc<dyn AgentRuntime>>,
        codex: HashMap<&'static str, Arc<dyn AgentRuntime>>,
        departments: HashMap<String, String>,
    ) -> Self {
        Self {
            claude,
            codex,
            departments,
            live: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Read the roster into a seat-to-department index.
    ///
    /// A roster that cannot be read is not fatal: every seat then falls to the
    /// unknown-department default, which is the middle tier on Claude. Losing
    /// the tiering is survivable; refusing to dispatch is not.
    pub fn departments_from_roster() -> HashMap<String, String> {
        let Ok(directory) = eevee_runtime::roster::default_agents_dir() else {
            return HashMap::new();
        };
        let Ok(personas) = eevee_runtime::roster::load_roster(&directory) else {
            return HashMap::new();
        };
        personas
            .into_iter()
            .map(|persona| (persona.id, persona.department))
            .collect()
    }

    fn runtime_for(&self, choice: &ModelChoice) -> Option<&Arc<dyn AgentRuntime>> {
        match choice.backend {
            Backend::Codex => self.codex.get(choice.model),
            Backend::ClaudeCli => self.claude.get(choice.model),
            // Deliberately unwired, and it has to be matched separately rather
            // than folded in with the CLI: both carry the *same model ids*, so
            // a map keyed on the model alone resolves the metered rung to the
            // subscription runtime and runs the job a third time on the
            // account that just failed it. The app has never constructed the
            // Anthropic HTTP client, and adding a paid backend to the fleet
            // should be a decision he makes out loud rather than one he
            // inherits from a lookup table.
            Backend::ClaudeApi => None,
        }
    }

    /// The ordered backends to try for this seat.
    fn chain_for(&self, agent: &AgentId) -> (Vec<Rung>, String) {
        let department = self
            .departments
            .get(&agent.0)
            .cloned()
            .unwrap_or_else(|| "unknown".to_string());
        let decision = route(&department, &agent.0);

        let mut chain = Vec::new();
        let mut seen_metered = false;
        for choice in decision.chain() {
            // Only one metered rung is worth having, and only at the end.
            if choice.backend.is_metered() {
                if seen_metered {
                    continue;
                }
                seen_metered = true;
            }
            if let Some(runtime) = self.runtime_for(&choice) {
                chain.push((choice.label(), Arc::clone(runtime)));
            }
        }
        (chain, decision.reason)
    }
}

#[async_trait::async_trait]
#[cfg(test)]
impl AgentRuntime for SeatRoutedRuntime {
    async fn availability(&self, agent: &AgentId) -> AgentRuntimeAvailability {
        let (chain, _) = self.chain_for(agent);
        let mut last = None;
        for (label, runtime) in chain {
            let availability = runtime.availability(agent).await;
            if availability.available {
                return AgentRuntimeAvailability {
                    version: Some(label),
                    ..availability
                };
            }
            last = availability.error.map(|error| format!("{label}: {error}"));
        }
        AgentRuntimeAvailability::unavailable(
            None,
            last.unwrap_or_else(|| format!("no backend is routed for `{}`", agent.0)),
        )
    }

    async fn execute(
        &self,
        request: AgentTaskRequest,
    ) -> Result<AgentTaskResult, AgentRuntimeError> {
        let (chain, reason) = self.chain_for(&request.agent);
        if chain.is_empty() {
            return Err(AgentRuntimeError::AgentNotConfigured(format!(
                "{} has no routed backend ({reason})",
                request.agent.0
            )));
        }

        let mut attempts: Vec<String> = Vec::new();
        for (label, runtime) in chain {
            let availability = runtime.availability(&request.agent).await;
            if !availability.available {
                attempts.push(format!(
                    "{label} unavailable ({})",
                    availability.error.as_deref().unwrap_or("no reason given")
                ));
                continue;
            }

            self.live
                .lock()
                .await
                .insert(request.task_id.clone(), Arc::clone(&runtime));

            match runtime.execute(request.clone()).await {
                Ok(result) => {
                    if !eevee_agents::routed::reads_as_exhaustion(&result) {
                        self.live.lock().await.remove(&request.task_id);
                        return Ok(annotate(result, &label, &attempts));
                    }
                    attempts.push(format!(
                        "{label} exhausted ({})",
                        result.error.as_deref().unwrap_or("no reason given")
                    ));
                }
                Err(error) => {
                    if !eevee_agents::routed::is_worth_retrying(&error) {
                        self.live.lock().await.remove(&request.task_id);
                        return Err(error);
                    }
                    attempts.push(format!("{label} errored ({error})"));
                }
            }
        }

        self.live.lock().await.remove(&request.task_id);
        Err(AgentRuntimeError::ExecutableUnavailable(format!(
            "no backend could run `{}`: {}",
            request.agent.0,
            attempts.join("; ")
        )))
    }

    async fn cancel(&self, task_id: &str) -> Result<bool, AgentRuntimeError> {
        if let Some(runtime) = self.live.lock().await.get(task_id).cloned() {
            return runtime.cancel(task_id).await;
        }
        // Not routed yet or already finished: ask everyone rather than
        // reporting a false negative, which would leave a worker alive.
        let mut cancelled = false;
        for runtime in self.claude.values().chain(self.codex.values()) {
            cancelled |= runtime.cancel(task_id).await.unwrap_or(false);
        }
        Ok(cancelled)
    }

    async fn worker_process_id(&self, task_id: &str) -> Option<u32> {
        let runtime = self.live.lock().await.get(task_id).cloned()?;
        runtime.worker_process_id(task_id).await
    }
}

/// Records which backend ran the job, and what was tried first.
#[cfg(test)]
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

/// The Codex tiers, all sharing one executable and one soul.
#[cfg(test)]
pub fn codex_tiers(executable: &std::path::Path) -> HashMap<&'static str, Arc<dyn AgentRuntime>> {
    let mut tiers: HashMap<&'static str, Arc<dyn AgentRuntime>> = HashMap::new();
    for model in ["gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna"] {
        let effort = match model {
            "gpt-5.6-sol" => eevee_models::Effort::High,
            "gpt-5.6-terra" => eevee_models::Effort::Medium,
            "gpt-5.6-luna" => eevee_models::Effort::Low,
            _ => eevee_models::Effort::Low,
        };
        let template = CodexAgent {
            id: AgentId("routed".into()),
            soul: CODEX_SOUL.to_string(),
            choice: ModelChoice {
                backend: Backend::Codex,
                model,
                effort: Some(effort),
            },
            // Her deputies have the owner's standing grant to change his
            // machine, and a read-only agent that cannot apply its own fix is
            // half a deputy. The sandbox still scopes it to the workspace.
            may_write: true,
        };
        tiers.insert(
            model,
            Arc::new(CodexAgentRuntime::new(executable, Vec::new()).with_default_agent(template)),
        );
    }
    tiers
}

#[cfg(test)]
impl std::fmt::Debug for SeatRoutedRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SeatRoutedRuntime")
            .field("claude_models", &self.claude.keys().collect::<Vec<_>>())
            .field("codex_models", &self.codex.keys().collect::<Vec<_>>())
            .field("rostered_seats", &self.departments.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn departments() -> HashMap<String, String> {
        HashMap::from([
            ("linus".to_string(), "engineering".to_string()),
            ("zoe".to_string(), "publication".to_string()),
            ("clara".to_string(), "sales".to_string()),
        ])
    }

    fn runtimes() -> SeatRoutedRuntime {
        let codex = codex_tiers(std::path::Path::new("/nonexistent/codex"));
        let mut claude: HashMap<&'static str, Arc<dyn AgentRuntime>> = HashMap::new();
        for model in ["claude-fable-5", "claude-opus-5", "claude-sonnet-5"] {
            claude.insert(
                model,
                Arc::new(CodexAgentRuntime::new("/nonexistent/claude", Vec::new())),
            );
        }
        SeatRoutedRuntime::new(claude, codex, departments())
    }

    #[test]
    fn active_capability_tiers_are_task_scoped_compute_not_personalities() {
        assert_eq!(DEFAULT_DEEP_CAPABILITY_PROVIDER_MODEL, "gpt-5.6-sol");
        assert_eq!(DEEP_CAPABILITY_AGENT_ID, "eevee-deep-capability");
        assert_eq!(
            capability_agent_id(WorkerTier::Luna),
            "eevee-capability-luna"
        );
        assert_eq!(
            capability_agent_id(WorkerTier::Terra),
            "eevee-capability-terra"
        );
        assert_eq!(
            capability_model_choice(WorkerTier::Luna).model,
            "gpt-5.6-luna"
        );
        assert_eq!(
            capability_model_choice(WorkerTier::Terra).model,
            "gpt-5.6-terra"
        );
        assert_eq!(
            capability_model_choice(WorkerTier::Sol).model,
            "gpt-5.6-sol"
        );
        assert_eq!(
            capability_model_choice(WorkerTier::None),
            capability_model_choice(WorkerTier::Sol),
            "legacy records fail upward to the previous Sol behavior"
        );
        assert!(CODEX_SOUL.contains("temporary task-scoped compute"));
        assert!(CODEX_SOUL.contains("not another assistant"));
        assert!(CODEX_SOUL.contains("never address Connor directly"));
        assert!(!CODEX_SOUL.contains("department head"));
    }

    /// Dispatches a real seat through the real Codex CLI, against the real
    /// installed roster.
    ///
    /// Ignored by default because it spends his Codex allowance. It exists
    /// because everything else in this file proves the *table* is right, and
    /// the table being right is not the claim that matters — the claim is that
    /// a seat she dispatches actually lands on a different backend than it did
    /// yesterday. Eevee herself reported she had "no GPT path" after this
    /// shipped; she was reading her tool registry, which sits above the
    /// routing and cannot see it. This is the check that settles it.
    ///
    /// Run with `cargo test -p eevee-desktop -- --ignored live_seat`.
    #[tokio::test]
    #[ignore = "spends the owner's Codex allowance; run deliberately"]
    async fn live_seat_actually_runs_on_codex() {
        let Some(codex) = CodexAgentRuntime::discover() else {
            panic!("no codex on PATH");
        };
        let departments = SeatRoutedRuntime::departments_from_roster();
        assert!(
            !departments.is_empty(),
            "the installed roster was empty, so every seat would fall to the default"
        );

        let runtime = SeatRoutedRuntime::new(HashMap::new(), codex_tiers(&codex), departments);

        // A Sales seat: Routine risk, so the cheapest Codex tier.
        let seat = AgentId("sales-clara".into());
        let (chain, reason) = runtime.chain_for(&seat);
        assert_eq!(chain[0].0, "codex:gpt-5.6-luna", "routed as: {reason}");

        let result = runtime
            .execute(AgentTaskRequest {
                task_id: "live-routing-check".into(),
                agent: seat,
                objective: "Reply with exactly the word: routed".into(),
                context: None,
                workspace: None,
                timeout_seconds: Some(180),
                requires_approval: false,
                correlation_id: "live".into(),
                idempotency_key: "live".into(),
                parent_task_id: None,
                delegation_depth: 0,
                max_delegation_depth: 0,
            })
            .await
            .expect("the dispatch ran");

        let summary = result.summary.clone().unwrap_or_default();
        assert!(
            summary.contains("ran on codex:gpt-5.6-luna"),
            "status {:?}, summary {summary:?}, error {:?}, output {:?}",
            result.status,
            result.error,
            result.output
        );
    }

    /// The bug this whole change exists to end: one model for everyone.
    #[test]
    fn different_seats_get_different_first_choices() {
        let runtime = runtimes();
        let first = |seat: &str| runtime.chain_for(&AgentId(seat.into())).0[0].0.clone();
        // Linus is on his named Fable list, so the scarce tier must reach a
        // real runtime rather than falling through to Codex.
        assert_eq!(first("linus"), "claude-cli:claude-fable-5");
        assert_eq!(first("zoe"), "codex:gpt-5.6-terra");
        assert_eq!(first("clara"), "codex:gpt-5.6-luna");
    }

    /// A seat she invented mid-run must still dispatch.
    #[test]
    fn an_unrostered_seat_lands_on_the_middle_tier_rather_than_refusing() {
        let runtime = runtimes();
        let (chain, _) = runtime.chain_for(&AgentId("some-seat-she-just-minted".into()));
        assert!(
            !chain.is_empty(),
            "an invented seat could not be dispatched"
        );
        assert_eq!(chain[0].0, "codex:gpt-5.6-terra");
    }

    /// Every seat keeps a real second account behind it.
    #[test]
    fn every_seat_has_a_fallback_on_a_different_account() {
        let runtime = runtimes();
        for seat in ["linus", "zoe", "clara", "invented"] {
            let (chain, _) = runtime.chain_for(&AgentId(seat.into()));
            let labels: Vec<&str> = chain.iter().map(|(l, _)| l.as_str()).collect();
            assert!(chain.len() >= 2, "{seat} has no fallback: {labels:?}");
            let backends: Vec<&str> = chain
                .iter()
                .map(|(label, _)| label.split(':').next().unwrap())
                .collect();
            assert!(
                backends.iter().any(|b| *b != backends[0]),
                "{seat} falls back onto its own account: {backends:?}"
            );
        }
    }

    /// The metered API is not wired into the app, so it must not appear as a
    /// rung that silently does nothing.
    #[test]
    fn the_metered_backend_is_not_dispatched_to() {
        let runtime = runtimes();
        let (chain, _) = runtime.chain_for(&AgentId("zoe".into()));
        let labels: Vec<&str> = chain.iter().map(|(l, _)| l.as_str()).collect();
        assert!(
            chain.len() <= 2,
            "a third rung appeared; the metered API must stay out of the app: {labels:?}"
        );
    }
}
