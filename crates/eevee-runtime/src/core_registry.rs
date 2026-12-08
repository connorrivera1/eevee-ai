//! EEVEE Core ownership of capabilities, workspaces, projects, authorization,
//! and the cross-domain failure journal.
//!
//! The pure contracts live in `eevee-capabilities`. This adapter imports the
//! existing lightweight project records so migration is additive and current
//! installations do not lose project context while callers move to the typed
//! registry.

use std::collections::{BTreeMap, BTreeSet};

use eevee_actions::{ProjectRecord, ToolAvailability, ToolDescriptor, ToolRisk};
pub use eevee_capabilities::*;
use serde::{Deserialize, Serialize};

use crate::EeveeRuntime;

const LEGACY_WORKSPACE_ID: &str = "workspace.legacy";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityInstallManifest {
    pub definition: CapabilityDefinition,
    pub availability: CapabilityAvailability,
}

pub fn import_legacy_projects(
    state: &mut CoreRegistryState,
    projects: &[ProjectRecord],
    current_project_id: Option<&str>,
    now_unix_ms: u64,
) -> Result<bool, String> {
    if projects.is_empty() {
        return Ok(false);
    }
    let pending = projects
        .iter()
        .map(|legacy| Ok((ProjectId::new(legacy.id.clone())?, legacy)))
        .collect::<Result<Vec<_>, String>>()?
        .into_iter()
        .filter(|(id, _)| state.workspaces.project(id).is_none())
        .collect::<Vec<_>>();
    let workspace_id = WorkspaceId::new(LEGACY_WORKSPACE_ID)?;
    let mut changed = false;
    if !pending.is_empty() {
        changed = state.workspaces.upsert_workspace(
            WorkspaceDefinition {
                id: workspace_id.clone(),
                name: "Imported Projects".into(),
                description:
                    "Compatibility workspace for projects created before the typed registry".into(),
                supported_project_types: vec![ProjectType::Custom("legacy".into())],
                root_paths: Vec::new(),
                capability_prefixes: Vec::new(),
            },
            now_unix_ms,
        )?;
    }
    for (project_id, legacy) in pending {
        let mut metadata = BTreeMap::new();
        if !legacy.owner_agent.trim().is_empty() {
            metadata.insert("legacy_owner_agent".into(), legacy.owner_agent.clone());
        }
        if !legacy.summary.trim().is_empty() {
            metadata.insert("legacy_summary".into(), legacy.summary.clone());
        }
        let timestamp = legacy.updated_at_unix_ms.min(u128::from(u64::MAX)) as u64;
        changed |= state.workspaces.upsert_project(
            ProjectDefinition {
                id: project_id,
                workspace_id: workspace_id.clone(),
                name: legacy.name.clone(),
                project_type: ProjectType::Custom("legacy".into()),
                status: legacy_status(&legacy.status),
                local_root: None,
                repository: RepositoryBinding::None,
                capability_ids: BTreeSet::new(),
                metadata,
                created_at_unix_ms: timestamp,
                updated_at_unix_ms: timestamp,
            },
            now_unix_ms,
        )?;
    }
    if let Some(current) = current_project_id {
        let id = ProjectId::new(current)?;
        if state.workspaces.active_project_id() != Some(&id) {
            state.workspaces.set_active_project(Some(id), now_unix_ms)?;
            changed = true;
        }
    }
    state.refresh_updated_at();
    state.validate()?;
    Ok(changed)
}

fn legacy_status(status: &str) -> ProjectStatus {
    match status.trim().to_ascii_lowercase().as_str() {
        "proposed" => ProjectStatus::Proposed,
        "paused" => ProjectStatus::Paused,
        "blocked" => ProjectStatus::Blocked,
        "completed" | "complete" | "done" => ProjectStatus::Completed,
        "archived" => ProjectStatus::Archived,
        _ => ProjectStatus::Active,
    }
}

impl EeveeRuntime {
    /// Install or upgrade one complete capability contract without changing
    /// the conversational model or any unrelated subsystem.
    ///
    /// The manifest is accepted only when all of its declared tools, workspace
    /// associations, presentation surface, permissions, risk, verification,
    /// failure behavior, and examples validate against the currently running
    /// Core. This is the runtime boundary behind directive sections 192 and
    /// 203; persisting the returned Core state makes the installation survive
    /// restart, while invalid or partially wired manifests change nothing.
    pub fn install_capability_manifest_json(
        &mut self,
        manifest_json: &str,
        now_unix_ms: u64,
    ) -> Result<RegistrationChange, String> {
        if manifest_json.is_empty() || manifest_json.len() > 256 * 1024 {
            return Err("Capability manifest must be 1-262144 UTF-8 bytes".into());
        }
        let manifest: CapabilityInstallManifest = serde_json::from_str(manifest_json)
            .map_err(|error| format!("Capability manifest is invalid: {error}"))?;
        manifest.definition.validate()?;

        for workspace_id in &manifest.definition.workspace_associations {
            if self
                .core_registry
                .workspaces
                .workspace(workspace_id)
                .is_none()
            {
                return Err(format!(
                    "Capability manifest references unknown workspace '{workspace_id}'"
                ));
            }
        }
        if let Some(surface_id) = manifest
            .definition
            .presentation
            .preferred_surface
            .as_deref()
            && self.domain_state.surfaces.definition(surface_id).is_none()
        {
            return Err(format!(
                "Capability manifest references unknown surface '{surface_id}'"
            ));
        }
        let execution_tools = if manifest.definition.tool_ids.is_empty() {
            vec!["eevee.agent.dispatch"]
        } else {
            manifest
                .definition
                .tool_ids
                .iter()
                .map(String::as_str)
                .collect()
        };
        for tool_id in execution_tools {
            self.tool_registry
                .require_available(tool_id)
                .map_err(|error| {
                    format!("Capability manifest tool '{tool_id}' is not executable: {error}")
                })?;
        }

        self.register_capability(manifest.definition, manifest.availability, now_unix_ms)
    }

    /// Register every executable tool as a discoverable base capability.
    /// Higher-level capabilities may compose these, but no shipped action is
    /// allowed to remain invisible to the capability resolver.
    pub fn ensure_builtin_capabilities(&mut self, now_unix_ms: u64) -> Result<usize, String> {
        let descriptors = self.tool_registry.descriptors();
        let before = self.core_registry.clone();
        let revision_before = self.snapshot_revision;
        let result = (|| {
            let mut changed = 0;
            for descriptor in descriptors {
                let definition = capability_from_tool(&descriptor)?;
                let availability = match &descriptor.availability {
                    ToolAvailability::Available => CapabilityAvailability::Available,
                    ToolAvailability::Degraded { reason } => CapabilityAvailability::Degraded {
                        reason: reason.clone(),
                    },
                    ToolAvailability::Unavailable { reason } => {
                        CapabilityAvailability::Unavailable {
                            reason: reason.clone(),
                        }
                    }
                };
                if self.register_capability(definition, availability, now_unix_ms)?
                    != RegistrationChange::Unchanged
                {
                    changed += 1;
                }
            }
            for (definition, availability) in builtin_composite_capabilities()? {
                if self.register_capability(definition, availability, now_unix_ms)?
                    != RegistrationChange::Unchanged
                {
                    changed += 1;
                }
            }
            self.core_registry.validate()?;
            Ok(changed)
        })();
        if result.is_err() {
            self.core_registry = before;
            self.snapshot_revision = revision_before;
        }
        result
    }
}

struct BuiltinCapabilitySpec {
    id: &'static str,
    description: &'static str,
    intents: &'static [&'static str],
    required_inputs: &'static [&'static str],
    optional_inputs: &'static [&'static str],
    tool_ids: &'static [&'static str],
    minimum: WorkerTier,
    preferred: WorkerTier,
    risk_category: RiskCategory,
    risk_level: RiskLevel,
    surface: &'static str,
    verifier: &'static str,
    permission_id: &'static str,
    permission_scope: &'static str,
    positive_example: &'static str,
    negative_example: &'static str,
    availability: CapabilityAvailability,
}

fn builtin_composite_capabilities()
-> Result<Vec<(CapabilityDefinition, CapabilityAvailability)>, String> {
    let specs = vec![
        BuiltinCapabilitySpec {
            id: "cognition.background_reasoning",
            description: "Investigate one substantive problem detected in consent-eligible ambient context, preserve the result as an unspoken thought, and take no external or mutating action.",
            intents: &["background_reasoning", "silent_problem_investigation"],
            required_inputs: &["objective"],
            optional_inputs: &["ambient_context_reference"],
            tool_ids: &["eevee.agent.dispatch"],
            minimum: WorkerTier::Luna,
            preferred: WorkerTier::Luna,
            risk_category: RiskCategory::Ordinary,
            risk_level: RiskLevel::Low,
            surface: "surface.status",
            verifier: "verifier.cognition.background_result",
            permission_id: "ambient_read_only_reasoning",
            permission_scope: "consent-eligible local semantic context and read-only reasoning only",
            positive_example: "Silently think through the substantive problem in the current conversation",
            negative_example: "Interrupt the room or mutate a system because a problem was overheard",
            availability: CapabilityAvailability::Available,
        },
        BuiltinCapabilitySpec {
            id: "news.get_current_events",
            description: "Retrieve current events from live sources, cross-check material claims, preserve source and publication-time truth, and render the dedicated News Surface.",
            intents: &["get_current_events", "news_briefing", "follow_news_story"],
            required_inputs: &["objective"],
            optional_inputs: &["topic", "location", "selected_story_id", "recency_days"],
            tool_ids: &["eevee.current_information.lookup", "eevee.presentation.show_surface"],
            minimum: WorkerTier::Luna,
            preferred: WorkerTier::Luna,
            risk_category: RiskCategory::Ordinary,
            risk_level: RiskLevel::Low,
            surface: "surface.news",
            verifier: "verifier.news.live_sources",
            permission_id: "news_network_read",
            permission_scope: "bounded read-only current-events retrieval from public sources",
            positive_example: "What important news happened overnight",
            negative_example: "Answer current news from model memory without live retrieval",
            availability: CapabilityAvailability::Available,
        },
        BuiltinCapabilitySpec {
            id: "architecture.design",
            description: "Research, compare, edit, and validate a persistent system architecture graph.",
            intents: &["design_architecture", "compare_architecture", "validate_architecture"],
            required_inputs: &["objective"],
            optional_inputs: &["constraints", "graph_id"],
            tool_ids: &["eevee.agent.dispatch", "eevee.presentation.show_surface"],
            minimum: WorkerTier::Terra,
            preferred: WorkerTier::Sol,
            risk_category: RiskCategory::Ordinary,
            risk_level: RiskLevel::Medium,
            surface: "surface.architecture",
            verifier: "verifier.architecture.graph",
            permission_id: "architecture_research",
            permission_scope: "read sources and mutate only the selected architecture graph",
            positive_example: "Design the architecture for this system and show me alternatives",
            negative_example: "Open the current map",
            availability: CapabilityAvailability::Available,
        },
        BuiltinCapabilitySpec {
            id: "research.quick",
            description: "Answer a bounded factual question with source-backed evidence and explicit uncertainty.",
            intents: &["research_quick", "look_up_fact"],
            required_inputs: &["objective"],
            optional_inputs: &["recency_days", "domains"],
            tool_ids: &["eevee.current_information.lookup", "eevee.presentation.show_surface"],
            minimum: WorkerTier::Luna,
            preferred: WorkerTier::Luna,
            risk_category: RiskCategory::Ordinary,
            risk_level: RiskLevel::Low,
            surface: "surface.research",
            verifier: "verifier.research.sources",
            permission_id: "research_network_read",
            permission_scope: "bounded read-only public research",
            positive_example: "Research this fact and show me the sources",
            negative_example: "Publish this post",
            availability: CapabilityAvailability::Available,
        },
        BuiltinCapabilitySpec {
            id: "research.deep_investigation",
            description: "Run a persistent multi-source or detective investigation with hypotheses, contradictions, a timeline, and a supported conclusion.",
            intents: &["research_deep_investigation", "detective_investigation", "trace_causality"],
            required_inputs: &["objective"],
            optional_inputs: &["workspace_id", "known_facts", "time_limit_minutes"],
            tool_ids: &["eevee.agent.dispatch", "eevee.presentation.show_surface"],
            minimum: WorkerTier::Terra,
            preferred: WorkerTier::Sol,
            risk_category: RiskCategory::Ordinary,
            risk_level: RiskLevel::Medium,
            surface: "surface.research",
            verifier: "verifier.research.independent_evidence",
            permission_id: "research_network_read",
            permission_scope: "bounded read-only evidence collection and durable research state",
            positive_example: "Something about this does not add up. Figure out what happened",
            negative_example: "Tell me the current time",
            availability: CapabilityAvailability::Available,
        },
        BuiltinCapabilitySpec {
            id: "meridian.investigate_customer",
            description: "Trace a MyMeridian customer complaint across account evidence, logs, integrations, calculations, code, repair, and independent verification.",
            intents: &[
                "meridian.investigate_customer",
                "investigate_meridian_customer",
                "inspect_profit_discrepancy",
                "reproduce_meridian_bug",
            ],
            required_inputs: &["case_id"],
            optional_inputs: &["merchant_reference", "symptom"],
            tool_ids: &["eevee.agent.dispatch", "eevee.presentation.show_surface"],
            minimum: WorkerTier::Terra,
            preferred: WorkerTier::Sol,
            risk_category: RiskCategory::Finance,
            risk_level: RiskLevel::High,
            surface: "surface.meridian",
            verifier: "verifier.meridian.independent_case",
            permission_id: "meridian_case_read",
            permission_scope: "selected merchant case and explicitly authorized development workspace",
            positive_example: "Investigate why this merchant's profit does not match Shopify",
            negative_example: "Send a customer response without review",
            availability: CapabilityAvailability::Degraded {
                reason: "The durable workflow exists, but live Meridian account and production connectors must be verified per case".into(),
            },
        },
        BuiltinCapabilitySpec {
            id: "rankforge.recover_failed_upload",
            description: "Inspect a failed RankForge job, apply a bounded recovery, resume the original pipeline state, and verify each requested platform delivery.",
            intents: &["recover_rankforge_upload", "repair_rankforge_pipeline"],
            required_inputs: &["job_id"],
            optional_inputs: &["platform", "failure_id"],
            tool_ids: &["eevee.agent.dispatch", "eevee.presentation.show_surface"],
            minimum: WorkerTier::Luna,
            preferred: WorkerTier::Terra,
            risk_category: RiskCategory::Communication,
            risk_level: RiskLevel::High,
            surface: "surface.rankforge",
            verifier: "verifier.rankforge.public_delivery",
            permission_id: "rankforge_selected_job",
            permission_scope: "the selected RankForge job; publishing still requires its normal authorization",
            positive_example: "Recover the failed upload and verify it on every platform",
            negative_example: "Call a scheduled upload publicly delivered",
            availability: CapabilityAvailability::Degraded {
                reason: "Recovery is registered; live provider credentials and per-platform public receipts remain runtime gates".into(),
            },
        },
        BuiltinCapabilitySpec {
            id: "rankforge.analyze_video",
            description: "Analyze a selected RankForge video's hook, retention, completion, engagement, traffic source, timing, topic, and comparable videos without inventing unavailable metrics.",
            intents: &["analyze_rankforge_video", "explain_video_performance"],
            required_inputs: &["job_id"],
            optional_inputs: &["comparison_job_ids"],
            tool_ids: &["eevee.agent.dispatch", "eevee.presentation.show_surface"],
            minimum: WorkerTier::Luna,
            preferred: WorkerTier::Terra,
            risk_category: RiskCategory::Ordinary,
            risk_level: RiskLevel::Low,
            surface: "surface.rankforge",
            verifier: "verifier.rankforge.analytics_receipt",
            permission_id: "rankforge_analytics_read",
            permission_scope: "read-only analytics for the selected RankForge video",
            positive_example: "Why did this selected video flop",
            negative_example: "Publish this video",
            availability: CapabilityAvailability::Available,
        },
        BuiltinCapabilitySpec {
            id: "marketing.generate_campaign_brief",
            description: "Create a source-backed campaign brief with audience, positioning, creative angles, asset plan, and explicit spend and publish gates.",
            intents: &[
                "marketing.generate_campaign_brief",
                "generate_campaign_brief",
                "plan_marketing_campaign",
            ],
            required_inputs: &["objective", "product_reference"],
            optional_inputs: &["audience", "platforms", "spend_cap_micros"],
            tool_ids: &[
                "eevee.marketing.create_campaign_draft",
                "eevee.presentation.show_surface",
            ],
            minimum: WorkerTier::Terra,
            preferred: WorkerTier::Terra,
            risk_category: RiskCategory::Finance,
            risk_level: RiskLevel::Medium,
            surface: "surface.marketing",
            verifier: "verifier.marketing.brief",
            permission_id: "marketing_draft_only",
            permission_scope: "research and local draft artifacts only; no spend or publication",
            positive_example: "Make a campaign brief and five creative angles for this product",
            negative_example: "Spend money and publish without my authorization",
            availability: CapabilityAvailability::Available,
        },
        BuiltinCapabilitySpec {
            id: "project.create",
            description: "Create a durable project workspace, preserve local and repository identity, plan the objective, and open its project surface.",
            intents: &["create_project", "start_new_project"],
            required_inputs: &["name", "objective"],
            optional_inputs: &["local_root", "repository", "project_type"],
            tool_ids: &["eevee.project.create"],
            minimum: WorkerTier::Terra,
            preferred: WorkerTier::Terra,
            risk_category: RiskCategory::Ordinary,
            risk_level: RiskLevel::Medium,
            surface: "surface.project",
            verifier: "verifier.project.registry",
            permission_id: "project_workspace",
            permission_scope: "create one durable project record; filesystem and repository mutations retain their own gates",
            positive_example: "Create a new project for this application",
            negative_example: "Delete an existing repository",
            availability: CapabilityAvailability::Available,
        },
        BuiltinCapabilitySpec {
            id: "skill.promote_verified_workflow",
            description: "Evaluate a verified repeatable workflow and promote it into a versioned reusable skill without weakening its permissions or verification gates.",
            intents: &["promote_verified_workflow", "create_reusable_skill"],
            required_inputs: &[
                "source_execution_id",
                "regression_execution_id",
                "skill_id",
                "intent",
            ],
            optional_inputs: &[],
            tool_ids: &["eevee.skill.promote_verified_workflow"],
            minimum: WorkerTier::Terra,
            preferred: WorkerTier::Terra,
            risk_category: RiskCategory::Security,
            risk_level: RiskLevel::High,
            surface: "surface.status",
            verifier: "verifier.skill.replay",
            permission_id: "skill_registry_write",
            permission_scope: "versioned skill registry only after a verified successful execution",
            positive_example: "Turn that verified workflow into a reusable skill",
            negative_example: "Learn from an unverified failed attempt",
            availability: CapabilityAvailability::Available,
        },
        BuiltinCapabilitySpec {
            id: "health.get_ecg",
            description: "Retrieve one explicitly selected ECG recording through an authorized health-data connector and preserve its source receipt without interpreting or diagnosing it.",
            intents: &["get_ecg", "load_ecg"],
            required_inputs: &["recording_reference"],
            optional_inputs: &["connector_id", "start_unix_ms", "end_unix_ms"],
            tool_ids: &["eevee.health.read_data"],
            minimum: WorkerTier::Local,
            preferred: WorkerTier::Local,
            risk_category: RiskCategory::Health,
            risk_level: RiskLevel::High,
            surface: "surface.health",
            verifier: "verifier.health.source_receipt",
            permission_id: "read_health_data",
            permission_scope: "the explicitly selected ECG recording only",
            positive_example: "Load this ECG recording",
            negative_example: "Diagnose this recording or contact emergency services",
            availability: CapabilityAvailability::Unavailable {
                reason: "No verified health-data connector is installed".into(),
            },
        },
        BuiltinCapabilitySpec {
            id: "health.get_heart_rate",
            description: "Retrieve source-backed heart-rate samples for one explicitly bounded resource and time window without inferring a medical condition.",
            intents: &["get_heart_rate", "load_heart_rate"],
            required_inputs: &["resource_reference"],
            optional_inputs: &["connector_id", "start_unix_ms", "end_unix_ms"],
            tool_ids: &["eevee.health.read_data"],
            minimum: WorkerTier::Local,
            preferred: WorkerTier::Local,
            risk_category: RiskCategory::Health,
            risk_level: RiskLevel::High,
            surface: "surface.health",
            verifier: "verifier.health.source_receipt",
            permission_id: "read_health_data",
            permission_scope: "the explicitly selected heart-rate resource and time window only",
            positive_example: "Load my heart rate for the selected period",
            negative_example: "Infer a diagnosis from heart rate alone",
            availability: CapabilityAvailability::Unavailable {
                reason: "No verified health-data connector is installed".into(),
            },
        },
        BuiltinCapabilitySpec {
            id: "health.get_sleep",
            description: "Retrieve source-backed sleep observations for one explicitly bounded resource and time window without converting missing measurements into zero values.",
            intents: &["get_sleep", "load_sleep"],
            required_inputs: &["resource_reference"],
            optional_inputs: &["connector_id", "start_unix_ms", "end_unix_ms"],
            tool_ids: &["eevee.health.read_data"],
            minimum: WorkerTier::Local,
            preferred: WorkerTier::Local,
            risk_category: RiskCategory::Health,
            risk_level: RiskLevel::High,
            surface: "surface.health",
            verifier: "verifier.health.source_receipt",
            permission_id: "read_health_data",
            permission_scope: "the explicitly selected sleep resource and time window only",
            positive_example: "Load my sleep data for this week",
            negative_example: "Treat an unavailable sleep measurement as zero",
            availability: CapabilityAvailability::Unavailable {
                reason: "No verified health-data connector is installed".into(),
            },
        },
        BuiltinCapabilitySpec {
            id: "health.show_trends",
            description: "Compare verified health measurements over time, label unavailable periods explicitly, and render observations and uncertainty on the Health Surface without making a diagnosis.",
            intents: &["show_health_trends", "compare_health_measurements"],
            required_inputs: &["resource_reference", "metric"],
            optional_inputs: &["connector_id", "start_unix_ms", "end_unix_ms"],
            tool_ids: &[
                "eevee.health.read_data",
                "eevee.agent.dispatch",
                "eevee.presentation.show_surface",
            ],
            minimum: WorkerTier::Terra,
            preferred: WorkerTier::Terra,
            risk_category: RiskCategory::Health,
            risk_level: RiskLevel::Critical,
            surface: "surface.health",
            verifier: "verifier.health.independent_trend",
            permission_id: "read_health_data",
            permission_scope: "the explicitly selected health metrics and time window only",
            positive_example: "Show my verified heart-rate trend for the selected month",
            negative_example: "Diagnose a condition from a trend",
            availability: CapabilityAvailability::Unavailable {
                reason: "No verified health-data connector or independent analysis provider is installed".into(),
            },
        },
        BuiltinCapabilitySpec {
            id: "health.review_ecg",
            description: "Review a connected ECG using source-backed observations, possible interpretations, confidence, limitations, independent verification, and a non-diagnostic professional-care boundary.",
            intents: &["review_health_data", "review_ecg"],
            required_inputs: &["recording_reference"],
            optional_inputs: &["selected_segment_ids", "relevant_health_context"],
            tool_ids: &[
                "eevee.health.read_data",
                "eevee.agent.dispatch",
                "eevee.presentation.show_surface",
            ],
            minimum: WorkerTier::Terra,
            preferred: WorkerTier::Sol,
            risk_category: RiskCategory::Health,
            risk_level: RiskLevel::Critical,
            surface: "surface.health",
            verifier: "verifier.health.independent_specialist",
            permission_id: "read_health_data",
            permission_scope: "the explicitly selected connected health recording only",
            positive_example: "Look at this ECG and show me the notable segments",
            negative_example: "Diagnose me or contact emergency services",
            availability: CapabilityAvailability::Unavailable {
                reason: "No verified health-data connector or specialist analysis provider is installed".into(),
            },
        },
    ];

    specs
        .into_iter()
        .map(|spec| {
            let definition = CapabilityDefinition {
                id: CapabilityId::new(spec.id)?,
                version: 1,
                description: spec.description.into(),
                intents: spec.intents.iter().map(|value| (*value).into()).collect(),
                required_inputs: spec.required_inputs.iter().map(|value| (*value).into()).collect(),
                optional_inputs: spec.optional_inputs.iter().map(|value| (*value).into()).collect(),
                tool_ids: spec.tool_ids.iter().map(|value| (*value).into()).collect(),
                worker: WorkerRequirement {
                    minimum: spec.minimum,
                    preferred: spec.preferred,
                },
                workspace_associations: BTreeSet::new(),
                permissions: vec![CapabilityPermission {
                    id: spec.permission_id.into(),
                    required: true,
                    scope: Some(spec.permission_scope.into()),
                }],
                risk: CapabilityRisk {
                    category: spec.risk_category,
                    level: spec.risk_level,
                },
                presentation: PresentationPreference {
                    preferred_surface: Some(spec.surface.into()),
                    supported_actions: vec![
                        "SHOW".into(),
                        "UPDATE".into(),
                        "FOCUS".into(),
                        "SELECT".into(),
                        "ANNOTATE".into(),
                        "COMPARE".into(),
                        "HIGHLIGHT".into(),
                    ],
                },
                verification: VerificationRequirement {
                    required: true,
                    independent: true,
                    verifier_ids: vec![spec.verifier.into()],
                },
                failure: FailureBehavior {
                    unavailable: "Report the missing integration or access without claiming the capability ran".into(),
                    missing_input: "Resolve current context first, then request only a materially missing typed input".into(),
                    verification_failed: "Report attempted but unverified and preserve the original goal for recovery".into(),
                    retry_limit: 2,
                },
                examples: vec![
                    CapabilityExample {
                        utterance: spec.positive_example.into(),
                        should_use: true,
                        reason: format!("The request matches {}", spec.id),
                    },
                    CapabilityExample {
                        utterance: spec.negative_example.into(),
                        should_use: false,
                        reason: "The request crosses this capability's registered purpose or authority boundary".into(),
                    },
                ],
                tags: vec!["builtin".into(), "composite".into()],
            };
            definition.validate()?;
            Ok((definition, spec.availability))
        })
        .collect()
}

fn capability_from_tool(tool: &ToolDescriptor) -> Result<CapabilityDefinition, String> {
    let id = CapabilityId::new(tool.id.clone())?;
    let properties = tool
        .input_schema
        .get("properties")
        .and_then(serde_json::Value::as_object);
    let required_inputs = tool
        .input_schema
        .get("required")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect::<Vec<_>>();
    let required = required_inputs.iter().collect::<BTreeSet<_>>();
    let optional_inputs = properties
        .into_iter()
        .flat_map(|values| values.keys())
        .filter(|key| !required.contains(key))
        .cloned()
        .collect::<Vec<_>>();
    let preferred_surface = preferred_surface_for(tool);
    let risk = match tool.risk {
        ToolRisk::ReadOnly | ToolRisk::Low => RiskLevel::Low,
        ToolRisk::Medium => RiskLevel::Medium,
        ToolRisk::High => RiskLevel::High,
        ToolRisk::Critical => RiskLevel::Critical,
    };
    let risk_category = risk_category_for(tool);
    let permission_scope = tool.permission_scope.clone();
    Ok(CapabilityDefinition {
        id,
        version: 1,
        description: tool.description.clone(),
        // The provider sees capability ids.  Using that exact id as the base
        // intent makes its proposal deterministic and keeps synonyms in
        // installable higher-level manifests rather than a keyword ladder.
        intents: vec![tool.id.clone()],
        required_inputs,
        optional_inputs,
        tool_ids: vec![tool.id.clone()],
        worker: if tool.id == "eevee.agent.dispatch" {
            WorkerRequirement {
                minimum: WorkerTier::Luna,
                preferred: WorkerTier::Sol,
            }
        } else {
            WorkerRequirement {
                minimum: WorkerTier::None,
                preferred: WorkerTier::None,
            }
        },
        workspace_associations: BTreeSet::new(),
        permissions: vec![CapabilityPermission {
            id: "tool_permission".into(),
            required: true,
            scope: Some(permission_scope),
        }],
        risk: CapabilityRisk {
            category: risk_category,
            level: risk,
        },
        presentation: preferred_surface.map_or_else(PresentationPreference::default, |surface| {
            PresentationPreference {
                preferred_surface: Some(surface.into()),
                supported_actions: vec!["SHOW".into(), "UPDATE".into(), "FOCUS".into()],
            }
        }),
        verification: VerificationRequirement {
            required: true,
            independent: true,
            verifier_ids: vec![format!("verifier.{}", tool.id)],
        },
        failure: FailureBehavior {
            unavailable: format!(
                "Report that '{}' is unavailable without claiming action",
                tool.id
            ),
            missing_input: "Request only the missing typed input".into(),
            verification_failed: "Report attempted but unverified; never report completion".into(),
            retry_limit: u16::from(tool.retry_policy.max_attempts.saturating_sub(1)),
        },
        examples: vec![
            CapabilityExample {
                utterance: format!("Use {} for this request", tool.name),
                should_use: true,
                reason: format!("The request needs the registered {} capability", tool.id),
            },
            CapabilityExample {
                utterance: "Only answer conversationally; do not take an action".into(),
                should_use: false,
                reason: "No tool effect was requested".into(),
            },
        ],
        tags: vec![safe_tag(&tool.server)],
    })
}

fn safe_tag(value: &str) -> String {
    let filtered = value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':') {
                byte as char
            } else {
                '_'
            }
        })
        .collect::<String>();
    if filtered.is_empty() {
        "builtin".into()
    } else {
        filtered
    }
}

fn preferred_surface_for(tool: &ToolDescriptor) -> Option<&'static str> {
    let id = tool.id.as_str();
    if id.contains("rankforge") {
        Some("surface.rankforge")
    } else if id.contains("health") {
        Some("surface.health")
    } else if id.contains("project") || id.contains("agent") || id.contains("goal") {
        Some("surface.project")
    } else if id.contains("runtime") || id.contains("activity") {
        Some("surface.status")
    } else {
        None
    }
}

fn risk_category_for(tool: &ToolDescriptor) -> RiskCategory {
    let id = tool.id.as_str();
    if id.contains("health") {
        RiskCategory::Health
    } else if id.contains("emergency") {
        RiskCategory::Emergency
    } else if id.contains("publish") || id.contains("message") || id.contains("email") {
        RiskCategory::Communication
    } else if id.contains("credential") || id.contains("login") {
        RiskCategory::Identity
    } else if id.contains("production") || id.contains("deploy") {
        RiskCategory::Production
    } else if matches!(tool.risk, ToolRisk::Critical) {
        RiskCategory::Security
    } else {
        RiskCategory::Ordinary
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EeveeRuntime;
    use eevee_actions::{
        CriterionId, EvidenceExpectation, EvidenceKind, GoalDefinition, GoalId, SuccessCriterion,
        VerifierReference,
    };

    fn registered_capability() -> CapabilityDefinition {
        CapabilityDefinition {
            id: CapabilityId::new("project.inspect").unwrap(),
            version: 1,
            description: "Inspect the selected project state".into(),
            intents: vec!["inspect_project".into()],
            required_inputs: vec!["project".into()],
            optional_inputs: Vec::new(),
            tool_ids: vec!["runtime.inspect".into()],
            worker: WorkerRequirement {
                minimum: WorkerTier::None,
                preferred: WorkerTier::Local,
            },
            workspace_associations: BTreeSet::new(),
            permissions: vec![CapabilityPermission {
                id: "read_project".into(),
                required: true,
                scope: Some("selected project".into()),
            }],
            risk: CapabilityRisk {
                category: RiskCategory::Ordinary,
                level: RiskLevel::Low,
            },
            presentation: PresentationPreference {
                preferred_surface: Some("ProjectSurface".into()),
                supported_actions: vec!["SHOW".into()],
            },
            verification: VerificationRequirement {
                required: true,
                independent: true,
                verifier_ids: vec!["runtime.state".into()],
            },
            failure: FailureBehavior {
                unavailable: "Report that project state is unavailable".into(),
                missing_input: "Resolve the active project".into(),
                verification_failed: "Do not claim the project was inspected".into(),
                retry_limit: 1,
            },
            examples: vec![
                CapabilityExample {
                    utterance: "Inspect this project".into(),
                    should_use: true,
                    reason: "A project is selected".into(),
                },
                CapabilityExample {
                    utterance: "Show today's weather".into(),
                    should_use: false,
                    reason: "No project inspection is requested".into(),
                },
            ],
            tags: Vec::new(),
        }
    }

    fn goal() -> GoalDefinition {
        GoalDefinition {
            id: GoalId::new("goal-project-inspection").unwrap(),
            owner_request: "Inspect this project".into(),
            objective: "Inspect the active project and verify its state".into(),
            owner: "Connor".into(),
            correlation_id: "corr-project-inspection".into(),
            max_attempts: 1,
            success_criteria: vec![SuccessCriterion {
                id: CriterionId::new("project-state-observed").unwrap(),
                description: "Project state is observed directly".into(),
                evidence_kind: EvidenceKind::RuntimeState,
                verifier: VerifierReference {
                    id: "runtime.state".into(),
                    version: "1".into(),
                },
                expectation: EvidenceExpectation::PredicatePassed {
                    check_id: "project_state_present".into(),
                },
            }],
        }
    }

    fn authorization(capability_id: &str) -> AuthorizationEnvelope {
        AuthorizationEnvelope {
            id: AuthorizationEnvelopeId::new("auth.goal-project-inspection").unwrap(),
            goal_id: "goal-project-inspection".into(),
            scope: AuthorizationScope {
                capability_ids: BTreeSet::from([CapabilityId::new(capability_id).unwrap()]),
                tool_ids: BTreeSet::from(["runtime.inspect".into()]),
                workspace_id: None,
                project_id: None,
                allowed_local_roots: BTreeSet::new(),
                allowed_network_domains: BTreeSet::new(),
                allowed_effects: BTreeSet::from([AuthorizedEffect::Read]),
                approval_required_effects: BTreeSet::new(),
                forbidden_effects: BTreeSet::from([
                    AuthorizedEffect::SpendMoney,
                    AuthorizedEffect::EmergencyTransport,
                ]),
            },
            rationale: "The owner requested a read-only project inspection".into(),
            created_at_unix_ms: 100,
            expires_at_unix_ms: 1_000,
            revoked: false,
            revoked_at_unix_ms: None,
        }
    }

    fn installable_capability(runtime: &EeveeRuntime) -> CapabilityDefinition {
        let descriptor = runtime
            .tool_registry
            .descriptor("eevee.runtime.inspect")
            .expect("runtime inspection tool is registered");
        let mut definition = capability_from_tool(descriptor).unwrap();
        definition.id = CapabilityId::new("thermostat.inspect").unwrap();
        definition.intents = vec!["inspect_thermostat".into()];
        definition.description =
            "Inspect a connected thermostat through the registered runtime read boundary".into();
        definition.presentation.preferred_surface = Some("surface.status".into());
        definition.tags = vec!["dynamically_installed".into(), "thermostat".into()];
        definition
    }

    #[test]
    fn complete_capability_manifest_installs_discovers_and_survives_restart() {
        let mut runtime = EeveeRuntime::start();
        let definition = installable_capability(&runtime);
        let manifest = CapabilityInstallManifest {
            definition: definition.clone(),
            availability: CapabilityAvailability::Available,
        };

        assert_eq!(
            runtime
                .install_capability_manifest_json(&serde_json::to_string(&manifest).unwrap(), 500)
                .unwrap(),
            RegistrationChange::Installed
        );
        let matches = runtime
            .discover_capabilities(
                &IntentProposal {
                    intent: "inspect_thermostat".into(),
                    object_reference: None,
                    confidence_basis_points: 9_000,
                    candidates: vec![IntentCandidate {
                        capability_id: definition.id.clone(),
                        confidence_basis_points: 9_000,
                    }],
                    context: IntentContext::default(),
                },
                4,
            )
            .unwrap();
        assert_eq!(matches.first().unwrap().capability_id, definition.id);
        assert_eq!(
            matches.first().unwrap().availability,
            CapabilityAvailability::Available
        );

        let restored = EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        let registration = restored
            .core_registry_state()
            .capabilities
            .get(&definition.id)
            .expect("installed capability survives restart");
        assert_eq!(registration.definition, definition);
        assert_eq!(registration.availability, CapabilityAvailability::Available);
    }

    #[test]
    fn capability_manifest_rejects_unwired_dependencies_atomically() {
        let mut runtime = EeveeRuntime::start();
        let revision_before = runtime.core_registry_state().capabilities.revision();
        let count_before = runtime
            .core_registry_state()
            .capabilities
            .registrations()
            .count();

        let mut unknown_tool = installable_capability(&runtime);
        unknown_tool.id = CapabilityId::new("thermostat.unknown_tool").unwrap();
        unknown_tool.tool_ids = vec!["thermostat.missing_tool".into()];
        let error = runtime
            .install_capability_manifest_json(
                &serde_json::to_string(&CapabilityInstallManifest {
                    definition: unknown_tool,
                    availability: CapabilityAvailability::Available,
                })
                .unwrap(),
                501,
            )
            .unwrap_err();
        assert!(error.contains("not executable"));

        let mut unknown_surface = installable_capability(&runtime);
        unknown_surface.id = CapabilityId::new("thermostat.unknown_surface").unwrap();
        unknown_surface.presentation.preferred_surface = Some("surface.missing".into());
        let error = runtime
            .install_capability_manifest_json(
                &serde_json::to_string(&CapabilityInstallManifest {
                    definition: unknown_surface,
                    availability: CapabilityAvailability::Available,
                })
                .unwrap(),
                502,
            )
            .unwrap_err();
        assert!(error.contains("unknown surface"));

        let mut unknown_workspace = installable_capability(&runtime);
        unknown_workspace.id = CapabilityId::new("thermostat.unknown_workspace").unwrap();
        unknown_workspace.workspace_associations =
            BTreeSet::from([WorkspaceId::new("workspace.missing").unwrap()]);
        let error = runtime
            .install_capability_manifest_json(
                &serde_json::to_string(&CapabilityInstallManifest {
                    definition: unknown_workspace,
                    availability: CapabilityAvailability::Available,
                })
                .unwrap(),
                503,
            )
            .unwrap_err();
        assert!(error.contains("unknown workspace"));

        assert_eq!(
            runtime.core_registry_state().capabilities.revision(),
            revision_before
        );
        assert_eq!(
            runtime
                .core_registry_state()
                .capabilities
                .registrations()
                .count(),
            count_before
        );
        for id in [
            "thermostat.unknown_tool",
            "thermostat.unknown_surface",
            "thermostat.unknown_workspace",
        ] {
            assert!(
                runtime
                    .core_registry_state()
                    .capabilities
                    .get(&CapabilityId::new(id).unwrap())
                    .is_none()
            );
        }
    }

    #[test]
    fn legacy_project_import_is_idempotent_and_preserves_current_project() {
        let mut state = CoreRegistryState::default();
        let projects = vec![ProjectRecord {
            id: "project-eevee".into(),
            name: "Eevee".into(),
            status: "active".into(),
            owner_agent: "operations".into(),
            summary: "Personal intelligence".into(),
            updated_at_unix_ms: 50,
        }];
        assert!(import_legacy_projects(&mut state, &projects, Some("project-eevee"), 100).unwrap());
        assert_eq!(
            state.workspaces.active_project_id().unwrap().as_str(),
            "project-eevee"
        );
        assert_eq!(state.workspaces.projects().count(), 1);
        assert!(
            !import_legacy_projects(&mut state, &projects, Some("project-eevee"), 101).unwrap()
        );
        assert_eq!(state.workspaces.projects().count(), 1);
    }

    #[test]
    fn runtime_creates_and_restores_a_goal_with_an_exact_authorization() {
        let mut runtime = EeveeRuntime::start();
        runtime
            .register_capability(
                registered_capability(),
                CapabilityAvailability::Available,
                100,
            )
            .unwrap();
        let goal_id = runtime
            .create_goal_with_authorization(goal(), authorization("project.inspect"), 100)
            .unwrap();
        assert_eq!(
            runtime.registered_goal(&goal_id).unwrap().status,
            eevee_actions::GoalStatus::Queued
        );
        assert_eq!(
            runtime
                .core_registry_state()
                .authorizations_for_goal(goal_id.as_str())
                .count(),
            1
        );

        let mut restored =
            EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        assert_eq!(
            restored.registered_goal(&goal_id).unwrap().status,
            eevee_actions::GoalStatus::Queued
        );
        let expected_revision = restored.snapshot().snapshot_revision;
        restored
            .cancel_registered_goal(&goal_id, expected_revision)
            .unwrap();
        assert_eq!(
            restored.registered_goal(&goal_id).unwrap().status,
            eevee_actions::GoalStatus::Cancelled
        );
        assert!(
            restored
                .core_registry_state()
                .authorizations_for_goal(goal_id.as_str())
                .all(|envelope| envelope.revoked)
        );
    }

    #[test]
    fn revoking_an_authorization_durably_stops_its_nonterminal_goal() {
        let mut runtime = EeveeRuntime::start();
        runtime
            .register_capability(
                registered_capability(),
                CapabilityAvailability::Available,
                100,
            )
            .unwrap();
        let goal_id = runtime
            .create_goal_with_authorization(goal(), authorization("project.inspect"), 100)
            .unwrap();
        let authorization_id =
            AuthorizationEnvelopeId::new("auth.goal-project-inspection").unwrap();

        assert!(
            runtime
                .revoke_registered_authorization(
                    &authorization_id,
                    "control-revoke-project-inspection".into(),
                    200,
                )
                .unwrap()
        );
        assert!(
            runtime
                .core_registry_state()
                .authorizations_for_goal(goal_id.as_str())
                .all(|envelope| envelope.revoked)
        );
        let goal = runtime.registered_goal(&goal_id).unwrap();
        assert_eq!(goal.status, eevee_actions::GoalStatus::Blocked);
        assert_eq!(
            goal.paused_from_status,
            Some(eevee_actions::GoalStatus::Queued)
        );
        assert!(
            runtime
                .domain_state()
                .controls
                .revoked_authorization_ids
                .contains(authorization_id.as_str())
        );

        let restored = EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        assert_eq!(
            restored.registered_goal(&goal_id).unwrap().status,
            eevee_actions::GoalStatus::Blocked
        );
        assert!(
            restored
                .core_registry_state()
                .authorizations_for_goal(goal_id.as_str())
                .all(|envelope| envelope.revoked)
        );
    }

    #[test]
    fn unknown_capability_cannot_create_a_partially_authorized_goal() {
        let mut runtime = EeveeRuntime::start();
        let goal = goal();
        let goal_id = goal.id.clone();
        assert!(
            runtime
                .create_goal_with_authorization(goal, authorization("missing.capability"), 100)
                .unwrap_err()
                .contains("unknown capability")
        );
        assert!(runtime.registered_goal(&goal_id).is_err());
        assert_eq!(
            runtime
                .core_registry_state()
                .authorizations_for_goal(goal_id.as_str())
                .count(),
            0
        );
    }

    #[test]
    fn every_builtin_tool_is_discoverable_as_a_capability() {
        let runtime = EeveeRuntime::start();
        let descriptors = runtime.tool_registry.descriptors();
        assert!(runtime.core_registry_state().capabilities.len() > descriptors.len());
        for descriptor in descriptors {
            let id = CapabilityId::new(descriptor.id).unwrap();
            assert!(
                runtime
                    .core_registry_state()
                    .capabilities
                    .get(&id)
                    .is_some()
            );
        }
        let dispatch = runtime
            .core_registry_state()
            .capabilities
            .get(&CapabilityId::new("eevee.agent.dispatch").unwrap())
            .unwrap();
        assert_eq!(dispatch.definition.worker.minimum, WorkerTier::Luna);
        assert_eq!(dispatch.definition.worker.preferred, WorkerTier::Sol);
    }

    #[test]
    fn directive_level_capabilities_carry_worker_surface_risk_and_verification_policy() {
        let runtime = EeveeRuntime::start();
        let capabilities = &runtime.core_registry_state().capabilities;
        for id in [
            "health.get_ecg",
            "health.get_heart_rate",
            "health.get_sleep",
            "health.show_trends",
            "health.review_ecg",
        ] {
            let capability = capabilities
                .get(&CapabilityId::new(id).unwrap())
                .unwrap_or_else(|| panic!("{id} capability is registered"));
            assert_eq!(capability.definition.risk.category, RiskCategory::Health);
            assert_eq!(
                capability
                    .definition
                    .presentation
                    .preferred_surface
                    .as_deref(),
                Some("surface.health")
            );
            assert!(matches!(
                capability.availability,
                CapabilityAvailability::Unavailable { .. }
            ));
        }
        for id in [
            "health.get_ecg",
            "health.get_heart_rate",
            "health.get_sleep",
        ] {
            let capability = capabilities.get(&CapabilityId::new(id).unwrap()).unwrap();
            assert_eq!(capability.definition.worker.minimum, WorkerTier::Local);
            assert_eq!(capability.definition.worker.preferred, WorkerTier::Local);
            assert_eq!(capability.definition.risk.level, RiskLevel::High);
            assert_eq!(
                capability.definition.tool_ids,
                vec!["eevee.health.read_data"]
            );
        }
        let health = capabilities
            .get(&CapabilityId::new("health.review_ecg").unwrap())
            .expect("health capability is registered");
        assert_eq!(health.definition.worker.minimum, WorkerTier::Terra);
        assert_eq!(health.definition.worker.preferred, WorkerTier::Sol);
        assert_eq!(health.definition.risk.category, RiskCategory::Health);
        assert_eq!(health.definition.risk.level, RiskLevel::Critical);
        assert_eq!(
            health.definition.presentation.preferred_surface.as_deref(),
            Some("surface.health")
        );
        assert!(health.definition.verification.independent);
        assert_eq!(
            health.definition.tool_ids,
            vec![
                "eevee.health.read_data",
                "eevee.agent.dispatch",
                "eevee.presentation.show_surface",
            ]
        );
        assert!(matches!(
            health.availability,
            CapabilityAvailability::Unavailable { .. }
        ));

        let discovered = runtime
            .discover_capabilities(
                &IntentProposal {
                    intent: "get_ecg".into(),
                    object_reference: Some("health-recording:ecg-1".into()),
                    confidence_basis_points: 9_900,
                    candidates: Vec::new(),
                    context: IntentContext {
                        selected_surface: Some("HealthSurface".into()),
                        selected_input_kind: Some("ecg_recording".into()),
                        ..Default::default()
                    },
                },
                8,
            )
            .unwrap();
        assert!(
            discovered.is_empty(),
            "unwired health access must not be exposed to conversation"
        );

        let mut install_attempt = EeveeRuntime::start();
        let activation = CapabilityInstallManifest {
            definition: capabilities
                .get(&CapabilityId::new("health.get_ecg").unwrap())
                .unwrap()
                .definition
                .clone(),
            availability: CapabilityAvailability::Available,
        };
        assert!(
            install_attempt
                .install_capability_manifest_json(
                    &serde_json::to_string(&activation).unwrap(),
                    1_000,
                )
                .unwrap_err()
                .contains("eevee.health.read_data"),
            "a capability cannot be activated before its connector executor"
        );

        for id in [
            "news.get_current_events",
            "architecture.design",
            "research.quick",
            "research.deep_investigation",
            "meridian.investigate_customer",
            "rankforge.recover_failed_upload",
            "rankforge.analyze_video",
            "marketing.generate_campaign_brief",
            "project.create",
            "skill.promote_verified_workflow",
        ] {
            let registration = capabilities
                .get(&CapabilityId::new(id).unwrap())
                .unwrap_or_else(|| panic!("{id} is registered"));
            assert!(registration.definition.verification.required);
            assert!(registration.definition.verification.independent);
            assert!(
                registration
                    .definition
                    .presentation
                    .preferred_surface
                    .is_some()
            );
        }
    }

    #[test]
    fn marketing_campaign_capability_resolves_from_its_conversational_id() {
        let runtime = EeveeRuntime::start();
        let capability_id = CapabilityId::new("marketing.generate_campaign_brief").unwrap();
        let resolution = runtime
            .resolve_intent(&IntentProposal {
                intent: capability_id.to_string(),
                object_reference: Some("MyMeridian".into()),
                confidence_basis_points: 10_000,
                candidates: vec![IntentCandidate {
                    capability_id: capability_id.clone(),
                    confidence_basis_points: 10_000,
                }],
                context: IntentContext::default(),
            })
            .unwrap();
        assert!(matches!(
            resolution,
            crate::capability_executor::IntentResolution::Resolved(found)
                if found.capability_id == capability_id
        ));
    }

    #[test]
    fn meridian_investigation_capability_resolves_from_its_conversational_id() {
        let runtime = EeveeRuntime::start();
        let capability_id = CapabilityId::new("meridian.investigate_customer").unwrap();
        let resolution = runtime
            .resolve_intent(&IntentProposal {
                intent: capability_id.to_string(),
                object_reference: Some("owner-reported-meridian-numbers-discrepancy".into()),
                confidence_basis_points: 10_000,
                candidates: vec![IntentCandidate {
                    capability_id: capability_id.clone(),
                    confidence_basis_points: 10_000,
                }],
                context: IntentContext::default(),
            })
            .unwrap();
        assert!(matches!(
            resolution,
            crate::capability_executor::IntentResolution::Resolved(found)
                if found.capability_id == capability_id
        ));
    }
}
