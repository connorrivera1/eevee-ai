use eevee_actions::{AgentId, AgentTaskRequest, AgentTaskStatus};
use eevee_agents::{AgentRuntime, HermesAgentRuntime, HermesRuntimeConfig};

const LIVE_AGENT_ID: &str = "eevee-connectivity";
const EXPECTED_PROOF: &str = r#"{"gate":"hermes_connectivity","status":"ok"}"#;
const LIVE_OBJECTIVE: &str = r#"Complete a harmless connectivity probe. Set `status` to `completed`, set `summary` to `Hermes connectivity verified.`, set `output` to exactly the following compact JSON text as a JSON string value, set `artifacts` to an empty array, and set `error` to null: {"gate":"hermes_connectivity","status":"ok"}"#;

#[tokio::test]
#[ignore = "requires an isolated authenticated Hermes home and live Portal credits"]
async fn connects_through_configured_portal() {
    assert_eq!(
        std::env::var("EEVEE_RUN_HERMES_LIVE").as_deref(),
        Ok("1"),
        "live Hermes test requires an explicit opt-in"
    );
    let executable = std::env::var_os("EEVEE_HERMES_EXECUTABLE")
        .expect("EEVEE_HERMES_EXECUTABLE must identify the verified executable");
    let agent = AgentId(LIVE_AGENT_ID.into());
    let runtime = HermesAgentRuntime::new(HermesRuntimeConfig::new(agent.clone(), executable));

    let availability = runtime.availability(&agent).await;
    assert!(
        availability.available,
        "verified Hermes CLI was unavailable"
    );

    let result = runtime
        .execute(AgentTaskRequest {
            task_id: "live-hermes-connectivity".into(),
            agent,
            objective: LIVE_OBJECTIVE.into(),
            context: None,
            workspace: None,
            timeout_seconds: Some(45),
            requires_approval: false,
            correlation_id: "live-hermes-connectivity".into(),
            idempotency_key: "live-hermes-connectivity".into(),
            parent_task_id: None,
            delegation_depth: 0,
            max_delegation_depth: 0,
        })
        .await
        .expect("Hermes connectivity execution must satisfy the verified CLI contract");

    assert_eq!(result.status, AgentTaskStatus::Completed);
    assert_eq!(result.output.as_deref(), Some(EXPECTED_PROOF));
    assert!(result.artifacts.is_empty());
    assert!(result.error.is_none());
    assert_eq!(result.exit_code, Some(0));
}
