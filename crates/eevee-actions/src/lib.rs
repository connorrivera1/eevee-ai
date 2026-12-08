//! eevee-actions: the shared action vocabulary of the Eevee operating environment.
//!
//! Pure data types + the declarative `PolicyEngine`. This crate sits between
//! `eevee-events` and everything agent/MCP-related, and deliberately has NO
//! async or I/O dependencies so `eevee-runtime` can depend on it without
//! pulling in tokio. See docs/architecture/permission-capability-model.md.

pub mod agent;
pub mod agent_execution;
pub mod analytics;
pub mod authority;
pub mod briefing;
pub mod goals;
pub mod operations;
pub mod policy;
pub mod recommendations;
pub mod reporting;
pub mod reversal;
pub mod scheduling;
pub mod tools;

pub use agent::{
    AgentEvent, AgentId, AgentState, AgentTaskRequest, AgentTaskResult, AgentTaskSpec,
    AgentTaskStatus, TranscriptRole,
};
pub use agent_execution::*;
pub use analytics::*;
pub use authority::*;
pub use briefing::*;
pub use goals::*;
pub use operations::{
    AgentApprovalRequest, AgentReport, AgentReportStatus, AgentResultPayload, AssetLicenseFact,
    AssetRecord, AssetSourceFact, CaptionCue, LunaVideoOutput, MissingAssetRequest,
    MissingPoseRequest, ProjectRecord, RetryInformation, ValidationResult, VideoSceneSpec,
};
pub use policy::{PolicyDecision, PolicyEngine, PolicyRule, RiskClass};
pub use recommendations::*;
pub use reversal::{
    ActionRecord, IRREVERSIBLE, IrreversibleReason, IrreversibleRule, Reversibility, UndoPlan,
    digest, irreversible_reason,
};
pub use scheduling::*;
pub use tools::{
    ApprovalRequirement, IdempotencyBehavior, InterruptionPolicy, ToolAuditBehavior,
    ToolAvailability, ToolCall, ToolDescriptor, ToolResult, ToolRetryPolicy, ToolRisk,
    ToolVerificationMethod,
};
