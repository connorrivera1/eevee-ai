use crate::supervision::{Incident, IncidentState, JobStatus, SupervisedJob, SupervisionSnapshot};
use crate::{BriefingRuntimeState, OwnerNavigationSettings, RecalledExchange, TimeWindow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

const DEFAULT_RETRIEVAL_LIMIT: usize = 8;
const MAX_RETRIEVAL_LIMIT: usize = 20;
const MAX_MEMORY_CONTENT_CHARS: usize = 4_000;
pub const MEMORY_SERVICE_SCHEMA_VERSION: u16 = 2;
pub const MEMORY_ENTRY_SCHEMA_VERSION: u16 = 1;

#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Preference,
    Goal,
    Project,
    Decision,
    LongTermPlan,
    Routine,
    Fact,
    Temporary,
    ToolState,
    Conversation,
    #[default]
    Legacy,
}

#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum MemorySourceType {
    Owner,
    Runtime,
    Agent,
    Tool,
    ExternalProvider,
    #[default]
    Legacy,
}

#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum MemorySourceBasis {
    #[default]
    Explicit,
    Inferred,
    External,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct MemoryProvenance {
    #[serde(default)]
    pub source_type: MemorySourceType,
    #[serde(default)]
    pub basis: MemorySourceBasis,
    #[serde(default)]
    pub actor_id: String,
    pub source_reference: Option<String>,
    #[serde(default)]
    pub observed_at_unix_ms: u64,
}

#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum MemorySensitivity {
    Public,
    #[default]
    Personal,
    Sensitive,
    Secret,
    HighRisk,
}

#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum MemoryLifecycle {
    #[default]
    Observed,
    Candidate,
    Inferred,
    Proposed,
    Confirmed,
    Active,
    Stale,
    Expired,
    Rejected,
    Deleted,
}

#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "snake_case")]
pub enum MemoryProviderExposure {
    #[default]
    Never,
    AllowList,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MemoryScope {
    #[serde(default = "default_true")]
    pub owner_visible: bool,
    #[serde(default = "default_true")]
    pub runtime_visible: bool,
    pub project_id: Option<String>,
    pub goal_id: Option<String>,
    #[serde(default)]
    pub agent_ids: BTreeSet<String>,
    #[serde(default)]
    pub provider_exposure: MemoryProviderExposure,
    #[serde(default)]
    pub allowed_provider_ids: BTreeSet<String>,
}

impl Default for MemoryScope {
    fn default() -> Self {
        Self {
            owner_visible: true,
            runtime_visible: true,
            project_id: None,
            goal_id: None,
            agent_ids: BTreeSet::new(),
            provider_exposure: MemoryProviderExposure::Never,
            allowed_provider_ids: BTreeSet::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct OwnerMemorySettings {
    #[serde(default = "default_true")]
    pub memory_enabled: bool,
    #[serde(default = "default_true")]
    pub learning_enabled: bool,
    #[serde(default)]
    pub allow_sensitive_storage: bool,
    #[serde(default)]
    pub allow_sensitive_recall: bool,
    #[serde(default)]
    pub allow_external_recall: bool,
    #[serde(default = "default_true")]
    pub allow_agent_recall: bool,
    #[serde(default)]
    pub allow_provider_recall: bool,
    #[serde(default)]
    pub allowed_provider_ids: BTreeSet<String>,
}

impl Default for OwnerMemorySettings {
    fn default() -> Self {
        Self {
            memory_enabled: true,
            learning_enabled: true,
            allow_sensitive_storage: false,
            allow_sensitive_recall: false,
            allow_external_recall: false,
            allow_agent_recall: true,
            allow_provider_recall: false,
            allowed_provider_ids: BTreeSet::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MemoryRevision {
    pub revision: u32,
    pub recorded_at_unix_ms: u64,
    pub changed_by: String,
    pub reason: String,
    pub content: String,
    pub structured_payload: Value,
    pub confidence: u16,
    pub lifecycle: MemoryLifecycle,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct StoreMemoryInput {
    pub category: MemoryCategory,
    pub kind: MemoryKind,
    pub subject: String,
    pub project: Option<String>,
    pub content: String,
    #[serde(default = "empty_object")]
    pub structured_payload: Value,
    pub confidence: Option<u16>,
    pub verification_status: Option<MemoryVerification>,
    pub outcome: Option<MemoryOutcome>,
    pub expires_at_unix_ms: Option<u64>,
    pub stale_after_unix_ms: Option<u64>,
    pub provenance: MemoryProvenance,
    pub sensitivity: MemorySensitivity,
    #[serde(default)]
    pub lifecycle: MemoryLifecycle,
    #[serde(default)]
    pub scope: MemoryScope,
    pub related_job_id: Option<String>,
    pub related_incident_id: Option<String>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MemoryCorrectionInput {
    pub content: String,
    #[serde(default = "empty_object")]
    pub structured_payload: Value,
    pub reason: String,
    pub actor_id: String,
    pub confidence: Option<u16>,
    #[serde(default = "default_true")]
    pub owner_confirmed: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "requester_type", rename_all = "snake_case")]
pub enum MemoryRequester {
    Owner {
        owner_id: String,
    },
    #[default]
    Runtime,
    Agent {
        agent_id: String,
    },
    Provider {
        provider_id: String,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ScopedMemoryQuery {
    #[serde(default)]
    pub query: String,
    pub project_id: Option<String>,
    pub goal_id: Option<String>,
    #[serde(default)]
    pub categories: Vec<MemoryCategory>,
    #[serde(default)]
    pub kinds: Vec<MemoryKind>,
    pub limit: Option<usize>,
    pub since_unix_ms: Option<u64>,
    pub now_unix_ms: Option<u64>,
    #[serde(default)]
    pub requester: MemoryRequester,
    #[serde(default)]
    pub include_unconfirmed: bool,
    #[serde(default)]
    pub allow_sensitive: bool,
    #[serde(default)]
    pub allow_external: bool,
}

/// Which slice of what Eevee knows a recall call should look at.
///
/// Named slices rather than raw category and kind lists because the caller is
/// a language model: "preferences" is a thing it can mean on purpose, whereas
/// `categories: ["user"], kinds: ["preference"]` is a thing it can get subtly
/// wrong and then be told, honestly, that nothing was found.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryRecallScope {
    /// Stored memories of every kind, plus past dialogue.
    #[default]
    Everything,
    /// How he likes things done.
    Preferences,
    /// Standing rules he has set.
    Routines,
    /// Durable facts about him and his projects.
    Facts,
    /// Decisions on the record.
    Decisions,
    /// Only what was actually said, verbatim.
    PastConversation,
}

/// A model-initiated lookup over memory and past conversation.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct MemoryRecallRequest {
    /// What to look for, in the owner's own words where possible.
    pub query: String,
    #[serde(default)]
    pub scope: MemoryRecallScope,
    /// A spoken time reference — "last Tuesday", "a couple of weeks ago" —
    /// resolved against the owner's real clock rather than by the model.
    pub time_expression: Option<String>,
    pub limit: Option<usize>,
}

/// One stored memory, as the model sees it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RecalledMemory {
    pub id: String,
    pub kind: MemoryKind,
    pub subject: String,
    pub project: Option<String>,
    pub content: String,
    /// Confidence in basis points, carried through unchanged so the model can
    /// hedge on a weak record instead of stating it flat.
    pub confidence: u16,
    pub lifecycle: MemoryLifecycle,
    /// Where the record came from — owner, agent, tool. The model must be able
    /// to tell "you told me this" from "I inferred this".
    pub source: String,
    pub recorded_at_unix_ms: u64,
    pub recorded_at_local: String,
}

/// What the lookup found, including finding nothing.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MemoryRecallResponse {
    /// Always `recalled` on a completed lookup, including an empty one:
    /// finding nothing is a successful answer, not a failure.
    pub status: String,
    pub query: String,
    /// The span `time_expression` resolved to, spelled out, so Eevee can name
    /// the day she searched instead of echoing a vague phrase back.
    pub resolved_window: Option<TimeWindow>,
    pub memories: Vec<RecalledMemory>,
    /// Past dialogue, verbatim. Kept in its own array rather than flattened in
    /// with `memories`: one is a curated record and the other is a quote, and
    /// blurring them would let a quote be repeated back as an established fact.
    pub exchanges: Vec<RecalledExchange>,
    /// Nothing matched. Carried explicitly so the reply is "nothing on record"
    /// rather than a plausible invention.
    pub found_nothing: bool,
    /// The owner has memory switched off, so this is not "nothing is stored" —
    /// it is "I am not permitted to look". The two must never read alike.
    pub memory_disabled: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryCategory {
    User,
    Operational,
    Analytical,
    Interaction,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryVerification {
    Pending,
    Verified,
    Rejected,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryOutcome {
    Unknown,
    Success,
    Failure,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExperienceData {
    pub goal: String,
    pub agent_id: Option<String>,
    pub application: Option<String>,
    pub tool: Option<String>,
    pub observed_state: String,
    pub attempted_action: String,
    pub expected_result: String,
    pub actual_result: String,
    pub failure_category: Option<String>,
    pub user_correction: Option<String>,
    pub successful_replacement_action: Option<String>,
    pub verification_evidence: Vec<String>,
    pub app_or_tool_version: Option<String>,
    pub success_count: u32,
    pub failure_count: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MemoryEntry {
    pub id: String,
    pub category: MemoryCategory,
    #[serde(default)]
    pub kind: MemoryKind,
    pub subject: String,
    pub project: Option<String>,
    pub source: String,
    #[serde(default)]
    pub provenance: MemoryProvenance,
    #[serde(default)]
    pub sensitivity: MemorySensitivity,
    #[serde(default)]
    pub lifecycle: MemoryLifecycle,
    #[serde(default)]
    pub scope: MemoryScope,
    #[serde(default)]
    pub model_version: u16,
    #[serde(default)]
    pub revision: u32,
    #[serde(default)]
    pub revisions: Vec<MemoryRevision>,
    #[serde(default)]
    pub pinned: bool,
    pub last_used_at_unix_ms: Option<u64>,
    #[serde(default)]
    pub use_count: u32,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    pub content: String,
    pub structured_payload: Value,
    /// Confidence in basis points (0-1000), avoiding unstable floating-point persistence.
    pub confidence: u16,
    pub verification_status: MemoryVerification,
    pub related_job_id: Option<String>,
    pub related_incident_id: Option<String>,
    pub outcome: MemoryOutcome,
    pub expires_at_unix_ms: Option<u64>,
    pub stale_after_unix_ms: Option<u64>,
    pub superseded_by: Option<String>,
    pub experience: Option<ExperienceData>,
    pub deleted_at_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RememberInput {
    pub category: MemoryCategory,
    pub subject: String,
    pub project: Option<String>,
    pub source: String,
    pub content: String,
    #[serde(default = "empty_object")]
    pub structured_payload: Value,
    pub confidence: Option<u16>,
    pub verification_status: Option<MemoryVerification>,
    pub related_job_id: Option<String>,
    pub related_incident_id: Option<String>,
    pub outcome: Option<MemoryOutcome>,
    pub expires_at_unix_ms: Option<u64>,
    pub stale_after_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExperienceInput {
    pub category: MemoryCategory,
    pub subject: String,
    pub project: Option<String>,
    pub source: String,
    pub goal: String,
    pub agent_id: Option<String>,
    pub application: Option<String>,
    pub tool: Option<String>,
    pub observed_state: String,
    pub attempted_action: String,
    pub expected_result: String,
    pub actual_result: String,
    pub failure_category: Option<String>,
    pub user_correction: Option<String>,
    pub successful_replacement_action: Option<String>,
    #[serde(default)]
    pub verification_evidence: Vec<String>,
    pub app_or_tool_version: Option<String>,
    pub verified: bool,
    pub succeeded: bool,
    pub related_job_id: Option<String>,
    pub related_incident_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct MemoryQuery {
    #[serde(default)]
    pub query: String,
    pub project: Option<String>,
    pub agent_id: Option<String>,
    pub failure_category: Option<String>,
    #[serde(default)]
    pub categories: Vec<MemoryCategory>,
    pub limit: Option<usize>,
    pub since_unix_ms: Option<u64>,
    pub now_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentIdentity {
    pub technical_id: String,
    pub display_name: String,
    pub role: String,
    pub responsibility: String,
    pub personality_descriptor: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct MemorySummary {
    pub total_memories: usize,
    pub verified_procedures: usize,
    pub pending_corrections: usize,
    pub unreported_updates: usize,
    pub recent_incidents: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityReportKind {
    Job,
    Incident,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ActivityReport {
    pub event_id: String,
    pub kind: ActivityReportKind,
    pub occurred_at_unix_ms: u64,
    pub agent: AgentIdentity,
    pub status: String,
    pub outcome_verified: bool,
    pub task: Option<String>,
    pub issue: Option<String>,
    pub progress_percent: Option<u8>,
    pub retries: u8,
    pub failures: u8,
    pub duration_ms: Option<u64>,
    pub verification_evidence: Vec<String>,
    pub recovery_attempts: usize,
    pub related_job_id: Option<String>,
    pub related_incident_id: Option<String>,
    pub reported_at_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct MemoryService {
    #[serde(default)]
    schema_version: u16,
    #[serde(default)]
    entries: BTreeMap<String, MemoryEntry>,
    #[serde(default)]
    identities: BTreeMap<String, AgentIdentity>,
    #[serde(default)]
    reported_events: BTreeMap<String, u64>,
    #[serde(default)]
    next_sequence: u64,
    #[serde(default)]
    owner_navigation_settings: OwnerNavigationSettings,
    #[serde(default)]
    briefing_runtime_state: BriefingRuntimeState,
    #[serde(default)]
    owner_memory_settings: OwnerMemorySettings,
}

impl Default for MemoryService {
    fn default() -> Self {
        Self {
            schema_version: MEMORY_SERVICE_SCHEMA_VERSION,
            entries: BTreeMap::new(),
            identities: BTreeMap::new(),
            reported_events: BTreeMap::new(),
            next_sequence: 0,
            owner_navigation_settings: OwnerNavigationSettings::default(),
            briefing_runtime_state: BriefingRuntimeState::default(),
            owner_memory_settings: OwnerMemorySettings::default(),
        }
    }
}

#[derive(Deserialize)]
struct MemoryServiceWire {
    #[serde(default)]
    schema_version: u16,
    #[serde(default)]
    entries: BTreeMap<String, MemoryEntry>,
    #[serde(default)]
    identities: BTreeMap<String, AgentIdentity>,
    #[serde(default)]
    reported_events: BTreeMap<String, u64>,
    #[serde(default)]
    next_sequence: u64,
    #[serde(default)]
    owner_navigation_settings: OwnerNavigationSettings,
    #[serde(default)]
    briefing_runtime_state: BriefingRuntimeState,
    #[serde(default)]
    owner_memory_settings: OwnerMemorySettings,
}

impl<'de> Deserialize<'de> for MemoryService {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let wire = MemoryServiceWire::deserialize(deserializer)?;
        let mut service = Self {
            schema_version: wire.schema_version,
            entries: wire.entries,
            identities: wire.identities,
            reported_events: wire.reported_events,
            next_sequence: wire.next_sequence,
            owner_navigation_settings: wire.owner_navigation_settings,
            briefing_runtime_state: wire.briefing_runtime_state,
            owner_memory_settings: wire.owner_memory_settings,
        };
        service.migrate_and_validate().map_err(D::Error::custom)?;
        Ok(service)
    }
}

impl MemoryService {
    fn migrate_and_validate(&mut self) -> Result<(), String> {
        if self.schema_version > MEMORY_SERVICE_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported memory schema version {} (maximum supported {})",
                self.schema_version, MEMORY_SERVICE_SCHEMA_VERSION
            ));
        }
        for entry in self.entries.values_mut() {
            if entry.model_version > MEMORY_ENTRY_SCHEMA_VERSION {
                return Err(format!(
                    "Unsupported memory entry schema version {}",
                    entry.model_version
                ));
            }
            if entry.model_version == 0 {
                let agent_id = entry
                    .experience
                    .as_ref()
                    .and_then(|experience| experience.agent_id.as_deref());
                let metadata = legacy_metadata(
                    entry.category,
                    &entry.source,
                    entry.project.as_deref(),
                    agent_id,
                    Some(entry.verification_status),
                    entry.created_at_unix_ms,
                );
                entry.kind = metadata.kind;
                entry.provenance = metadata.provenance;
                entry.sensitivity = metadata.sensitivity;
                entry.lifecycle = if entry.superseded_by.is_some() {
                    MemoryLifecycle::Stale
                } else {
                    metadata.lifecycle
                };
                entry.scope = metadata.scope;
                entry.model_version = MEMORY_ENTRY_SCHEMA_VERSION;
                entry.revision = entry.revision.max(1);
            }
        }
        self.schema_version = MEMORY_SERVICE_SCHEMA_VERSION;
        self.validate_durable_state()
    }

    pub const fn schema_version(&self) -> u16 {
        self.schema_version
    }

    pub fn owner_memory_settings(&self) -> &OwnerMemorySettings {
        &self.owner_memory_settings
    }

    pub fn set_owner_memory_settings(
        &mut self,
        settings: OwnerMemorySettings,
    ) -> Result<(), String> {
        for provider_id in &settings.allowed_provider_ids {
            validate_identifier("provider id", provider_id)?;
        }
        self.owner_memory_settings = settings;
        Ok(())
    }

    pub fn to_durable_json(&self) -> Result<String, String> {
        self.validate_durable_state()?;
        serde_json::to_string(self)
            .map_err(|error| format!("Memory state serialization failed: {error}"))
    }

    pub fn from_durable_json(payload: &str) -> Result<Self, String> {
        serde_json::from_str(payload)
            .map_err(|error| format!("Memory state deserialization failed: {error}"))
    }

    pub fn validate_durable_state(&self) -> Result<(), String> {
        if self.schema_version != MEMORY_SERVICE_SCHEMA_VERSION {
            return Err(format!(
                "Memory schema version {} is not current version {}",
                self.schema_version, MEMORY_SERVICE_SCHEMA_VERSION
            ));
        }
        for (id, entry) in &self.entries {
            if id != &entry.id {
                return Err("Memory storage key does not match its entry id".into());
            }
            validate_entry(entry)?;
            if let Some(replacement) = entry.superseded_by.as_ref()
                && (replacement == id || !self.entries.contains_key(replacement))
            {
                return Err(format!(
                    "Memory '{}' has an invalid superseding memory reference",
                    entry.id
                ));
            }
        }
        Ok(())
    }

    pub fn inspect_memory(&self, memory_id: &str) -> Option<MemoryEntry> {
        self.entries.get(memory_id).cloned()
    }

    pub fn inspect_memories(&self, include_deleted: bool) -> Vec<MemoryEntry> {
        self.entries
            .values()
            .filter(|entry| include_deleted || entry.lifecycle != MemoryLifecycle::Deleted)
            .cloned()
            .collect()
    }

    pub fn store_memory(
        &mut self,
        mut input: StoreMemoryInput,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        if !self.owner_memory_settings.memory_enabled
            || !self.owner_memory_settings.learning_enabled
        {
            return Err("Memory learning is disabled by the owner".into());
        }
        validate_text("subject", &input.subject)?;
        validate_memory_content(&input.content, &input.structured_payload)?;
        validate_provenance(&input.provenance)?;
        validate_scope(&input.scope)?;
        if input.sensitivity == MemorySensitivity::Secret {
            return Err("Secret or credential material cannot be stored in memory".into());
        }
        if matches!(
            input.sensitivity,
            MemorySensitivity::Sensitive | MemorySensitivity::HighRisk
        ) && !self.owner_memory_settings.allow_sensitive_storage
        {
            return Err("Sensitive memory storage is disabled by the owner".into());
        }
        if input.kind == MemoryKind::Temporary && input.expires_at_unix_ms.is_none() {
            return Err("Temporary memory requires an expiration timestamp".into());
        }
        if matches!(
            input.lifecycle,
            MemoryLifecycle::Stale
                | MemoryLifecycle::Expired
                | MemoryLifecycle::Rejected
                | MemoryLifecycle::Deleted
        ) {
            return Err("A new memory cannot begin in a terminal lifecycle state".into());
        }
        validate_future_timestamp("expiration", input.expires_at_unix_ms, now)?;
        validate_future_timestamp("staleness", input.stale_after_unix_ms, now)?;

        input.project = clean_optional(input.project);
        input.scope.project_id = clean_optional(input.scope.project_id);
        input.scope.goal_id = clean_optional(input.scope.goal_id);
        if input.scope.project_id.is_none() {
            input.scope.project_id.clone_from(&input.project);
        }
        let lifecycle = constrained_initial_lifecycle(&input);
        let source = provenance_source_label(&input.provenance);
        let id = self.next_id("memory", now);
        let entry = MemoryEntry {
            id: id.clone(),
            category: input.category,
            kind: input.kind,
            subject: input.subject.trim().to_owned(),
            project: input.project,
            source,
            provenance: input.provenance,
            sensitivity: input.sensitivity,
            lifecycle,
            scope: input.scope,
            model_version: MEMORY_ENTRY_SCHEMA_VERSION,
            revision: 1,
            revisions: Vec::new(),
            pinned: input.pinned,
            last_used_at_unix_ms: None,
            use_count: 0,
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
            content: input.content.trim().to_owned(),
            structured_payload: input.structured_payload,
            confidence: input.confidence.unwrap_or(500).min(1000),
            verification_status: input.verification_status.unwrap_or_else(|| {
                if lifecycle == MemoryLifecycle::Confirmed {
                    MemoryVerification::Verified
                } else {
                    MemoryVerification::Pending
                }
            }),
            related_job_id: clean_optional(input.related_job_id),
            related_incident_id: clean_optional(input.related_incident_id),
            outcome: input.outcome.unwrap_or(MemoryOutcome::Unknown),
            expires_at_unix_ms: input.expires_at_unix_ms,
            stale_after_unix_ms: input.stale_after_unix_ms,
            superseded_by: None,
            experience: None,
            deleted_at_unix_ms: None,
        };
        validate_entry(&entry)?;
        self.entries.insert(id, entry.clone());
        Ok(entry)
    }

    pub fn correct_memory(
        &mut self,
        memory_id: &str,
        input: MemoryCorrectionInput,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        validate_memory_content(&input.content, &input.structured_payload)?;
        validate_text("correction reason", &input.reason)?;
        validate_identifier("correction actor", &input.actor_id)?;
        let entry = self
            .entries
            .get_mut(memory_id)
            .ok_or_else(|| format!("Unknown memory '{memory_id}'"))?;
        if entry.lifecycle == MemoryLifecycle::Deleted {
            return Err("Deleted memory cannot be corrected".into());
        }
        let revision = memory_revision(entry, &input.actor_id, &input.reason, now);
        entry.revisions.push(revision);
        entry.revision = entry.revision.saturating_add(1).max(2);
        entry.content = input.content.trim().to_owned();
        entry.structured_payload = input.structured_payload;
        entry.confidence = input.confidence.unwrap_or(entry.confidence).min(1000);
        entry.lifecycle = if input.owner_confirmed {
            MemoryLifecycle::Confirmed
        } else {
            MemoryLifecycle::Proposed
        };
        entry.verification_status = if input.owner_confirmed {
            MemoryVerification::Verified
        } else {
            MemoryVerification::Pending
        };
        entry.updated_at_unix_ms = now;
        entry.deleted_at_unix_ms = None;
        entry.expires_at_unix_ms = None;
        entry.stale_after_unix_ms = None;
        let result = entry.clone();
        validate_entry(&result)?;
        Ok(result)
    }

    pub fn confirm_memory(
        &mut self,
        memory_id: &str,
        owner_id: &str,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        self.transition_memory(
            memory_id,
            owner_id,
            "owner confirmed memory",
            MemoryLifecycle::Confirmed,
            Some(MemoryVerification::Verified),
            now,
        )
    }

    pub fn reject_memory(
        &mut self,
        memory_id: &str,
        owner_id: &str,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        self.transition_memory(
            memory_id,
            owner_id,
            "owner rejected memory",
            MemoryLifecycle::Rejected,
            Some(MemoryVerification::Rejected),
            now,
        )
    }

    pub fn expire_memory(
        &mut self,
        memory_id: &str,
        actor_id: &str,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        self.transition_memory(
            memory_id,
            actor_id,
            "memory expired",
            MemoryLifecycle::Expired,
            None,
            now,
        )
    }

    pub fn set_memory_pinned(
        &mut self,
        memory_id: &str,
        pinned: bool,
        actor_id: &str,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        validate_identifier("pin actor", actor_id)?;
        let entry = self
            .entries
            .get_mut(memory_id)
            .ok_or_else(|| format!("Unknown memory '{memory_id}'"))?;
        if entry.lifecycle == MemoryLifecycle::Deleted {
            return Err("Deleted memory cannot be pinned".into());
        }
        entry.pinned = pinned;
        entry.updated_at_unix_ms = now;
        Ok(entry.clone())
    }

    pub fn delete_memory(
        &mut self,
        memory_id: &str,
        actor_id: &str,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        validate_identifier("deletion actor", actor_id)?;
        let entry = self
            .entries
            .get_mut(memory_id)
            .ok_or_else(|| format!("Unknown memory '{memory_id}'"))?;
        entry.subject = "[deleted]".into();
        entry.project = None;
        entry.source = "deleted".into();
        entry.provenance = MemoryProvenance {
            source_type: MemorySourceType::Owner,
            basis: MemorySourceBasis::Explicit,
            actor_id: actor_id.trim().to_owned(),
            source_reference: None,
            observed_at_unix_ms: now,
        };
        entry.scope = MemoryScope {
            runtime_visible: false,
            ..MemoryScope::default()
        };
        entry.content.clear();
        entry.structured_payload = Value::Null;
        entry.revisions.clear();
        entry.experience = None;
        entry.related_job_id = None;
        entry.related_incident_id = None;
        entry.superseded_by = None;
        entry.lifecycle = MemoryLifecycle::Deleted;
        entry.verification_status = MemoryVerification::Rejected;
        entry.pinned = false;
        entry.last_used_at_unix_ms = None;
        entry.use_count = 0;
        entry.updated_at_unix_ms = now;
        entry.deleted_at_unix_ms = Some(now);
        entry.revision = entry.revision.saturating_add(1).max(2);
        Ok(entry.clone())
    }

    pub fn purge_memory(&mut self, memory_id: &str) -> bool {
        self.entries.remove(memory_id).is_some()
    }

    pub fn purge_deleted_memories(&mut self) -> usize {
        let before = self.entries.len();
        self.entries
            .retain(|_, entry| entry.lifecycle != MemoryLifecycle::Deleted);
        before.saturating_sub(self.entries.len())
    }

    pub fn purge_all_memories(&mut self) -> usize {
        let count = self.entries.len();
        self.entries.clear();
        count
    }

    fn transition_memory(
        &mut self,
        memory_id: &str,
        actor_id: &str,
        reason: &str,
        lifecycle: MemoryLifecycle,
        verification: Option<MemoryVerification>,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        validate_identifier("memory actor", actor_id)?;
        let entry = self
            .entries
            .get_mut(memory_id)
            .ok_or_else(|| format!("Unknown memory '{memory_id}'"))?;
        if entry.lifecycle == MemoryLifecycle::Deleted {
            return Err("Deleted memory cannot change lifecycle".into());
        }
        if entry.lifecycle == MemoryLifecycle::Expired && lifecycle != MemoryLifecycle::Rejected {
            return Err("Expired memory cannot be reactivated without a correction".into());
        }
        if entry.lifecycle == MemoryLifecycle::Rejected && lifecycle == MemoryLifecycle::Confirmed {
            return Err("Rejected memory requires a correction before confirmation".into());
        }
        let revision = memory_revision(entry, actor_id, reason, now);
        entry.revisions.push(revision);
        entry.revision = entry.revision.saturating_add(1).max(2);
        entry.lifecycle = lifecycle;
        if let Some(verification) = verification {
            entry.verification_status = verification;
        }
        entry.updated_at_unix_ms = now;
        if lifecycle == MemoryLifecycle::Expired {
            entry.expires_at_unix_ms = Some(now);
        }
        Ok(entry.clone())
    }

    pub(crate) fn owner_navigation_settings(&self) -> &OwnerNavigationSettings {
        &self.owner_navigation_settings
    }

    pub(crate) fn set_owner_navigation_settings(&mut self, settings: OwnerNavigationSettings) {
        self.owner_navigation_settings = settings;
    }

    pub(crate) fn briefing_runtime_state(&self) -> &BriefingRuntimeState {
        &self.briefing_runtime_state
    }

    pub(crate) fn briefing_runtime_state_mut(&mut self) -> &mut BriefingRuntimeState {
        &mut self.briefing_runtime_state
    }

    pub fn entries(&self) -> Vec<MemoryEntry> {
        if !self.owner_memory_settings.memory_enabled {
            return Vec::new();
        }
        self.entries.values().cloned().collect()
    }

    pub fn configure_identities(&mut self, identities: impl IntoIterator<Item = AgentIdentity>) {
        self.identities.clear();
        for identity in identities {
            self.identities
                .insert(identity.technical_id.clone(), identity);
        }
    }

    pub fn identities(&self) -> Vec<AgentIdentity> {
        self.identities.values().cloned().collect()
    }

    pub fn identity(&self, id: &str) -> Option<AgentIdentity> {
        self.identities.get(id).cloned()
    }

    pub fn remember(&mut self, input: RememberInput, now: u64) -> Result<MemoryEntry, String> {
        if !self.owner_memory_settings.memory_enabled {
            return Err("Memory is disabled by the owner".into());
        }
        validate_text("subject", &input.subject)?;
        validate_text("source", &input.source)?;
        validate_memory_content(&input.content, &input.structured_payload)?;
        let metadata = legacy_metadata(
            input.category,
            &input.source,
            input.project.as_deref(),
            None,
            input.verification_status,
            now,
        );
        let id = self.next_id("memory", now);
        let entry = MemoryEntry {
            id: id.clone(),
            category: input.category,
            kind: metadata.kind,
            subject: input.subject.trim().into(),
            project: clean_optional(input.project),
            source: input.source.trim().into(),
            provenance: metadata.provenance,
            sensitivity: metadata.sensitivity,
            lifecycle: metadata.lifecycle,
            scope: metadata.scope,
            model_version: MEMORY_ENTRY_SCHEMA_VERSION,
            revision: 1,
            revisions: Vec::new(),
            pinned: false,
            last_used_at_unix_ms: None,
            use_count: 0,
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
            content: input.content.trim().into(),
            structured_payload: input.structured_payload,
            confidence: input.confidence.unwrap_or(500).min(1000),
            verification_status: input
                .verification_status
                .unwrap_or(MemoryVerification::Pending),
            related_job_id: clean_optional(input.related_job_id),
            related_incident_id: clean_optional(input.related_incident_id),
            outcome: input.outcome.unwrap_or(MemoryOutcome::Unknown),
            expires_at_unix_ms: input.expires_at_unix_ms,
            stale_after_unix_ms: input.stale_after_unix_ms,
            superseded_by: None,
            experience: None,
            deleted_at_unix_ms: None,
        };
        self.entries.insert(id, entry.clone());
        Ok(entry)
    }

    pub fn remember_preference(
        &mut self,
        subject: String,
        project: Option<String>,
        content: String,
        source: String,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        self.remember(
            RememberInput {
                category: MemoryCategory::User,
                subject,
                project,
                source,
                content,
                structured_payload: empty_object(),
                confidence: Some(700),
                verification_status: Some(MemoryVerification::Pending),
                related_job_id: None,
                related_incident_id: None,
                outcome: Some(MemoryOutcome::Unknown),
                expires_at_unix_ms: None,
                stale_after_unix_ms: None,
            },
            now,
        )
    }

    pub fn record_correction(
        &mut self,
        subject: String,
        project: Option<String>,
        correction: String,
        supersedes: Option<String>,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        let entry = self.remember(
            RememberInput {
                category: MemoryCategory::User,
                subject,
                project,
                source: "explicit_user_correction".into(),
                content: correction.clone(),
                structured_payload: json!({"correction": correction, "verify_next_time": true}),
                confidence: Some(900),
                verification_status: Some(MemoryVerification::Pending),
                related_job_id: None,
                related_incident_id: None,
                outcome: Some(MemoryOutcome::Unknown),
                expires_at_unix_ms: None,
                stale_after_unix_ms: None,
            },
            now,
        )?;
        if let Some(old) = supersedes {
            self.mark_superseded(&old, &entry.id, now)?;
        }
        Ok(entry)
    }

    pub fn record_experience(
        &mut self,
        input: ExperienceInput,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        if !self.owner_memory_settings.memory_enabled
            || !self.owner_memory_settings.learning_enabled
        {
            return Err("Memory learning is disabled by the owner".into());
        }
        validate_text("goal", &input.goal)?;
        validate_text("attempted action", &input.attempted_action)?;
        validate_memory_content(
            &format!(
                "{} {} {} {}",
                input.observed_state,
                input.attempted_action,
                input.actual_result,
                input.user_correction.as_deref().unwrap_or_default()
            ),
            &json!({"evidence": input.verification_evidence}),
        )?;
        let verified_correction = (input.succeeded && input.verified)
            .then_some(input.user_correction.as_deref())
            .flatten()
            .map(str::trim)
            .filter(|correction| !correction.is_empty())
            .map(str::to_owned);
        let correction_subject = input.subject.clone();
        let correction_project = input.project.clone();
        let signature = experience_signature(&input);
        if let Some(existing) = self.entries.values_mut().find(|entry| {
            entry.superseded_by.is_none()
                && entry.experience.as_ref().is_some_and(|experience| {
                    experience_signature_from_data(entry, experience) == signature
                })
        }) {
            let revision = memory_revision(
                existing,
                input.agent_id.as_deref().unwrap_or("runtime"),
                "experience was observed again",
                now,
            );
            existing.revisions.push(revision);
            existing.revision = existing.revision.saturating_add(1).max(2);
            let experience = existing.experience.as_mut().unwrap();
            existing.updated_at_unix_ms = now;
            experience.observed_state = input.observed_state;
            experience.actual_result = input.actual_result;
            experience.failure_category = input.failure_category;
            experience.user_correction = input.user_correction;
            experience.successful_replacement_action = input.successful_replacement_action;
            experience.verification_evidence = input.verification_evidence;
            experience.app_or_tool_version = input.app_or_tool_version;
            if input.succeeded && input.verified {
                experience.success_count = experience.success_count.saturating_add(1);
                existing.confidence = existing.confidence.saturating_add(100).min(1000);
                existing.verification_status = MemoryVerification::Verified;
                existing.outcome = MemoryOutcome::Success;
                existing.lifecycle = MemoryLifecycle::Active;
            } else {
                experience.failure_count = experience.failure_count.saturating_add(1);
                existing.confidence = existing.confidence.saturating_sub(150);
                existing.verification_status = MemoryVerification::Pending;
                existing.outcome = MemoryOutcome::Failure;
                existing.lifecycle = MemoryLifecycle::Observed;
            }
            existing.content = experience_summary(experience, input.succeeded, input.verified);
            let result = existing.clone();
            self.verify_matching_correction(
                verified_correction.as_deref(),
                &correction_subject,
                correction_project.as_deref(),
                now,
            );
            return Ok(result);
        }

        let succeeded = input.succeeded;
        let verified = input.verified;
        let metadata = legacy_metadata(
            input.category,
            &input.source,
            input.project.as_deref(),
            input.agent_id.as_deref(),
            Some(if verified {
                MemoryVerification::Verified
            } else {
                MemoryVerification::Pending
            }),
            now,
        );
        let experience = ExperienceData {
            goal: input.goal,
            agent_id: clean_optional(input.agent_id),
            application: clean_optional(input.application),
            tool: clean_optional(input.tool),
            observed_state: input.observed_state,
            attempted_action: input.attempted_action,
            expected_result: input.expected_result,
            actual_result: input.actual_result,
            failure_category: clean_optional(input.failure_category),
            user_correction: clean_optional(input.user_correction),
            successful_replacement_action: clean_optional(input.successful_replacement_action),
            verification_evidence: input.verification_evidence,
            app_or_tool_version: clean_optional(input.app_or_tool_version),
            success_count: u32::from(succeeded && verified),
            failure_count: u32::from(!succeeded),
        };
        let id = self.next_id("experience", now);
        let entry = MemoryEntry {
            id: id.clone(),
            category: input.category,
            kind: MemoryKind::ToolState,
            subject: input.subject,
            project: clean_optional(input.project),
            source: input.source,
            provenance: metadata.provenance,
            sensitivity: metadata.sensitivity,
            lifecycle: if succeeded && verified {
                MemoryLifecycle::Active
            } else {
                metadata.lifecycle
            },
            scope: metadata.scope,
            model_version: MEMORY_ENTRY_SCHEMA_VERSION,
            revision: 1,
            revisions: Vec::new(),
            pinned: false,
            last_used_at_unix_ms: None,
            use_count: 0,
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
            content: experience_summary(&experience, succeeded, verified),
            structured_payload: json!({"experience": true}),
            confidence: if succeeded && verified { 600 } else { 350 },
            verification_status: if succeeded && verified {
                MemoryVerification::Verified
            } else {
                MemoryVerification::Pending
            },
            related_job_id: clean_optional(input.related_job_id),
            related_incident_id: clean_optional(input.related_incident_id),
            outcome: if succeeded {
                MemoryOutcome::Success
            } else {
                MemoryOutcome::Failure
            },
            expires_at_unix_ms: None,
            stale_after_unix_ms: None,
            superseded_by: None,
            experience: Some(experience),
            deleted_at_unix_ms: None,
        };
        self.entries.insert(id, entry.clone());
        self.verify_matching_correction(
            verified_correction.as_deref(),
            &correction_subject,
            correction_project.as_deref(),
            now,
        );
        Ok(entry)
    }

    pub fn mark_superseded(
        &mut self,
        old_id: &str,
        replacement_id: &str,
        now: u64,
    ) -> Result<(), String> {
        if old_id == replacement_id || !self.entries.contains_key(replacement_id) {
            return Err("A memory can only be superseded by another existing memory".into());
        }
        let old = self
            .entries
            .get_mut(old_id)
            .ok_or_else(|| format!("Unknown memory '{old_id}'"))?;
        let revision =
            memory_revision(old, "runtime", "memory was superseded by a correction", now);
        old.revisions.push(revision);
        old.revision = old.revision.saturating_add(1).max(2);
        old.superseded_by = Some(replacement_id.into());
        old.lifecycle = MemoryLifecycle::Stale;
        old.updated_at_unix_ms = now;
        Ok(())
    }

    pub fn find_relevant(&self, query: &MemoryQuery) -> Vec<MemoryEntry> {
        if !self.owner_memory_settings.memory_enabled {
            return Vec::new();
        }
        let now = query.now_unix_ms.unwrap_or(u64::MAX);
        let terms = search_terms(&query.query);
        if terms.is_empty()
            && query.project.is_none()
            && query.agent_id.is_none()
            && query.failure_category.is_none()
            && query.categories.is_empty()
            && query.since_unix_ms.is_none()
        {
            return Vec::new();
        }
        let limit = query
            .limit
            .unwrap_or(DEFAULT_RETRIEVAL_LIMIT)
            .clamp(1, MAX_RETRIEVAL_LIMIT);
        let mut matches = self
            .entries
            .values()
            .filter(|entry| entry.superseded_by.is_none())
            .filter(|entry| entry.expires_at_unix_ms.is_none_or(|expiry| expiry > now))
            .filter(|entry| entry.stale_after_unix_ms.is_none_or(|stale| stale > now))
            .filter(|entry| legacy_recall_allowed(self, entry, query, now))
            .filter(|entry| {
                query
                    .since_unix_ms
                    .is_none_or(|since| entry.updated_at_unix_ms >= since)
            })
            .filter(|entry| {
                query.categories.is_empty() || query.categories.contains(&entry.category)
            })
            .filter(|entry| {
                query
                    .project
                    .as_ref()
                    .is_none_or(|project| entry.project.as_deref() == Some(project.as_str()))
            })
            .filter(|entry| {
                query.agent_id.as_ref().is_none_or(|agent| {
                    entry
                        .experience
                        .as_ref()
                        .and_then(|item| item.agent_id.as_deref())
                        == Some(agent.as_str())
                })
            })
            .filter(|entry| {
                query.failure_category.as_ref().is_none_or(|category| {
                    entry
                        .experience
                        .as_ref()
                        .and_then(|item| item.failure_category.as_deref())
                        == Some(category.as_str())
                })
            })
            .filter_map(|entry| {
                let haystack = format!(
                    "{} {} {}",
                    entry.subject,
                    entry.content,
                    entry.project.as_deref().unwrap_or_default()
                )
                .to_ascii_lowercase();
                let overlap = terms
                    .iter()
                    .filter(|term| haystack.contains(term.as_str()))
                    .count();
                if !terms.is_empty()
                    && overlap == 0
                    && query.project.is_none()
                    && query.agent_id.is_none()
                    && query.failure_category.is_none()
                {
                    return None;
                }
                let correction = usize::from(entry.source == "explicit_user_correction") * 80;
                let verified =
                    usize::from(entry.verification_status == MemoryVerification::Verified) * 40;
                let freshness =
                    usize::from(entry.stale_after_unix_ms.is_none_or(|stale| stale > now)) * 10;
                Some((
                    overlap * 100
                        + correction
                        + verified
                        + freshness
                        + usize::from(entry.pinned) * 25
                        + usize::from(entry.confidence / 25),
                    entry,
                ))
            })
            .collect::<Vec<_>>();
        matches.sort_by_key(|(score, entry)| (Reverse(*score), Reverse(entry.updated_at_unix_ms)));
        matches
            .into_iter()
            .take(limit)
            .map(|(_, entry)| entry.clone())
            .collect()
    }

    pub fn recall_scoped(&mut self, query: &ScopedMemoryQuery) -> Vec<MemoryEntry> {
        if !self.owner_memory_settings.memory_enabled || scoped_query_is_empty(query) {
            return Vec::new();
        }
        let now = query.now_unix_ms.unwrap_or(u64::MAX);
        let terms = search_terms(&query.query);
        let limit = query
            .limit
            .unwrap_or(DEFAULT_RETRIEVAL_LIMIT)
            .clamp(1, MAX_RETRIEVAL_LIMIT);
        let mut matches = self
            .entries
            .values()
            .filter(|entry| entry.superseded_by.is_none())
            .filter(|entry| entry.expires_at_unix_ms.is_none_or(|expiry| expiry > now))
            .filter(|entry| entry.stale_after_unix_ms.is_none_or(|stale| stale > now))
            .filter(|entry| scoped_recall_allowed(self, entry, query))
            .filter(|entry| {
                query.categories.is_empty() || query.categories.contains(&entry.category)
            })
            .filter(|entry| query.kinds.is_empty() || query.kinds.contains(&entry.kind))
            .filter(|entry| {
                query
                    .since_unix_ms
                    .is_none_or(|since| entry.updated_at_unix_ms >= since)
            })
            .filter(|entry| {
                query.project_id.as_ref().is_none_or(|project_id| {
                    entry.scope.project_id.as_deref() == Some(project_id.as_str())
                        || entry.project.as_deref() == Some(project_id.as_str())
                })
            })
            .filter(|entry| {
                query
                    .goal_id
                    .as_ref()
                    .is_none_or(|goal_id| entry.scope.goal_id.as_deref() == Some(goal_id.as_str()))
            })
            .filter_map(|entry| {
                let haystack = format!(
                    "{} {} {} {:?}",
                    entry.subject,
                    entry.content,
                    entry.project.as_deref().unwrap_or_default(),
                    entry.kind
                )
                .to_ascii_lowercase();
                let overlap = matched_terms(&terms, &haystack).len();
                if !terms.is_empty() && overlap == 0 {
                    return None;
                }
                Some((
                    overlap * TERM_MATCH_WEIGHT
                        + usize::from(entry.pinned) * 40
                        + usize::from(entry.lifecycle == MemoryLifecycle::Confirmed) * 30
                        + usize::from(entry.verification_status == MemoryVerification::Verified)
                            * 20
                        + usize::from(entry.confidence / 25),
                    entry.id.clone(),
                ))
            })
            .collect::<Vec<_>>();
        matches.sort_by_key(|(score, id)| {
            (
                Reverse(*score),
                Reverse(
                    self.entries
                        .get(id)
                        .map_or(0, |entry| entry.updated_at_unix_ms),
                ),
            )
        });
        let selected = matches
            .into_iter()
            .take(limit)
            .map(|(_, id)| id)
            .collect::<Vec<_>>();
        selected
            .into_iter()
            .filter_map(|id| {
                let entry = self.entries.get_mut(&id)?;
                entry.last_used_at_unix_ms = Some(now);
                entry.use_count = entry.use_count.saturating_add(1);
                Some(entry.clone())
            })
            .collect()
    }

    pub fn verified_procedures(&self, query: &MemoryQuery) -> Vec<MemoryEntry> {
        let mut query = query.clone();
        query.categories = vec![MemoryCategory::Operational, MemoryCategory::Analytical];
        let now = query.now_unix_ms.unwrap_or(u64::MAX);
        self.find_relevant(&query)
            .into_iter()
            .filter(|entry| entry.experience.is_some())
            .filter(|entry| entry.verification_status == MemoryVerification::Verified)
            .filter(|entry| entry.outcome == MemoryOutcome::Success)
            .filter(|entry| entry.stale_after_unix_ms.is_none_or(|stale| stale > now))
            .collect()
    }

    /// Recently recorded decisions.
    ///
    /// # Read the filters before adding a caller
    ///
    /// It selects `MemoryCategory::Interaction` entries whose subject contains
    /// "decision", and NEITHER half has a producer. No production path writes
    /// `Interaction` at all — the only three writers use `User`, `Operational`
    /// and `User` — and the one place `MemoryKind::Decision` is derived keys off
    /// the SOURCE string containing "decision" while this reads the SUBJECT.
    /// So this returns an empty list, always, and cannot do otherwise.
    ///
    /// It is kept rather than deleted because the shape is right and the store
    /// is not; deleting it would lose the only statement of what a decision
    /// record should look like. What answers "what did we decide about X?"
    /// today is `recall_memory_for_model` with `MemoryRecallScope::Decisions`,
    /// which reads the conversation archive — where decisions he and Eevee
    /// reached out loud actually are.
    ///
    /// The Tauri command that exposed this is gone. A registered command that
    /// can only return `[]` is a panel somebody builds and then cannot debug.
    #[cfg(test)]
    pub fn recent_decisions(&self, limit: usize) -> Vec<MemoryEntry> {
        if !self.owner_memory_settings.memory_enabled {
            return Vec::new();
        }
        let mut decisions = self
            .entries
            .values()
            .filter(|entry| entry.category == MemoryCategory::Interaction)
            .filter(|entry| entry.subject.to_ascii_lowercase().contains("decision"))
            .filter(|entry| entry.superseded_by.is_none())
            .filter(|entry| lifecycle_recallable(entry.lifecycle, &MemoryRequester::Runtime, false))
            .filter(|entry| {
                !matches!(
                    entry.sensitivity,
                    MemorySensitivity::Secret
                        | MemorySensitivity::Sensitive
                        | MemorySensitivity::HighRisk
                )
            })
            .cloned()
            .collect::<Vec<_>>();
        decisions.sort_by_key(|entry| Reverse(entry.updated_at_unix_ms));
        decisions
            .into_iter()
            .take(limit.min(MAX_RETRIEVAL_LIMIT))
            .collect()
    }

    pub fn mark_reported(&mut self, event_id: &str, now: u64) {
        self.reported_events.insert(event_id.into(), now);
    }

    pub fn was_reported(&self, event_id: &str) -> Option<u64> {
        self.reported_events.get(event_id).copied()
    }

    pub fn report_for_job(&self, job: &SupervisedJob) -> ActivityReport {
        let identity = self.identity_or_fallback(&job.agent_id, &job.agent_name);
        let event_id = format!("job:{}:{}", job.job_id, status_wire(job.status));
        let terminal_at = job.verified_at_unix_ms.or(Some(job.last_progress_unix_ms));
        ActivityReport {
            event_id: event_id.clone(),
            kind: ActivityReportKind::Job,
            occurred_at_unix_ms: job.verified_at_unix_ms.unwrap_or(job.last_progress_unix_ms),
            agent: identity,
            status: status_wire(job.status).into(),
            outcome_verified: job.status == JobStatus::Verified,
            task: Some(concise(&job.objective, 500)),
            issue: job.failure.as_deref().map(|value| concise(value, 500)),
            progress_percent: job.progress.percent,
            retries: job.retries,
            failures: job.failures,
            duration_ms: job
                .started_at_unix_ms
                .zip(terminal_at)
                .map(|(start, end)| end.saturating_sub(start)),
            verification_evidence: job
                .verification_evidence
                .iter()
                .take(8)
                .map(|value| concise(value, 500))
                .collect(),
            recovery_attempts: 0,
            related_job_id: Some(job.job_id.clone()),
            related_incident_id: None,
            reported_at_unix_ms: self.was_reported(&event_id),
        }
    }

    pub fn report_for_incident(
        &self,
        incident: &Incident,
        job: Option<&SupervisedJob>,
    ) -> ActivityReport {
        let fallback = job
            .map(|item| item.agent_name.as_str())
            .unwrap_or(&incident.affected_agent);
        let identity = self.identity_or_fallback(&incident.affected_agent, fallback);
        let event_id = format!(
            "incident:{}:{}",
            incident.incident_id,
            incident_state_wire(incident.current_state)
        );
        let verified = job.is_some_and(|item| item.status == JobStatus::Verified);
        ActivityReport {
            event_id: event_id.clone(),
            kind: ActivityReportKind::Incident,
            occurred_at_unix_ms: incident.timestamp_unix_ms,
            agent: identity,
            status: incident_state_wire(incident.current_state).into(),
            outcome_verified: verified && incident.current_state == IncidentState::Resolved,
            task: job.map(|item| concise(&item.objective, 500)),
            issue: Some(concise(
                incident
                    .final_outcome
                    .as_deref()
                    .unwrap_or(&incident.failure_type),
                500,
            )),
            progress_percent: job.and_then(|item| item.progress.percent),
            retries: job.map_or(0, |item| item.retries),
            failures: job.map_or(1, |item| item.failures),
            duration_ms: job.and_then(|item| {
                item.started_at_unix_ms
                    .zip(item.verified_at_unix_ms)
                    .map(|(start, verified_at)| verified_at.saturating_sub(start))
            }),
            verification_evidence: job
                .map(|item| {
                    item.verification_evidence
                        .iter()
                        .take(8)
                        .map(|value| concise(value, 500))
                        .collect()
                })
                .unwrap_or_default(),
            recovery_attempts: incident.attempted_recovery.len(),
            related_job_id: Some(incident.job_id.clone()),
            related_incident_id: Some(incident.incident_id.clone()),
            reported_at_unix_ms: self.was_reported(&event_id),
        }
    }

    pub fn activity_reports(&self, supervision: &SupervisionSnapshot) -> Vec<ActivityReport> {
        let jobs = supervision
            .jobs
            .iter()
            .map(|job| (job.job_id.as_str(), job))
            .collect::<BTreeMap<_, _>>();
        let mut reports = supervision
            .jobs
            .iter()
            .filter(|job| {
                matches!(
                    job.status,
                    JobStatus::WaitingForApproval
                        | JobStatus::Blocked
                        | JobStatus::Failed
                        | JobStatus::Completed
                        | JobStatus::Verified
                )
            })
            .map(|job| self.report_for_job(job))
            .chain(supervision.incidents.iter().map(|incident| {
                self.report_for_incident(incident, jobs.get(incident.job_id.as_str()).copied())
            }))
            .collect::<Vec<_>>();
        reports.sort_by_key(|report| Reverse(report.occurred_at_unix_ms));
        reports
    }

    pub fn unreported_activity(&self, supervision: &SupervisionSnapshot) -> Vec<ActivityReport> {
        self.activity_reports(supervision)
            .into_iter()
            .filter(|report| report.reported_at_unix_ms.is_none())
            .take(MAX_RETRIEVAL_LIMIT)
            .collect()
    }

    pub fn summary(&self, supervision: &SupervisionSnapshot) -> MemorySummary {
        if !self.owner_memory_settings.memory_enabled {
            return MemorySummary {
                recent_incidents: supervision.incidents.iter().rev().take(25).count(),
                ..MemorySummary::default()
            };
        }
        MemorySummary {
            total_memories: self
                .entries
                .values()
                .filter(|entry| {
                    entry.superseded_by.is_none()
                        && !matches!(
                            entry.lifecycle,
                            MemoryLifecycle::Stale
                                | MemoryLifecycle::Expired
                                | MemoryLifecycle::Rejected
                                | MemoryLifecycle::Deleted
                        )
                })
                .count(),
            verified_procedures: self
                .entries
                .values()
                .filter(|entry| {
                    entry.superseded_by.is_none()
                        && entry.experience.is_some()
                        && entry.outcome == MemoryOutcome::Success
                        && entry.verification_status == MemoryVerification::Verified
                })
                .count(),
            pending_corrections: self
                .entries
                .values()
                .filter(|entry| {
                    entry.superseded_by.is_none()
                        && entry.source == "explicit_user_correction"
                        && entry.verification_status != MemoryVerification::Verified
                })
                .count(),
            unreported_updates: self.unreported_activity(supervision).len(),
            recent_incidents: supervision.incidents.iter().rev().take(25).count(),
        }
    }

    pub fn lessons_for_agent(
        &self,
        agent_id: &str,
        objective: &str,
        limit: usize,
        now: u64,
    ) -> Vec<String> {
        let query = MemoryQuery {
            query: objective.into(),
            agent_id: Some(agent_id.into()),
            limit: Some(limit.min(5)),
            now_unix_ms: Some(now),
            ..MemoryQuery::default()
        };
        self.find_relevant(&query)
            .into_iter()
            .filter(|entry| {
                entry.verification_status == MemoryVerification::Verified
                    || entry.source == "explicit_user_correction"
            })
            .map(|entry| {
                if entry.source == "explicit_user_correction" {
                    format!(
                        "User correction to verify on this run: {}",
                        concise(&entry.content, 280)
                    )
                } else {
                    format!(
                        "Verified prior experience: {}",
                        concise(&entry.content, 280)
                    )
                }
            })
            .collect()
    }

    fn identity_or_fallback(&self, id: &str, fallback: &str) -> AgentIdentity {
        self.identity(id).unwrap_or_else(|| AgentIdentity {
            technical_id: id.into(),
            display_name: fallback.into(),
            role: "Hermes Agent".into(),
            responsibility: "Specialist work coordinated by Eevee".into(),
            personality_descriptor: None,
        })
    }

    fn verify_matching_correction(
        &mut self,
        correction: Option<&str>,
        subject: &str,
        project: Option<&str>,
        now: u64,
    ) {
        let Some(correction) = correction else {
            return;
        };
        for entry in self.entries.values_mut().filter(|entry| {
            entry.source == "explicit_user_correction"
                && entry.superseded_by.is_none()
                && entry.verification_status == MemoryVerification::Pending
                && normalize(&entry.subject) == normalize(subject)
                && entry.project.as_deref() == project
                && normalize(&entry.content) == normalize(correction)
        }) {
            let revision = memory_revision(entry, "runtime", "owner correction was verified", now);
            entry.revisions.push(revision);
            entry.revision = entry.revision.saturating_add(1).max(2);
            entry.verification_status = MemoryVerification::Verified;
            entry.outcome = MemoryOutcome::Success;
            entry.lifecycle = MemoryLifecycle::Confirmed;
            entry.updated_at_unix_ms = now;
            entry.confidence = entry.confidence.saturating_add(50).min(1000);
        }
    }

    fn next_id(&mut self, prefix: &str, now: u64) -> String {
        loop {
            self.next_sequence = self.next_sequence.saturating_add(1);
            let candidate = format!("{prefix}-{now}-{}", self.next_sequence);
            if !self.entries.contains_key(&candidate) {
                return candidate;
            }
        }
    }
}

struct LegacyMetadata {
    kind: MemoryKind,
    provenance: MemoryProvenance,
    sensitivity: MemorySensitivity,
    lifecycle: MemoryLifecycle,
    scope: MemoryScope,
}

fn scoped_query_is_empty(query: &ScopedMemoryQuery) -> bool {
    search_terms(&query.query).is_empty()
        && query.project_id.is_none()
        && query.goal_id.is_none()
        && query.categories.is_empty()
        && query.kinds.is_empty()
        && query.since_unix_ms.is_none()
}

fn lifecycle_recallable(
    lifecycle: MemoryLifecycle,
    requester: &MemoryRequester,
    include_unconfirmed: bool,
) -> bool {
    match lifecycle {
        MemoryLifecycle::Observed | MemoryLifecycle::Confirmed | MemoryLifecycle::Active => true,
        MemoryLifecycle::Candidate | MemoryLifecycle::Inferred | MemoryLifecycle::Proposed => {
            include_unconfirmed && matches!(requester, MemoryRequester::Owner { .. })
        }
        MemoryLifecycle::Stale
        | MemoryLifecycle::Expired
        | MemoryLifecycle::Rejected
        | MemoryLifecycle::Deleted => false,
    }
}

fn legacy_recall_allowed(
    service: &MemoryService,
    entry: &MemoryEntry,
    query: &MemoryQuery,
    _now: u64,
) -> bool {
    if !lifecycle_recallable(entry.lifecycle, &MemoryRequester::Runtime, false) {
        return false;
    }
    if !entry.scope.runtime_visible {
        return false;
    }
    if matches!(
        entry.sensitivity,
        MemorySensitivity::Secret | MemorySensitivity::HighRisk
    ) {
        return false;
    }
    if entry.sensitivity == MemorySensitivity::Sensitive
        && !service.owner_memory_settings.allow_sensitive_recall
    {
        return false;
    }
    if entry.provenance.source_type == MemorySourceType::ExternalProvider
        && !service.owner_memory_settings.allow_external_recall
    {
        return false;
    }
    if let Some(agent_id) = query.agent_id.as_deref() {
        service.owner_memory_settings.allow_agent_recall && entry.scope.agent_ids.contains(agent_id)
    } else {
        true
    }
}

fn scoped_recall_allowed(
    service: &MemoryService,
    entry: &MemoryEntry,
    query: &ScopedMemoryQuery,
) -> bool {
    if !lifecycle_recallable(entry.lifecycle, &query.requester, query.include_unconfirmed) {
        return false;
    }
    let external = entry.provenance.source_type == MemorySourceType::ExternalProvider
        || entry.provenance.basis == MemorySourceBasis::External;
    if external {
        let owner_inspection =
            matches!(query.requester, MemoryRequester::Owner { .. }) && query.include_unconfirmed;
        if !owner_inspection
            && (!query.allow_external || !service.owner_memory_settings.allow_external_recall)
        {
            return false;
        }
    }
    match &query.requester {
        MemoryRequester::Owner { .. } => {
            if !entry.scope.owner_visible || entry.sensitivity == MemorySensitivity::Secret {
                return false;
            }
            if matches!(
                entry.sensitivity,
                MemorySensitivity::Sensitive | MemorySensitivity::HighRisk
            ) {
                query.allow_sensitive && service.owner_memory_settings.allow_sensitive_recall
            } else {
                true
            }
        }
        MemoryRequester::Runtime => {
            if !entry.scope.runtime_visible
                || matches!(
                    entry.sensitivity,
                    MemorySensitivity::Secret | MemorySensitivity::HighRisk
                )
            {
                return false;
            }
            entry.sensitivity != MemorySensitivity::Sensitive
                || (query.allow_sensitive && service.owner_memory_settings.allow_sensitive_recall)
        }
        MemoryRequester::Agent { agent_id } => {
            service.owner_memory_settings.allow_agent_recall
                && entry.scope.agent_ids.contains(agent_id)
                && matches!(
                    entry.sensitivity,
                    MemorySensitivity::Public | MemorySensitivity::Personal
                )
        }
        MemoryRequester::Provider { provider_id } => {
            service.owner_memory_settings.allow_provider_recall
                && service
                    .owner_memory_settings
                    .allowed_provider_ids
                    .contains(provider_id)
                && entry.scope.provider_exposure == MemoryProviderExposure::AllowList
                && entry.scope.allowed_provider_ids.contains(provider_id)
                && entry.sensitivity == MemorySensitivity::Public
        }
    }
}

fn legacy_metadata(
    category: MemoryCategory,
    source: &str,
    project: Option<&str>,
    agent_id: Option<&str>,
    verification: Option<MemoryVerification>,
    observed_at_unix_ms: u64,
) -> LegacyMetadata {
    let normalized_source = normalize(source);
    let owner_source = normalized_source == "owner"
        || normalized_source.contains("user")
        || normalized_source.contains("owner");
    let source_type = if owner_source {
        MemorySourceType::Owner
    } else if agent_id.is_some() {
        MemorySourceType::Agent
    } else if normalized_source.contains("tool") || normalized_source.contains("supervision") {
        MemorySourceType::Tool
    } else {
        MemorySourceType::Runtime
    };
    let mut scope = MemoryScope {
        project_id: project.map(str::to_owned),
        ..MemoryScope::default()
    };
    if let Some(agent_id) = agent_id.map(str::trim).filter(|value| !value.is_empty()) {
        scope.agent_ids.insert(agent_id.to_owned());
    }
    let lifecycle = if owner_source {
        MemoryLifecycle::Confirmed
    } else if verification == Some(MemoryVerification::Verified) {
        MemoryLifecycle::Active
    } else if verification == Some(MemoryVerification::Rejected) {
        MemoryLifecycle::Rejected
    } else {
        MemoryLifecycle::Observed
    };
    LegacyMetadata {
        kind: match category {
            MemoryCategory::User => MemoryKind::Preference,
            MemoryCategory::Operational => MemoryKind::ToolState,
            MemoryCategory::Analytical => MemoryKind::Fact,
            MemoryCategory::Interaction => {
                if normalized_source.contains("decision") {
                    MemoryKind::Decision
                } else {
                    MemoryKind::Conversation
                }
            }
        },
        provenance: MemoryProvenance {
            source_type,
            basis: MemorySourceBasis::Explicit,
            actor_id: source.trim().to_owned(),
            source_reference: None,
            observed_at_unix_ms,
        },
        sensitivity: if category == MemoryCategory::User {
            MemorySensitivity::Personal
        } else {
            MemorySensitivity::Public
        },
        lifecycle,
        scope,
    }
}

fn empty_object() -> Value {
    json!({})
}

const fn default_true() -> bool {
    true
}

fn validate_identifier(label: &str, value: &str) -> Result<(), String> {
    validate_text(label, value)?;
    if value.chars().count() > 256 {
        return Err(format!("Memory {label} exceeds 256 characters"));
    }
    validate_no_secret(value)
}

fn validate_provenance(provenance: &MemoryProvenance) -> Result<(), String> {
    validate_identifier("provenance actor", &provenance.actor_id)?;
    if let Some(reference) = provenance.source_reference.as_deref() {
        validate_identifier("provenance reference", reference)?;
    }
    if provenance.observed_at_unix_ms == 0 {
        return Err("Memory provenance requires an observation timestamp".into());
    }
    if provenance.source_type == MemorySourceType::ExternalProvider
        && provenance.basis != MemorySourceBasis::External
    {
        return Err("External-provider memory must use an external source basis".into());
    }
    Ok(())
}

fn validate_scope(scope: &MemoryScope) -> Result<(), String> {
    for (label, value) in [
        ("project scope", scope.project_id.as_deref()),
        ("goal scope", scope.goal_id.as_deref()),
    ] {
        if let Some(value) = value {
            validate_identifier(label, value)?;
        }
    }
    for agent_id in &scope.agent_ids {
        validate_identifier("agent scope", agent_id)?;
    }
    for provider_id in &scope.allowed_provider_ids {
        validate_identifier("provider scope", provider_id)?;
    }
    if scope.provider_exposure == MemoryProviderExposure::AllowList
        && scope.allowed_provider_ids.is_empty()
    {
        return Err("Provider memory exposure requires an explicit nonempty allow list".into());
    }
    Ok(())
}

fn validate_future_timestamp(label: &str, value: Option<u64>, now: u64) -> Result<(), String> {
    if value.is_some_and(|timestamp| timestamp <= now) {
        Err(format!("Memory {label} timestamp must be in the future"))
    } else {
        Ok(())
    }
}

fn constrained_initial_lifecycle(input: &StoreMemoryInput) -> MemoryLifecycle {
    if input.provenance.source_type == MemorySourceType::ExternalProvider
        || input.provenance.basis == MemorySourceBasis::External
    {
        MemoryLifecycle::Candidate
    } else if input.provenance.basis == MemorySourceBasis::Inferred {
        MemoryLifecycle::Inferred
    } else if input.provenance.source_type == MemorySourceType::Owner
        && input.lifecycle == MemoryLifecycle::Observed
    {
        MemoryLifecycle::Confirmed
    } else {
        input.lifecycle
    }
}

fn provenance_source_label(provenance: &MemoryProvenance) -> String {
    let source_type = match provenance.source_type {
        MemorySourceType::Owner => "owner",
        MemorySourceType::Runtime => "runtime",
        MemorySourceType::Agent => "agent",
        MemorySourceType::Tool => "tool",
        MemorySourceType::ExternalProvider => "external_provider",
        MemorySourceType::Legacy => "legacy",
    };
    format!("{source_type}:{}", provenance.actor_id.trim())
}

fn memory_revision(
    entry: &MemoryEntry,
    changed_by: &str,
    reason: &str,
    now: u64,
) -> MemoryRevision {
    MemoryRevision {
        revision: entry.revision.max(1),
        recorded_at_unix_ms: now,
        changed_by: changed_by.trim().to_owned(),
        reason: reason.trim().to_owned(),
        content: entry.content.clone(),
        structured_payload: entry.structured_payload.clone(),
        confidence: entry.confidence,
        lifecycle: entry.lifecycle,
    }
}

fn validate_entry(entry: &MemoryEntry) -> Result<(), String> {
    validate_identifier("id", &entry.id)?;
    if entry.model_version != MEMORY_ENTRY_SCHEMA_VERSION {
        return Err(format!(
            "Memory '{}' has unsupported entry version {}",
            entry.id, entry.model_version
        ));
    }
    if entry.revision == 0 {
        return Err(format!("Memory '{}' has no revision", entry.id));
    }
    if entry.lifecycle == MemoryLifecycle::Deleted {
        if !entry.content.is_empty()
            || !entry.structured_payload.is_null()
            || !entry.revisions.is_empty()
            || entry.experience.is_some()
            || entry.deleted_at_unix_ms.is_none()
        {
            return Err(format!(
                "Deleted memory '{}' still retains owner content",
                entry.id
            ));
        }
        return Ok(());
    }
    validate_text("subject", &entry.subject)?;
    validate_memory_content(&entry.content, &entry.structured_payload)?;
    validate_provenance(&entry.provenance)?;
    validate_scope(&entry.scope)?;
    if entry.sensitivity == MemorySensitivity::Secret {
        return Err(format!(
            "Memory '{}' is classified as secret and cannot be persisted",
            entry.id
        ));
    }
    if entry.deleted_at_unix_ms.is_some() {
        return Err(format!(
            "Active memory '{}' has an invalid deletion timestamp",
            entry.id
        ));
    }
    let mut prior_revision = 0;
    for revision in &entry.revisions {
        if revision.revision <= prior_revision || revision.revision >= entry.revision {
            return Err(format!(
                "Memory '{}' has an invalid revision history",
                entry.id
            ));
        }
        validate_identifier("revision actor", &revision.changed_by)?;
        validate_text("revision reason", &revision.reason)?;
        validate_memory_content(&revision.content, &revision.structured_payload)?;
        prior_revision = revision.revision;
    }
    Ok(())
}

fn clean_optional(value: Option<String>) -> Option<String> {
    value.and_then(|item| (!item.trim().is_empty()).then(|| item.trim().into()))
}

fn validate_text(label: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        Err(format!("Memory {label} cannot be empty"))
    } else {
        Ok(())
    }
}

fn validate_memory_content(content: &str, payload: &Value) -> Result<(), String> {
    if content.trim().is_empty() {
        return Err("Memory content cannot be empty".into());
    }
    if content.chars().count() > MAX_MEMORY_CONTENT_CHARS {
        return Err(format!(
            "Memory content exceeds {MAX_MEMORY_CONTENT_CHARS} characters"
        ));
    }
    let combined = format!("{} {}", content, payload);
    validate_no_secret(&combined)
}

/// Spoken announcements of a secret.
///
/// [`validate_no_secret`] catches credentials that *look* like credentials:
/// key prefixes, JWTs, PEM headers, high-entropy tokens. It cannot catch "my
/// password is the dog's name", because those are six ordinary words. Capture
/// reads dictated speech, where that is the normal shape a secret arrives in,
/// so it needs the announcement as well as the payload.
///
/// What this does **not** cover, stated plainly: a secret said with no
/// announcement and no recognisable shape — "the answer is Rosebud1993" — is
/// indistinguishable from any other short fact, and nothing deterministic can
/// separate them. The mitigations for that case are the owner's own controls
/// and the fact that every captured record is visible and deletable in the
/// memory UI, not a cleverer regex.
const SPOKEN_CREDENTIAL_CUES: &[&str] = &[
    "password",
    "passphrase",
    "pass phrase",
    "passcode",
    "pin is",
    "pin number",
    "my pin",
    "security code",
    "cvv",
    "one time code",
    "one-time code",
    "verification code",
    "recovery code",
    "backup code",
    "seed phrase",
    "recovery phrase",
    "api key",
    "secret key",
    "private key",
    "access token",
    "auth token",
    "authentication token",
    "license key",
    "licence key",
    "activation code",
    "account number",
    "routing number",
    "sort code",
    "card number",
    "credit card",
    "debit card",
    "social security number",
    "iban",
    "swift code",
    "otp code",
    "one time password",
    "2fa code",
    "my credentials",
    "credentials are",
    "login is",
];

/// Categories the owner gates separately through `allow_sensitive_storage`.
///
/// Coverage is health, money, legal exposure, and identity documents — the
/// four families where a record being merely *stored* is itself the risk. It
/// is deliberately blunt: a false positive costs one memory that the owner can
/// enable storage for, a false negative writes a medical detail into a store
/// he expected to hold his briefing preferences.
const SENSITIVE_TOPIC_CUES: &[&str] = &[
    "diagnos",
    "prescription",
    "prescribed",
    "medication",
    "my doctor",
    "therapist",
    "therapy",
    "mental health",
    "blood pressure",
    "pregnan",
    "my salary",
    "net worth",
    "my mortgage",
    "bank balance",
    "my debt",
    "passport number",
    "driver's license",
    "drivers license",
    "driving licence",
    "national insurance number",
    "my lawyer",
    "my attorney",
    "lawsuit",
    "custody",
    "divorce",
    "immigration status",
    "visa status",
];

/// Whether a statement announces or carries credential material.
///
/// Returns the family that fired rather than a bare bool, so the refusal can
/// be audited by category without the audit trail ever carrying the words.
pub(crate) fn statement_reveals_credential(statement: &str) -> Option<&'static str> {
    let lowered = statement.to_ascii_lowercase();
    if SPOKEN_CREDENTIAL_CUES
        .iter()
        .any(|cue| lowered.contains(cue))
    {
        return Some("spoken_credential");
    }
    if let Some(family) = statement_carries_numeric_secret(&lowered) {
        return Some(family);
    }
    validate_no_secret(statement)
        .is_err()
        .then_some("credential_material")
}

/// Nouns whose nearby digits are a secret rather than a fact.
///
/// Deliberately separate from [`SPOKEN_CREDENTIAL_CUES`]: those match a phrase
/// outright, these only fire when digits actually follow. "I keep forgetting
/// my account number" is a complaint and worth remembering; "my account number
/// is 4417 8890" is not.
const NUMERIC_SECRET_NOUNS: &[&str] = &[
    "pin",
    "passcode",
    "pass code",
    "cvv",
    "cvc",
    "security code",
    "access code",
    "alarm code",
    "door code",
    "gate code",
    "safe combination",
    "account number",
    "routing number",
    "sort code",
    "card number",
    "social security",
    "ssn",
    "tax id",
    "license key",
    "serial number",
    "otp",
    "seed phrase",
    "recovery phrase",
];

/// Structural detection for secrets that carry no cue phrase at all.
///
/// The lexical list cannot catch these and it was never going to. Two real
/// statements got straight through it into durable memory: "my Visa is 4111
/// 1111 1111 1111" (no cue matches "visa" — the only "visa" entry is
/// `"visa status"`, an immigration topic) and "my banking PIN for Chase is
/// 8812" (the substring is "banking pin for", which is neither `"pin is"` nor
/// `"my pin"`). Substring matching over hand-written phrases will always lose
/// this game, because the owner does not phrase things the way the list
/// anticipated.
///
/// So this looks at shape instead:
///
/// * a 13–19 digit run that satisfies Luhn is a payment card with very high
///   precision — the checksum is what keeps ordinary long numbers out; and
/// * a run of four or more digits close after one of
///   [`NUMERIC_SECRET_NOUNS`] is that noun's value.
///
/// It over-refuses rather than under-refuses, on the same asymmetry that
/// governs the rest of this module: a refused capture is visible and the owner
/// can rephrase, while a stored card number is invisible and permanent.
fn statement_carries_numeric_secret(lowered: &str) -> Option<&'static str> {
    let digits_only: String = lowered.chars().filter(char::is_ascii_digit).collect();
    // Scan every window rather than the whole run, since a card is usually
    // spoken inside a sentence that carries other numbers too.
    for length in (13..=19).rev() {
        if digits_only.len() < length {
            continue;
        }
        for start in 0..=digits_only.len() - length {
            if luhn_valid(&digits_only[start..start + length]) {
                return Some("payment_card");
            }
        }
    }
    for noun in NUMERIC_SECRET_NOUNS {
        let Some(at) = lowered.find(noun) else {
            continue;
        };
        // Only the text just after the noun: "the 4417 alarm code" is a label,
        // "alarm code is 4417" is the secret.
        let tail: String = lowered[at + noun.len()..].chars().take(24).collect();
        let mut run = 0_usize;
        for character in tail.chars() {
            if character.is_ascii_digit() {
                run += 1;
                if run >= 4 {
                    return Some("numeric_secret");
                }
            } else if !character.is_whitespace() && character != '-' {
                run = 0;
            }
        }
    }
    None
}

/// Luhn checksum — the thing that separates a card number from any other long
/// digit run, and the reason this can refuse cards without refusing phone
/// numbers, order references, or timestamps.
fn luhn_valid(digits: &str) -> bool {
    let mut sum = 0_u32;
    let mut double = false;
    for character in digits.chars().rev() {
        let Some(mut value) = character.to_digit(10) else {
            return false;
        };
        if double {
            value *= 2;
            if value > 9 {
                value -= 9;
            }
        }
        sum += value;
        double = !double;
    }
    sum.is_multiple_of(10)
}

/// How sensitive a captured statement is.
///
/// `Personal` is the floor: everything the owner says about himself is at
/// least that. `Sensitive` is what `allow_sensitive_storage` gates.
pub(crate) fn statement_sensitivity(statement: &str) -> MemorySensitivity {
    let lowered = statement.to_ascii_lowercase();
    if SENSITIVE_TOPIC_CUES.iter().any(|cue| lowered.contains(cue)) {
        MemorySensitivity::Sensitive
    } else {
        MemorySensitivity::Personal
    }
}

fn validate_no_secret(value: &str) -> Result<(), String> {
    let combined = value.to_ascii_lowercase();
    let secret_markers = [
        "-----begin private key-----", // gitleaks:allow -- detector marker
        "-----begin rsa private key-----",
        "-----begin openssh private key-----",
        "authorization: basic ",
        "authorization: bearer ",
        "password=",
        "password:",
        "api_key=",
        "api-key:",
        "\"api_key\":",
        "\"apikey\":",
        "\"api-key\":",
        "xi-api-key:",
        "access_token=",
        "\"access_token\":",
        "refresh_token=",
        "\"refresh_token\":",
        "client_secret=",
        "\"client_secret\":",
        "aws_secret_access_key",
    ];
    if secret_markers
        .iter()
        .any(|marker| combined.contains(marker))
    {
        return Err("Memory rejected because it appears to contain a secret or credential".into());
    }
    for token in value.split(|character: char| {
        character.is_whitespace()
            || matches!(
                character,
                '"' | '\'' | ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>'
            )
    }) {
        let token =
            token.trim_matches(|character: char| matches!(character, ':' | '=' | '/' | '\\' | '`'));
        let lowered = token.to_ascii_lowercase();
        let provider_token = [
            "sk-",
            "sk_live_",
            "rk_live_",
            "github_pat_",
            "glpat-",
            "xoxb-",
            "xoxp-",
            "xoxa-",
            "xoxr-",
            "ghp_",
        ]
        .iter()
        .any(|prefix| lowered.starts_with(prefix) && token.len() >= prefix.len().saturating_add(8));
        if provider_token || looks_like_jwt(token) || looks_like_high_entropy_secret(token) {
            return Err(
                "Memory rejected because it appears to contain a secret or credential".into(),
            );
        }
    }
    Ok(())
}

fn looks_like_jwt(value: &str) -> bool {
    let mut parts = value.split('.');
    let Some(header) = parts.next() else {
        return false;
    };
    let Some(payload) = parts.next() else {
        return false;
    };
    let Some(signature) = parts.next() else {
        return false;
    };
    parts.next().is_none()
        && header.starts_with("eyJ")
        && header.len() >= 8
        && payload.len() >= 8
        && signature.len() >= 8
}

fn looks_like_high_entropy_secret(value: &str) -> bool {
    if value.len() < 40
        || value.len() > 512
        || value.chars().all(|character| character.is_ascii_hexdigit())
    {
        return false;
    }
    let has_lower = value
        .chars()
        .any(|character| character.is_ascii_lowercase());
    let has_upper = value
        .chars()
        .any(|character| character.is_ascii_uppercase());
    let has_digit = value.chars().any(|character| character.is_ascii_digit());
    let token_characters = value
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '+' | '/' | '=')
        })
        .count();
    has_lower
        && has_upper
        && has_digit
        && token_characters == value.chars().count()
        && !value.contains('/')
}

fn experience_signature(input: &ExperienceInput) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}",
        normalize(&input.subject),
        normalize(input.project.as_deref().unwrap_or_default()),
        normalize(input.agent_id.as_deref().unwrap_or_default()),
        normalize(input.application.as_deref().unwrap_or_default()),
        normalize(input.tool.as_deref().unwrap_or_default()),
        normalize(&input.attempted_action),
    )
}

fn experience_signature_from_data(entry: &MemoryEntry, data: &ExperienceData) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}",
        normalize(&entry.subject),
        normalize(entry.project.as_deref().unwrap_or_default()),
        normalize(data.agent_id.as_deref().unwrap_or_default()),
        normalize(data.application.as_deref().unwrap_or_default()),
        normalize(data.tool.as_deref().unwrap_or_default()),
        normalize(&data.attempted_action),
    )
}

fn experience_summary(data: &ExperienceData, succeeded: bool, verified: bool) -> String {
    if succeeded && verified {
        format!(
            "Verified procedure: {}. Result: {}",
            data.attempted_action, data.actual_result
        )
    } else {
        format!(
            "Failed procedure: {}. Result: {}",
            data.attempted_action, data.actual_result
        )
    }
}

fn normalize(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Function words that carry no retrieval signal.
///
/// A spoken question is mostly scaffolding. "What did I say about the roof
/// last Tuesday" contains one term that identifies anything; without this
/// list, "what", "did", "say" and "about" count as matches, so a long entry
/// that happens to contain them outranks the short one that actually mentions
/// the roof. Kept deliberately narrow — only words that are never the subject
/// of a sentence — because dropping a real term is far worse than keeping a
/// weak one.
pub(crate) const RETRIEVAL_STOPWORDS: &[&str] = &[
    "about", "after", "again", "all", "and", "any", "are", "been", "before", "being", "but", "can",
    "could", "did", "does", "doing", "for", "from", "had", "has", "have", "her", "here", "him",
    "his", "how", "into", "its", "just", "like", "may", "might", "more", "much", "must", "not",
    "now", "our", "out", "she", "should", "some", "such", "than", "that", "the", "their", "them",
    "then", "there", "these", "they", "this", "those", "was", "were", "what", "when", "which",
    "who", "why", "will", "with", "would", "you", "your",
];

/// Distinct retrieval terms in a query or a stored record.
///
/// Two refinements over a bare split, both aimed at spoken language. Stopwords
/// are dropped (see [`RETRIEVAL_STOPWORDS`]). Trailing plurals are folded
/// because the owner rarely says a noun the same way twice, and "invoices"
/// failing to find "invoice" reads as amnesia rather than as a tokenizer
/// detail. Folding only the query side is enough: matching is substring
/// containment, so the singular stem still finds the plural in the text.
///
/// If stripping stopwords would leave nothing, the unfiltered terms are kept.
/// A question made entirely of function words is still a question, and
/// silently turning it into a match-everything query would be worse than
/// scoring it weakly.
pub(crate) fn search_terms(value: &str) -> BTreeSet<String> {
    let raw = value
        .split(|character: char| !character.is_alphanumeric() && character != '_')
        .map(str::to_ascii_lowercase)
        .filter(|term| term.len() >= 3)
        .collect::<BTreeSet<_>>();
    let filtered = raw
        .iter()
        .filter(|term| !RETRIEVAL_STOPWORDS.contains(&term.as_str()))
        .map(|term| singular_stem(term))
        .collect::<BTreeSet<_>>();
    if filtered.is_empty() { raw } else { filtered }
}

/// Fold a trailing plural "s" when it is plainly a plural marker.
///
/// Conservative on purpose: "process" and "status" must survive intact, and a
/// three-letter word has no room for a suffix worth stripping.
fn singular_stem(term: &str) -> String {
    let plural = term.len() > 3
        && term.ends_with('s')
        && !term.ends_with("ss")
        && !term.ends_with("us")
        && !term.ends_with("is");
    if plural {
        term[..term.len() - 1].to_string()
    } else {
        term.to_string()
    }
}

/// Which of `terms` appear in `haystack`, in the order the terms were given.
///
/// The single definition of "this record matches", shared by memory recall and
/// by conversation archive search so that the two cannot drift apart. Callers
/// that only need a score take the length; callers that must explain the hit
/// to the owner keep the words themselves.
pub(crate) fn matched_terms(terms: &BTreeSet<String>, haystack: &str) -> Vec<String> {
    let haystack = haystack.to_ascii_lowercase();
    terms
        .iter()
        .filter(|term| haystack.contains(term.as_str()))
        .cloned()
        .collect()
}

/// Score contributed by one matched term.
///
/// Exported to the archive so its own signals can be checked against it: any
/// bonus that is allowed to outweigh this would let a non-match beat a match.
pub(crate) const TERM_MATCH_WEIGHT: usize = 100;

fn concise(value: &str, limit: usize) -> String {
    let value = value.trim().trim_end_matches('.');
    if value.chars().count() <= limit {
        return value.into();
    }
    let mut output = value
        .chars()
        .take(limit.saturating_sub(1))
        .collect::<String>();
    while output.ends_with(char::is_whitespace) {
        output.pop();
    }
    output.push('…');
    output
}

fn status_wire(status: JobStatus) -> &'static str {
    match status {
        JobStatus::Queued => "queued",
        JobStatus::Starting => "starting",
        JobStatus::Running => "running",
        JobStatus::WaitingForTool => "waiting_for_tool",
        JobStatus::WaitingForApproval => "waiting_for_approval",
        JobStatus::Retrying => "retrying",
        JobStatus::Blocked => "blocked",
        JobStatus::Failed => "failed",
        JobStatus::Completed => "completed",
        JobStatus::Verified => "verified",
    }
}

fn incident_state_wire(state: IncidentState) -> &'static str {
    match state {
        IncidentState::Open => "open",
        IncidentState::Recovering => "recovering",
        IncidentState::Resolved => "resolved",
        IncidentState::Escalated => "escalated",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IncidentSeverity, JobProgress, VerificationStatus};

    fn service() -> MemoryService {
        let mut service = MemoryService::default();
        service.configure_identities([AgentIdentity {
            technical_id: "engineer".into(),
            display_name: "Tom".into(),
            role: "Engineer & Recovery Agent".into(),
            responsibility: "Repairs systems".into(),
            personality_descriptor: Some("methodical".into()),
        }]);
        service
    }

    fn experience(action: &str, succeeded: bool, verified: bool) -> ExperienceInput {
        ExperienceInput {
            category: MemoryCategory::Operational,
            subject: "publisher recovery".into(),
            project: Some("Eevee".into()),
            source: "supervision".into(),
            goal: "restore publisher worker".into(),
            agent_id: Some("engineer".into()),
            application: Some("Eevee".into()),
            tool: Some("Hermes".into()),
            observed_state: "connection failed".into(),
            attempted_action: action.into(),
            expected_result: "healthy worker".into(),
            actual_result: if succeeded {
                "worker healthy"
            } else {
                "connection failed again"
            }
            .into(),
            failure_category: (!succeeded).then(|| "connection_failure".into()),
            user_correction: None,
            successful_replacement_action: None,
            verification_evidence: verified
                .then(|| "fresh heartbeat".into())
                .into_iter()
                .collect(),
            app_or_tool_version: Some("1.0".into()),
            verified,
            succeeded,
            related_job_id: Some("job-1".into()),
            related_incident_id: Some("inc-1".into()),
        }
    }

    fn store_input(
        kind: MemoryKind,
        subject: &str,
        content: &str,
        source_type: MemorySourceType,
        basis: MemorySourceBasis,
    ) -> StoreMemoryInput {
        StoreMemoryInput {
            category: match kind {
                MemoryKind::Preference => MemoryCategory::User,
                MemoryKind::Decision | MemoryKind::Conversation => MemoryCategory::Interaction,
                MemoryKind::Fact | MemoryKind::Project | MemoryKind::LongTermPlan => {
                    MemoryCategory::Analytical
                }
                MemoryKind::Goal
                | MemoryKind::Routine
                | MemoryKind::Temporary
                | MemoryKind::ToolState
                | MemoryKind::Legacy => MemoryCategory::Operational,
            },
            kind,
            subject: subject.into(),
            project: Some("Eevee".into()),
            content: content.into(),
            structured_payload: json!({"safe": true}),
            confidence: Some(800),
            verification_status: None,
            outcome: None,
            expires_at_unix_ms: None,
            stale_after_unix_ms: None,
            provenance: MemoryProvenance {
                source_type,
                basis,
                actor_id: match source_type {
                    MemorySourceType::Owner => "owner",
                    MemorySourceType::Agent => "agent-a",
                    MemorySourceType::ExternalProvider => "external-analytics",
                    MemorySourceType::Tool => "tool-registry",
                    MemorySourceType::Runtime | MemorySourceType::Legacy => "eevee-runtime",
                }
                .into(),
                source_reference: Some("artifact-1".into()),
                observed_at_unix_ms: 10,
            },
            sensitivity: MemorySensitivity::Personal,
            lifecycle: MemoryLifecycle::Observed,
            scope: MemoryScope {
                project_id: Some("Eevee".into()),
                ..MemoryScope::default()
            },
            related_job_id: None,
            related_incident_id: None,
            pinned: false,
        }
    }

    #[test]
    fn repeated_success_promotes_and_failure_reduces_confidence() {
        let mut service = service();
        let first = service
            .record_experience(experience("restart worker", true, true), 1)
            .unwrap();
        let promoted = service
            .record_experience(experience("restart worker", true, true), 2)
            .unwrap();
        assert_eq!(first.id, promoted.id);
        assert!(promoted.confidence > first.confidence);
        let reduced = service
            .record_experience(experience("restart worker", false, false), 3)
            .unwrap();
        assert!(reduced.confidence < promoted.confidence);
        assert_eq!(reduced.outcome, MemoryOutcome::Failure);
    }

    #[test]
    fn corrected_verified_procedure_wins_retrieval() {
        let mut service = service();
        service
            .record_experience(experience("retry same connection", false, false), 1)
            .unwrap();
        let correction = service
            .record_correction(
                "publisher recovery".into(),
                Some("Eevee".into()),
                "Restart the worker with a fresh connection".into(),
                None,
                2,
            )
            .unwrap();
        let mut corrected = experience("restart worker with fresh connection", true, true);
        corrected.user_correction = Some("Restart the worker with a fresh connection".into());
        service.record_experience(corrected, 3).unwrap();
        assert_eq!(
            service
                .entries
                .get(&correction.id)
                .unwrap()
                .verification_status,
            MemoryVerification::Verified
        );
        let results = service.find_relevant(&MemoryQuery {
            query: "publisher recovery connection".into(),
            project: Some("Eevee".into()),
            agent_id: None,
            failure_category: None,
            categories: vec![],
            limit: Some(3),
            since_unix_ms: None,
            now_unix_ms: Some(4),
        });
        assert!(
            results[0].content.contains("Restart the worker")
                || results[0].content.contains("Verified procedure")
        );
        let procedures = service.verified_procedures(&MemoryQuery {
            query: "publisher recovery".into(),
            project: Some("Eevee".into()),
            limit: Some(5),
            ..MemoryQuery::default()
        });
        assert_eq!(procedures.len(), 1);
        assert!(procedures[0].content.contains("Verified procedure"));
    }

    #[test]
    fn superseding_and_bounded_retrieval_are_enforced() {
        let mut service = service();
        let old = service
            .remember_preference(
                "style".into(),
                None,
                "Use long reports".into(),
                "owner".into(),
                1,
            )
            .unwrap();
        let new = service
            .record_correction(
                "style".into(),
                None,
                "Use concise reports".into(),
                Some(old.id.clone()),
                2,
            )
            .unwrap();
        let results = service.find_relevant(&MemoryQuery {
            query: "reports".into(),
            limit: Some(1000),
            ..MemoryQuery::default()
        });
        assert!(results.len() <= MAX_RETRIEVAL_LIMIT);
        assert!(!results.iter().any(|entry| entry.id == old.id));
        assert!(results.iter().any(|entry| entry.id == new.id));
    }

    #[test]
    fn retrieval_can_be_bounded_by_recency() {
        let mut service = service();
        let old = service
            .remember_preference(
                "briefing style".into(),
                Some("Eevee".into()),
                "Use detailed briefings".into(),
                "owner".into(),
                10,
            )
            .unwrap();
        let recent = service
            .remember_preference(
                "briefing schedule".into(),
                Some("Eevee".into()),
                "Brief after verified activity".into(),
                "owner".into(),
                20,
            )
            .unwrap();
        let results = service.find_relevant(&MemoryQuery {
            project: Some("Eevee".into()),
            since_unix_ms: Some(15),
            now_unix_ms: Some(25),
            ..MemoryQuery::default()
        });
        assert!(!results.iter().any(|entry| entry.id == old.id));
        assert!(results.iter().any(|entry| entry.id == recent.id));
    }

    #[test]
    fn rejects_detectable_secrets() {
        let mut service = service();
        let result = service.remember_preference(
            "credential".into(),
            None,
            "api_key=not-for-memory".into(),
            "owner".into(),
            1,
        );
        assert!(result.unwrap_err().contains("secret"));
    }

    #[test]
    fn scoped_recall_requires_relevance_and_never_floods_an_empty_query() {
        let mut service = service();
        service
            .store_memory(
                store_input(
                    MemoryKind::Preference,
                    "briefing density",
                    "Use concise operational briefings",
                    MemorySourceType::Owner,
                    MemorySourceBasis::Explicit,
                ),
                10,
            )
            .unwrap();
        service
            .store_memory(
                store_input(
                    MemoryKind::Fact,
                    "build health",
                    "The signed application build passed verification",
                    MemorySourceType::Tool,
                    MemorySourceBasis::Explicit,
                ),
                11,
            )
            .unwrap();

        assert!(
            service
                .recall_scoped(&ScopedMemoryQuery {
                    now_unix_ms: Some(20),
                    ..ScopedMemoryQuery::default()
                })
                .is_empty()
        );
        assert!(
            service
                .recall_scoped(&ScopedMemoryQuery {
                    query: "calendar vacation".into(),
                    now_unix_ms: Some(20),
                    ..ScopedMemoryQuery::default()
                })
                .is_empty()
        );
        let relevant = service.recall_scoped(&ScopedMemoryQuery {
            query: "signed build verification".into(),
            now_unix_ms: Some(20),
            ..ScopedMemoryQuery::default()
        });
        assert_eq!(relevant.len(), 1);
        assert_eq!(relevant[0].kind, MemoryKind::Fact);
        assert_eq!(relevant[0].last_used_at_unix_ms, Some(20));
        assert_eq!(relevant[0].use_count, 1);
    }

    #[test]
    fn sensitive_recall_requires_both_owner_setting_and_explicit_request() {
        let mut service = service();
        let mut settings = service.owner_memory_settings().clone();
        settings.allow_sensitive_storage = true;
        service.set_owner_memory_settings(settings).unwrap();
        let mut input = store_input(
            MemoryKind::Fact,
            "private operating constraint",
            "The owner uses a private noncredential account identifier",
            MemorySourceType::Owner,
            MemorySourceBasis::Explicit,
        );
        input.sensitivity = MemorySensitivity::Sensitive;
        service.store_memory(input, 10).unwrap();

        let mut query = ScopedMemoryQuery {
            query: "private account identifier".into(),
            allow_sensitive: true,
            now_unix_ms: Some(20),
            requester: MemoryRequester::Owner {
                owner_id: "owner".into(),
            },
            ..ScopedMemoryQuery::default()
        };
        assert!(service.recall_scoped(&query).is_empty());
        let mut settings = service.owner_memory_settings().clone();
        settings.allow_sensitive_recall = true;
        service.set_owner_memory_settings(settings).unwrap();
        assert_eq!(service.recall_scoped(&query).len(), 1);
        query.allow_sensitive = false;
        assert!(service.recall_scoped(&query).is_empty());
        query.requester = MemoryRequester::Agent {
            agent_id: "agent-a".into(),
        };
        query.allow_sensitive = true;
        assert!(service.recall_scoped(&query).is_empty());
    }

    #[test]
    fn global_owner_control_disables_learning_and_recall_but_not_inspection() {
        let mut service = service();
        let stored = service
            .store_memory(
                store_input(
                    MemoryKind::Preference,
                    "briefing voice",
                    "Use the configured Eevee voice",
                    MemorySourceType::Owner,
                    MemorySourceBasis::Explicit,
                ),
                10,
            )
            .unwrap();
        let mut settings = service.owner_memory_settings().clone();
        settings.memory_enabled = false;
        service.set_owner_memory_settings(settings).unwrap();
        assert!(service.entries().is_empty());
        assert!(
            service
                .recall_scoped(&ScopedMemoryQuery {
                    query: "Eevee voice".into(),
                    now_unix_ms: Some(20),
                    ..ScopedMemoryQuery::default()
                })
                .is_empty()
        );
        assert!(
            service
                .remember_preference(
                    "another preference".into(),
                    None,
                    "Do something".into(),
                    "owner".into(),
                    20
                )
                .unwrap_err()
                .contains("disabled")
        );
        assert_eq!(service.inspect_memory(&stored.id).unwrap().id, stored.id);
    }

    #[test]
    fn correction_keeps_revision_history_and_deletion_erases_actual_content() {
        let mut service = service();
        let stored = service
            .store_memory(
                store_input(
                    MemoryKind::Preference,
                    "response format",
                    "Use lengthy responses",
                    MemorySourceType::Owner,
                    MemorySourceBasis::Explicit,
                ),
                10,
            )
            .unwrap();
        let corrected = service
            .correct_memory(
                &stored.id,
                MemoryCorrectionInput {
                    content: "Use concise responses".into(),
                    structured_payload: json!({"format": "concise"}),
                    reason: "owner corrected the preference".into(),
                    actor_id: "owner".into(),
                    confidence: Some(950),
                    owner_confirmed: true,
                },
                20,
            )
            .unwrap();
        assert_eq!(corrected.revision, 2);
        assert_eq!(corrected.revisions.len(), 1);
        assert_eq!(corrected.revisions[0].content, "Use lengthy responses");
        assert_eq!(corrected.lifecycle, MemoryLifecycle::Confirmed);

        let deleted = service.delete_memory(&stored.id, "owner", 30).unwrap();
        assert_eq!(deleted.lifecycle, MemoryLifecycle::Deleted);
        assert!(deleted.content.is_empty());
        assert!(deleted.structured_payload.is_null());
        assert!(deleted.revisions.is_empty());
        assert_eq!(deleted.subject, "[deleted]");
        let payload = service.to_durable_json().unwrap();
        assert!(!payload.contains("lengthy"));
        assert!(!payload.contains("concise"));
        assert_eq!(service.purge_deleted_memories(), 1);
        assert!(service.inspect_memory(&stored.id).is_none());
    }

    #[test]
    fn external_records_cannot_poison_recall_before_owner_confirmation() {
        let mut service = service();
        let mut settings = service.owner_memory_settings().clone();
        settings.allow_external_recall = true;
        service.set_owner_memory_settings(settings).unwrap();
        let mut input = store_input(
            MemoryKind::Fact,
            "external claim",
            "A third-party source claims the build is failing",
            MemorySourceType::ExternalProvider,
            MemorySourceBasis::External,
        );
        input.lifecycle = MemoryLifecycle::Active;
        input.sensitivity = MemorySensitivity::Public;
        let candidate = service.store_memory(input, 10).unwrap();
        assert_eq!(candidate.lifecycle, MemoryLifecycle::Candidate);
        let query = ScopedMemoryQuery {
            query: "build failing".into(),
            allow_external: true,
            now_unix_ms: Some(20),
            ..ScopedMemoryQuery::default()
        };
        assert!(service.recall_scoped(&query).is_empty());
        service.confirm_memory(&candidate.id, "owner", 21).unwrap();
        assert_eq!(service.recall_scoped(&query).len(), 1);
    }

    #[test]
    fn stale_expired_and_rejected_memory_never_enters_recall() {
        let mut service = service();
        let mut stale = store_input(
            MemoryKind::Fact,
            "temporary build observation",
            "The build queue is currently busy",
            MemorySourceType::Tool,
            MemorySourceBasis::Explicit,
        );
        stale.stale_after_unix_ms = Some(50);
        let stale = service.store_memory(stale, 10).unwrap();
        let rejected = service
            .store_memory(
                store_input(
                    MemoryKind::Fact,
                    "unconfirmed build claim",
                    "The build queue has a permanent failure",
                    MemorySourceType::Runtime,
                    MemorySourceBasis::Inferred,
                ),
                11,
            )
            .unwrap();
        service.reject_memory(&rejected.id, "owner", 20).unwrap();
        let expired = service
            .store_memory(
                store_input(
                    MemoryKind::Fact,
                    "short-lived build fact",
                    "The current build worker is available",
                    MemorySourceType::Tool,
                    MemorySourceBasis::Explicit,
                ),
                12,
            )
            .unwrap();
        service.expire_memory(&expired.id, "runtime", 21).unwrap();
        let results = service.recall_scoped(&ScopedMemoryQuery {
            query: "build queue worker".into(),
            now_unix_ms: Some(60),
            ..ScopedMemoryQuery::default()
        });
        assert!(results.is_empty());
        assert_eq!(
            service.inspect_memory(&stale.id).unwrap().lifecycle,
            MemoryLifecycle::Observed
        );
        assert_eq!(
            service.inspect_memory(&rejected.id).unwrap().lifecycle,
            MemoryLifecycle::Rejected
        );
        assert_eq!(
            service.inspect_memory(&expired.id).unwrap().lifecycle,
            MemoryLifecycle::Expired
        );
    }

    #[test]
    fn agents_and_providers_receive_only_explicitly_scoped_public_memory() {
        let mut service = service();
        let mut settings = service.owner_memory_settings().clone();
        settings.allow_provider_recall = true;
        settings.allowed_provider_ids.insert("provider-a".into());
        service.set_owner_memory_settings(settings).unwrap();
        let mut input = store_input(
            MemoryKind::Routine,
            "safe build routine",
            "Run the read-only status check before reporting",
            MemorySourceType::Runtime,
            MemorySourceBasis::Explicit,
        );
        input.sensitivity = MemorySensitivity::Public;
        input.scope.runtime_visible = false;
        input.scope.agent_ids.insert("agent-a".into());
        input.scope.provider_exposure = MemoryProviderExposure::AllowList;
        input.scope.allowed_provider_ids.insert("provider-a".into());
        service.store_memory(input, 10).unwrap();

        let agent_query = |agent_id: &str| ScopedMemoryQuery {
            query: "read-only status check".into(),
            requester: MemoryRequester::Agent {
                agent_id: agent_id.into(),
            },
            now_unix_ms: Some(20),
            ..ScopedMemoryQuery::default()
        };
        assert_eq!(service.recall_scoped(&agent_query("agent-a")).len(), 1);
        assert!(service.recall_scoped(&agent_query("agent-b")).is_empty());
        let provider_query = |provider_id: &str| ScopedMemoryQuery {
            query: "read-only status check".into(),
            requester: MemoryRequester::Provider {
                provider_id: provider_id.into(),
            },
            now_unix_ms: Some(20),
            ..ScopedMemoryQuery::default()
        };
        assert_eq!(
            service.recall_scoped(&provider_query("provider-a")).len(),
            1
        );
        assert!(
            service
                .recall_scoped(&provider_query("provider-b"))
                .is_empty()
        );
    }

    #[test]
    fn durable_json_migrates_legacy_entries_and_rejects_future_versions() {
        let legacy = json!({
            "entries": {
                "memory-1": {
                    "id": "memory-1",
                    "category": "user",
                    "subject": "briefing style",
                    "project": "Eevee",
                    "source": "owner",
                    "created_at_unix_ms": 10,
                    "updated_at_unix_ms": 10,
                    "content": "Use concise briefings",
                    "structured_payload": {},
                    "confidence": 900,
                    "verification_status": "verified",
                    "related_job_id": null,
                    "related_incident_id": null,
                    "outcome": "unknown",
                    "expires_at_unix_ms": null,
                    "stale_after_unix_ms": null,
                    "superseded_by": null,
                    "experience": null
                }
            },
            "next_sequence": 1
        })
        .to_string();
        let restored = MemoryService::from_durable_json(&legacy).unwrap();
        assert_eq!(restored.schema_version(), MEMORY_SERVICE_SCHEMA_VERSION);
        let entry = restored.inspect_memory("memory-1").unwrap();
        assert_eq!(entry.kind, MemoryKind::Preference);
        assert_eq!(entry.lifecycle, MemoryLifecycle::Confirmed);
        assert_eq!(entry.model_version, MEMORY_ENTRY_SCHEMA_VERSION);
        assert_eq!(entry.revision, 1);
        let round_trip = MemoryService::from_durable_json(&restored.to_durable_json().unwrap())
            .expect("current memory payload should round-trip");
        assert_eq!(round_trip, restored);

        let future = json!({
            "schema_version": MEMORY_SERVICE_SCHEMA_VERSION + 1
        })
        .to_string();
        assert!(
            MemoryService::from_durable_json(&future)
                .unwrap_err()
                .contains("Unsupported memory schema")
        );
    }

    #[test]
    fn hard_secret_detection_covers_structured_credentials_and_tokens() {
        let mut service = service();
        for content in [
            r#"{"apiKey":"not-for-memory"}"#,
            "authorization: basic not-for-memory",
            "sk-proj-1234567890abcdefghijklmnopqrstuv",
            "ghp_1234567890abcdefghijklmnopqrstuv",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJvd25lciJ9.signature123456", // gitleaks:allow -- rejection fixture
            "Aa1bcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMN",
        ] {
            let result = service.remember_preference(
                "credential".into(),
                None,
                content.into(),
                "owner".into(),
                1,
            );
            assert!(result.unwrap_err().contains("secret"));
        }
        assert_eq!(
            statement_reveals_credential("local_repository_git_v1 passed for agent-task-job-573"),
            None
        );
    }

    fn supervised_job(status: JobStatus) -> SupervisedJob {
        SupervisedJob {
            job_id: "job-1".into(),
            agent_id: "engineer".into(),
            agent_name: "Recovery".into(),
            objective: "repair the publisher worker".into(),
            correlation_id: "corr-1".into(),
            status,
            queued_at_unix_ms: 1,
            started_at_unix_ms: Some(2),
            last_heartbeat_unix_ms: Some(3),
            last_progress_unix_ms: 4,
            progress: JobProgress {
                percent: Some(100),
                current_step: "done".into(),
            },
            retries: 2,
            failures: 2,
            failure: Some("two connection attempts failed".into()),
            completion_summary: Some("publisher worker healthy".into()),
            verification_status: if status == JobStatus::Verified {
                VerificationStatus::Verified
            } else {
                VerificationStatus::Pending
            },
            verification_evidence: vec!["fresh heartbeat".into()],
            verified_at_unix_ms: (status == JobStatus::Verified).then_some(5),
        }
    }

    #[test]
    fn reporting_returns_structured_facts_and_never_marks_unverified_success() {
        let service = service();
        let completed = service.report_for_job(&supervised_job(JobStatus::Completed));
        assert_eq!(completed.agent.display_name, "Tom");
        assert_eq!(completed.agent.role, "Engineer & Recovery Agent");
        assert_eq!(completed.status, "completed");
        assert!(!completed.outcome_verified);
        let verified = service.report_for_job(&supervised_job(JobStatus::Verified));
        assert_eq!(verified.verification_evidence, vec!["fresh heartbeat"]);
        assert_eq!(verified.retries, 2);
        assert_eq!(verified.failures, 2);
        assert!(verified.outcome_verified);
        for report in [completed, verified] {
            assert_eq!(report.agent.display_name, "Tom");
            assert_eq!(report.agent.role, "Engineer & Recovery Agent");
            assert_eq!(report.task.as_deref(), Some("repair the publisher worker"));
        }
    }

    #[test]
    fn incident_reporting_and_reported_tracking_are_deterministic() {
        let mut service = service();
        let job = supervised_job(JobStatus::Verified);
        let incident = Incident {
            incident_id: "inc-1".into(),
            timestamp_unix_ms: 3,
            affected_agent: "engineer".into(),
            job_id: "job-1".into(),
            failure_type: "connection_failure".into(),
            severity: IncidentSeverity::Error,
            logs: vec!["concise failure".into()],
            attempted_recovery: vec![],
            current_state: IncidentState::Resolved,
            final_outcome: Some("healthy".into()),
        };
        let report = service.report_for_incident(&incident, Some(&job));
        assert_eq!(report.agent.display_name, "Tom");
        assert_eq!(report.issue.as_deref(), Some("healthy"));
        assert!(report.outcome_verified);
        service.mark_reported(&report.event_id, 9);
        let snapshot = SupervisionSnapshot {
            agents: vec![],
            jobs: vec![job],
            incidents: vec![incident],
            summary: Default::default(),
        };
        assert!(
            service
                .unreported_activity(&snapshot)
                .iter()
                .all(|item| item.event_id != report.event_id)
        );
    }
}
