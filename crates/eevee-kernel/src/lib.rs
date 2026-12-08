use eevee_events::{
    AuditEvent, CorrelationId, DomainEvent, EventEnvelope, EventPayload, ProjectionEvent,
};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub enum KernelStatus {
    Starting,
    Ready,
    Degraded(String),
    Stopping,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CapabilityRequest {
    pub actor: String,
    pub capability: String,
    pub scope: String,
    pub reason: String,
    pub binding: Option<ApprovalBinding>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalAuthorization {
    SingleUse,
    Standing { scope_digest: String },
}

/// How one block of approval detail should be shown.
///
/// The interface renders all three monospaced and unwrapped; the kind is what
/// lets it colour a diff's `-`/`+` lines and mark a command as a command. It is
/// presentation only — nothing downstream branches on it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDetailKind {
    /// `-`/`+` lines, shown as a patch.
    Diff,
    /// A command line, shown verbatim.
    Command,
    /// Anything else that must survive line breaks.
    Plain,
}

/// The most detail blocks one approval may carry.
pub const MAX_APPROVAL_DETAIL_SECTIONS: usize = 6;
/// The most characters one detail block may carry. Generous enough for a real
/// patch, bounded so an approval cannot become a wall the owner scrolls past
/// without reading — which is the same failure as showing nothing.
pub const MAX_APPROVAL_DETAIL_CHARS: usize = 8_000;

/// What the owner is shown before a gated action runs, derived from the
/// action's own typed arguments.
///
/// Derived entirely from those arguments — no filesystem, no clock, no
/// caller-supplied prose. That is what makes it checkable: the same arguments
/// always render the same approval, and the arguments are exactly what the
/// typed action digest binds. A caller cannot describe the action as one thing
/// and have the executor do another, because the caller does not write the
/// description.
///
/// It lives here rather than beside any one renderer because more than one tier
/// needs it: a shell command and a calendar entry are approved for different
/// reasons and rendered by different code, and both owe the owner the same
/// thing — the literal action, in the same shape.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DerivedApproval {
    pub proposed_action: String,
    pub consequence: String,
    /// The single most identifying line, repeated here because it is the field
    /// every approval surface already renders. An interface that showed nothing
    /// but this would still name the command, the file or the event.
    pub exact_scope: String,
    pub detail: Vec<ApprovalDetailSection>,
}

/// One labelled block of what the owner is actually approving.
///
/// `proposed_action`, `consequence` and `exact_scope` are single sentences, and
/// a single sentence cannot show a diff or a shell command without lying by
/// omission. This is where the literal thing goes.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ApprovalDetailSection {
    pub heading: String,
    pub kind: ApprovalDetailKind,
    pub body: String,
}

impl ApprovalDetailSection {
    pub fn validate(&self) -> Result<(), String> {
        if self.heading.trim().is_empty() {
            return Err("Approval detail heading cannot be empty".into());
        }
        // The body may be indentation-only in a diff context, so this checks
        // for emptiness rather than for blankness.
        if self.body.is_empty() {
            return Err("Approval detail body cannot be empty".into());
        }
        if self.body.chars().count() > MAX_APPROVAL_DETAIL_CHARS {
            return Err(format!(
                "Approval detail '{}' exceeds {MAX_APPROVAL_DETAIL_CHARS} characters",
                self.heading
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ApprovalBinding {
    pub goal_id: String,
    pub step_id: String,
    pub tool_invocation_id: String,
    pub proposed_action: String,
    pub consequence: String,
    pub exact_scope: String,
    pub action_digest: String,
    pub idempotency_key: String,
    pub requested_at_unix_ms: u64,
    pub expires_at_unix_ms: u64,
    pub authorization: ApprovalAuthorization,
    /// The literal thing being approved: the command and its directory, the
    /// patch, the process's identity. Empty for approvals whose one-line scope
    /// already says everything — `#[serde(default)]` so state persisted before
    /// this field existed still loads.
    #[serde(default)]
    pub detail: Vec<ApprovalDetailSection>,
}

impl ApprovalBinding {
    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("goal id", self.goal_id.as_str()),
            ("step id", self.step_id.as_str()),
            ("tool invocation id", self.tool_invocation_id.as_str()),
            ("proposed action", self.proposed_action.as_str()),
            ("consequence", self.consequence.as_str()),
            ("exact scope", self.exact_scope.as_str()),
            ("action digest", self.action_digest.as_str()),
            ("idempotency key", self.idempotency_key.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(format!("Approval {label} cannot be empty"));
            }
        }
        if self.detail.len() > MAX_APPROVAL_DETAIL_SECTIONS {
            return Err(format!(
                "An approval may carry at most {MAX_APPROVAL_DETAIL_SECTIONS} detail sections"
            ));
        }
        for section in &self.detail {
            section.validate()?;
        }
        if self.expires_at_unix_ms <= self.requested_at_unix_ms {
            return Err("Approval expiration must be after its request time".into());
        }
        // NOTE: `Standing` is never minted in production — every binding this
        // app creates is `SingleUse`, and the only constructions of `Standing`
        // are in this module's tests and the scheduler's validation arm. So the
        // branch below, and the scheduler branch it pairs with, are a contract
        // waiting for a producer rather than live behaviour.
        if let ApprovalAuthorization::Standing { scope_digest } = &self.authorization
            && scope_digest.trim().is_empty()
        {
            return Err("Standing approval scope digest cannot be empty".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ApprovalAuditEntry {
    pub occurred_at_unix_ms: u64,
    pub event: String,
    pub actor: String,
    pub detail: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ApprovalExecutionResult {
    pub occurred_at_unix_ms: u64,
    pub action_digest: String,
    pub idempotency_key: String,
    pub status: String,
    pub evidence_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Denied,
    Expired,
    Revoked,
    Consumed,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct PendingApproval {
    pub id: String,
    pub actor: String,
    pub capability: String,
    pub scope: String,
    pub reason: String,
    pub status: ApprovalStatus,
    #[serde(default)]
    pub binding: Option<ApprovalBinding>,
    #[serde(default)]
    pub approving_party: Option<String>,
    #[serde(default)]
    pub resolved_at_unix_ms: Option<u64>,
    #[serde(default)]
    pub revoked_at_unix_ms: Option<u64>,
    #[serde(default)]
    pub execution_results: Vec<ApprovalExecutionResult>,
    #[serde(default)]
    pub audit_trail: Vec<ApprovalAuditEntry>,
}

#[derive(Debug)]
pub struct Kernel {
    status: KernelStatus,
    next_approval_id: u64,
    approvals: Vec<PendingApproval>,
}

impl Default for Kernel {
    fn default() -> Self {
        Self {
            status: KernelStatus::Starting,
            next_approval_id: 1,
            approvals: Vec::new(),
        }
    }
}

impl Kernel {
    pub fn start(&mut self, correlation_id: CorrelationId) -> Vec<EventEnvelope> {
        self.status = KernelStatus::Ready;
        vec![
            EventEnvelope::new(
                EventPayload::Domain(DomainEvent::KernelStarted),
                "kernel",
                "eevee-kernel",
                correlation_id.clone(),
            ),
            EventEnvelope::new(
                EventPayload::Projection(ProjectionEvent::KernelHealthChanged {
                    status: self.status_label().to_string(),
                }),
                "kernel",
                "eevee-kernel",
                correlation_id,
            ),
        ]
    }

    pub fn status(&self) -> &KernelStatus {
        &self.status
    }

    pub fn status_label(&self) -> &'static str {
        match self.status {
            KernelStatus::Starting => "starting",
            KernelStatus::Ready => "ready",
            KernelStatus::Degraded(_) => "degraded",
            KernelStatus::Stopping => "stopping",
        }
    }

    /// Approvals that are genuinely still waiting on him.
    ///
    /// # This used to be `approval_history` under a second name
    ///
    /// Both returned `&self.approvals` — every approval ever raised, in every
    /// status. Two of the three callers filtered by
    /// `status == ApprovalStatus::Pending` themselves and were fine; the third,
    /// the session report's count, did not, so "approvals awaiting you" was the
    /// running total of everything he had ever been asked and answered, and it
    /// only ever went up.
    ///
    /// Filtering here rather than at the call site because the NAME is the
    /// contract: a function called `pending_approvals` that returns resolved
    /// ones is a trap the next caller falls into exactly the way that one did.
    pub fn pending_approvals(&self) -> Vec<&PendingApproval> {
        self.approvals
            .iter()
            .filter(|approval| approval.status == ApprovalStatus::Pending)
            .collect()
    }

    /// Every approval ever raised, whatever became of it.
    pub fn approval_history(&self) -> &[PendingApproval] {
        &self.approvals
    }

    pub fn restore_approval_history(&mut self, approvals: Vec<PendingApproval>) {
        self.next_approval_id = next_number_after_prefix(&approvals, "approval-");
        self.approvals = approvals;
    }

    /// Age out any pending approval whose window has closed.
    ///
    /// # Why this needs its own sweep
    ///
    /// Expiry happened in exactly two places: restart recovery, and the moment
    /// something tried to AUTHORIZE the approval. Neither runs while the app
    /// sits idle — so a proposal he simply ignored stayed `Pending` for the life
    /// of the process, holding the approval surface against the next one.
    ///
    /// That matters more now that Eevee proposes machine changes
    /// conversationally: one offer he did not answer would block every offer
    /// after it, and the reason would be invisible.
    ///
    /// Returns the ids that expired, so the caller can say so rather than
    /// having them vanish.
    pub fn expire_stale_approvals(&mut self, now: u64) -> Vec<String> {
        let mut expired = Vec::new();
        for approval in &mut self.approvals {
            if approval.status != ApprovalStatus::Pending {
                continue;
            }
            let Some(binding) = approval.binding.as_ref() else {
                continue;
            };
            if binding.expires_at_unix_ms > now {
                continue;
            }
            approval.status = ApprovalStatus::Expired;
            approval.resolved_at_unix_ms = Some(now);
            approval.audit_trail.push(ApprovalAuditEntry {
                occurred_at_unix_ms: now,
                event: "expired".into(),
                actor: "eevee-kernel".into(),
                detail: "The approval window closed before he answered".into(),
            });
            expired.push(approval.id.clone());
        }
        expired
    }

    pub fn invalidate_bound_approvals_after_restart(&mut self, now: u64) -> Vec<String> {
        let mut invalidated = Vec::new();
        for approval in &mut self.approvals {
            let Some(binding) = approval.binding.as_ref() else {
                continue;
            };
            if !matches!(
                approval.status,
                ApprovalStatus::Pending | ApprovalStatus::Approved
            ) {
                continue;
            }
            if binding.expires_at_unix_ms <= now {
                approval.status = ApprovalStatus::Expired;
                approval.resolved_at_unix_ms = Some(now);
                approval.audit_trail.push(ApprovalAuditEntry {
                    occurred_at_unix_ms: now,
                    event: "restart_expired".into(),
                    actor: "eevee-kernel".into(),
                    detail: "Authorization expired before restart recovery".into(),
                });
                invalidated.push(approval.id.clone());
            } else if binding.authorization == ApprovalAuthorization::SingleUse {
                approval.status = ApprovalStatus::Revoked;
                approval.revoked_at_unix_ms = Some(now);
                approval.audit_trail.push(ApprovalAuditEntry {
                    occurred_at_unix_ms: now,
                    event: "restart_invalidated".into(),
                    actor: "eevee-kernel".into(),
                    detail: "Bound authorization requires a new owner decision after restart"
                        .into(),
                });
                invalidated.push(approval.id.clone());
            }
        }
        invalidated
    }

    pub fn request_capability(
        &mut self,
        request: CapabilityRequest,
        correlation_id: CorrelationId,
    ) -> (PendingApproval, Vec<EventEnvelope>) {
        let requested_at = request
            .binding
            .as_ref()
            .map_or_else(now_unix_ms, |binding| binding.requested_at_unix_ms);
        let approval = PendingApproval {
            id: format!("approval-{}", self.next_approval_id),
            actor: request.actor,
            capability: request.capability,
            scope: request.scope,
            reason: request.reason,
            status: ApprovalStatus::Pending,
            binding: request.binding,
            approving_party: None,
            resolved_at_unix_ms: None,
            revoked_at_unix_ms: None,
            execution_results: Vec::new(),
            audit_trail: vec![ApprovalAuditEntry {
                occurred_at_unix_ms: requested_at,
                event: "requested".into(),
                actor: "eevee-kernel".into(),
                detail: "Capability approval requested".into(),
            }],
        };
        self.next_approval_id += 1;
        self.approvals.push(approval.clone());

        let summary = format!(
            "{} requests {} for {}",
            approval.actor, approval.capability, approval.scope
        );

        (
            approval.clone(),
            vec![
                EventEnvelope::new(
                    EventPayload::Domain(DomainEvent::ApprovalRequested {
                        approval_id: approval.id.clone(),
                        summary,
                    }),
                    approval.actor.clone(),
                    "eevee-kernel",
                    correlation_id.clone(),
                ),
                EventEnvelope::new(
                    EventPayload::Audit(AuditEvent::CapabilityRequested {
                        approval_id: approval.id.clone(),
                        capability: approval.capability.clone(),
                        scope: approval.scope.clone(),
                    }),
                    approval.actor.clone(),
                    "eevee-kernel",
                    correlation_id.clone(),
                ),
                EventEnvelope::new(
                    EventPayload::Projection(ProjectionEvent::PendingApprovalsChanged),
                    "kernel",
                    "eevee-kernel",
                    correlation_id,
                ),
            ],
        )
    }

    pub fn request_bound_capability(
        &mut self,
        request: CapabilityRequest,
        correlation_id: CorrelationId,
    ) -> Result<(PendingApproval, Vec<EventEnvelope>), String> {
        request
            .binding
            .as_ref()
            .ok_or_else(|| "Bound approval request is missing an exact action binding".to_string())?
            .validate()?;
        Ok(self.request_capability(request, correlation_id))
    }

    pub fn resolve_approval(
        &mut self,
        approval_id: &str,
        approved: bool,
        correlation_id: CorrelationId,
    ) -> Result<Vec<EventEnvelope>, String> {
        self.resolve_approval_as(
            approval_id,
            approved,
            "owner",
            now_unix_ms(),
            correlation_id,
        )
    }

    pub fn resolve_approval_as(
        &mut self,
        approval_id: &str,
        approved: bool,
        approving_party: &str,
        now: u64,
        correlation_id: CorrelationId,
    ) -> Result<Vec<EventEnvelope>, String> {
        if approving_party.trim().is_empty() {
            return Err("Approving party identity cannot be empty".into());
        }
        let approval = self
            .approvals
            .iter_mut()
            .find(|approval| approval.id == approval_id)
            .ok_or_else(|| format!("Approval {} was not found", approval_id))?;

        if approval.status != ApprovalStatus::Pending {
            return Err(format!("Approval {} is already resolved", approval_id));
        }
        if approval
            .binding
            .as_ref()
            .is_some_and(|binding| binding.expires_at_unix_ms <= now)
        {
            approval.status = ApprovalStatus::Expired;
            approval.resolved_at_unix_ms = Some(now);
            approval.audit_trail.push(ApprovalAuditEntry {
                occurred_at_unix_ms: now,
                event: "expired".into(),
                actor: "eevee-kernel".into(),
                detail: "Approval expired before an owner decision".into(),
            });
            return Err(format!("Approval {} has expired", approval_id));
        }

        approval.status = if approved {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Denied
        };
        approval.approving_party = Some(approving_party.trim().to_string());
        approval.resolved_at_unix_ms = Some(now);
        approval.audit_trail.push(ApprovalAuditEntry {
            occurred_at_unix_ms: now,
            event: if approved { "approved" } else { "denied" }.into(),
            actor: approving_party.trim().to_string(),
            detail: if approved {
                "Exact bound action approved"
            } else {
                "Exact bound action denied"
            }
            .into(),
        });

        let decision = if approved { "approved" } else { "denied" };
        let audit_payload = if approved {
            EventPayload::Audit(AuditEvent::CapabilityApproved {
                approval_id: approval.id.clone(),
            })
        } else {
            EventPayload::Audit(AuditEvent::CapabilityDenied {
                approval_id: approval.id.clone(),
            })
        };

        Ok(vec![
            EventEnvelope::new(
                EventPayload::Domain(DomainEvent::ApprovalResolved {
                    approval_id: approval.id.clone(),
                    decision: decision.to_string(),
                }),
                "kernel",
                "eevee-kernel",
                correlation_id.clone(),
            ),
            EventEnvelope::new(
                audit_payload,
                "kernel",
                "eevee-kernel",
                correlation_id.clone(),
            ),
            EventEnvelope::new(
                EventPayload::Projection(ProjectionEvent::PendingApprovalsChanged),
                "kernel",
                "eevee-kernel",
                correlation_id,
            ),
        ])
    }

    pub fn authorize_bound_action(
        &self,
        approval_id: &str,
        action_digest: &str,
        idempotency_key: &str,
        now: u64,
    ) -> Result<(), String> {
        let approval = self
            .approvals
            .iter()
            .find(|approval| approval.id == approval_id)
            .ok_or_else(|| format!("Approval {} was not found", approval_id))?;
        if approval.status != ApprovalStatus::Approved {
            return Err(format!("Approval {} is not active", approval_id));
        }
        let binding = approval
            .binding
            .as_ref()
            .ok_or_else(|| "Legacy approval cannot authorize a bound action".to_string())?;
        if binding.expires_at_unix_ms <= now {
            return Err(format!("Approval {} has expired", approval_id));
        }
        if binding.action_digest != action_digest || binding.idempotency_key != idempotency_key {
            return Err("Approval is bound to a different typed action".into());
        }
        Ok(())
    }

    pub fn record_bound_execution(
        &mut self,
        approval_id: &str,
        action_digest: &str,
        idempotency_key: &str,
        status: impl Into<String>,
        evidence_id: Option<String>,
        now: u64,
    ) -> Result<(), String> {
        self.authorize_bound_action(approval_id, action_digest, idempotency_key, now)?;
        let approval = self
            .approvals
            .iter_mut()
            .find(|approval| approval.id == approval_id)
            .ok_or_else(|| format!("Approval {} was not found", approval_id))?;
        let status = status.into();
        approval.execution_results.push(ApprovalExecutionResult {
            occurred_at_unix_ms: now,
            action_digest: action_digest.into(),
            idempotency_key: idempotency_key.into(),
            status: status.clone(),
            evidence_id,
        });
        approval.audit_trail.push(ApprovalAuditEntry {
            occurred_at_unix_ms: now,
            event: "executed".into(),
            actor: "eevee-runtime".into(),
            detail: status,
        });
        if approval
            .binding
            .as_ref()
            .is_some_and(|binding| binding.authorization == ApprovalAuthorization::SingleUse)
        {
            approval.status = ApprovalStatus::Consumed;
        }
        Ok(())
    }

    /// Take back an authorization he already gave.
    ///
    /// # NOTHING CALLS THIS
    ///
    /// Complete, correct, and unreachable: `rg` finds callers only in this
    /// module's own tests. `expire_stale_approvals` covers an approval he never
    /// ANSWERED — it moves Pending to Expired on its own clock — and nothing
    /// covers one he answered and then changed his mind about. `Approved` and
    /// `Consumed` are terminal in practice, so today "yes" is final until the
    /// app is quit.
    ///
    /// This is a missing surface rather than a broken one: the kernel half is
    /// here and correct, and what does not exist is a way for him to ask. The
    /// approval card is where it would go, which is a design decision and his
    /// to make.
    ///
    /// Written down because the shape of the gap matters: the reason there is
    /// no revoke button is not that revocation is hard. It is done.
    pub fn revoke_approval(
        &mut self,
        approval_id: &str,
        actor: &str,
        now: u64,
    ) -> Result<(), String> {
        let approval = self
            .approvals
            .iter_mut()
            .find(|approval| approval.id == approval_id)
            .ok_or_else(|| format!("Approval {} was not found", approval_id))?;
        if !matches!(
            approval.status,
            ApprovalStatus::Pending | ApprovalStatus::Approved
        ) {
            return Err(format!("Approval {} is not revocable", approval_id));
        }
        approval.status = ApprovalStatus::Revoked;
        approval.revoked_at_unix_ms = Some(now);
        approval.audit_trail.push(ApprovalAuditEntry {
            occurred_at_unix_ms: now,
            event: "revoked".into(),
            actor: actor.trim().into(),
            detail: "Authorization revoked".into(),
        });
        Ok(())
    }

    pub fn authorize_runtime_test_event(
        &self,
        task_id: impl Into<String>,
        actor: impl Into<String>,
        correlation_id: CorrelationId,
    ) -> Vec<EventEnvelope> {
        let task_id = task_id.into();
        let actor = actor.into();
        let summary = format!("Kernel accepted test runtime event for {}", task_id);

        vec![
            EventEnvelope::new(
                EventPayload::Domain(DomainEvent::RuntimeTestEventAccepted {
                    task_id: task_id.clone(),
                    summary: summary.clone(),
                }),
                actor.clone(),
                "eevee-kernel",
                correlation_id.clone(),
            ),
            EventEnvelope::new(
                EventPayload::Audit(AuditEvent::RuntimeTestEventAuthorized {
                    task_id,
                    actor: actor.clone(),
                }),
                actor,
                "eevee-kernel",
                correlation_id.clone(),
            ),
            EventEnvelope::new(
                EventPayload::Projection(ProjectionEvent::RuntimeEventProofChanged { summary }),
                "kernel",
                "eevee-kernel",
                correlation_id,
            ),
        ]
    }

    pub fn authorize_clear_runtime_history(
        &self,
        actor: impl Into<String>,
        correlation_id: CorrelationId,
    ) -> Vec<EventEnvelope> {
        let actor = actor.into();

        vec![
            EventEnvelope::new(
                EventPayload::Domain(DomainEvent::RuntimeHistoryClearRequested),
                actor.clone(),
                "eevee-kernel",
                correlation_id.clone(),
            ),
            EventEnvelope::new(
                EventPayload::Audit(AuditEvent::RuntimeHistoryCleared {
                    actor: actor.clone(),
                }),
                actor,
                "eevee-kernel",
                correlation_id.clone(),
            ),
            EventEnvelope::new(
                EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
                "kernel",
                "eevee-kernel",
                correlation_id,
            ),
        ]
    }
}

fn next_number_after_prefix(approvals: &[PendingApproval], prefix: &str) -> u64 {
    approvals
        .iter()
        .filter_map(|approval| approval.id.strip_prefix(prefix))
        .filter_map(|suffix| suffix.parse::<u64>().ok())
        .max()
        .unwrap_or_default()
        + 1
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound_request(now: u64, digest: &str) -> CapabilityRequest {
        CapabilityRequest {
            actor: "eevee".into(),
            capability: "workspace_write".into(),
            scope: "goal-artifacts/receipt.txt".into(),
            reason: "Write an exact owner-approved goal artifact".into(),
            binding: Some(ApprovalBinding {
                goal_id: "goal-1".into(),
                step_id: "step-1".into(),
                tool_invocation_id: "invocation-1".into(),
                proposed_action: "Write goal artifact".into(),
                consequence: "Creates or replaces one scoped local artifact".into(),
                exact_scope: "goal-artifacts/receipt.txt".into(),
                action_digest: digest.into(),
                idempotency_key: "goal-1-step-1-attempt-1".into(),
                requested_at_unix_ms: now,
                expires_at_unix_ms: now + 60_000,
                authorization: ApprovalAuthorization::SingleUse,
                detail: Vec::new(),
            }),
        }
    }

    fn detailed(heading: &str, body: &str) -> ApprovalDetailSection {
        ApprovalDetailSection {
            heading: heading.into(),
            kind: ApprovalDetailKind::Command,
            body: body.into(),
        }
    }

    /// The detail is what makes an approval evaluable, so a malformed one must
    /// stop the approval from being minted rather than render as a blank box
    /// the owner approves anyway.
    #[test]
    fn approval_detail_is_bounded_and_never_blank() {
        let mut binding = bound_request(1_000, "digest-a").binding.unwrap();
        binding.detail = vec![detailed("Command", "cargo test -p eevee-runtime")];
        assert!(binding.validate().is_ok());

        binding.detail = vec![detailed("Command", "")];
        assert!(binding.validate().is_err(), "an empty body shows nothing");

        binding.detail = vec![detailed("", "cargo test")];
        assert!(binding.validate().is_err(), "an unlabelled block is noise");

        binding.detail = vec![detailed(
            "Command",
            &"x".repeat(MAX_APPROVAL_DETAIL_CHARS + 1),
        )];
        assert!(
            binding.validate().is_err(),
            "a wall of text is as unreadable as no text"
        );

        binding.detail = (0..MAX_APPROVAL_DETAIL_SECTIONS + 1)
            .map(|index| detailed(&format!("Block {index}"), "body"))
            .collect();
        assert!(binding.validate().is_err());
    }

    /// State written before the field existed must still load, or an Eevee
    /// upgrade would strand every persisted approval.
    #[test]
    fn a_binding_persisted_without_detail_still_loads() {
        let legacy = serde_json::json!({
            "goal_id": "goal-1",
            "step_id": "step-1",
            "tool_invocation_id": "invocation-1",
            "proposed_action": "Write goal artifact",
            "consequence": "Creates one scoped local artifact",
            "exact_scope": "goal-artifacts/receipt.txt",
            "action_digest": "digest-a",
            "idempotency_key": "goal-1-step-1-attempt-1",
            "requested_at_unix_ms": 1_000,
            "expires_at_unix_ms": 61_000,
            "authorization": "single_use",
        });
        let binding = serde_json::from_value::<ApprovalBinding>(legacy).unwrap();
        assert!(binding.detail.is_empty());
        assert!(binding.validate().is_ok());
    }

    #[test]
    fn bound_approval_only_authorizes_the_exact_action_once() {
        let mut kernel = Kernel::default();
        let (approval, _) = kernel
            .request_bound_capability(
                bound_request(1_000, "digest-a"),
                CorrelationId::new("corr-1"),
            )
            .unwrap();
        kernel
            .resolve_approval_as(
                &approval.id,
                true,
                "owner",
                2_000,
                CorrelationId::new("corr-2"),
            )
            .unwrap();

        assert_eq!(
            kernel.authorize_bound_action(
                &approval.id,
                "digest-b",
                "goal-1-step-1-attempt-1",
                3_000
            ),
            Err("Approval is bound to a different typed action".into())
        );
        kernel
            .record_bound_execution(
                &approval.id,
                "digest-a",
                "goal-1-step-1-attempt-1",
                "completed",
                Some("evidence-1".into()),
                3_000,
            )
            .unwrap();
        assert_eq!(
            kernel.authorize_bound_action(
                &approval.id,
                "digest-a",
                "goal-1-step-1-attempt-1",
                3_001
            ),
            Err(format!("Approval {} is not active", approval.id))
        );
    }

    #[test]
    fn expired_and_revoked_approvals_fail_closed() {
        let mut kernel = Kernel::default();
        let (expired, _) = kernel
            .request_bound_capability(
                bound_request(1_000, "digest-expired"),
                CorrelationId::new("corr-expired"),
            )
            .unwrap();
        assert_eq!(
            kernel.resolve_approval_as(
                &expired.id,
                true,
                "owner",
                61_000,
                CorrelationId::new("corr-expired-resolve")
            ),
            Err(format!("Approval {} has expired", expired.id))
        );

        let (revoked, _) = kernel
            .request_bound_capability(
                bound_request(100_000, "digest-revoked"),
                CorrelationId::new("corr-revoked"),
            )
            .unwrap();
        kernel
            .resolve_approval_as(
                &revoked.id,
                true,
                "owner",
                101_000,
                CorrelationId::new("corr-revoked-resolve"),
            )
            .unwrap();
        kernel
            .revoke_approval(&revoked.id, "owner", 102_000)
            .unwrap();
        assert_eq!(
            kernel.authorize_bound_action(
                &revoked.id,
                "digest-revoked",
                "goal-1-step-1-attempt-1",
                103_000
            ),
            Err(format!("Approval {} is not active", revoked.id))
        );
    }

    #[test]
    fn standing_approval_remains_active_until_revoked_or_expired() {
        let mut request = bound_request(1_000, "digest-standing");
        request.binding.as_mut().unwrap().authorization = ApprovalAuthorization::Standing {
            scope_digest: "workspace:goal-artifacts".into(),
        };
        let mut kernel = Kernel::default();
        let (approval, _) = kernel
            .request_bound_capability(request, CorrelationId::new("corr-standing"))
            .unwrap();
        kernel
            .resolve_approval_as(
                &approval.id,
                true,
                "owner",
                2_000,
                CorrelationId::new("corr-standing-resolve"),
            )
            .unwrap();
        kernel
            .record_bound_execution(
                &approval.id,
                "digest-standing",
                "goal-1-step-1-attempt-1",
                "completed",
                None,
                3_000,
            )
            .unwrap();
        assert!(
            kernel
                .authorize_bound_action(
                    &approval.id,
                    "digest-standing",
                    "goal-1-step-1-attempt-1",
                    4_000
                )
                .is_ok()
        );
    }

    #[test]
    fn restart_invalidates_active_bound_approval_but_keeps_audit_history() {
        let mut kernel = Kernel::default();
        let (approval, _) = kernel
            .request_bound_capability(
                bound_request(1_000, "digest-restart"),
                CorrelationId::new("corr-restart"),
            )
            .unwrap();
        let invalidated = kernel.invalidate_bound_approvals_after_restart(2_000);
        assert_eq!(invalidated, vec![approval.id.clone()]);
        let stored = kernel
            .approval_history()
            .iter()
            .find(|item| item.id == approval.id)
            .unwrap();
        assert_eq!(stored.status, ApprovalStatus::Revoked);
        assert_eq!(
            stored.audit_trail.last().unwrap().event,
            "restart_invalidated"
        );
    }

    #[test]
    fn an_approval_he_never_answered_stops_holding_the_surface() {
        // Expiry ran in exactly two places — restart recovery, and the moment
        // something tried to AUTHORIZE — and neither happens while the app sits
        // idle. So a proposal he ignored stayed `Pending` for the life of the
        // process, holding the approval surface against every one after it.
        //
        // It matters more now that Eevee proposes machine changes
        // conversationally: one unanswered offer would silently block the rest.
        let mut kernel = Kernel::default();
        let (approval, _) = kernel
            .request_bound_capability(
                bound_request(1_000, "digest-a"),
                CorrelationId::new("corr-1"),
            )
            .expect("raised");
        let id = approval.id.clone();

        // Still inside its window (it expires at 61_000): untouched.
        assert!(kernel.expire_stale_approvals(1_000).is_empty());
        assert_eq!(
            kernel
                .approval_history()
                .iter()
                .find(|approval| approval.id == id)
                .map(|approval| approval.status.clone()),
            Some(ApprovalStatus::Pending)
        );

        // Past it: retired, once, and named so the caller can say so.
        let expired = kernel.expire_stale_approvals(u64::MAX);
        assert_eq!(expired, vec![id.clone()]);
        assert_eq!(
            kernel
                .approval_history()
                .iter()
                .find(|approval| approval.id == id)
                .map(|approval| approval.status.clone()),
            Some(ApprovalStatus::Expired)
        );
        // And not again — a sweep every minute must not keep re-reporting it.
        assert!(kernel.expire_stale_approvals(u64::MAX).is_empty());
    }

    #[test]
    fn pending_means_pending_and_not_everything_ever_asked() {
        // `pending_approvals` and `approval_history` both returned the same
        // slice. Two callers filtered for themselves and were fine; the session
        // report's count did not, so "approvals awaiting you" was the running
        // total of everything he had ever been asked and answered, and it only
        // ever went up.
        // A live window, because `resolve_approval` uses the wall clock.
        let now = now_unix_ms();
        let mut kernel = Kernel::default();
        let (first, _) =
            kernel.request_capability(bound_request(now, "a"), CorrelationId::new("c-1"));
        let (_second, _) =
            kernel.request_capability(bound_request(now, "b"), CorrelationId::new("c-2"));

        assert_eq!(kernel.pending_approvals().len(), 2);
        assert_eq!(kernel.approval_history().len(), 2);

        kernel
            .resolve_approval(&first.id, true, CorrelationId::new("c-3"))
            .expect("an approval he gave");

        assert_eq!(
            kernel.pending_approvals().len(),
            1,
            "an answered approval is not still waiting on him"
        );
        assert_eq!(
            kernel.approval_history().len(),
            2,
            "and the history still remembers it"
        );
    }
}
