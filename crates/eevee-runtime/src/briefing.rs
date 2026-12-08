pub use eevee_actions::{
    Briefing, BriefingActionEffect, BriefingConsequentialAction, BriefingDisplayMode,
    BriefingEvidence, BriefingItem, BriefingItemKind, BriefingLocatorKind, BriefingMateriality,
    BriefingNavigationReceipt, BriefingNavigationStatus, BriefingOpenedResourceEvidence,
    BriefingPresentationRequest, BriefingResourceKind, BriefingSupportingResource,
    OwnerNavigationSettings,
};

use crate::{
    ApprovalCompatibilitySource, BoundActionAuthorization, BoundApprovalRequest, EeveeRuntime,
    RegisteredGoalRequest, canonical_bound_approval, now_unix_ms,
};
use eevee_events::{CorrelationId, EventEnvelope, EventPayload, ProjectionEvent};
use eevee_kernel::ApprovalAuthorization;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

pub const BRIEFING_PRESENT_TOOL_ID: &str = "eevee.briefing.present";
pub const BRIEFING_MATERIALITY_THRESHOLD_BPS: u16 = 6_000;
pub const MAX_WORKSPACE_SUPPORTING_VIEWS: usize = 4;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefingSkipReason {
    VoiceOnly,
    AutomaticOpeningDisabled,
    NoSupportingResource,
    NotMaterial,
    DisplayLimit,
    DuplicateResource,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BriefingPlanDisposition {
    Execute {
        request: RegisteredGoalRequest,
        presentation: BriefingPresentationRequest,
    },
    AwaitingApproval {
        approval_id: String,
        effect: BriefingActionEffect,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        presentation: Option<BriefingPresentationRequest>,
    },
    Skipped {
        reason: BriefingSkipReason,
    },
    Blocked {
        reason: String,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BriefingItemPlan {
    pub briefing_id: String,
    pub item_id: String,
    pub evidence_id: String,
    pub claim_or_recommendation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what_to_notice: Option<String>,
    pub disposition: BriefingPlanDisposition,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BriefingOrchestrationPlan {
    pub briefing_id: String,
    pub display_mode: BriefingDisplayMode,
    pub items: Vec<BriefingItemPlan>,
}

/// The evidence id for one opened resource, guaranteed to fit.
///
/// # Why this is not just `format!("{briefing}:{item}:{resource}:{at}")`
///
/// It was, and `validate_identifier` caps an identifier at 160 bytes — so every
/// briefing whose ids are long enough failed validation AFTER the resource had
/// already been opened in front of the owner.
///
/// The surface that trips it is the recommendation-evidence briefing, whose
/// caller renames both halves:
/// `recommendation-evidence-{recommendation_id}-{now}` and
/// `recommendation-{recommendation_id}`, where a project-health recommendation
/// id is itself `project-health-{stage}-{16 hex}`. Seven of the eight stages
/// produce a composite between 175 and 189 bytes.
///
/// What he saw: Finder opens, selects the artifact, and Eevee then reports
/// "did not record a verified briefing navigation receipt" and marks the goal
/// failed — watching it work and being told it did not. The same file reached
/// through the project-status chip worked, so it looked arbitrary.
///
/// The composite is kept when it fits, because a readable id is worth more than
/// a uniform one; when it does not, the tail is replaced by a digest of the
/// whole thing, so the id stays unique and stays derived from the same four
/// facts.
fn bounded_opened_evidence_id(
    briefing_id: &str,
    item_id: &str,
    resource_id: &str,
    completed_at_unix_ms: u64,
) -> String {
    let composite = format!("{briefing_id}:{item_id}:{resource_id}:{completed_at_unix_ms}");
    if composite.len() <= MAX_OPENED_EVIDENCE_ID_BYTES {
        return composite;
    }
    let digest = {
        use sha2::{Digest, Sha256};
        let full = format!("{:x}", Sha256::digest(composite.as_bytes()));
        full[..24].to_string()
    };
    // Enough of the head to stay readable at a glance, then the digest. Sliced
    // on a char boundary, because an id is not guaranteed to be ASCII.
    let keep = MAX_OPENED_EVIDENCE_ID_BYTES - digest.len() - 1;
    let mut head = String::new();
    for character in composite.chars() {
        if head.len() + character.len_utf8() > keep {
            break;
        }
        head.push(character);
    }
    format!("{head}-{digest}")
}

/// `validate_identifier`'s cap, restated where the id is built rather than only
/// where it is checked.
const MAX_OPENED_EVIDENCE_ID_BYTES: usize = 160;

impl BriefingOrchestrationPlan {
    pub fn registered_requests(&self) -> Vec<&RegisteredGoalRequest> {
        self.items
            .iter()
            .filter_map(|item| match &item.disposition {
                BriefingPlanDisposition::Execute { request, .. } => Some(request),
                _ => None,
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
// This short-lived boundary value keeps its canonical request and presentation
// independently typed so desktop approval routing cannot mix their parameters.
#[allow(clippy::large_enum_variant)]
pub enum BriefingNavigationDispatch {
    Execute {
        request: RegisteredGoalRequest,
        presentation: BriefingPresentationRequest,
        authorization: BoundActionAuthorization,
    },
    Rejected {
        approval_id: String,
    },
    ConsequentialApprovalGranted {
        approval_id: String,
        action: BriefingConsequentialAction,
        authorization: BoundActionAuthorization,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum PendingBriefingAction {
    Presentation {
        presentation: BriefingPresentationRequest,
    },
    Consequential {
        briefing_id: String,
        item_id: String,
        evidence_id: String,
        action: BriefingConsequentialAction,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct PendingBriefingApproval {
    approval_id: String,
    action: PendingBriefingAction,
    action_digest: String,
    idempotency_key: String,
    approved: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct PendingBriefingPresentation {
    presentation: BriefingPresentationRequest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    approval_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct BriefingRuntimeState {
    #[serde(default)]
    pending_approvals: BTreeMap<String, PendingBriefingApproval>,
    #[serde(default)]
    pending_presentations: BTreeMap<String, PendingBriefingPresentation>,
    #[serde(default)]
    navigation_receipts: Vec<BriefingNavigationReceipt>,
    #[serde(default)]
    opened_resource_evidence: Vec<BriefingOpenedResourceEvidence>,
}

impl BriefingRuntimeState {
    pub fn navigation_receipts(&self) -> &[BriefingNavigationReceipt] {
        &self.navigation_receipts
    }

    pub fn opened_resource_evidence(&self) -> &[BriefingOpenedResourceEvidence] {
        &self.opened_resource_evidence
    }

    pub fn pending_approval_ids(&self) -> Vec<&str> {
        self.pending_approvals.keys().map(String::as_str).collect()
    }

    pub fn pending_presentation_count(&self) -> usize {
        self.pending_presentations.len()
    }
}

impl EeveeRuntime {
    pub fn owner_navigation_settings(&self) -> &OwnerNavigationSettings {
        self.memory.owner_navigation_settings()
    }

    pub fn update_owner_navigation_settings(
        &mut self,
        settings: OwnerNavigationSettings,
        expected_revision: u64,
    ) -> Result<(), String> {
        if self.snapshot_revision != expected_revision {
            return Err(format!(
                "Owner settings changed: expected snapshot revision {expected_revision}, current revision is {}",
                self.snapshot_revision
            ));
        }
        self.memory.set_owner_navigation_settings(settings);
        self.latest_event_summary = "Owner briefing navigation settings updated".into();
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "owner",
            "eevee-briefing",
            CorrelationId::new("owner-briefing-navigation-settings"),
        ));
        Ok(())
    }

    pub fn briefing_runtime_state(&self) -> &BriefingRuntimeState {
        self.memory.briefing_runtime_state()
    }

    pub fn is_briefing_navigation_approval(&self, approval_id: &str) -> bool {
        self.memory
            .briefing_runtime_state()
            .pending_approvals
            .contains_key(approval_id)
    }

    pub fn orchestrate_briefing(
        &mut self,
        briefing: Briefing,
    ) -> Result<BriefingOrchestrationPlan, String> {
        briefing.validate()?;
        let settings = self.owner_navigation_settings().clone();
        let selected = selected_item_indices(&briefing, &settings);
        let mut plans = Vec::with_capacity(briefing.items.len());
        for (index, item) in briefing.items.iter().enumerate() {
            let resource = item.strongest_evidence.supporting_resource.as_ref();
            let notice = resource.map(|resource| resource.what_to_notice.clone());
            let disposition = if settings.briefing_display_mode == BriefingDisplayMode::VoiceOnly {
                BriefingPlanDisposition::Skipped {
                    reason: BriefingSkipReason::VoiceOnly,
                }
            } else if !settings.show_supporting_apps_automatically {
                BriefingPlanDisposition::Skipped {
                    reason: BriefingSkipReason::AutomaticOpeningDisabled,
                }
            } else if resource.is_none() {
                BriefingPlanDisposition::Skipped {
                    reason: BriefingSkipReason::NoSupportingResource,
                }
            } else if resource.is_some_and(|resource| {
                resource.materiality.basis_points < BRIEFING_MATERIALITY_THRESHOLD_BPS
            }) {
                BriefingPlanDisposition::Skipped {
                    reason: BriefingSkipReason::NotMaterial,
                }
            } else if !selected.contains(&index) {
                let reason = if duplicate_of_selected_resource(&briefing, &selected, index) {
                    BriefingSkipReason::DuplicateResource
                } else {
                    BriefingSkipReason::DisplayLimit
                };
                BriefingPlanDisposition::Skipped { reason }
            } else {
                let Some(resource) = resource else {
                    unreachable!("selected items always have a resource");
                };
                match resource.effect {
                    BriefingActionEffect::ReadOnly => {
                        let presentation = presentation_request(&briefing, item, resource)?;
                        if let Err(reason) = self
                            .tool_registry
                            .require_available(BRIEFING_PRESENT_TOOL_ID)
                        {
                            BriefingPlanDisposition::Blocked { reason }
                        } else if settings.ask_before_opening_apps {
                            match self.request_briefing_approval(
                                PendingBriefingAction::Presentation {
                                    presentation: presentation.clone(),
                                },
                            ) {
                                Ok(approval_id) => BriefingPlanDisposition::AwaitingApproval {
                                    approval_id,
                                    effect: BriefingActionEffect::ReadOnly,
                                    presentation: Some(presentation),
                                },
                                Err(reason) => BriefingPlanDisposition::Blocked { reason },
                            }
                        } else {
                            match self.track_briefing_presentation(&presentation, None) {
                                Ok(()) => BriefingPlanDisposition::Execute {
                                    request: registered_presentation_request(&presentation),
                                    presentation,
                                },
                                Err(reason) => BriefingPlanDisposition::Blocked { reason },
                            }
                        }
                    }
                    BriefingActionEffect::Consequential => {
                        let action = resource.consequential_action.clone().ok_or_else(|| {
                            "Consequential briefing resource omitted its typed action".to_string()
                        })?;
                        if let Err(reason) = self.validate_consequential_briefing_action(&action) {
                            BriefingPlanDisposition::Blocked { reason }
                        } else {
                            match self.request_briefing_approval(
                                PendingBriefingAction::Consequential {
                                    briefing_id: briefing.briefing_id.clone(),
                                    item_id: item.item_id.clone(),
                                    evidence_id: item.strongest_evidence.evidence_id.clone(),
                                    action,
                                },
                            ) {
                                Ok(approval_id) => BriefingPlanDisposition::AwaitingApproval {
                                    approval_id,
                                    effect: BriefingActionEffect::Consequential,
                                    presentation: None,
                                },
                                Err(reason) => BriefingPlanDisposition::Blocked { reason },
                            }
                        }
                    }
                }
            };
            plans.push(BriefingItemPlan {
                briefing_id: briefing.briefing_id.clone(),
                item_id: item.item_id.clone(),
                evidence_id: item.strongest_evidence.evidence_id.clone(),
                claim_or_recommendation: item.claim_or_recommendation.clone(),
                what_to_notice: notice,
                disposition,
            });
        }
        Ok(BriefingOrchestrationPlan {
            briefing_id: briefing.briefing_id,
            display_mode: settings.briefing_display_mode,
            items: plans,
        })
    }

    pub fn authorization_for_briefing_navigation(
        &self,
        approval_id: &str,
    ) -> Result<BoundActionAuthorization, String> {
        let pending = self
            .memory
            .briefing_runtime_state()
            .pending_approvals
            .get(approval_id)
            .ok_or_else(|| format!("Briefing approval {approval_id} was not found"))?;
        if !pending.approved {
            return Err(format!("Briefing approval {approval_id} is not approved"));
        }
        self.kernel.authorize_bound_action(
            approval_id,
            &pending.action_digest,
            &pending.idempotency_key,
            now_unix_ms(),
        )?;
        let action_signature = match &pending.action {
            PendingBriefingAction::Presentation { presentation } => {
                let descriptor = self
                    .tool_registry
                    .require_available(BRIEFING_PRESENT_TOOL_ID)?;
                eevee_actions::ToolAction::from_descriptor(
                    descriptor,
                    serde_json::to_value(presentation).map_err(|error| error.to_string())?,
                    None,
                )?
                .signature()?
            }
            PendingBriefingAction::Consequential { .. } => pending.action_digest.clone(),
        };
        Ok(BoundActionAuthorization {
            approval_id: approval_id.into(),
            action_signature,
            action_digest: pending.action_digest.clone(),
            idempotency_key: pending.idempotency_key.clone(),
        })
    }

    pub fn authorization_for_pending_briefing_presentation(
        &self,
        presentation: &BriefingPresentationRequest,
    ) -> Result<Option<BoundActionAuthorization>, String> {
        presentation.validate()?;
        let pending = self
            .memory
            .briefing_runtime_state()
            .pending_presentations
            .get(&presentation_request_key(presentation))
            .ok_or_else(|| "The exact briefing presentation is not pending".to_string())?;
        if pending.presentation != *presentation {
            return Err("The pending briefing presentation parameters do not match".into());
        }
        pending
            .approval_id
            .as_deref()
            .map(|approval_id| self.authorization_for_briefing_navigation(approval_id))
            .transpose()
    }

    pub fn resolve_briefing_navigation_approval(
        &mut self,
        approval_id: &str,
        approved: bool,
    ) -> Result<BriefingNavigationDispatch, String> {
        let pending = self
            .memory
            .briefing_runtime_state()
            .pending_approvals
            .get(approval_id)
            .cloned()
            .ok_or_else(|| format!("Briefing approval {approval_id} was not found"))?;
        if approved && let PendingBriefingAction::Presentation { presentation } = &pending.action {
            self.validate_briefing_presentation_slot(presentation, Some(approval_id))?;
        }
        let events = self.kernel.resolve_approval_as(
            approval_id,
            approved,
            "owner",
            now_unix_ms(),
            CorrelationId::new(format!("{approval_id}-briefing-resolution")),
        )?;
        for event in events {
            self.record(event);
        }
        if !approved {
            self.memory
                .briefing_runtime_state_mut()
                .pending_approvals
                .remove(approval_id);
            return Ok(BriefingNavigationDispatch::Rejected {
                approval_id: approval_id.into(),
            });
        }
        self.memory
            .briefing_runtime_state_mut()
            .pending_approvals
            .get_mut(approval_id)
            .expect("pending approval was checked")
            .approved = true;
        let authorization = self.authorization_for_briefing_navigation(approval_id)?;
        match pending.action {
            PendingBriefingAction::Presentation { presentation } => {
                self.track_briefing_presentation(&presentation, Some(approval_id))?;
                Ok(BriefingNavigationDispatch::Execute {
                    request: registered_presentation_request(&presentation),
                    presentation,
                    authorization,
                })
            }
            PendingBriefingAction::Consequential { action, .. } => {
                Ok(BriefingNavigationDispatch::ConsequentialApprovalGranted {
                    approval_id: approval_id.into(),
                    action,
                    authorization,
                })
            }
        }
    }

    pub fn record_briefing_navigation_receipt(
        &mut self,
        receipt: BriefingNavigationReceipt,
    ) -> Result<Option<BriefingOpenedResourceEvidence>, String> {
        receipt.validate()?;
        if self
            .memory
            .briefing_runtime_state()
            .navigation_receipts
            .iter()
            .any(|existing| {
                existing.briefing_id == receipt.briefing_id
                    && existing.item_id == receipt.item_id
                    && existing.resource_id == receipt.resource_id
                    && existing.completed_at_unix_ms == receipt.completed_at_unix_ms
            })
        {
            return Err("Duplicate briefing navigation receipt".into());
        }
        let presentation_key = presentation_receipt_key(&receipt);
        let pending_presentation = self
            .memory
            .briefing_runtime_state()
            .pending_presentations
            .get(&presentation_key)
            .cloned()
            .ok_or_else(|| {
                "Briefing navigation receipt has no exact persisted presentation plan".to_string()
            })?;
        if !receipt_matches_request(&receipt, &pending_presentation.presentation)
            || receipt.approval_id != pending_presentation.approval_id
        {
            return Err(
                "Briefing navigation receipt does not match its exact persisted presentation plan"
                    .into(),
            );
        }
        let evidence = (receipt.status == BriefingNavigationStatus::Visible).then(|| {
            BriefingOpenedResourceEvidence {
                opened_evidence_id: bounded_opened_evidence_id(
                    &receipt.briefing_id,
                    &receipt.item_id,
                    &receipt.resource_id,
                    receipt.completed_at_unix_ms,
                ),
                briefing_id: receipt.briefing_id.clone(),
                item_id: receipt.item_id.clone(),
                source_evidence_id: receipt.evidence_id.clone(),
                resource_id: receipt.resource_id.clone(),
                application_id: receipt.application_id.clone(),
                locator: receipt.locator.clone(),
                what_to_notice: receipt.what_to_notice.clone(),
                visible_state_reference: receipt
                    .visible_state_reference
                    .clone()
                    .expect("visible receipts are validated"),
                window_reused: receipt.window_reused,
                recorded_at_unix_ms: receipt.completed_at_unix_ms,
            }
        });
        if let Some(evidence) = &evidence {
            evidence.validate()?;
        }

        if let Some(approval_id) = receipt.approval_id.as_deref() {
            let pending = self
                .memory
                .briefing_runtime_state()
                .pending_approvals
                .get(approval_id)
                .cloned()
                .ok_or_else(|| format!("Briefing approval {approval_id} was not found"))?;
            let PendingBriefingAction::Presentation { presentation } = &pending.action else {
                return Err(
                    "A consequential approval cannot authorize read-only presentation".into(),
                );
            };
            if !pending.approved || !receipt_matches_request(&receipt, presentation) {
                return Err(
                    "Briefing receipt does not match its exact approved presentation".into(),
                );
            }
            self.kernel.record_bound_execution(
                approval_id,
                &pending.action_digest,
                &pending.idempotency_key,
                if evidence.is_some() {
                    "visibility_verified"
                } else {
                    "navigation_failed"
                },
                evidence
                    .as_ref()
                    .map(|evidence| evidence.opened_evidence_id.clone()),
                receipt.completed_at_unix_ms,
            )?;
            self.memory
                .briefing_runtime_state_mut()
                .pending_approvals
                .remove(approval_id);
        }

        let state = self.memory.briefing_runtime_state_mut();
        state.pending_presentations.remove(&presentation_key);
        state.navigation_receipts.push(receipt);
        if let Some(evidence) = &evidence {
            state.opened_resource_evidence.push(evidence.clone());
        }
        self.latest_event_summary = if evidence.is_some() {
            "Briefing supporting resource visibly verified".into()
        } else {
            "Briefing navigation failed; briefing continued".into()
        };
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "eevee-briefing",
            "eevee-runtime",
            CorrelationId::new("briefing-navigation-receipt"),
        ));
        Ok(evidence)
    }

    fn validate_briefing_presentation_slot(
        &self,
        presentation: &BriefingPresentationRequest,
        approval_id: Option<&str>,
    ) -> Result<(), String> {
        let key = presentation_request_key(presentation);
        let candidate = PendingBriefingPresentation {
            presentation: presentation.clone(),
            approval_id: approval_id.map(str::to_string),
        };
        if self
            .memory
            .briefing_runtime_state()
            .pending_presentations
            .get(&key)
            .is_some_and(|existing| existing != &candidate)
        {
            return Err(
                "A different briefing presentation is already pending for these exact identifiers"
                    .into(),
            );
        }
        Ok(())
    }

    fn track_briefing_presentation(
        &mut self,
        presentation: &BriefingPresentationRequest,
        approval_id: Option<&str>,
    ) -> Result<(), String> {
        self.validate_briefing_presentation_slot(presentation, approval_id)?;
        self.memory
            .briefing_runtime_state_mut()
            .pending_presentations
            .entry(presentation_request_key(presentation))
            .or_insert_with(|| PendingBriefingPresentation {
                presentation: presentation.clone(),
                approval_id: approval_id.map(str::to_string),
            });
        Ok(())
    }

    fn validate_consequential_briefing_action(
        &self,
        action: &BriefingConsequentialAction,
    ) -> Result<(), String> {
        let descriptor = self.tool_registry.require_available(&action.tool_id)?;
        if descriptor.approval_requirement == eevee_actions::ApprovalRequirement::Never {
            return Err(format!(
                "Consequential briefing tool '{}' is not registered to require approval",
                action.tool_id
            ));
        }
        if descriptor.risk == eevee_actions::ToolRisk::ReadOnly {
            return Err(format!(
                "Consequential briefing action cannot use read-only tool '{}'",
                action.tool_id
            ));
        }
        self.tool_registry
            .validate_input(&action.tool_id, &action.typed_input)
    }

    fn request_briefing_approval(
        &mut self,
        pending_action: PendingBriefingAction,
    ) -> Result<String, String> {
        let now = now_unix_ms();
        let (
            capability,
            goal_id,
            step_id,
            invocation_id,
            proposed_action,
            consequence,
            exact_scope,
            typed_input,
            idempotency_key,
        ) = match &pending_action {
            PendingBriefingAction::Presentation { presentation } => (
                BRIEFING_PRESENT_TOOL_ID.to_string(),
                presentation.briefing_id.clone(),
                presentation.item_id.clone(),
                format!(
                    "{}:{}:{}",
                    presentation.briefing_id, presentation.item_id, presentation.resource_id
                ),
                "Present one exact read-only briefing resource".into(),
                "Opens or focuses only the exact supporting resource and does not modify it".into(),
                presentation.exact_scope.clone(),
                serde_json::to_value(presentation).map_err(|error| error.to_string())?,
                format!(
                    "{}:{}:{}",
                    presentation.briefing_id, presentation.item_id, presentation.resource_id
                ),
            ),
            PendingBriefingAction::Consequential {
                briefing_id,
                item_id,
                evidence_id,
                action,
            } => (
                action.tool_id.clone(),
                briefing_id.clone(),
                item_id.clone(),
                format!("{briefing_id}:{item_id}:{evidence_id}"),
                action.proposed_action.clone(),
                action.consequence.clone(),
                action.exact_scope.clone(),
                action.typed_input.clone(),
                action.idempotency_key.clone(),
            ),
        };
        let capability_request = canonical_bound_approval(BoundApprovalRequest {
            source: ApprovalCompatibilitySource::Kernel,
            actor: "eevee-briefing",
            capability: &capability,
            goal_id: &goal_id,
            step_id: &step_id,
            invocation_id: &invocation_id,
            proposed_action: &proposed_action,
            consequence: &consequence,
            exact_scope: &exact_scope,
            typed_input: &typed_input,
            idempotency_key: &idempotency_key,
            requested_at_unix_ms: now,
            expires_at_unix_ms: None,
            authorization: ApprovalAuthorization::SingleUse,
            detail: Vec::new(),
        })?;
        let (approval, events) = self.kernel.request_bound_capability(
            capability_request,
            CorrelationId::new(format!("{invocation_id}-briefing-approval")),
        )?;
        let binding = approval
            .binding
            .as_ref()
            .ok_or_else(|| "Kernel omitted the exact briefing approval binding".to_string())?;
        let pending = PendingBriefingApproval {
            approval_id: approval.id.clone(),
            action: pending_action,
            action_digest: binding.action_digest.clone(),
            idempotency_key: binding.idempotency_key.clone(),
            approved: false,
        };
        self.memory
            .briefing_runtime_state_mut()
            .pending_approvals
            .insert(approval.id.clone(), pending);
        for event in events {
            self.record(event);
        }
        Ok(approval.id)
    }
}

fn selected_item_indices(
    briefing: &Briefing,
    settings: &OwnerNavigationSettings,
) -> BTreeSet<usize> {
    if settings.briefing_display_mode == BriefingDisplayMode::VoiceOnly
        || !settings.show_supporting_apps_automatically
    {
        return BTreeSet::new();
    }
    let mut candidates = briefing
        .items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            item.strongest_evidence
                .supporting_resource
                .as_ref()
                .filter(|resource| {
                    resource.materiality.basis_points >= BRIEFING_MATERIALITY_THRESHOLD_BPS
                })
                .map(|resource| (index, resource))
        })
        .collect::<Vec<_>>();
    candidates
        .sort_by_key(|(index, resource)| (Reverse(resource.materiality.basis_points), *index));
    let limit = match settings.briefing_display_mode {
        BriefingDisplayMode::VoiceOnly => 0,
        BriefingDisplayMode::Guided => 1,
        BriefingDisplayMode::Workspace => MAX_WORKSPACE_SUPPORTING_VIEWS,
    };
    let mut seen = BTreeSet::new();
    candidates
        .into_iter()
        .filter(|(_, resource)| {
            seen.insert((resource.application_id.clone(), resource.locator.clone()))
        })
        .take(limit)
        .map(|(index, _)| index)
        .collect()
}

fn duplicate_of_selected_resource(
    briefing: &Briefing,
    selected: &BTreeSet<usize>,
    index: usize,
) -> bool {
    let Some(resource) = briefing.items[index]
        .strongest_evidence
        .supporting_resource
        .as_ref()
    else {
        return false;
    };
    selected.iter().any(|selected_index| {
        briefing.items[*selected_index]
            .strongest_evidence
            .supporting_resource
            .as_ref()
            .is_some_and(|selected| {
                selected.application_id == resource.application_id
                    && selected.locator == resource.locator
            })
    })
}

fn presentation_request(
    briefing: &Briefing,
    item: &BriefingItem,
    resource: &BriefingSupportingResource,
) -> Result<BriefingPresentationRequest, String> {
    let request = BriefingPresentationRequest {
        briefing_id: briefing.briefing_id.clone(),
        item_id: item.item_id.clone(),
        evidence_id: item.strongest_evidence.evidence_id.clone(),
        resource_id: resource.resource_id.clone(),
        application_id: resource.application_id.clone(),
        application_name: resource.application_name.clone(),
        resource_kind: resource.resource_kind,
        locator_kind: resource.locator_kind,
        locator: resource.locator.clone(),
        exact_scope: resource.exact_scope.clone(),
        what_to_notice: resource.what_to_notice.clone(),
        reuse_existing: resource.reuse_existing,
        read_only: true,
    };
    request.validate()?;
    Ok(request)
}

fn registered_presentation_request(
    presentation: &BriefingPresentationRequest,
) -> RegisteredGoalRequest {
    RegisteredGoalRequest {
        owner_request: format!(
            "Show supporting evidence for briefing item {}",
            presentation.item_id
        ),
        objective: format!(
            "Present and visibly verify briefing resource {}",
            presentation.resource_id
        ),
        tool_id: BRIEFING_PRESENT_TOOL_ID.into(),
        arguments: serde_json::to_value(presentation)
            .expect("validated presentation requests always serialize"),
        exact_scope: Some(presentation.exact_scope.clone()),
        consequence: Some(
            "Opens or focuses one exact read-only supporting resource without modifying it".into(),
        ),
        context_fingerprint: Some(format!(
            "{}:{}:{}:{}",
            presentation.briefing_id,
            presentation.item_id,
            presentation.evidence_id,
            presentation.resource_id
        )),
    }
}

fn receipt_matches_request(
    receipt: &BriefingNavigationReceipt,
    request: &BriefingPresentationRequest,
) -> bool {
    receipt.briefing_id == request.briefing_id
        && receipt.item_id == request.item_id
        && receipt.evidence_id == request.evidence_id
        && receipt.resource_id == request.resource_id
        && receipt.application_id == request.application_id
        && receipt.locator == request.locator
        && receipt.what_to_notice == request.what_to_notice
}

fn presentation_request_key(request: &BriefingPresentationRequest) -> String {
    presentation_identity_key(
        &request.briefing_id,
        &request.item_id,
        &request.evidence_id,
        &request.resource_id,
    )
}

fn presentation_receipt_key(receipt: &BriefingNavigationReceipt) -> String {
    presentation_identity_key(
        &receipt.briefing_id,
        &receipt.item_id,
        &receipt.evidence_id,
        &receipt.resource_id,
    )
}

fn presentation_identity_key(
    briefing_id: &str,
    item_id: &str,
    evidence_id: &str,
    resource_id: &str,
) -> String {
    [briefing_id, item_id, evidence_id, resource_id]
        .into_iter()
        .map(|value| format!("{}:{value}", value.len()))
        .collect::<Vec<_>>()
        .join("|")
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::EvidenceBasis;

    fn resource(
        id: &str,
        application_id: &str,
        application_name: &str,
        kind: BriefingResourceKind,
        locator_kind: BriefingLocatorKind,
        locator: &str,
        materiality: u16,
    ) -> BriefingSupportingResource {
        BriefingSupportingResource {
            resource_id: id.into(),
            application_id: application_id.into(),
            application_name: application_name.into(),
            resource_kind: kind,
            locator_kind,
            locator: locator.into(),
            exact_scope: locator.into(),
            what_to_notice: format!("Notice the exact evidence for {id}"),
            materiality: BriefingMateriality {
                basis_points: materiality,
                rationale: "This view materially supports the briefing".into(),
            },
            reuse_existing: true,
            effect: BriefingActionEffect::ReadOnly,
            consequential_action: None,
        }
    }

    fn item(id: &str, resource: Option<BriefingSupportingResource>) -> BriefingItem {
        BriefingItem {
            item_id: id.into(),
            kind: BriefingItemKind::Claim,
            claim_or_recommendation: format!("Briefing claim {id}"),
            strongest_evidence: BriefingEvidence {
                evidence_id: format!("evidence-{id}"),
                source: "authorized analytics".into(),
                summary: format!("Direct evidence for {id}"),
                captured_at_unix_ms: 1,
                basis: EvidenceBasis::Direct,
                confidence_basis_points: 10_000,
                supporting_resource: resource,
            },
        }
    }

    fn briefing(items: Vec<BriefingItem>) -> Briefing {
        Briefing {
            briefing_id: "briefing-1".into(),
            title: "Owner briefing".into(),
            created_at_unix_ms: 1,
            items,
        }
    }

    fn execution(
        item_plan: &BriefingItemPlan,
    ) -> (&RegisteredGoalRequest, &BriefingPresentationRequest) {
        let BriefingPlanDisposition::Execute {
            request,
            presentation,
        } = &item_plan.disposition
        else {
            panic!("expected registered presentation");
        };
        (request, presentation)
    }

    #[test]
    fn guided_youtube_plan_preserves_exact_video_analytics_view() {
        let locator =
            "https://studio.youtube.com/video/abc123def45/analytics/tab-engagement/period-default";
        let mut runtime = EeveeRuntime::start();
        let plan = runtime
            .orchestrate_briefing(briefing(vec![item(
                "youtube-retention",
                Some(resource(
                    "youtube-abc123-retention",
                    "com.google.Chrome",
                    "Google Chrome",
                    BriefingResourceKind::YoutubeVideoAnalytics,
                    BriefingLocatorKind::WebUrl,
                    locator,
                    9_800,
                )),
            )]))
            .unwrap();
        assert_eq!(plan.display_mode, BriefingDisplayMode::Guided);
        let (request, presentation) = execution(&plan.items[0]);
        assert_eq!(request.tool_id, BRIEFING_PRESENT_TOOL_ID);
        assert_eq!(presentation.locator, locator);
        assert_eq!(presentation.item_id, "youtube-retention");
        assert_eq!(presentation.evidence_id, "evidence-youtube-retention");
        assert!(presentation.reuse_existing);
        assert!(presentation.read_only);
    }

    #[test]
    fn app_health_plan_opens_the_exact_log_view() {
        // A path-shaped locator rather than the `log://` scheme the sibling
        // cases use, so this still covers an absolute file path surviving
        // orchestration byte for byte.
        //
        // It is deliberately synthetic. Orchestration never opens, stats, or
        // canonicalizes a locator — it only has to carry the exact string
        // through — so pointing this at a real generated artifact only made the
        // test fail on every fresh clone, because that file is gitignored.
        let locator = "/Users/eevee-owner/Developer/Eevee/artifacts/project-health/latest.json";
        let mut runtime = EeveeRuntime::start();
        let plan = runtime
            .orchestrate_briefing(briefing(vec![item(
                "app-health",
                Some(resource(
                    "eevee-runtime-log",
                    "com.apple.Console",
                    "Console",
                    BriefingResourceKind::ApplicationLog,
                    BriefingLocatorKind::LogQuery,
                    locator,
                    9_500,
                )),
            )]))
            .unwrap();
        let (_, presentation) = execution(&plan.items[0]);
        assert_eq!(presentation.application_id, "com.apple.Console");
        assert_eq!(presentation.locator, locator);
        assert!(presentation.what_to_notice.contains("eevee-runtime-log"));
    }

    #[test]
    fn workspace_deduplicates_the_same_application_view_across_resource_ids() {
        let mut runtime = EeveeRuntime::start();
        let revision = runtime.snapshot().snapshot_revision;
        runtime
            .update_owner_navigation_settings(
                OwnerNavigationSettings {
                    show_supporting_apps_automatically: true,
                    ask_before_opening_apps: false,
                    briefing_display_mode: BriefingDisplayMode::Workspace,
                },
                revision,
            )
            .unwrap();
        let shared_locator = "https://analytics.example.test/exact-view";
        let plan = runtime
            .orchestrate_briefing(briefing(vec![
                item(
                    "primary",
                    Some(resource(
                        "resource-primary",
                        "com.google.Chrome",
                        "Google Chrome",
                        BriefingResourceKind::AnalyticsDashboard,
                        BriefingLocatorKind::WebUrl,
                        shared_locator,
                        9_500,
                    )),
                ),
                item(
                    "duplicate",
                    Some(resource(
                        "resource-alias",
                        "com.google.Chrome",
                        "Google Chrome",
                        BriefingResourceKind::AnalyticsDashboard,
                        BriefingLocatorKind::WebUrl,
                        shared_locator,
                        9_000,
                    )),
                ),
                item(
                    "distinct",
                    Some(resource(
                        "resource-distinct",
                        "com.google.Chrome",
                        "Google Chrome",
                        BriefingResourceKind::AnalyticsDashboard,
                        BriefingLocatorKind::WebUrl,
                        "https://analytics.example.test/other-view",
                        8_500,
                    )),
                ),
            ]))
            .unwrap();
        assert_eq!(plan.registered_requests().len(), 2);
        assert!(matches!(
            plan.items[1].disposition,
            BriefingPlanDisposition::Skipped {
                reason: BriefingSkipReason::DuplicateResource
            }
        ));
    }

    #[test]
    fn workspace_is_bounded_and_voice_only_never_depends_on_navigation_availability() {
        let mut workspace_runtime = EeveeRuntime::start();
        let revision = workspace_runtime.snapshot().snapshot_revision;
        workspace_runtime
            .update_owner_navigation_settings(
                OwnerNavigationSettings {
                    show_supporting_apps_automatically: true,
                    ask_before_opening_apps: false,
                    briefing_display_mode: BriefingDisplayMode::Workspace,
                },
                revision,
            )
            .unwrap();
        let items = (0..6)
            .map(|index| {
                let item_id = format!("workspace-{index}");
                let resource_id = format!("workspace-resource-{index}");
                let locator = format!("https://analytics.example.test/view-{index}");
                item(
                    &item_id,
                    Some(resource(
                        &resource_id,
                        "com.google.Chrome",
                        "Google Chrome",
                        BriefingResourceKind::AnalyticsDashboard,
                        BriefingLocatorKind::WebUrl,
                        &locator,
                        9_000 - index * 100,
                    )),
                )
            })
            .collect();
        let plan = workspace_runtime
            .orchestrate_briefing(briefing(items))
            .unwrap();
        assert_eq!(
            plan.registered_requests().len(),
            MAX_WORKSPACE_SUPPORTING_VIEWS
        );
        assert!(
            plan.items[MAX_WORKSPACE_SUPPORTING_VIEWS..]
                .iter()
                .all(|item| matches!(
                    item.disposition,
                    BriefingPlanDisposition::Skipped {
                        reason: BriefingSkipReason::DisplayLimit
                    }
                ))
        );

        let mut voice_runtime = EeveeRuntime::start();
        voice_runtime
            .tool_registry
            .set_availability(
                BRIEFING_PRESENT_TOOL_ID,
                eevee_actions::ToolAvailability::Unavailable {
                    reason: "desktop navigator offline".into(),
                },
            )
            .unwrap();
        let revision = voice_runtime.snapshot().snapshot_revision;
        voice_runtime
            .update_owner_navigation_settings(
                OwnerNavigationSettings {
                    show_supporting_apps_automatically: true,
                    ask_before_opening_apps: false,
                    briefing_display_mode: BriefingDisplayMode::VoiceOnly,
                },
                revision,
            )
            .unwrap();
        let plan = voice_runtime
            .orchestrate_briefing(briefing(vec![item(
                "voice-only",
                Some(resource(
                    "voice-resource",
                    "com.google.Chrome",
                    "Google Chrome",
                    BriefingResourceKind::AnalyticsDashboard,
                    BriefingLocatorKind::WebUrl,
                    "https://analytics.example.test/voice",
                    9_000,
                )),
            )]))
            .unwrap();
        assert!(matches!(
            plan.items[0].disposition,
            BriefingPlanDisposition::Skipped {
                reason: BriefingSkipReason::VoiceOnly
            }
        ));
    }

    #[test]
    fn unavailable_navigation_blocks_only_the_supporting_view() {
        let mut runtime = EeveeRuntime::start();
        runtime
            .tool_registry
            .set_availability(
                BRIEFING_PRESENT_TOOL_ID,
                eevee_actions::ToolAvailability::Unavailable {
                    reason: "desktop navigator offline".into(),
                },
            )
            .unwrap();
        let plan = runtime
            .orchestrate_briefing(briefing(vec![item(
                "unavailable",
                Some(resource(
                    "unavailable-resource",
                    "com.google.Chrome",
                    "Google Chrome",
                    BriefingResourceKind::AnalyticsDashboard,
                    BriefingLocatorKind::WebUrl,
                    "https://analytics.example.test/unavailable",
                    9_000,
                )),
            )]))
            .unwrap();
        assert!(matches!(
            &plan.items[0].disposition,
            BriefingPlanDisposition::Blocked { reason }
                if reason.contains("desktop navigator offline")
        ));
    }

    #[test]
    fn irrelevant_resources_and_guided_overflow_do_not_open() {
        let mut runtime = EeveeRuntime::start();
        let plan = runtime
            .orchestrate_briefing(briefing(vec![
                item(
                    "material",
                    Some(resource(
                        "material-view",
                        "com.apple.Console",
                        "Console",
                        BriefingResourceKind::ApplicationLog,
                        BriefingLocatorKind::LogQuery,
                        "log://material",
                        9_000,
                    )),
                ),
                item(
                    "irrelevant",
                    Some(resource(
                        "irrelevant-view",
                        "com.apple.Safari",
                        "Safari",
                        BriefingResourceKind::Other,
                        BriefingLocatorKind::WebUrl,
                        "https://example.com/unrelated",
                        2_000,
                    )),
                ),
                item(
                    "guided-overflow",
                    Some(resource(
                        "second-view",
                        "com.apple.TextEdit",
                        "TextEdit",
                        BriefingResourceKind::Report,
                        BriefingLocatorKind::FilePath,
                        "/tmp/report.txt",
                        8_000,
                    )),
                ),
            ]))
            .unwrap();
        assert_eq!(plan.registered_requests().len(), 1);
        assert!(matches!(
            plan.items[1].disposition,
            BriefingPlanDisposition::Skipped {
                reason: BriefingSkipReason::NotMaterial
            }
        ));
        assert!(matches!(
            plan.items[2].disposition,
            BriefingPlanDisposition::Skipped {
                reason: BriefingSkipReason::DisplayLimit
            }
        ));
    }

    #[test]
    fn owner_settings_persist_and_disable_or_bound_application_opening() {
        let mut runtime = EeveeRuntime::start();
        let revision = runtime.snapshot().snapshot_revision;
        runtime
            .update_owner_navigation_settings(
                OwnerNavigationSettings {
                    show_supporting_apps_automatically: false,
                    ask_before_opening_apps: false,
                    briefing_display_mode: BriefingDisplayMode::Workspace,
                },
                revision,
            )
            .unwrap();
        assert!(
            runtime
                .update_owner_navigation_settings(OwnerNavigationSettings::default(), revision,)
                .is_err()
        );
        let restored = EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        assert_eq!(
            restored.owner_navigation_settings(),
            &OwnerNavigationSettings {
                show_supporting_apps_automatically: false,
                ask_before_opening_apps: false,
                briefing_display_mode: BriefingDisplayMode::Workspace,
            }
        );
        let mut restored = restored;
        let plan = restored
            .orchestrate_briefing(briefing(vec![item(
                "disabled",
                Some(resource(
                    "disabled-view",
                    "com.apple.Console",
                    "Console",
                    BriefingResourceKind::ApplicationLog,
                    BriefingLocatorKind::LogQuery,
                    "log://disabled",
                    9_000,
                )),
            )]))
            .unwrap();
        assert!(plan.registered_requests().is_empty());
        assert!(matches!(
            plan.items[0].disposition,
            BriefingPlanDisposition::Skipped {
                reason: BriefingSkipReason::AutomaticOpeningDisabled
            }
        ));
    }

    #[test]
    fn ask_before_opening_creates_exact_canonical_approval() {
        let locator =
            "https://studio.youtube.com/video/abc123def45/analytics/tab-engagement/period-default";
        let mut runtime = EeveeRuntime::start();
        let revision = runtime.snapshot().snapshot_revision;
        runtime
            .update_owner_navigation_settings(
                OwnerNavigationSettings {
                    show_supporting_apps_automatically: true,
                    ask_before_opening_apps: true,
                    briefing_display_mode: BriefingDisplayMode::Guided,
                },
                revision,
            )
            .unwrap();
        let plan = runtime
            .orchestrate_briefing(briefing(vec![item(
                "ask",
                Some(resource(
                    "ask-view",
                    "com.google.Chrome",
                    "Google Chrome",
                    BriefingResourceKind::YoutubeVideoAnalytics,
                    BriefingLocatorKind::WebUrl,
                    locator,
                    9_000,
                )),
            )]))
            .unwrap();
        let BriefingPlanDisposition::AwaitingApproval {
            approval_id,
            effect: BriefingActionEffect::ReadOnly,
            presentation: Some(presentation),
        } = &plan.items[0].disposition
        else {
            panic!("ask-before must create a pending approval");
        };
        let approval = runtime
            .kernel
            .approval_history()
            .iter()
            .find(|approval| approval.id == *approval_id)
            .unwrap();
        assert!(runtime.is_briefing_navigation_approval(approval_id));
        let binding = approval.binding.as_ref().unwrap();
        assert_eq!(binding.exact_scope, locator);
        assert_eq!(approval.capability, BRIEFING_PRESENT_TOOL_ID);
        let dispatch = runtime
            .resolve_briefing_navigation_approval(approval_id, true)
            .unwrap();
        let BriefingNavigationDispatch::Execute {
            presentation: approved,
            authorization,
            ..
        } = dispatch
        else {
            panic!("approved read-only navigation must become executable");
        };
        assert_eq!(&approved, presentation);
        assert_eq!(authorization.approval_id, *approval_id);
        assert_eq!(
            runtime
                .briefing_runtime_state()
                .pending_presentation_count(),
            1
        );
        assert_eq!(
            runtime
                .authorization_for_pending_briefing_presentation(presentation)
                .unwrap()
                .unwrap()
                .approval_id,
            *approval_id
        );
        let approved_receipt = BriefingNavigationReceipt {
            briefing_id: presentation.briefing_id.clone(),
            item_id: presentation.item_id.clone(),
            evidence_id: presentation.evidence_id.clone(),
            resource_id: presentation.resource_id.clone(),
            application_id: presentation.application_id.clone(),
            locator: presentation.locator.clone(),
            what_to_notice: presentation.what_to_notice.clone(),
            status: BriefingNavigationStatus::Visible,
            window_reused: true,
            visibility_verified: true,
            visible_state_reference: Some("window:approved:analytics".into()),
            failure_code: None,
            failure_message: None,
            approval_id: None,
            completed_at_unix_ms: now_unix_ms(),
        };
        assert!(
            runtime
                .record_briefing_navigation_receipt(approved_receipt.clone())
                .unwrap_err()
                .contains("does not match")
        );
        let mut approved_receipt = approved_receipt;
        approved_receipt.approval_id = Some(approval_id.clone());
        assert!(
            runtime
                .record_briefing_navigation_receipt(approved_receipt)
                .unwrap()
                .is_some()
        );
        assert!(!runtime.is_briefing_navigation_approval(approval_id));
    }

    #[test]
    fn workspace_continues_after_failed_navigation_and_records_only_visible_evidence() {
        let mut runtime = EeveeRuntime::start();
        let revision = runtime.snapshot().snapshot_revision;
        runtime
            .update_owner_navigation_settings(
                OwnerNavigationSettings {
                    show_supporting_apps_automatically: true,
                    ask_before_opening_apps: false,
                    briefing_display_mode: BriefingDisplayMode::Workspace,
                },
                revision,
            )
            .unwrap();
        let plan = runtime
            .orchestrate_briefing(briefing(vec![
                item(
                    "failed",
                    Some(resource(
                        "failed-view",
                        "com.apple.Console",
                        "Console",
                        BriefingResourceKind::ApplicationLog,
                        BriefingLocatorKind::LogQuery,
                        "log://failed",
                        9_500,
                    )),
                ),
                item(
                    "visible",
                    Some(resource(
                        "visible-view",
                        "com.google.Chrome",
                        "Google Chrome",
                        BriefingResourceKind::AnalyticsDashboard,
                        BriefingLocatorKind::WebUrl,
                        "https://analytics.example.test/exact",
                        9_000,
                    )),
                ),
            ]))
            .unwrap();
        assert_eq!(plan.registered_requests().len(), 2);
        let (_, first) = execution(&plan.items[0]);
        assert!(
            runtime
                .record_briefing_navigation_receipt(BriefingNavigationReceipt {
                    briefing_id: first.briefing_id.clone(),
                    item_id: first.item_id.clone(),
                    evidence_id: first.evidence_id.clone(),
                    resource_id: first.resource_id.clone(),
                    application_id: first.application_id.clone(),
                    locator: first.locator.clone(),
                    what_to_notice: first.what_to_notice.clone(),
                    status: BriefingNavigationStatus::Failed,
                    window_reused: false,
                    visibility_verified: false,
                    visible_state_reference: None,
                    failure_code: Some("navigation_failed".into()),
                    failure_message: Some("The exact log view could not be selected".into()),
                    approval_id: None,
                    completed_at_unix_ms: 10,
                })
                .unwrap()
                .is_none()
        );
        let (_, second) = execution(&plan.items[1]);
        let evidence = runtime
            .record_briefing_navigation_receipt(BriefingNavigationReceipt {
                briefing_id: second.briefing_id.clone(),
                item_id: second.item_id.clone(),
                evidence_id: second.evidence_id.clone(),
                resource_id: second.resource_id.clone(),
                application_id: second.application_id.clone(),
                locator: second.locator.clone(),
                what_to_notice: second.what_to_notice.clone(),
                status: BriefingNavigationStatus::Visible,
                window_reused: true,
                visibility_verified: true,
                visible_state_reference: Some("window:42:view:analytics".into()),
                failure_code: None,
                failure_message: None,
                approval_id: None,
                completed_at_unix_ms: 11,
            })
            .unwrap()
            .unwrap();
        assert_eq!(evidence.item_id, "visible");
        assert_eq!(
            runtime
                .briefing_runtime_state()
                .opened_resource_evidence()
                .len(),
            1
        );
        assert_eq!(
            runtime.briefing_runtime_state().navigation_receipts().len(),
            2
        );
    }

    #[test]
    fn receipts_require_an_exact_persisted_plan_and_are_consumed_once() {
        let mut runtime = EeveeRuntime::start();
        let forged = BriefingNavigationReceipt {
            briefing_id: "briefing-1".into(),
            item_id: "planned".into(),
            evidence_id: "evidence-planned".into(),
            resource_id: "planned-resource".into(),
            application_id: "com.google.Chrome".into(),
            locator: "https://analytics.example.test/planned".into(),
            what_to_notice: "Notice the exact evidence for planned-resource".into(),
            status: BriefingNavigationStatus::Visible,
            window_reused: true,
            visibility_verified: true,
            visible_state_reference: Some("window:42:planned".into()),
            failure_code: None,
            failure_message: None,
            approval_id: None,
            completed_at_unix_ms: 20,
        };
        assert!(
            runtime
                .record_briefing_navigation_receipt(forged.clone())
                .unwrap_err()
                .contains("no exact persisted presentation plan")
        );

        let plan = runtime
            .orchestrate_briefing(briefing(vec![item(
                "planned",
                Some(resource(
                    "planned-resource",
                    "com.google.Chrome",
                    "Google Chrome",
                    BriefingResourceKind::AnalyticsDashboard,
                    BriefingLocatorKind::WebUrl,
                    "https://analytics.example.test/planned",
                    9_000,
                )),
            )]))
            .unwrap();
        let (_, presentation) = execution(&plan.items[0]);
        assert_eq!(
            runtime
                .briefing_runtime_state()
                .pending_presentation_count(),
            1
        );

        let mut tampered = forged.clone();
        tampered.locator = "https://analytics.example.test/tampered".into();
        assert!(
            runtime
                .record_briefing_navigation_receipt(tampered)
                .unwrap_err()
                .contains("does not match")
        );
        assert_eq!(
            runtime
                .briefing_runtime_state()
                .pending_presentation_count(),
            1
        );

        let persisted = runtime.persisted_state();
        let mut restored = EeveeRuntime::start_with_persisted_state(Some(persisted));
        assert_eq!(
            restored
                .briefing_runtime_state()
                .pending_presentation_count(),
            1
        );
        let mut verified = forged;
        verified.application_id = presentation.application_id.clone();
        verified.completed_at_unix_ms = 21;
        assert!(
            restored
                .record_briefing_navigation_receipt(verified.clone())
                .unwrap()
                .is_some()
        );
        assert_eq!(
            restored
                .briefing_runtime_state()
                .pending_presentation_count(),
            0
        );
        verified.completed_at_unix_ms = 22;
        assert!(
            restored
                .record_briefing_navigation_receipt(verified)
                .unwrap_err()
                .contains("no exact persisted presentation plan")
        );
    }

    #[test]
    fn rejected_briefing_receipt_cannot_advance_its_registered_goal() {
        let mut runtime = EeveeRuntime::start();
        let plan = runtime
            .orchestrate_briefing(briefing(vec![item(
                "atomic",
                Some(resource(
                    "atomic-resource",
                    "com.google.Chrome",
                    "Google Chrome",
                    BriefingResourceKind::AnalyticsDashboard,
                    BriefingLocatorKind::WebUrl,
                    "https://analytics.example.test/atomic",
                    9_000,
                )),
            )]))
            .unwrap();
        let (request, presentation) = execution(&plan.items[0]);
        let request = request.clone();
        let presentation = presentation.clone();
        let dispatch = runtime.create_registered_goal_at(request, 30).unwrap();
        let crate::GoalDispatch::Execute {
            goal_id,
            invocation,
        } = dispatch
        else {
            panic!("read-only briefing navigation should execute");
        };
        let mut rejected = BriefingNavigationReceipt {
            briefing_id: presentation.briefing_id,
            item_id: presentation.item_id,
            evidence_id: presentation.evidence_id,
            resource_id: presentation.resource_id,
            application_id: presentation.application_id,
            locator: presentation.locator,
            what_to_notice: presentation.what_to_notice,
            status: BriefingNavigationStatus::Visible,
            window_reused: true,
            visibility_verified: true,
            visible_state_reference: Some("window:atomic:visible".into()),
            failure_code: None,
            failure_message: None,
            approval_id: None,
            completed_at_unix_ms: 31,
        };
        rejected.locator = "https://analytics.example.test/forged".into();
        let tool_receipt = eevee_actions::ToolInvocationReceipt {
            invocation_id: invocation.invocation_id,
            outcome: eevee_actions::ToolInvocationOutcome::Succeeded,
            output: Some(serde_json::to_value(&rejected).unwrap()),
            failure: None,
            started_at_unix_ms: 30,
            completed_at_unix_ms: 31,
            provider_receipt_id: None,
        };

        assert!(
            runtime
                .record_briefing_navigation_goal_receipt(&goal_id, rejected, tool_receipt,)
                .unwrap_err()
                .contains("does not match")
        );
        let goal = runtime.goal_execution().goal(&goal_id).unwrap();
        assert_eq!(goal.status, eevee_actions::GoalStatus::Executing);
        assert!(goal.execution_attempts[0].receipt.is_none());
        assert!(goal.evidence.is_empty());
        assert_eq!(
            runtime
                .briefing_runtime_state()
                .pending_presentation_count(),
            1
        );
        assert!(
            runtime
                .briefing_runtime_state()
                .navigation_receipts()
                .is_empty()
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
    fn consequential_briefing_action_fails_closed_behind_exact_approval() {
        let mut consequential = resource(
            "artifact-action",
            "com.eevee.desktop",
            "Eevee.",
            BriefingResourceKind::Report,
            BriefingLocatorKind::ApplicationView,
            "eevee://goal-artifacts/briefing-proof.txt",
            9_500,
        );
        consequential.effect = BriefingActionEffect::Consequential;
        // The exemplar has to be a confirm-set tool: `write_artifact` stood
        // here until the owner's rule took local writes off the approval list,
        // at which point a briefing proposing one simply executes instead of
        // minting a card.
        consequential.consequential_action = Some(BriefingConsequentialAction {
            tool_id: "eevee.machine.git_push".into(),
            proposed_action: "Publish the verified commits".into(),
            consequence: "Publishes local commits to the remote".into(),
            exact_scope: "origin/main from /tmp/repo".into(),
            typed_input: serde_json::json!({
                "repository":"/tmp/repo",
                "remote":"origin",
                "branch":"main"
            }),
            idempotency_key: "push-briefing-proof".into(),
        });
        let mut runtime = EeveeRuntime::start();
        let plan = runtime
            .orchestrate_briefing(briefing(vec![item("write", Some(consequential))]))
            .unwrap();
        assert!(plan.registered_requests().is_empty());
        let BriefingPlanDisposition::AwaitingApproval {
            approval_id,
            effect: BriefingActionEffect::Consequential,
            presentation: None,
        } = &plan.items[0].disposition
        else {
            panic!("consequential action must fail closed behind approval");
        };
        let approval = runtime
            .kernel
            .approval_history()
            .iter()
            .find(|approval| approval.id == *approval_id)
            .unwrap();
        assert_eq!(approval.capability, "eevee.machine.git_push");
        assert!(approval.binding.is_some());
        assert!(matches!(
            runtime
                .resolve_briefing_navigation_approval(approval_id, true)
                .unwrap(),
            BriefingNavigationDispatch::ConsequentialApprovalGranted { .. }
        ));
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
    fn invalid_or_unavailable_consequential_actions_never_solicit_approval() {
        let cases = [
            (
                "eevee.unknown.mutate",
                serde_json::json!({"target":"unknown"}),
                "not registered",
            ),
            (
                // A tool that is genuinely unavailable — it is registered and
                // has no executor. This was `eevee.rankforge.publish` until the
                // content crew was reconnected and that tool gained one; the
                // fixture has to be something still in the state the assertion
                // is about, or the test passes for the wrong reason.
                "eevee.desktop.navigate",
                serde_json::json!({"target":"unknown"}),
                "unavailable",
            ),
            (
                "eevee.machine.git_push",
                serde_json::json!({"repository":"/tmp/repo","remote":"origin"}),
                "input.branch is required",
            ),
            (
                "eevee.runtime.inspect",
                serde_json::json!({}),
                "not registered to require approval",
            ),
            (
                // Approval-free by the owner's rule now, so a briefing cannot
                // dress a local write up as something needing his word.
                "eevee.goal.write_artifact",
                serde_json::json!({
                    "relative_path":"briefing-proof.txt",
                    "content":"verified briefing proof"
                }),
                "not registered to require approval",
            ),
        ];
        for (index, (tool_id, typed_input, expected_reason)) in cases.into_iter().enumerate() {
            let mut proposed = resource(
                &format!("blocked-action-{index}"),
                "com.eevee.desktop",
                "Eevee.",
                BriefingResourceKind::Other,
                BriefingLocatorKind::ApplicationView,
                &format!("eevee://blocked-action/{index}"),
                9_500,
            );
            proposed.effect = BriefingActionEffect::Consequential;
            proposed.consequential_action = Some(BriefingConsequentialAction {
                tool_id: tool_id.into(),
                proposed_action: "Attempt one exact consequential action".into(),
                consequence: "Would change owner state".into(),
                exact_scope: format!("blocked-action-{index}"),
                typed_input,
                idempotency_key: format!("blocked-action-{index}"),
            });
            let mut runtime = EeveeRuntime::start();
            let plan = runtime
                .orchestrate_briefing(briefing(vec![item(
                    &format!("blocked-{index}"),
                    Some(proposed),
                )]))
                .unwrap();
            assert!(plan.registered_requests().is_empty());
            assert!(runtime.kernel.approval_history().is_empty());
            assert!(matches!(
                &plan.items[0].disposition,
                BriefingPlanDisposition::Blocked { reason }
                    if reason.contains(expected_reason)
            ));
        }
    }

    #[test]
    fn a_long_briefing_still_produces_an_id_that_validates() {
        // The real shape from `present_recommendation_evidence`: a project
        // health recommendation id is `project-health-{stage}-{16 hex}`, and
        // the caller wraps it twice. Seven of the eight stages produced a
        // composite between 175 and 189 bytes against a 160-byte cap — so
        // Finder opened the artifact in front of him and Eevee then reported
        // that it had not.
        let recommendation = "project-health-code_signature-0123456789abcdef";
        let briefing_id = format!("recommendation-evidence-{recommendation}-1785650000000");
        let item_id = format!("recommendation-{recommendation}");
        let id = bounded_opened_evidence_id(
            &briefing_id,
            &item_id,
            "eevee_project_health_report",
            1_785_650_000_000,
        );

        assert!(
            id.len() <= MAX_OPENED_EVIDENCE_ID_BYTES,
            "{} bytes",
            id.len()
        );
        // Still derived from all four facts, so two opens of different
        // resources in the same millisecond cannot collide.
        let other = bounded_opened_evidence_id(
            &briefing_id,
            &item_id,
            "eevee_project_health_summary",
            1_785_650_000_000,
        );
        assert_ne!(id, other);
        // And still readable at a glance.
        assert!(id.starts_with("recommendation-evidence-project-health"));
    }

    #[test]
    fn a_short_briefing_keeps_its_readable_composite() {
        let id = bounded_opened_evidence_id("brief-1", "item-1", "resource-1", 1_785_650_000_000);
        assert_eq!(id, "brief-1:item-1:resource-1:1785650000000");
    }
}
