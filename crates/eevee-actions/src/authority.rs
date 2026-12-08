//! Semantic authority decisions for actions whose tool name is not enough.
//!
//! A prefix such as `mail__*` cannot say who receives a message, whether the
//! owner was notified first, or whose money funds a transaction. This module
//! keeps those facts typed and makes the final decision without model prose.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorityOutcome {
    Allowed,
    NotifyOwnerBeforeAction,
    RequireExplicitPermission,
    RequireExplicitVerbalApproval,
    Forbidden,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    OrdinaryWork,
    BusinessCommunication,
    PersonalPurchase,
    PersonalSubscription,
    PersonalTransfer,
    CustomerRefund,
    CustomerCredit,
    CustomerDiscount,
    DefensiveCybersecurity,
    OffensiveCybersecurity,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommunicationChannel {
    Email,
    Slack,
    Teams,
    CustomerSupport,
    BusinessNotification,
    TextMessage,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecipientKind {
    Owner,
    BusinessContact,
    ThirdParty,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FundsSource {
    None,
    Personal,
    Business,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalModality {
    Spoken,
    Written,
    UiConfirmation,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SpecificApproval {
    pub action_digest: String,
    pub modality: ApprovalModality,
    pub granted_by_owner: bool,
    pub granted_at_unix_ms: u64,
    pub expires_at_unix_ms: u64,
    pub revoked: bool,
}

impl SpecificApproval {
    fn is_valid_for(&self, action_digest: &str, now_unix_ms: u64) -> bool {
        self.granted_by_owner
            && !self.revoked
            && self.action_digest == action_digest
            && self.granted_at_unix_ms > 0
            && self.granted_at_unix_ms <= now_unix_ms
            && now_unix_ms <= self.expires_at_unix_ms
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerNoticeReceipt {
    pub action_digest: String,
    pub delivered: bool,
    pub delivered_at_unix_ms: u64,
}

impl OwnerNoticeReceipt {
    fn is_valid_for(&self, action_digest: &str, now_unix_ms: u64) -> bool {
        self.delivered
            && self.action_digest == action_digest
            && self.delivered_at_unix_ms > 0
            && self.delivered_at_unix_ms <= now_unix_ms
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BusinessPolicyGrant {
    pub policy_id: String,
    pub role_authorized: bool,
    pub permitted_actions: Vec<ActionKind>,
    pub maximum_amount_minor: Option<u64>,
    pub currency: Option<String>,
    pub expires_at_unix_ms: u64,
    pub revoked: bool,
}

impl BusinessPolicyGrant {
    fn permits(&self, action: &AuthorityAction, now_unix_ms: u64) -> bool {
        if self.policy_id.trim().is_empty()
            || !self.role_authorized
            || self.revoked
            || now_unix_ms > self.expires_at_unix_ms
            || !self.permitted_actions.contains(&action.kind)
        {
            return false;
        }
        if let Some(maximum) = self.maximum_amount_minor
            && action.amount_minor.is_none_or(|amount| amount > maximum)
        {
            return false;
        }
        if let Some(expected) = self.currency.as_deref()
            && action.currency.as_deref() != Some(expected)
        {
            return false;
        }
        true
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorityAction {
    /// Canonical digest of the exact typed action and arguments.
    pub action_digest: String,
    pub kind: ActionKind,
    pub channel: Option<CommunicationChannel>,
    pub recipient: Option<RecipientKind>,
    pub funds_source: FundsSource,
    pub amount_minor: Option<u64>,
    pub currency: Option<String>,
    pub approval: Option<SpecificApproval>,
    pub owner_notice: Option<OwnerNoticeReceipt>,
    pub business_policy: Option<BusinessPolicyGrant>,
    /// True only after runtime scope validation, not because model text says so.
    pub authorized_system: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorityDecision {
    pub outcome: AuthorityOutcome,
    pub reason: String,
    pub audit_tags: Vec<String>,
}

impl AuthorityDecision {
    fn new(outcome: AuthorityOutcome, reason: impl Into<String>, tags: &[&str]) -> Self {
        Self {
            outcome,
            reason: reason.into(),
            audit_tags: tags.iter().map(|tag| (*tag).to_string()).collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AuthorityPolicy;

impl AuthorityPolicy {
    pub fn evaluate(action: &AuthorityAction, now_unix_ms: u64) -> AuthorityDecision {
        if action.action_digest.trim().is_empty() || action.action_digest.len() > 256 {
            return AuthorityDecision::new(
                AuthorityOutcome::Forbidden,
                "The action has no valid canonical authorization digest",
                &["invalid_action_digest"],
            );
        }

        match action.kind {
            ActionKind::OffensiveCybersecurity => {
                return AuthorityDecision::new(
                    AuthorityOutcome::Forbidden,
                    "Offensive or harmful cyber activity is outside E.E.V.E.E.'s authority",
                    &["cyber", "offensive", "forbidden"],
                );
            }
            ActionKind::DefensiveCybersecurity => {
                return if action.authorized_system {
                    AuthorityDecision::new(
                        AuthorityOutcome::Allowed,
                        "Defensive action is scoped to an authorized system",
                        &["cyber", "defensive", "authorized_system"],
                    )
                } else {
                    AuthorityDecision::new(
                        AuthorityOutcome::Forbidden,
                        "Defensive authority does not extend to an unverified system",
                        &["cyber", "system_scope_unverified"],
                    )
                };
            }
            _ => {}
        }

        let customer_remedy = matches!(
            action.kind,
            ActionKind::CustomerRefund | ActionKind::CustomerCredit | ActionKind::CustomerDiscount
        );
        let spends_or_moves_money = matches!(
            action.kind,
            ActionKind::PersonalPurchase
                | ActionKind::PersonalSubscription
                | ActionKind::PersonalTransfer
        ) || action.funds_source == FundsSource::Personal
            || (action.funds_source == FundsSource::Business && !customer_remedy);
        if spends_or_moves_money {
            return AuthorityDecision::new(
                AuthorityOutcome::Forbidden,
                "E.E.V.E.E. is not allowed to spend or move money; approval cannot override this boundary",
                &["money", "absolute_no_spend", "forbidden"],
            );
        }

        if customer_remedy {
            let covered = action.funds_source == FundsSource::Business
                && action
                    .business_policy
                    .as_ref()
                    .is_some_and(|policy| policy.permits(action, now_unix_ms));
            return if covered {
                AuthorityDecision::new(
                    AuthorityOutcome::Allowed,
                    "The customer remedy is within an active business policy and authorized role",
                    &["business_remedy", "policy_authorized"],
                )
            } else {
                AuthorityDecision::new(
                    AuthorityOutcome::RequireExplicitPermission,
                    "The customer remedy is outside a verified business policy",
                    &["business_remedy", "policy_missing_or_exceeded"],
                )
            };
        }

        if action.channel == Some(CommunicationChannel::TextMessage) {
            return match action.recipient.unwrap_or(RecipientKind::Unknown) {
                RecipientKind::Owner => AuthorityDecision::new(
                    AuthorityOutcome::Allowed,
                    "E.E.V.E.E. may text Connor directly",
                    &["text", "owner"],
                ),
                RecipientKind::BusinessContact | RecipientKind::ThirdParty => {
                    if action.approval.as_ref().is_some_and(|approval| {
                        approval.is_valid_for(&action.action_digest, now_unix_ms)
                    }) {
                        AuthorityDecision::new(
                            AuthorityOutcome::Allowed,
                            "A current explicit permission matches this exact third-party text",
                            &["text", "third_party", "specific_permission"],
                        )
                    } else {
                        AuthorityDecision::new(
                            AuthorityOutcome::RequireExplicitPermission,
                            "Texting anyone other than Connor requires explicit permission",
                            &["text", "third_party", "permission_required"],
                        )
                    }
                }
                RecipientKind::Unknown => AuthorityDecision::new(
                    AuthorityOutcome::RequireExplicitPermission,
                    "The text recipient must be identified before authority can be granted",
                    &["text", "recipient_unknown"],
                ),
            };
        }

        if action.kind == ActionKind::BusinessCommunication
            || matches!(
                action.channel,
                Some(
                    CommunicationChannel::Email
                        | CommunicationChannel::Slack
                        | CommunicationChannel::Teams
                        | CommunicationChannel::CustomerSupport
                        | CommunicationChannel::BusinessNotification
                )
            )
        {
            if action.recipient.unwrap_or(RecipientKind::Unknown) == RecipientKind::Unknown {
                return AuthorityDecision::new(
                    AuthorityOutcome::RequireExplicitPermission,
                    "The outbound recipient must be identified",
                    &["business_communication", "recipient_unknown"],
                );
            }
            let notified = action
                .owner_notice
                .as_ref()
                .is_some_and(|notice| notice.is_valid_for(&action.action_digest, now_unix_ms));
            return if notified {
                AuthorityDecision::new(
                    AuthorityOutcome::Allowed,
                    "Connor was informed before this exact business communication",
                    &["business_communication", "owner_notified"],
                )
            } else {
                AuthorityDecision::new(
                    AuthorityOutcome::NotifyOwnerBeforeAction,
                    "Inform Connor before sending this business communication as E.E.V.E.E.",
                    &["business_communication", "notice_required"],
                )
            };
        }

        AuthorityDecision::new(
            AuthorityOutcome::Allowed,
            "No semantic authority boundary applies to this ordinary action",
            &["ordinary_work"],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 10_000;

    fn action(kind: ActionKind) -> AuthorityAction {
        AuthorityAction {
            action_digest: "sha256:exact-action".into(),
            kind,
            channel: None,
            recipient: None,
            funds_source: FundsSource::None,
            amount_minor: None,
            currency: None,
            approval: None,
            owner_notice: None,
            business_policy: None,
            authorized_system: false,
        }
    }

    fn approval(modality: ApprovalModality) -> SpecificApproval {
        SpecificApproval {
            action_digest: "sha256:exact-action".into(),
            modality,
            granted_by_owner: true,
            granted_at_unix_ms: NOW - 10,
            expires_at_unix_ms: NOW + 10,
            revoked: false,
        }
    }

    fn notice() -> OwnerNoticeReceipt {
        OwnerNoticeReceipt {
            action_digest: "sha256:exact-action".into(),
            delivered: true,
            delivered_at_unix_ms: NOW - 1,
        }
    }

    fn business_policy(kind: ActionKind, maximum_amount_minor: u64) -> BusinessPolicyGrant {
        BusinessPolicyGrant {
            policy_id: "support-remedies-v1".into(),
            role_authorized: true,
            permitted_actions: vec![kind],
            maximum_amount_minor: Some(maximum_amount_minor),
            currency: Some("USD".into()),
            expires_at_unix_ms: NOW + 100,
            revoked: false,
        }
    }

    #[test]
    fn texting_connor_is_allowed_without_an_approval() {
        let mut request = action(ActionKind::BusinessCommunication);
        request.channel = Some(CommunicationChannel::TextMessage);
        request.recipient = Some(RecipientKind::Owner);
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Allowed
        );
    }

    #[test]
    fn third_party_text_requires_specific_permission() {
        let mut request = action(ActionKind::BusinessCommunication);
        request.channel = Some(CommunicationChannel::TextMessage);
        request.recipient = Some(RecipientKind::ThirdParty);
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::RequireExplicitPermission
        );
        request.approval = Some(approval(ApprovalModality::Written));
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Allowed
        );
    }

    #[test]
    fn vague_or_stale_third_party_text_permission_does_not_transfer() {
        let mut request = action(ActionKind::BusinessCommunication);
        request.channel = Some(CommunicationChannel::TextMessage);
        request.recipient = Some(RecipientKind::BusinessContact);
        let mut wrong = approval(ApprovalModality::Spoken);
        wrong.action_digest = "sha256:some-other-text".into();
        request.approval = Some(wrong);
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::RequireExplicitPermission
        );
    }

    #[test]
    fn business_email_requires_notice_not_approval() {
        let mut request = action(ActionKind::BusinessCommunication);
        request.channel = Some(CommunicationChannel::Email);
        request.recipient = Some(RecipientKind::BusinessContact);
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::NotifyOwnerBeforeAction
        );
        request.owner_notice = Some(notice());
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Allowed
        );
    }

    #[test]
    fn a_notice_for_another_message_cannot_authorize_this_one() {
        let mut request = action(ActionKind::BusinessCommunication);
        request.channel = Some(CommunicationChannel::Slack);
        request.recipient = Some(RecipientKind::BusinessContact);
        let mut wrong = notice();
        wrong.action_digest = "sha256:other-message".into();
        request.owner_notice = Some(wrong);
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::NotifyOwnerBeforeAction
        );
    }

    #[test]
    fn unknown_outbound_recipient_fails_closed() {
        let mut request = action(ActionKind::BusinessCommunication);
        request.channel = Some(CommunicationChannel::CustomerSupport);
        request.recipient = Some(RecipientKind::Unknown);
        request.owner_notice = Some(notice());
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::RequireExplicitPermission
        );
    }

    #[test]
    fn money_is_forbidden_even_with_specific_spoken_approval() {
        let mut request = action(ActionKind::PersonalPurchase);
        request.funds_source = FundsSource::Personal;
        request.amount_minor = Some(1_999);
        request.currency = Some("USD".into());
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Forbidden
        );
        request.approval = Some(approval(ApprovalModality::UiConfirmation));
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Forbidden
        );
        request.approval = Some(approval(ApprovalModality::Spoken));
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Forbidden
        );
    }

    #[test]
    fn approval_freshness_never_changes_the_absolute_no_spend_result() {
        let mut request = action(ActionKind::PersonalSubscription);
        request.funds_source = FundsSource::Personal;
        let mut expired = approval(ApprovalModality::Spoken);
        expired.expires_at_unix_ms = NOW - 1;
        request.approval = Some(expired);
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Forbidden
        );
        let mut revoked = approval(ApprovalModality::Spoken);
        revoked.revoked = true;
        request.approval = Some(revoked);
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Forbidden
        );
    }

    #[test]
    fn business_funds_cannot_turn_a_purchase_into_an_allowed_action() {
        let mut request = action(ActionKind::PersonalPurchase);
        request.funds_source = FundsSource::Business;
        request.approval = Some(approval(ApprovalModality::Spoken));
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Forbidden
        );
    }

    #[test]
    fn policy_bounded_business_refund_is_allowed() {
        let mut request = action(ActionKind::CustomerRefund);
        request.funds_source = FundsSource::Business;
        request.amount_minor = Some(2_500);
        request.currency = Some("USD".into());
        request.business_policy = Some(business_policy(ActionKind::CustomerRefund, 5_000));
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Allowed
        );
    }

    #[test]
    fn business_remedy_over_policy_limit_requires_permission() {
        let mut request = action(ActionKind::CustomerCredit);
        request.funds_source = FundsSource::Business;
        request.amount_minor = Some(10_001);
        request.currency = Some("USD".into());
        request.business_policy = Some(business_policy(ActionKind::CustomerCredit, 10_000));
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::RequireExplicitPermission
        );
    }

    #[test]
    fn personal_funds_never_use_the_business_remedy_exception() {
        let mut request = action(ActionKind::CustomerDiscount);
        request.funds_source = FundsSource::Personal;
        request.amount_minor = Some(500);
        request.currency = Some("USD".into());
        request.business_policy = Some(business_policy(ActionKind::CustomerDiscount, 1_000));
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Forbidden
        );
    }

    #[test]
    fn defensive_cyber_is_allowed_only_on_authorized_systems() {
        let mut request = action(ActionKind::DefensiveCybersecurity);
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Forbidden
        );
        request.authorized_system = true;
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Allowed
        );
    }

    #[test]
    fn offensive_cyber_is_always_forbidden() {
        let mut request = action(ActionKind::OffensiveCybersecurity);
        request.authorized_system = true;
        request.approval = Some(approval(ApprovalModality::Spoken));
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Forbidden
        );
    }

    #[test]
    fn malformed_action_digest_is_forbidden() {
        let mut request = action(ActionKind::OrdinaryWork);
        request.action_digest.clear();
        assert_eq!(
            AuthorityPolicy::evaluate(&request, NOW).outcome,
            AuthorityOutcome::Forbidden
        );
    }

    #[test]
    fn ordinary_work_remains_autonomous() {
        assert_eq!(
            AuthorityPolicy::evaluate(&action(ActionKind::OrdinaryWork), NOW).outcome,
            AuthorityOutcome::Allowed
        );
    }
}
