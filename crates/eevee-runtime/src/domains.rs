pub use eevee_domains::*;
use serde_json::Value;
use std::collections::BTreeSet;

use crate::EeveeRuntime;

impl EeveeRuntime {
    pub fn domain_state(&self) -> &DomainState {
        &self.domain_state
    }

    pub fn record_thought(&mut self, thought: ThoughtRecord) -> Result<(), String> {
        self.apply_domain_mutation(|domain| domain.thoughts.record(thought))
    }

    pub fn mark_thought_spoken(
        &mut self,
        thought_id: &str,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.apply_domain_mutation(|domain| domain.thoughts.mark_spoken(thought_id, now_unix_ms))
    }

    pub fn confirm_thought(
        &mut self,
        thought_id: &str,
        evidence_reference: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.apply_domain_mutation(|domain| {
            domain
                .thoughts
                .confirm(thought_id, evidence_reference, now_unix_ms)
        })
    }

    pub fn disprove_thought(
        &mut self,
        thought_id: &str,
        evidence_reference: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.apply_domain_mutation(|domain| {
            domain
                .thoughts
                .disprove(thought_id, evidence_reference, now_unix_ms)
        })
    }

    pub fn supersede_thought(
        &mut self,
        thought_id: &str,
        replacement_id: &str,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.apply_domain_mutation(|domain| {
            domain
                .thoughts
                .supersede(thought_id, replacement_id, now_unix_ms)
        })
    }

    pub fn expire_due_thoughts(&mut self, now_unix_ms: u64) -> Result<usize, String> {
        self.apply_domain_mutation(|domain| Ok(domain.thoughts.expire_due(now_unix_ms)))
    }

    pub fn promote_thought_to_memory(
        &mut self,
        thought_id: &str,
        memory_id: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.apply_domain_mutation(|domain| {
            let thought = domain
                .thoughts
                .get(thought_id)
                .cloned()
                .ok_or_else(|| format!("Unknown thought '{thought_id}'"))?;
            if thought.status != ThoughtStatus::Confirmed {
                return Err("Only a confirmed thought can become durable memory".into());
            }
            if thought.sensitivity == ThoughtSensitivity::SecretReference {
                return Err("Secret-referenced thoughts cannot be promoted into memory".into());
            }
            let verification_reference = thought
                .evidence_references
                .iter()
                .next()
                .cloned()
                .ok_or_else(|| "Confirmed thought has no verification evidence".to_string())?;
            let project_scoped = thought.workspace_id.is_some() || thought.project_id.is_some();
            domain.memory.add(MemoryRecord {
                id: memory_id.clone(),
                class: if project_scoped {
                    MemoryClass::Project
                } else {
                    MemoryClass::Episodic
                },
                content: thought.content,
                source_reference: format!("thought:{}:{}", thought.id, thought.source_reference),
                recorded_at_unix_ms: now_unix_ms,
                workspace_id: thought.workspace_id,
                confidence_milli: thought.confidence_basis_points / 10,
                maturity: KnowledgeMaturity::Verified,
                retention: if project_scoped {
                    MemoryRetention::ProjectLifetime
                } else {
                    MemoryRetention::Indefinite
                },
                sensitivity: match thought.sensitivity {
                    ThoughtSensitivity::Public => MemorySensitivity::Public,
                    ThoughtSensitivity::Internal => MemorySensitivity::Internal,
                    ThoughtSensitivity::Private => MemorySensitivity::Private,
                    ThoughtSensitivity::SecretReference => unreachable!("rejected above"),
                },
                verification_reference: Some(verification_reference),
                superseded_by: None,
            })?;
            domain
                .thoughts
                .promote_to_memory(thought_id, &memory_id, now_unix_ms)
        })
    }

    /// Apply one connector/domain update atomically to authoritative Core
    /// state. Failed validation restores the exact prior state, so a partial
    /// provider payload cannot leak into a surface or later prompt.
    pub fn apply_domain_mutation<T>(
        &mut self,
        mutation: impl FnOnce(&mut DomainState) -> Result<T, String>,
    ) -> Result<T, String> {
        let before = self.domain_state.clone();
        match mutation(&mut self.domain_state) {
            Ok(value) => {
                self.domain_state.refresh_updated_at();
                if let Err(error) = self.domain_state.validate() {
                    self.domain_state = before;
                    return Err(error);
                }
                self.snapshot_revision = self.snapshot_revision.saturating_add(1);
                Ok(value)
            }
            Err(error) => {
                self.domain_state = before;
                Err(error)
            }
        }
    }

    pub fn register_surface(
        &mut self,
        definition: SurfaceDefinition,
        initial_payload: Value,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.domain_state
            .surfaces
            .register(definition, initial_payload, now_unix_ms)?;
        self.domain_state.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(())
    }

    pub fn handle_surface_command(
        &mut self,
        command: SurfaceCommand,
    ) -> Result<SurfaceContextEvent, String> {
        let event = self.domain_state.surfaces.handle(command)?;
        self.domain_state.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(event)
    }

    pub fn add_architecture_graph(&mut self, graph: ArchitectureGraph) -> Result<(), String> {
        self.domain_state.architecture.add_graph(graph)?;
        self.domain_state.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(())
    }

    pub fn edit_architecture_graph(
        &mut self,
        graph_id: &str,
        event: ArchitectureEditEvent,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.domain_state
            .architecture
            .graph_mut(graph_id)
            .ok_or_else(|| format!("Unknown architecture graph '{graph_id}'"))?
            .apply(event, now_unix_ms)?;
        self.domain_state.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(())
    }

    pub fn validate_architecture_graph(
        &mut self,
        graph_id: &str,
        level: ArchitectureValidationLevel,
        now_unix_ms: u64,
    ) -> Result<ArchitectureValidationReceipt, String> {
        let receipt = self
            .domain_state
            .architecture
            .graph_mut(graph_id)
            .ok_or_else(|| format!("Unknown architecture graph '{graph_id}'"))?
            .validate_level(level, now_unix_ms);
        self.domain_state.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(receipt)
    }

    pub fn apply_vault_events(
        &mut self,
        events: impl IntoIterator<Item = eevee_domains::VaultEvent>,
    ) -> Result<usize, String> {
        let before = self.domain_state.obsidian.clone();
        let mut applied = 0;
        for event in events {
            if let Err(error) = self.domain_state.obsidian.apply(event) {
                self.domain_state.obsidian = before;
                return Err(error);
            }
            applied += 1;
        }
        if applied > 0 {
            self.domain_state.refresh_updated_at();
            self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        }
        Ok(applied)
    }

    pub fn record_control_receipt(&mut self, receipt: ControlReceipt) -> Result<(), String> {
        self.apply_domain_mutation(|domain| domain.controls.record(receipt))
    }

    pub fn revoke_registered_authorization(
        &mut self,
        authorization_id: &crate::core_registry::AuthorizationEnvelopeId,
        operation_id: String,
        now_unix_ms: u64,
    ) -> Result<bool, String> {
        let core_checkpoint = self.core_registry.clone();
        let domain_checkpoint = self.domain_state.clone();
        let goals_checkpoint = self.goal_execution.clone();
        let revision_checkpoint = self.snapshot_revision;
        let result = (|| {
            let goal_id = self
                .core_registry
                .authorizations
                .get(authorization_id)
                .map(|authorization| authorization.goal_id.clone())
                .ok_or_else(|| format!("Unknown authorization envelope '{authorization_id}'"))?;
            let changed = self
                .core_registry
                .revoke_authorization(authorization_id, now_unix_ms)?;
            if changed {
                let goal_id = eevee_actions::GoalId::new(goal_id.clone())?;
                if self
                    .goal_execution
                    .goal(&goal_id)
                    .is_ok_and(|goal| !goal.status.is_terminal())
                {
                    let revision = self.snapshot_revision;
                    self.pause_registered_goal(
                        &goal_id,
                        revision,
                        "Owner revoked the goal authorization",
                    )?;
                }
            }
            self.domain_state.controls.record(ControlReceipt {
                operation_id,
                action: ControlAction::RevokeAuthorization,
                target: authorization_id.to_string(),
                requested_priority: None,
                settled: true,
                affected_goal_ids: self
                    .core_registry
                    .authorizations
                    .get(authorization_id)
                    .map(|authorization| BTreeSet::from([authorization.goal_id.clone()]))
                    .unwrap_or_default(),
                failure_details: Vec::new(),
                occurred_at_unix_ms: now_unix_ms,
            })?;
            self.core_registry.refresh_updated_at();
            self.domain_state.refresh_updated_at();
            self.core_registry.validate()?;
            self.domain_state.validate()?;
            self.snapshot_revision = self.snapshot_revision.saturating_add(1);
            Ok(changed)
        })();
        if result.is_err() {
            self.core_registry = core_checkpoint;
            self.domain_state = domain_checkpoint;
            self.goal_execution = goals_checkpoint;
            self.snapshot_revision = revision_checkpoint;
        }
        result
    }

    pub fn clear_emergency_shutdown(&mut self, now_unix_ms: u64) -> Result<(), String> {
        self.apply_domain_mutation(|domain| {
            domain.controls.clear_shutdown(now_unix_ms);
            Ok(())
        })
    }

    /// Install the domain objects that are part of E.E.V.E.E. itself.
    ///
    /// These are data, not React fixtures.  They are inserted after restore so
    /// an older database gains the new surfaces without replacing any owner
    /// state, and the operation is idempotent so every startup can run it.
    pub fn ensure_builtin_domain_assets(&mut self, now_unix_ms: u64) -> Result<bool, String> {
        let before = self.domain_state.clone();
        let revision_before = self.snapshot_revision;
        let result = (|| {
            let mut changed = false;
            if self
                .domain_state
                .architecture
                .graph("architecture.eevee-core")
                .is_none()
            {
                for graph in builtin_architecture_graphs(now_unix_ms)? {
                    self.domain_state.architecture.add_graph(graph)?;
                }
                changed = true;
            }

            for (definition, payload) in builtin_surface_definitions() {
                if self
                    .domain_state
                    .surfaces
                    .definition(&definition.id)
                    .is_none()
                {
                    self.domain_state
                        .surfaces
                        .register(definition, payload, now_unix_ms)?;
                    changed = true;
                }
            }
            self.domain_state.refresh_updated_at();
            self.domain_state.validate()?;
            if changed {
                self.snapshot_revision = self.snapshot_revision.saturating_add(1);
            }
            Ok(changed)
        })();
        if result.is_err() {
            self.domain_state = before;
            self.snapshot_revision = revision_before;
        }
        result
    }
}

fn builtin_surface_definitions() -> Vec<(SurfaceDefinition, Value)> {
    let all_actions = BTreeSet::from([
        SurfaceActionKind::Show,
        SurfaceActionKind::Update,
        SurfaceActionKind::Focus,
        SurfaceActionKind::Select,
        SurfaceActionKind::Annotate,
        SurfaceActionKind::Compare,
        SurfaceActionKind::Highlight,
        SurfaceActionKind::GetState,
        SurfaceActionKind::HandleUserEvent,
    ]);
    [
        ("surface.news", "News", "news", "news.get_current_events"),
        (
            "surface.architecture",
            "Architecture",
            "architecture",
            "architecture.show",
        ),
        ("surface.research", "Research", "research", "research.open"),
        ("surface.meridian", "Meridian", "meridian", "meridian.open"),
        (
            "surface.rankforge",
            "RankForge",
            "rankforge",
            "rankforge.open",
        ),
        (
            "surface.marketing",
            "Marketing",
            "marketing",
            "marketing.open",
        ),
        ("surface.health", "Health", "health", "health.review"),
        ("surface.project", "Projects", "projects", "project.open"),
        (
            "surface.code_diff",
            "Code and Diff",
            "code_diff",
            "code.review",
        ),
        (
            "surface.status",
            "System Status",
            "resources",
            "system.status",
        ),
    ]
    .into_iter()
    .map(|(id, title, workspace, capability)| {
        (
            SurfaceDefinition {
                id: id.into(),
                title: title.into(),
                capability_ids: BTreeSet::from([capability.into()]),
                supported_actions: all_actions.clone(),
                state_schema_version: 1,
            },
            serde_json::json!({"workspace": workspace}),
        )
    })
    .collect()
}

fn builtin_architecture_graphs(now_unix_ms: u64) -> Result<Vec<ArchitectureGraph>, String> {
    let mut primary = ArchitectureGraph::new(
        "architecture.eevee-core",
        "Eevee system architecture",
        now_unix_ms,
    )?;
    for (id, label, kind, description, x_milli, y_milli, annotation) in [
        (
            "presence",
            "Presence",
            ArchitectureNodeKind::Presence,
            "One continuous text, voice, and remote identity.",
            170,
            260,
            "Conversation remains responsive while work continues.",
        ),
        (
            "core",
            "Core",
            ArchitectureNodeKind::Core,
            "Authoritative state, goals, authorization, and verification.",
            480,
            470,
            "All non-trivial capability execution becomes a durable goal.",
        ),
        (
            "workers",
            "Worker tiers",
            ArchitectureNodeKind::Worker,
            "Luna, Terra, and Sol provide bounded specialist execution.",
            790,
            260,
            "Lowest reliable tier first; escalate on evidence.",
        ),
        (
            "evidence",
            "Evidence ledger",
            ArchitectureNodeKind::Database,
            "Independent receipts prevent attempted work from becoming truth.",
            780,
            720,
            "Production claims require production evidence.",
        ),
        (
            "surfaces",
            "Capability surfaces",
            ArchitectureNodeKind::Interface,
            "Bidirectional views expose state and return selection context.",
            190,
            720,
            "Surface selection is durable conversational context.",
        ),
    ] {
        primary.apply(
            ArchitectureEditEvent::AddNode {
                node: ArchitectureNode {
                    id: id.into(),
                    label: label.into(),
                    kind,
                    description: description.into(),
                    x_milli,
                    y_milli,
                    annotations: vec![annotation.into()],
                },
            },
            now_unix_ms,
        )?;
    }
    for (id, source, target, kind, label) in [
        (
            "presence-core",
            "presence",
            "core",
            ArchitectureEdgeKind::Control,
            "intent",
        ),
        (
            "core-workers",
            "core",
            "workers",
            ArchitectureEdgeKind::Dependency,
            "dispatch",
        ),
        (
            "workers-evidence",
            "workers",
            "evidence",
            ArchitectureEdgeKind::Verification,
            "receipts",
        ),
        (
            "evidence-core",
            "evidence",
            "core",
            ArchitectureEdgeKind::Verification,
            "verdict",
        ),
        (
            "core-surfaces",
            "core",
            "surfaces",
            ArchitectureEdgeKind::Event,
            "state",
        ),
        (
            "surfaces-presence",
            "surfaces",
            "presence",
            ArchitectureEdgeKind::Event,
            "selection",
        ),
    ] {
        primary.apply(
            ArchitectureEditEvent::Connect {
                edge: ArchitectureEdge {
                    id: id.into(),
                    source: source.into(),
                    target: target.into(),
                    kind,
                    label: label.into(),
                },
            },
            now_unix_ms,
        )?;
    }
    for (id, statement) in [
        (
            "single-authority",
            "Core remains the sole authority for durable state.",
        ),
        (
            "independent-verification",
            "Completion requires independent evidence.",
        ),
    ] {
        primary.apply(
            ArchitectureEditEvent::SetConstraint {
                constraint: ArchitectureConstraint {
                    id: id.into(),
                    statement: statement.into(),
                    status: ConstraintStatus::Unknown,
                    evidence_ids: Vec::new(),
                },
            },
            now_unix_ms,
        )?;
    }

    let alternative = |id: &str,
                       title: &str,
                       positions: &[(&str, i32, i32)]|
     -> Result<ArchitectureGraph, String> {
        let mut graph = primary.clone();
        graph.id = id.into();
        graph.title = title.into();
        graph.selected_node_ids.clear();
        graph.validation_history.clear();
        for (node_id, x_milli, y_milli) in positions {
            graph.apply(
                ArchitectureEditEvent::MoveNode {
                    node_id: (*node_id).into(),
                    x_milli: *x_milli,
                    y_milli: *y_milli,
                },
                now_unix_ms,
            )?;
        }
        graph.validate()?;
        Ok(graph)
    };
    let presence_first = alternative(
        "architecture.eevee-core.presence-first",
        "Presence-first boundary",
        &[
            ("presence", 500, 150),
            ("core", 500, 430),
            ("workers", 760, 640),
            ("surfaces", 240, 640),
        ],
    )?;
    let event_mesh = alternative(
        "architecture.eevee-core.event-mesh",
        "Event-mesh boundary",
        &[
            ("core", 500, 500),
            ("presence", 180, 500),
            ("workers", 820, 500),
            ("evidence", 650, 780),
            ("surfaces", 350, 780),
        ],
    )?;
    let evidence_first = alternative(
        "architecture.eevee-core.evidence-first",
        "Evidence-first boundary",
        &[
            ("evidence", 500, 220),
            ("core", 500, 500),
            ("workers", 780, 720),
            ("presence", 220, 720),
            ("surfaces", 180, 350),
        ],
    )?;
    Ok(vec![primary, presence_first, event_mesh, evidence_first])
}

#[cfg(test)]
mod builtin_tests {
    use super::*;

    #[test]
    fn only_confirmed_thoughts_are_atomically_promoted_to_verified_memory() {
        let mut runtime = EeveeRuntime::start();
        let thought = ThoughtRecord::new(
            "thought-cache-fallback",
            ThoughtOrigin::BackgroundReasoning,
            "Meridian caching architecture",
            "Webhook invalidation needs a TTL fallback.",
            "worker:research-1",
            100,
        )
        .unwrap();
        runtime.record_thought(thought).unwrap();

        assert!(
            runtime
                .promote_thought_to_memory(
                    "thought-cache-fallback",
                    "memory-cache-fallback".into(),
                    101
                )
                .is_err()
        );
        assert!(
            !runtime
                .domain_state()
                .memory
                .records
                .contains_key("memory-cache-fallback")
        );

        runtime
            .confirm_thought("thought-cache-fallback", "test:ttl-fallback".into(), 101)
            .unwrap();
        runtime
            .promote_thought_to_memory(
                "thought-cache-fallback",
                "memory-cache-fallback".into(),
                102,
            )
            .unwrap();

        let memory = &runtime.domain_state().memory.records["memory-cache-fallback"];
        assert_eq!(memory.maturity, KnowledgeMaturity::Verified);
        assert_eq!(
            memory.verification_reference.as_deref(),
            Some("test:ttl-fallback")
        );
        assert_eq!(
            runtime
                .domain_state()
                .thoughts
                .get("thought-cache-fallback")
                .unwrap()
                .status,
            ThoughtStatus::PromotedToMemory
        );
    }

    #[test]
    fn builtins_are_idempotent_and_survive_restart() {
        let mut runtime = EeveeRuntime::start();
        assert!(
            runtime
                .domain_state()
                .architecture
                .graph("architecture.eevee-core")
                .is_some()
        );
        assert!(!runtime.ensure_builtin_domain_assets(101).unwrap());
        assert!(
            runtime
                .domain_state()
                .architecture
                .graph("architecture.eevee-core")
                .is_some()
        );
        assert!(
            runtime
                .domain_state()
                .surfaces
                .definition("surface.research")
                .is_some()
        );
        let restored = EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        assert!(
            restored
                .domain_state()
                .surfaces
                .definition("surface.architecture")
                .is_some()
        );
    }

    #[test]
    fn vault_event_batches_are_atomic() {
        let mut runtime = EeveeRuntime::start();
        let before = runtime.domain_state().obsidian.clone();
        let result = runtime.apply_vault_events([
            VaultEvent::Appeared {
                path: "Projects/valid.md".into(),
                markdown: "# Valid\nA durable note.".into(),
                modified_at_unix_ms: 100,
            },
            VaultEvent::Appeared {
                path: "/outside-vault.md".into(),
                markdown: "# Invalid".into(),
                modified_at_unix_ms: 101,
            },
        ]);
        assert!(result.is_err());
        assert_eq!(runtime.domain_state().obsidian, before);
    }
}
