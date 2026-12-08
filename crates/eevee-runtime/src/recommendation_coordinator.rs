use eevee_actions::{
    GoalExecutionState, GoalId, ProactivityLevel, Recommendation, RecommendationCandidate,
    RecommendationStatus,
};
use eevee_events::{
    AuditEvent, CorrelationId, DomainEvent, EventEnvelope, EventPayload, ProjectionEvent,
};
use sha2::{Digest, Sha256};

use super::{
    CandidateDispositionKind, EeveeRuntime, RecommendationDisposition, RecommendationEvaluation,
    RecommendationEvaluationOutcome, RecommendationEvaluationResult, RecommendationGoalSync,
    RecommendationService, RegisteredGoalRequest, now_unix_ms,
};

impl EeveeRuntime {
    pub fn recommendation_service(&self) -> &RecommendationService {
        &self.recommendations
    }

    pub fn should_evaluate_automatic_recommendation_material(
        &self,
        source_id: &str,
        material_fingerprint: &str,
    ) -> Result<bool, String> {
        self.recommendations
            .should_evaluate_automatic_material_change(source_id, material_fingerprint)
    }

    pub fn record_automatic_recommendation_material(
        &mut self,
        source_id: impl Into<String>,
        material_fingerprint: impl Into<String>,
    ) -> Result<(), String> {
        self.recommendations
            .record_automatic_material_evaluation(source_id, material_fingerprint)
    }

    pub fn evaluate_recommendation_candidates(
        &mut self,
        candidates: Vec<RecommendationCandidate>,
        expected_revision: u64,
    ) -> Result<RecommendationEvaluationResult, String> {
        self.evaluate_recommendation_candidates_at(candidates, expected_revision, now_unix_ms())
    }

    pub fn evaluate_recommendation_candidates_at(
        &mut self,
        candidates: Vec<RecommendationCandidate>,
        expected_revision: u64,
        now: u64,
    ) -> Result<RecommendationEvaluationResult, String> {
        self.require_recommendation_snapshot_revision(expected_revision)?;
        let result =
            self.recommendations
                .evaluate_candidates(candidates, &self.tool_registry, now)?;
        self.record_recommendation_evaluation(&result.evaluation);
        Ok(result)
    }

    pub fn record_recommendation_insufficient_data(
        &mut self,
        reason: impl Into<String>,
        expected_revision: u64,
    ) -> Result<RecommendationEvaluationResult, String> {
        self.record_recommendation_insufficient_data_at(reason, expected_revision, now_unix_ms())
    }

    pub fn record_recommendation_insufficient_data_at(
        &mut self,
        reason: impl Into<String>,
        expected_revision: u64,
        now: u64,
    ) -> Result<RecommendationEvaluationResult, String> {
        self.require_recommendation_snapshot_revision(expected_revision)?;
        let result = self.recommendations.record_insufficient_data(reason, now)?;
        self.record_recommendation_evaluation(&result.evaluation);
        Ok(result)
    }

    pub fn record_recommendation_evaluation_failure(
        &mut self,
        reason: impl Into<String>,
        expected_revision: u64,
    ) -> Result<RecommendationEvaluationResult, String> {
        self.record_recommendation_evaluation_failure_at(reason, expected_revision, now_unix_ms())
    }

    pub fn record_recommendation_evaluation_failure_at(
        &mut self,
        reason: impl Into<String>,
        expected_revision: u64,
        now: u64,
    ) -> Result<RecommendationEvaluationResult, String> {
        self.require_recommendation_snapshot_revision(expected_revision)?;
        let result = self
            .recommendations
            .record_evaluation_failure(reason, now)?;
        self.record_recommendation_evaluation(&result.evaluation);
        Ok(result)
    }

    pub fn set_recommendation_proactivity(
        &mut self,
        proactivity: ProactivityLevel,
        expected_revision: u64,
    ) -> Result<(), String> {
        self.require_recommendation_snapshot_revision(expected_revision)?;
        if self.recommendations.proactivity() == proactivity {
            return Ok(());
        }
        self.recommendations.set_proactivity(proactivity);
        self.latest_event_summary = "Recommendation proactivity policy updated".into();
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "owner",
            "eevee-recommendations",
            CorrelationId::new(format!(
                "recommendation-proactivity-{}",
                self.snapshot_revision
            )),
        ));
        Ok(())
    }

    pub fn set_recommendation_disposition(
        &mut self,
        recommendation_id: &str,
        disposition: RecommendationDisposition,
        expected_revision: u64,
    ) -> Result<Recommendation, String> {
        self.set_recommendation_disposition_at(
            recommendation_id,
            disposition,
            expected_revision,
            now_unix_ms(),
        )
    }

    pub fn set_recommendation_disposition_at(
        &mut self,
        recommendation_id: &str,
        disposition: RecommendationDisposition,
        expected_revision: u64,
        now: u64,
    ) -> Result<Recommendation, String> {
        self.require_recommendation_snapshot_revision(expected_revision)?;
        let recommendation = match disposition {
            RecommendationDisposition::Accept => self.recommendations.accept(
                recommendation_id,
                "owner",
                "Owner accepted the recommendation",
                now,
            ),
            RecommendationDisposition::Reject => self.recommendations.reject(
                recommendation_id,
                "owner",
                "Owner rejected the recommendation",
                now,
            ),
            RecommendationDisposition::Dismiss => self.recommendations.dismiss(
                recommendation_id,
                "owner",
                "Owner dismissed the recommendation",
                now,
            ),
            RecommendationDisposition::Ignore => self.recommendations.ignore(
                recommendation_id,
                "owner",
                "Owner ignored the recommendation",
                now,
            ),
        }?;
        self.record_recommendation_status(&recommendation);
        Ok(recommendation)
    }

    pub fn prepare_recommendation_goal_request(
        &self,
        recommendation_id: &str,
        expected_revision: u64,
    ) -> Result<RegisteredGoalRequest, String> {
        self.require_recommendation_snapshot_revision(expected_revision)?;
        self.recommendations.prepare_registered_goal_request(
            recommendation_id,
            &self.tool_registry,
            now_unix_ms(),
        )
    }

    pub fn link_recommendation_execution_goal(
        &mut self,
        recommendation_id: &str,
        goal_id: &GoalId,
        expected_revision: u64,
    ) -> Result<Recommendation, String> {
        self.link_recommendation_execution_goal_at(
            recommendation_id,
            goal_id,
            expected_revision,
            now_unix_ms(),
        )
    }

    pub fn link_recommendation_execution_goal_at(
        &mut self,
        recommendation_id: &str,
        goal_id: &GoalId,
        expected_revision: u64,
        now: u64,
    ) -> Result<Recommendation, String> {
        self.require_recommendation_snapshot_revision(expected_revision)?;
        let recommendation =
            self.recommendations
                .link_execution_goal(recommendation_id, goal_id, now)?;
        let correlation_id = CorrelationId::new(format!("{recommendation_id}-execution-linked"));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::RecommendationExecutionLinked {
                recommendation_id: recommendation_id.into(),
                goal_id: goal_id.to_string(),
            }),
            "eevee-runtime",
            "eevee-recommendations",
            correlation_id.clone(),
        ));
        self.record_recommendation_status_with_correlation(&recommendation, correlation_id);
        Ok(recommendation)
    }

    pub fn sync_recommendation_execution_goal(
        &mut self,
        recommendation_id: &str,
        goal: &GoalExecutionState,
        expected_revision: u64,
    ) -> Result<RecommendationGoalSync, String> {
        self.sync_recommendation_execution_goal_at(
            recommendation_id,
            goal,
            expected_revision,
            now_unix_ms(),
        )
    }

    pub fn sync_recommendation_execution_goal_at(
        &mut self,
        recommendation_id: &str,
        goal: &GoalExecutionState,
        expected_revision: u64,
        now: u64,
    ) -> Result<RecommendationGoalSync, String> {
        self.require_recommendation_snapshot_revision(expected_revision)?;
        let outcome = self
            .recommendations
            .sync_linked_goal(recommendation_id, goal, now)?;
        if outcome != RecommendationGoalSync::NoChange {
            let recommendation = self
                .recommendations
                .recommendation(recommendation_id)
                .expect("successful synchronization keeps its recommendation")
                .clone();
            self.record_recommendation_status(&recommendation);
        }
        Ok(outcome)
    }

    pub fn sync_recommendations_for_goal(
        &mut self,
        goal_id: &GoalId,
        expected_revision: u64,
    ) -> Result<Vec<(String, RecommendationGoalSync)>, String> {
        self.require_recommendation_snapshot_revision(expected_revision)?;
        let goal = self
            .goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?
            .clone();
        let recommendation_ids = self
            .recommendations
            .recommendations()
            .filter(|recommendation| {
                recommendation.execution_goal_id.as_deref() == Some(goal_id.as_str())
            })
            .map(|recommendation| recommendation.id.to_string())
            .collect::<Vec<_>>();
        let now = now_unix_ms();
        let mut outcomes = Vec::with_capacity(recommendation_ids.len());
        for recommendation_id in recommendation_ids {
            let outcome = self
                .recommendations
                .sync_linked_goal(&recommendation_id, &goal, now)?;
            if outcome != RecommendationGoalSync::NoChange {
                let recommendation = self
                    .recommendations
                    .recommendation(&recommendation_id)
                    .expect("successful synchronization keeps its recommendation")
                    .clone();
                self.record_recommendation_status(&recommendation);
            }
            outcomes.push((recommendation_id, outcome));
        }
        Ok(outcomes)
    }

    pub fn expire_recommendations(
        &mut self,
        expected_revision: u64,
    ) -> Result<Vec<String>, String> {
        self.expire_recommendations_at(expected_revision, now_unix_ms())
    }

    pub fn expire_recommendations_at(
        &mut self,
        expected_revision: u64,
        now: u64,
    ) -> Result<Vec<String>, String> {
        self.require_recommendation_snapshot_revision(expected_revision)?;
        let expired = self.recommendations.expire_due(now)?;
        for recommendation_id in &expired {
            let recommendation = self
                .recommendations
                .recommendation(recommendation_id)
                .expect("expired recommendation remains in durable history")
                .clone();
            self.record_recommendation_status(&recommendation);
        }
        Ok(expired)
    }

    pub(crate) fn recover_recommendations_after_restart(&mut self) -> Result<(), String> {
        let linked = self
            .recommendations
            .recommendations()
            .filter_map(|recommendation| {
                recommendation
                    .execution_goal_id
                    .as_ref()
                    .map(|goal_id| (recommendation.id.to_string(), goal_id.clone()))
            })
            .collect::<Vec<_>>();
        let now = now_unix_ms();
        for (recommendation_id, goal_id) in linked {
            let goal_id = GoalId::new(goal_id)?;
            let goal = self
                .goal_execution
                .goal(&goal_id)
                .map_err(|_| {
                    format!(
                        "Recommendation '{recommendation_id}' references missing goal '{goal_id}'"
                    )
                })?
                .clone();
            let outcome = self
                .recommendations
                .sync_linked_goal(&recommendation_id, &goal, now)?;
            if outcome != RecommendationGoalSync::NoChange {
                let recommendation = self
                    .recommendations
                    .recommendation(&recommendation_id)
                    .expect("restart synchronization keeps its recommendation")
                    .clone();
                self.record_recommendation_status(&recommendation);
            }
        }
        Ok(())
    }

    fn require_recommendation_snapshot_revision(
        &self,
        expected_revision: u64,
    ) -> Result<(), String> {
        if self.snapshot_revision == expected_revision {
            Ok(())
        } else {
            Err(format!(
                "Recommendation state changed: expected snapshot revision {expected_revision}, current revision is {}",
                self.snapshot_revision
            ))
        }
    }

    fn record_recommendation_evaluation(&mut self, evaluation: &RecommendationEvaluation) {
        let correlation_id = CorrelationId::new(evaluation.id.clone());
        let rejected_count = evaluation
            .dispositions
            .iter()
            .filter(|disposition| {
                !matches!(
                    disposition.kind,
                    CandidateDispositionKind::Activated
                        | CandidateDispositionKind::SupersededPredecessor
                )
            })
            .count();
        self.latest_event_summary = format!(
            "Recommendation evaluation recorded {}",
            recommendation_evaluation_label(evaluation.outcome)
        );
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::RecommendationEvaluated {
                evaluation_id: evaluation.id.clone(),
                status: recommendation_evaluation_label(evaluation.outcome).into(),
                surfaced_count: evaluation.surfaced_recommendation_ids.len(),
                rejected_count,
            }),
            "eevee-runtime",
            "eevee-recommendations",
            correlation_id.clone(),
        ));

        for disposition in &evaluation.dispositions {
            match disposition.kind {
                CandidateDispositionKind::Activated
                | CandidateDispositionKind::SupersededPredecessor => {
                    if let Some(recommendation) = self
                        .recommendations
                        .recommendation(&disposition.recommendation_id)
                        .cloned()
                    {
                        self.record(EventEnvelope::new(
                            EventPayload::Audit(AuditEvent::RecommendationEvidenceAccepted {
                                recommendation_id: recommendation.id.to_string(),
                                evidence_count: recommendation.evidence.len(),
                                material_identity: recommendation.material_identity.clone(),
                            }),
                            "eevee-runtime",
                            "eevee-recommendations",
                            correlation_id.clone(),
                        ));
                        if let Some(action) = recommendation.proposed_action.as_ref() {
                            self.record(EventEnvelope::new(
                                EventPayload::Audit(AuditEvent::RecommendationActionBound {
                                    recommendation_id: recommendation.id.to_string(),
                                    tool_id: action.tool_id.clone(),
                                    action_digest: recommendation_action_digest(action),
                                    requires_approval: recommendation.requires_approval,
                                }),
                                "eevee-runtime",
                                "eevee-recommendations",
                                correlation_id.clone(),
                            ));
                        }
                    }
                }
                CandidateDispositionKind::SuppressedDuplicate
                | CandidateDispositionKind::SuppressedParaphrase => {
                    if let Some(related_id) = disposition.related_recommendation_id.as_deref()
                        && let Some(recommendation) =
                            self.recommendations.recommendation(related_id).cloned()
                    {
                        self.record(EventEnvelope::new(
                            EventPayload::Domain(DomainEvent::RecommendationDeduplicated {
                                semantic_identity: recommendation.semantic_identity,
                                material_identity: recommendation.material_identity,
                            }),
                            "eevee-runtime",
                            "eevee-recommendations",
                            correlation_id.clone(),
                        ));
                    }
                }
                CandidateDispositionKind::SuppressedCooldown
                | CandidateDispositionKind::SuppressedInFlight
                | CandidateDispositionKind::BelowThreshold
                | CandidateDispositionKind::Expired => {}
            }
        }
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "eevee-runtime",
            "eevee-recommendations",
            correlation_id,
        ));
    }

    fn record_recommendation_status(&mut self, recommendation: &Recommendation) {
        self.record_recommendation_status_with_correlation(
            recommendation,
            CorrelationId::new(format!(
                "{}-{}",
                recommendation.id,
                recommendation_status_label(recommendation.status)
            )),
        );
    }

    fn record_recommendation_status_with_correlation(
        &mut self,
        recommendation: &Recommendation,
        correlation_id: CorrelationId,
    ) {
        let status = recommendation_status_label(recommendation.status);
        self.latest_event_summary = format!("Recommendation {} is {status}", recommendation.id);
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::RecommendationStatusChanged {
                recommendation_id: recommendation.id.to_string(),
                status: status.into(),
            }),
            "eevee-runtime",
            "eevee-recommendations",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "eevee-runtime",
            "eevee-recommendations",
            correlation_id,
        ));
    }
}

fn recommendation_evaluation_label(outcome: RecommendationEvaluationOutcome) -> &'static str {
    match outcome {
        RecommendationEvaluationOutcome::RecommendationsAvailable => "recommendations_available",
        RecommendationEvaluationOutcome::NoMeaningfulRecommendation => {
            "no_meaningful_recommendation"
        }
        RecommendationEvaluationOutcome::InsufficientData => "insufficient_data",
        RecommendationEvaluationOutcome::EvaluationFailed => "evaluation_failed",
    }
}

fn recommendation_status_label(status: RecommendationStatus) -> &'static str {
    match status {
        RecommendationStatus::Candidate => "candidate",
        RecommendationStatus::Active => "active",
        RecommendationStatus::Accepted => "accepted",
        RecommendationStatus::Rejected => "rejected",
        RecommendationStatus::Dismissed => "dismissed",
        RecommendationStatus::Executing => "executing",
        RecommendationStatus::ActionBlocked => "action_blocked",
        RecommendationStatus::Completed => "completed",
        RecommendationStatus::Ignored => "ignored",
        RecommendationStatus::Expired => "expired",
        RecommendationStatus::Superseded => "superseded",
    }
}

fn recommendation_action_digest(action: &eevee_actions::RecommendationActionIntent) -> String {
    let encoded =
        serde_json::to_vec(action).expect("validated recommendation action always serializes");
    format!("{:x}", Sha256::digest(encoded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        EvidenceBasis, EvidenceConfidence, EvidenceId, EvidenceReference, EvidenceSource,
        EvidenceVerdict, RecommendationActionIntent, RecommendationCategory,
        RecommendationClaimBasis, RecommendationConfidence, RecommendationDomain,
        RecommendationEvidence, RecommendationId, RecommendationRankingSignals,
        RecommendationUrgency, ToolInvocationOutcome, ToolInvocationReceipt,
    };
    use eevee_events::{EventClass, EventPayload};
    use serde_json::{Value, json};

    fn candidate(id: &str, tool_id: &str, arguments: Value) -> RecommendationCandidate {
        RecommendationCandidate {
            id: RecommendationId::new(id).unwrap(),
            subject_key: format!("runtime.{id}"),
            title: "Inspect Eevee runtime health".into(),
            summary: "Verify Eevee runtime health from direct current evidence.".into(),
            rationale: "A verified runtime observation reduces execution uncertainty.".into(),
            evidence: vec![RecommendationEvidence {
                id: EvidenceId::new(format!("{id}-evidence")).unwrap(),
                source: EvidenceSource::Runtime {
                    component: "eevee-runtime".into(),
                    snapshot_id: format!("{id}-snapshot"),
                },
                summary: "The runtime reported a directly observed health state.".into(),
                observed_at_unix_ms: 1_000,
                verdict: EvidenceVerdict::Verified,
                basis: EvidenceBasis::Direct,
                confidence: EvidenceConfidence {
                    basis_points: 9_500,
                    rationale: "Direct runtime state".into(),
                },
                claim_basis: RecommendationClaimBasis::Observation,
                causal_method: None,
                metric_comparison: None,
                material_fingerprint: format!("{id}-digest"),
                references: vec![EvidenceReference::Log {
                    source: "runtime".into(),
                    locator: format!("snapshot-{id}"),
                }],
            }],
            confidence: RecommendationConfidence::High,
            urgency: RecommendationUrgency::High,
            category: RecommendationCategory::NextAction,
            domain: RecommendationDomain::General,
            claim_basis: RecommendationClaimBasis::Observation,
            expected_benefit: Some("Confirms the execution substrate is ready.".into()),
            risk: Some("The inspection may reveal a blocker.".into()),
            proposed_action: Some(RecommendationActionIntent {
                tool_id: tool_id.into(),
                arguments,
                exact_scope: "Eevee runtime health".into(),
                consequence: "Uses one registered action within the stated scope.".into(),
            }),
            ranking: RecommendationRankingSignals {
                relevance_basis_points: 9_500,
                expected_benefit_basis_points: 9_000,
                estimated_cost_basis_points: 500,
            },
            created_at_unix_ms: 1_000,
            expires_at_unix_ms: None,
        }
    }

    #[test]
    fn evaluation_projects_ranked_evidence_and_metadata_only_audit_events() {
        let mut runtime = EeveeRuntime::start();
        let expected_revision = runtime.snapshot().snapshot_revision;
        let result = runtime
            .evaluate_recommendation_candidates_at(
                vec![candidate(
                    "recommendation-projection",
                    "eevee.runtime.inspect",
                    json!({}),
                )],
                expected_revision,
                2_000,
            )
            .unwrap();

        assert_eq!(
            result.evaluation.outcome,
            RecommendationEvaluationOutcome::RecommendationsAvailable
        );
        let snapshot = runtime.snapshot();
        assert_eq!(snapshot.recommendations.len(), 1);
        let projected = &snapshot.recommendations[0];
        assert_eq!(projected.rank, 1);
        assert_eq!(projected.evidence.len(), 1);
        assert_eq!(projected.evidence[0].basis, EvidenceBasis::Direct);
        assert_eq!(
            projected.approval_requirement,
            super::super::RecommendationApprovalUiStatus::NotRequired
        );
        assert!(
            projected
                .allowed_actions
                .contains(&super::super::RecommendationUiAction::ShowEvidence)
        );
        assert_eq!(
            snapshot.recommendation_evaluation.status,
            RecommendationEvaluationOutcome::RecommendationsAvailable
        );
        assert_eq!(
            snapshot.recommendation_proactivity,
            ProactivityLevel::ChiefOfStaff
        );
        let projection = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(
            projection["recommendations"][0]["approval_requirement"],
            json!("not_required")
        );
        assert_eq!(
            projection["recommendations"][0]["allowed_actions"][3],
            json!("show_evidence")
        );
        assert_eq!(
            projection["recommendation_evaluation"]["status"],
            json!("recommendations_available")
        );
        assert_eq!(
            projection["recommendation_proactivity"],
            json!("chief_of_staff")
        );

        let audit_events = runtime.events_by_class(EventClass::Audit);
        assert!(audit_events.iter().any(|event| matches!(
            event.payload,
            EventPayload::Audit(AuditEvent::RecommendationEvidenceAccepted {
                evidence_count: 1,
                ..
            })
        )));
        assert!(audit_events.iter().any(|event| matches!(
            event.payload,
            EventPayload::Audit(AuditEvent::RecommendationActionBound {
                ref tool_id,
                ..
            }) if tool_id == "eevee.runtime.inspect"
        )));
        let encoded_events = serde_json::to_string(&audit_events).unwrap();
        assert!(!encoded_events.contains("directly observed health state"));
        assert!(!encoded_events.contains("snapshot-recommendation-projection"));
    }

    #[test]
    fn recommendation_mutations_reject_stale_snapshot_revisions() {
        let mut runtime = EeveeRuntime::start();
        let expected_revision = runtime.snapshot().snapshot_revision;
        runtime
            .evaluate_recommendation_candidates_at(
                vec![candidate(
                    "recommendation-stale",
                    "eevee.runtime.inspect",
                    json!({}),
                )],
                expected_revision,
                2_000,
            )
            .unwrap();

        let evaluations_before = runtime.recommendation_service().evaluations().len();
        let error = runtime
            .set_recommendation_disposition_at(
                "recommendation-stale",
                RecommendationDisposition::Accept,
                expected_revision,
                2_100,
            )
            .unwrap_err();
        assert!(error.contains("expected snapshot revision"));
        assert_eq!(
            runtime.recommendation_service().evaluations().len(),
            evaluations_before
        );
        assert_eq!(
            runtime
                .recommendation_service()
                .recommendation("recommendation-stale")
                .unwrap()
                .status,
            RecommendationStatus::Active
        );
    }

    #[test]
    fn recommendation_state_and_evidence_survive_runtime_restart() {
        let mut runtime = EeveeRuntime::start();
        let expected_revision = runtime.snapshot().snapshot_revision;
        runtime
            .evaluate_recommendation_candidates_at(
                vec![candidate(
                    "recommendation-restart",
                    "eevee.runtime.inspect",
                    json!({}),
                )],
                expected_revision,
                2_000,
            )
            .unwrap();
        let durable = runtime.persisted_state();
        let restarted = EeveeRuntime::start_with_persisted_state(Some(durable));

        let recommendation = restarted
            .recommendation_service()
            .recommendation("recommendation-restart")
            .unwrap();
        assert_eq!(recommendation.status, RecommendationStatus::Active);
        assert_eq!(recommendation.evidence.len(), 1);
        assert_eq!(
            recommendation.evidence[0].verdict,
            EvidenceVerdict::Verified
        );
        assert_eq!(restarted.recommendation_service().evaluations().len(), 1);
        let snapshot = restarted.snapshot();
        assert_eq!(snapshot.recommendations.len(), 1);
        assert_eq!(
            snapshot.recommendations[0].recommendation_id,
            "recommendation-restart"
        );
    }

    #[test]
    fn restart_synchronizes_verified_linked_goal_completion() {
        let mut runtime = EeveeRuntime::start();
        let expected_revision = runtime.snapshot().snapshot_revision;
        runtime
            .evaluate_recommendation_candidates_at(
                vec![candidate(
                    "recommendation-completed-restart",
                    "eevee.runtime.inspect",
                    json!({}),
                )],
                expected_revision,
                2_000,
            )
            .unwrap();
        let expected_revision = runtime.snapshot().snapshot_revision;
        runtime
            .set_recommendation_disposition_at(
                "recommendation-completed-restart",
                RecommendationDisposition::Accept,
                expected_revision,
                2_100,
            )
            .unwrap();
        let expected_revision = runtime.snapshot().snapshot_revision;
        let request = runtime
            .prepare_recommendation_goal_request(
                "recommendation-completed-restart",
                expected_revision,
            )
            .unwrap();
        let super::super::GoalDispatch::Execute {
            goal_id,
            invocation,
        } = runtime.create_registered_goal_at(request, 2_200).unwrap()
        else {
            panic!("read-only recommendation should execute");
        };
        let expected_revision = runtime.snapshot().snapshot_revision;
        runtime
            .link_recommendation_execution_goal_at(
                "recommendation-completed-restart",
                &goal_id,
                expected_revision,
                2_300,
            )
            .unwrap();
        runtime
            .record_registered_goal_receipt(
                &goal_id,
                ToolInvocationReceipt {
                    invocation_id: invocation.invocation_id,
                    outcome: ToolInvocationOutcome::Succeeded,
                    output: Some(json!({
                        "runtime_status":"ready",
                        "kernel_status":"ready",
                        "application_state":"idle"
                    })),
                    failure: None,
                    started_at_unix_ms: 2_400,
                    completed_at_unix_ms: 2_401,
                    provider_receipt_id: None,
                },
            )
            .unwrap();
        assert_eq!(
            runtime
                .recommendation_service()
                .recommendation("recommendation-completed-restart")
                .unwrap()
                .status,
            RecommendationStatus::Executing
        );
        let durable_before_sync = runtime.persisted_state();
        let expected_revision = runtime.snapshot().snapshot_revision;
        let outcomes = runtime
            .sync_recommendations_for_goal(&goal_id, expected_revision)
            .unwrap();
        assert_eq!(
            outcomes,
            vec![(
                "recommendation-completed-restart".into(),
                RecommendationGoalSync::Completed
            )]
        );
        assert_eq!(
            runtime
                .recommendation_service()
                .recommendation("recommendation-completed-restart")
                .unwrap()
                .status,
            RecommendationStatus::Completed
        );

        let restarted = EeveeRuntime::start_with_persisted_state(Some(durable_before_sync));
        assert_eq!(
            restarted
                .recommendation_service()
                .recommendation("recommendation-completed-restart")
                .unwrap()
                .status,
            RecommendationStatus::Completed
        );
    }

    /// PARKED, not deleted: exercises the approval gate through a confirm-set
    /// tool, and neither publishing nor pushing is in the confirm set any more.
    ///
    /// The owner narrowed it to money and credentials — "she should not be
    /// blocked from absolutely ANYTHING besides those things" — and no
    /// registered tool spends or handles secrets today, so the gate this
    /// asserts is unreachable in production rather than broken. The rule itself
    /// is pinned where it actually lives, by
    /// `eevee_actions::reversal::tests::only_money_and_credentials_wait_for_his_word`.
    ///
    /// Re-enable this — do not rewrite it — with the first money or credential
    /// tool. The property it covers has not changed.
    #[ignore = "no registered tool is in the confirm set; re-enable with the first money/credential tool"]
    #[test]
    fn accepted_high_consequence_recommendation_projects_pending_bound_approval() {
        let mut runtime = EeveeRuntime::start();
        let expected_revision = runtime.snapshot().snapshot_revision;
        runtime
            .evaluate_recommendation_candidates_at(
                vec![candidate(
                    "recommendation-approval",
                    "eevee.machine.git_push",
                    json!({"repository":"/tmp/repo","remote":"origin","branch":"main"}),
                )],
                expected_revision,
                2_000,
            )
            .unwrap();
        let expected_revision = runtime.snapshot().snapshot_revision;
        runtime
            .set_recommendation_disposition_at(
                "recommendation-approval",
                RecommendationDisposition::Accept,
                expected_revision,
                2_100,
            )
            .unwrap();
        let expected_revision = runtime.snapshot().snapshot_revision;
        let request = runtime
            .prepare_recommendation_goal_request("recommendation-approval", expected_revision)
            .unwrap();
        let dispatch = runtime.create_registered_goal_at(request, 2_200).unwrap();
        let super::super::GoalDispatch::AwaitingApproval { goal_id, .. } = dispatch else {
            panic!("high-consequence recommendation must await approval");
        };
        let expected_revision = runtime.snapshot().snapshot_revision;
        runtime
            .link_recommendation_execution_goal_at(
                "recommendation-approval",
                &goal_id,
                expected_revision,
                2_300,
            )
            .unwrap();

        let snapshot = runtime.snapshot();
        assert_eq!(snapshot.recommendations.len(), 1);
        assert_eq!(
            snapshot.recommendations[0].approval_requirement,
            super::super::RecommendationApprovalUiStatus::Pending
        );
        assert_eq!(
            snapshot.recommendations[0].status,
            RecommendationStatus::Executing
        );
    }

    #[test]
    fn evidence_free_candidate_records_failure_without_inventing_a_projection() {
        let mut runtime = EeveeRuntime::start();
        let mut invalid = candidate("recommendation-invalid", "eevee.runtime.inspect", json!({}));
        invalid.evidence.clear();
        let expected_revision = runtime.snapshot().snapshot_revision;
        let result = runtime
            .evaluate_recommendation_candidates_at(vec![invalid], expected_revision, 2_000)
            .unwrap();

        assert_eq!(
            result.evaluation.outcome,
            RecommendationEvaluationOutcome::EvaluationFailed
        );
        let snapshot = runtime.snapshot();
        assert!(snapshot.recommendations.is_empty());
        assert_eq!(
            snapshot.recommendation_evaluation.status,
            RecommendationEvaluationOutcome::EvaluationFailed
        );
    }
}
