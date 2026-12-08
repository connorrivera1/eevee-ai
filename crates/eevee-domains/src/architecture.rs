use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchitectureValidationLevel {
    Conceptual,
    StaticallyValidated,
    Simulated,
    PrototypeVerified,
    ProductionVerified,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchitectureNodeKind {
    Presence,
    Core,
    Service,
    Model,
    Worker,
    Database,
    Queue,
    Interface,
    ExternalSystem,
    Human,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureNode {
    pub id: String,
    pub label: String,
    pub kind: ArchitectureNodeKind,
    pub description: String,
    pub x_milli: i32,
    pub y_milli: i32,
    #[serde(default)]
    pub annotations: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchitectureEdgeKind {
    Data,
    Control,
    Event,
    Dependency,
    Verification,
    HumanApproval,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureEdge {
    pub id: String,
    pub source: String,
    pub target: String,
    pub kind: ArchitectureEdgeKind,
    pub label: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConstraintStatus {
    Unknown,
    Satisfied,
    Violated,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureConstraint {
    pub id: String,
    pub statement: String,
    pub status: ConstraintStatus,
    #[serde(default)]
    pub evidence_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchitectureEvidenceEnvironment {
    Static,
    Simulation,
    Prototype,
    Production,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchitectureEvidenceAuthority {
    TestHarness,
    DirectObservation,
    AuthoritativeProvider,
    ExternalReceipt,
    ModelClaim,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureEvidence {
    pub id: String,
    pub environment: ArchitectureEvidenceEnvironment,
    pub authority: ArchitectureEvidenceAuthority,
    pub claim: String,
    pub source_reference: String,
    pub verified: bool,
    pub recorded_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureValidationReceipt {
    pub level: ArchitectureValidationLevel,
    pub passed: bool,
    pub checks: Vec<String>,
    pub evidence_ids: Vec<String>,
    pub validated_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureGraph {
    pub id: String,
    pub title: String,
    pub revision: u64,
    pub nodes: BTreeMap<String, ArchitectureNode>,
    pub edges: BTreeMap<String, ArchitectureEdge>,
    pub constraints: BTreeMap<String, ArchitectureConstraint>,
    pub evidence: BTreeMap<String, ArchitectureEvidence>,
    #[serde(default)]
    pub validation_history: Vec<ArchitectureValidationReceipt>,
    #[serde(default)]
    pub selected_node_ids: BTreeSet<String>,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
}

impl ArchitectureGraph {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<Self, String> {
        let graph = Self {
            id: id.into(),
            title: title.into(),
            revision: 1,
            nodes: BTreeMap::new(),
            edges: BTreeMap::new(),
            constraints: BTreeMap::new(),
            evidence: BTreeMap::new(),
            validation_history: Vec::new(),
            selected_node_ids: BTreeSet::new(),
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
        };
        graph.validate()?;
        Ok(graph)
    }

    pub fn apply(&mut self, event: ArchitectureEditEvent, now_unix_ms: u64) -> Result<(), String> {
        match event {
            ArchitectureEditEvent::AddNode { node } => {
                validate_node(&node)?;
                if self.nodes.contains_key(&node.id) {
                    return Err(format!("Architecture node '{}' already exists", node.id));
                }
                self.nodes.insert(node.id.clone(), node);
            }
            ArchitectureEditEvent::MoveNode {
                node_id,
                x_milli,
                y_milli,
            } => {
                let node = self
                    .nodes
                    .get_mut(&node_id)
                    .ok_or_else(|| format!("Unknown architecture node '{node_id}'"))?;
                node.x_milli = x_milli;
                node.y_milli = y_milli;
            }
            ArchitectureEditEvent::RemoveNode { node_id } => {
                if self
                    .edges
                    .values()
                    .any(|edge| edge.source == node_id || edge.target == node_id)
                {
                    return Err("Disconnect a node before removing it".into());
                }
                self.nodes
                    .remove(&node_id)
                    .ok_or_else(|| format!("Unknown architecture node '{node_id}'"))?;
                self.selected_node_ids.remove(&node_id);
            }
            ArchitectureEditEvent::Connect { edge } => {
                validate_edge(&edge)?;
                if !self.nodes.contains_key(&edge.source) || !self.nodes.contains_key(&edge.target)
                {
                    return Err("Architecture edge endpoints must already exist".into());
                }
                if self.edges.contains_key(&edge.id) {
                    return Err(format!("Architecture edge '{}' already exists", edge.id));
                }
                self.edges.insert(edge.id.clone(), edge);
            }
            ArchitectureEditEvent::AnnotateNode {
                node_id,
                annotation,
            } => {
                validate_text("Architecture annotation", &annotation, 2_000)?;
                let node = self
                    .nodes
                    .get_mut(&node_id)
                    .ok_or_else(|| format!("Unknown architecture node '{node_id}'"))?;
                node.annotations.push(annotation);
            }
            ArchitectureEditEvent::Select { node_ids } => {
                if node_ids.iter().any(|id| !self.nodes.contains_key(id)) {
                    return Err("Architecture selection names an unknown node".into());
                }
                self.selected_node_ids = node_ids.into_iter().collect();
            }
            ArchitectureEditEvent::SetConstraint { constraint } => {
                validate_id("Architecture constraint id", &constraint.id)?;
                validate_text("Architecture constraint", &constraint.statement, 2_000)?;
                self.constraints.insert(constraint.id.clone(), constraint);
            }
            ArchitectureEditEvent::RecordEvidence { evidence } => {
                validate_evidence(&evidence)?;
                if self.evidence.contains_key(&evidence.id) {
                    return Err(format!(
                        "Architecture evidence '{}' already exists",
                        evidence.id
                    ));
                }
                self.evidence.insert(evidence.id.clone(), evidence);
            }
        }
        self.revision = self.revision.saturating_add(1);
        self.updated_at_unix_ms = now_unix_ms;
        self.validate()
    }

    pub fn validate_level(
        &mut self,
        level: ArchitectureValidationLevel,
        now_unix_ms: u64,
    ) -> ArchitectureValidationReceipt {
        let mut checks = Vec::new();
        let mut evidence_ids = Vec::new();
        let structural = self.validate().is_ok() && !self.nodes.is_empty();
        checks.push(
            if structural {
                "graph_structure_valid"
            } else {
                "graph_structure_invalid"
            }
            .into(),
        );
        let constraints_clear = self
            .constraints
            .values()
            .all(|constraint| constraint.status == ConstraintStatus::Satisfied);
        if level >= ArchitectureValidationLevel::StaticallyValidated {
            checks.push(
                if constraints_clear {
                    "constraints_satisfied"
                } else {
                    "constraints_unresolved"
                }
                .into(),
            );
        }
        let required_environment = match level {
            ArchitectureValidationLevel::Conceptual
            | ArchitectureValidationLevel::StaticallyValidated => None,
            ArchitectureValidationLevel::Simulated => {
                Some(ArchitectureEvidenceEnvironment::Simulation)
            }
            ArchitectureValidationLevel::PrototypeVerified => {
                Some(ArchitectureEvidenceEnvironment::Prototype)
            }
            ArchitectureValidationLevel::ProductionVerified => {
                Some(ArchitectureEvidenceEnvironment::Production)
            }
        };
        let evidence_ok = required_environment.is_none_or(|environment| {
            self.evidence.values().any(|evidence| {
                evidence.environment == environment
                    && evidence.verified
                    && !matches!(
                        evidence.authority,
                        ArchitectureEvidenceAuthority::ModelClaim
                    )
                    && (environment != ArchitectureEvidenceEnvironment::Production
                        || matches!(
                            evidence.authority,
                            ArchitectureEvidenceAuthority::AuthoritativeProvider
                                | ArchitectureEvidenceAuthority::ExternalReceipt
                                | ArchitectureEvidenceAuthority::DirectObservation
                        ))
            })
        });
        if let Some(environment) = required_environment {
            for evidence in self.evidence.values().filter(|evidence| {
                evidence.environment == environment
                    && evidence.verified
                    && !matches!(
                        evidence.authority,
                        ArchitectureEvidenceAuthority::ModelClaim
                    )
            }) {
                evidence_ids.push(evidence.id.clone());
            }
            checks.push(
                if evidence_ok {
                    "environment_evidence_verified"
                } else {
                    "environment_evidence_missing"
                }
                .into(),
            );
        }
        let passed = structural
            && (level < ArchitectureValidationLevel::StaticallyValidated || constraints_clear)
            && evidence_ok;
        let receipt = ArchitectureValidationReceipt {
            level,
            passed,
            checks,
            evidence_ids,
            validated_at_unix_ms: now_unix_ms,
        };
        self.validation_history.push(receipt.clone());
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        receipt
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_id("Architecture graph id", &self.id)?;
        validate_text("Architecture graph title", &self.title, 200)?;
        if self.revision == 0 || self.updated_at_unix_ms < self.created_at_unix_ms {
            return Err("Architecture graph revision and timestamps are invalid".into());
        }
        for (id, node) in &self.nodes {
            if id != &node.id {
                return Err("Architecture node key mismatch".into());
            }
            validate_node(node)?;
        }
        for (id, edge) in &self.edges {
            if id != &edge.id {
                return Err("Architecture edge key mismatch".into());
            }
            validate_edge(edge)?;
            if !self.nodes.contains_key(&edge.source) || !self.nodes.contains_key(&edge.target) {
                return Err("Architecture edge references a missing node".into());
            }
        }
        if self
            .selected_node_ids
            .iter()
            .any(|id| !self.nodes.contains_key(id))
        {
            return Err("Architecture selection references a missing node".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ArchitectureEditEvent {
    AddNode {
        node: ArchitectureNode,
    },
    MoveNode {
        node_id: String,
        x_milli: i32,
        y_milli: i32,
    },
    RemoveNode {
        node_id: String,
    },
    Connect {
        edge: ArchitectureEdge,
    },
    AnnotateNode {
        node_id: String,
        annotation: String,
    },
    Select {
        node_ids: Vec<String>,
    },
    SetConstraint {
        constraint: ArchitectureConstraint,
    },
    RecordEvidence {
        evidence: ArchitectureEvidence,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureComparison {
    pub graph_ids: [String; 3],
    pub node_counts: [usize; 3],
    pub edge_counts: [usize; 3],
    pub highest_validation: [ArchitectureValidationLevel; 3],
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArchitectureWorkspace {
    graphs: BTreeMap<String, ArchitectureGraph>,
    active_graph_id: Option<String>,
    updated_at_unix_ms: u64,
}

impl ArchitectureWorkspace {
    pub fn add_graph(&mut self, graph: ArchitectureGraph) -> Result<(), String> {
        graph.validate()?;
        if self.graphs.contains_key(&graph.id) {
            return Err(format!("Architecture graph '{}' already exists", graph.id));
        }
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(graph.updated_at_unix_ms);
        if self.active_graph_id.is_none() {
            self.active_graph_id = Some(graph.id.clone());
        }
        self.graphs.insert(graph.id.clone(), graph);
        Ok(())
    }

    pub fn graph(&self, id: &str) -> Option<&ArchitectureGraph> {
        self.graphs.get(id)
    }
    pub fn graph_mut(&mut self, id: &str) -> Option<&mut ArchitectureGraph> {
        self.graphs.get_mut(id)
    }

    pub fn active_graph(&self) -> Option<&ArchitectureGraph> {
        self.active_graph_id
            .as_deref()
            .and_then(|id| self.graphs.get(id))
    }

    pub fn set_active_graph(&mut self, id: &str, now_unix_ms: u64) -> Result<bool, String> {
        if !self.graphs.contains_key(id) {
            return Err(format!("Unknown architecture graph '{id}'"));
        }
        if self.active_graph_id.as_deref() == Some(id) {
            return Ok(false);
        }
        self.active_graph_id = Some(id.to_string());
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(true)
    }

    pub fn compare_three(&self, ids: [String; 3]) -> Result<ArchitectureComparison, String> {
        if ids.iter().collect::<BTreeSet<_>>().len() != 3 {
            return Err("Architecture comparison requires three distinct alternatives".into());
        }
        let graphs = ids
            .iter()
            .map(|id| {
                self.graphs
                    .get(id)
                    .ok_or_else(|| format!("Unknown architecture alternative '{id}'"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let highest = |graph: &ArchitectureGraph| {
            graph
                .validation_history
                .iter()
                .filter(|receipt| receipt.passed)
                .map(|receipt| receipt.level)
                .max()
                .unwrap_or(ArchitectureValidationLevel::Conceptual)
        };
        Ok(ArchitectureComparison {
            graph_ids: ids,
            node_counts: [
                graphs[0].nodes.len(),
                graphs[1].nodes.len(),
                graphs[2].nodes.len(),
            ],
            edge_counts: [
                graphs[0].edges.len(),
                graphs[1].edges.len(),
                graphs[2].edges.len(),
            ],
            highest_validation: [highest(graphs[0]), highest(graphs[1]), highest(graphs[2])],
        })
    }

    pub fn updated_at_unix_ms(&self) -> u64 {
        self.updated_at_unix_ms
    }

    pub fn validate(&self) -> Result<(), String> {
        for (id, graph) in &self.graphs {
            if id != &graph.id {
                return Err("Architecture workspace graph key mismatch".into());
            }
            graph.validate()?;
        }
        if self
            .active_graph_id
            .as_ref()
            .is_some_and(|id| !self.graphs.contains_key(id))
        {
            return Err("Active architecture graph is missing".into());
        }
        Ok(())
    }
}

fn validate_node(node: &ArchitectureNode) -> Result<(), String> {
    validate_id("Architecture node id", &node.id)?;
    validate_text("Architecture node label", &node.label, 160)?;
    validate_text("Architecture node description", &node.description, 2_000)
}

fn validate_edge(edge: &ArchitectureEdge) -> Result<(), String> {
    validate_id("Architecture edge id", &edge.id)?;
    validate_id("Architecture edge source", &edge.source)?;
    validate_id("Architecture edge target", &edge.target)?;
    validate_text("Architecture edge label", &edge.label, 160)?;
    if edge.source == edge.target {
        return Err("Architecture edge cannot connect a node to itself".into());
    }
    Ok(())
}

fn validate_evidence(evidence: &ArchitectureEvidence) -> Result<(), String> {
    validate_id("Architecture evidence id", &evidence.id)?;
    validate_text("Architecture evidence claim", &evidence.claim, 2_000)?;
    validate_text(
        "Architecture evidence source",
        &evidence.source_reference,
        4_096,
    )
}

fn validate_id(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 160
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err(format!("{label} must be a 1-160 character identifier"));
    }
    Ok(())
}

fn validate_text(label: &str, value: &str, maximum: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > maximum {
        return Err(format!("{label} must be 1-{maximum} characters"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(id: &str) -> ArchitectureGraph {
        let mut graph = ArchitectureGraph::new(id, "Eevee architecture", 1).unwrap();
        for (node_id, label, kind, x) in [
            ("presence", "Presence", ArchitectureNodeKind::Presence, 100),
            ("core", "Core", ArchitectureNodeKind::Core, 500),
        ] {
            graph
                .apply(
                    ArchitectureEditEvent::AddNode {
                        node: ArchitectureNode {
                            id: node_id.into(),
                            label: label.into(),
                            kind,
                            description: format!("{label} boundary"),
                            x_milli: x,
                            y_milli: 200,
                            annotations: Vec::new(),
                        },
                    },
                    2,
                )
                .unwrap();
        }
        graph
            .apply(
                ArchitectureEditEvent::Connect {
                    edge: ArchitectureEdge {
                        id: "presence-core".into(),
                        source: "presence".into(),
                        target: "core".into(),
                        kind: ArchitectureEdgeKind::Control,
                        label: "intent".into(),
                    },
                },
                3,
            )
            .unwrap();
        graph
    }

    #[test]
    fn graph_edits_are_bidirectional_and_survive_round_trip() {
        let mut graph = graph("graph-main");
        graph
            .apply(
                ArchitectureEditEvent::MoveNode {
                    node_id: "core".into(),
                    x_milli: 700,
                    y_milli: 300,
                },
                4,
            )
            .unwrap();
        graph
            .apply(
                ArchitectureEditEvent::Select {
                    node_ids: vec!["core".into()],
                },
                5,
            )
            .unwrap();
        let restored: ArchitectureGraph =
            serde_json::from_str(&serde_json::to_string(&graph).unwrap()).unwrap();
        assert_eq!(restored.nodes["core"].x_milli, 700);
        assert!(restored.selected_node_ids.contains("core"));
        restored.validate().unwrap();
    }

    #[test]
    fn production_validation_requires_authoritative_production_evidence() {
        let mut graph = graph("graph-production");
        graph
            .apply(
                ArchitectureEditEvent::RecordEvidence {
                    evidence: ArchitectureEvidence {
                        id: "model-claim".into(),
                        environment: ArchitectureEvidenceEnvironment::Production,
                        authority: ArchitectureEvidenceAuthority::ModelClaim,
                        claim: "It should work".into(),
                        source_reference: "worker-summary".into(),
                        verified: true,
                        recorded_at_unix_ms: 5,
                    },
                },
                5,
            )
            .unwrap();
        assert!(
            !graph
                .validate_level(ArchitectureValidationLevel::ProductionVerified, 6)
                .passed
        );
        graph
            .apply(
                ArchitectureEditEvent::RecordEvidence {
                    evidence: ArchitectureEvidence {
                        id: "production-receipt".into(),
                        environment: ArchitectureEvidenceEnvironment::Production,
                        authority: ArchitectureEvidenceAuthority::ExternalReceipt,
                        claim: "Installed service completed the flow".into(),
                        source_reference: "receipt:production-1".into(),
                        verified: true,
                        recorded_at_unix_ms: 7,
                    },
                },
                7,
            )
            .unwrap();
        assert!(
            graph
                .validate_level(ArchitectureValidationLevel::ProductionVerified, 8)
                .passed
        );
    }

    #[test]
    fn comparison_requires_exactly_three_distinct_alternatives() {
        let mut workspace = ArchitectureWorkspace::default();
        for id in ["a", "b", "c"] {
            workspace.add_graph(graph(id)).unwrap();
        }
        let comparison = workspace
            .compare_three(["a".into(), "b".into(), "c".into()])
            .unwrap();
        assert_eq!(comparison.node_counts, [2, 2, 2]);
        assert!(
            workspace
                .compare_three(["a".into(), "a".into(), "c".into()])
                .is_err()
        );
    }
}
