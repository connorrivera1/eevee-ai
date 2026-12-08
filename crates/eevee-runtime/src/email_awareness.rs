//! Authorized multi-alias email awareness and context-first reference
//! resolution for one E.E.V.E.E.
//!
//! Mailboxes are communication surfaces, not personalities or separate
//! memories. This module normalizes authorized Meridian mail into one context,
//! ranks vague references before asking Connor to restate them, preserves the
//! receiving alias, and produces a policy-bounded investigation plan when the
//! resolved message indicates a real operating problem.

use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

const MAX_EMAILS: usize = 10_000;
const MAX_REFERENCE_CANDIDATES: usize = 250;
const HIGH_CONFIDENCE_MINIMUM: i32 = 18;
const HIGH_CONFIDENCE_MARGIN: i32 = 10;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailImportance {
    Low,
    Normal,
    High,
    Critical,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct EmailAttachment {
    pub id: String,
    pub filename: Option<String>,
    pub media_type: Option<String>,
    pub byte_length: Option<u64>,
    pub content_reference: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EmailMessage {
    pub message_id: String,
    pub thread_id: String,
    pub sender: String,
    pub recipients: Vec<String>,
    /// The exact authorized alias through which this message entered context.
    pub original_alias: String,
    pub subject: String,
    pub body: String,
    pub received_at_unix_ms: u64,
    pub read: bool,
    pub importance: EmailImportance,
    #[serde(default)]
    pub attachments: Vec<EmailAttachment>,
    pub merchant_id: Option<String>,
    pub customer_identity: Option<String>,
    pub support_case_id: Option<String>,
    #[serde(default)]
    pub related_incident_ids: Vec<String>,
}

impl EmailMessage {
    fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("message id", self.message_id.as_str()),
            ("thread id", self.thread_id.as_str()),
            ("sender", self.sender.as_str()),
            ("original alias", self.original_alias.as_str()),
        ] {
            if value.trim().is_empty() || value.chars().count() > 512 {
                return Err(format!("{label} must be present and bounded"));
            }
        }
        if self.subject.chars().count() > 2_000 || self.body.chars().count() > 200_000 {
            return Err("email subject or body exceeds the awareness bound".into());
        }
        if self.recipients.is_empty() {
            return Err("email recipients are required".into());
        }
        Ok(())
    }

    fn searchable_text(&self) -> String {
        format!(
            "{} {} {} {} {} {} {}",
            self.subject,
            self.body,
            self.sender,
            self.original_alias,
            self.merchant_id.as_deref().unwrap_or_default(),
            self.customer_identity.as_deref().unwrap_or_default(),
            self.support_case_id.as_deref().unwrap_or_default()
        )
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AuthorizedMailboxes {
    aliases: BTreeSet<String>,
}

impl AuthorizedMailboxes {
    pub fn new<I, S>(aliases: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut authorized = BTreeSet::new();
        for alias in aliases {
            authorized.insert(normalize_address(alias.as_ref())?);
        }
        if authorized.is_empty() {
            return Err("at least one authorized mailbox alias is required".into());
        }
        Ok(Self {
            aliases: authorized,
        })
    }

    pub fn meridian_defaults() -> Self {
        Self::new([
            "support@mymeridian.io",
            "hello@mymeridian.io",
            "eevee@mymeridian.io",
            "billing@mymeridian.io",
            "security@mymeridian.io",
        ])
        .expect("static Meridian aliases are valid")
    }

    pub fn permits(&self, alias: &str) -> bool {
        normalize_address(alias)
            .ok()
            .is_some_and(|alias| self.aliases.contains(&alias))
    }

    pub fn aliases(&self) -> impl Iterator<Item = &str> {
        self.aliases.iter().map(String::as_str)
    }
}

fn normalize_address(value: &str) -> Result<String, String> {
    let normalized = value.trim().to_ascii_lowercase();
    let Some((local, domain)) = normalized.split_once('@') else {
        return Err("mailbox alias must be an email address".into());
    };
    if local.is_empty()
        || domain.is_empty()
        || normalized.matches('@').count() != 1
        || normalized.chars().count() > 320
    {
        return Err("mailbox alias is invalid".into());
    }
    Ok(normalized)
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct EmailAwarenessState {
    messages: Vec<EmailMessage>,
    last_referent: Option<EmailReferent>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct EmailReferent {
    message_id: String,
    resolved_at_unix_ms: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IngestDisposition {
    Inserted,
    Updated,
}

impl EmailAwarenessState {
    pub fn ingest(
        &mut self,
        authorized: &AuthorizedMailboxes,
        mut message: EmailMessage,
    ) -> Result<IngestDisposition, String> {
        message.validate()?;
        message.original_alias = normalize_address(&message.original_alias)?;
        if !authorized.permits(&message.original_alias) {
            return Err("email arrived through an unauthorized mailbox alias".into());
        }
        let recipients = message
            .recipients
            .iter()
            .filter_map(|recipient| normalize_address(recipient).ok())
            .collect::<BTreeSet<_>>();
        if !recipients.contains(&message.original_alias) {
            return Err("original alias is not present in the normalized recipients".into());
        }
        if let Some(existing) = self
            .messages
            .iter_mut()
            .find(|existing| existing.message_id == message.message_id)
        {
            *existing = message;
            return Ok(IngestDisposition::Updated);
        }
        self.messages.push(message);
        self.messages
            .sort_by_key(|message| message.received_at_unix_ms);
        if self.messages.len() > MAX_EMAILS {
            self.messages.drain(..self.messages.len() - MAX_EMAILS);
        }
        Ok(IngestDisposition::Inserted)
    }

    pub fn messages(&self) -> &[EmailMessage] {
        &self.messages
    }

    pub fn resolve(
        &mut self,
        reference: &str,
        context: &EmailResolutionContext,
    ) -> ReferenceResolution {
        let reference_concepts = concepts(reference);
        let context_concepts = concepts(&format!(
            "{} {}",
            context.current_conversation, context.active_task
        ));
        let deictic = is_deictic_reference(reference);
        let prior = self.last_referent.as_ref().filter(|prior| {
            context
                .now_unix_ms
                .saturating_sub(prior.resolved_at_unix_ms)
                <= context.referent_ttl_ms
        });

        let mut candidates = self
            .messages
            .iter()
            .rev()
            .take(MAX_REFERENCE_CANDIDATES)
            .map(|message| {
                score_candidate(
                    message,
                    context,
                    &reference_concepts,
                    &context_concepts,
                    deictic,
                    prior.map(|prior| prior.message_id.as_str()),
                )
            })
            .collect::<Vec<_>>();
        candidates.sort_by_key(|candidate| {
            (
                Reverse(candidate.score),
                Reverse(candidate.received_at_unix_ms),
                candidate.message_id.clone(),
            )
        });
        let Some(best) = candidates.first().cloned() else {
            return ReferenceResolution::NotFound {
                clarification: "Which email do you mean?".into(),
            };
        };
        let second = candidates.get(1);
        let margin = second.map_or(best.score, |candidate| best.score - candidate.score);
        if best.score >= HIGH_CONFIDENCE_MINIMUM && margin >= HIGH_CONFIDENCE_MARGIN {
            self.last_referent = Some(EmailReferent {
                message_id: best.message_id.clone(),
                resolved_at_unix_ms: context.now_unix_ms,
            });
            return ReferenceResolution::Matched {
                candidate: best,
                action: self.action_plan_for_id(
                    candidates
                        .first()
                        .map(|candidate| candidate.message_id.as_str())
                        .unwrap_or_default(),
                ),
            };
        }
        if let Some(second) = second
            && best.score >= HIGH_CONFIDENCE_MINIMUM.saturating_sub(6)
            && second.score >= HIGH_CONFIDENCE_MINIMUM.saturating_sub(6)
        {
            return ReferenceResolution::Ambiguous {
                candidates: vec![best.clone(), second.clone()],
                clarification: format!("The {} or the {}?", best.short_label, second.short_label),
            };
        }
        ReferenceResolution::NotFound {
            clarification: "Which email do you mean?".into(),
        }
    }

    pub fn action_plan_for_id(&self, message_id: &str) -> Option<EmailActionPlan> {
        let message = self
            .messages
            .iter()
            .find(|message| message.message_id == message_id)?;
        let concepts = concepts(&message.searchable_text());
        let operational = concepts.contains("malfunction")
            || !message.related_incident_ids.is_empty()
            || message.importance >= EmailImportance::High;
        if !operational {
            return Some(EmailActionPlan {
                message_id: message_id.to_string(),
                justified_without_reprompt: false,
                steps: vec![EmailAction::MaintainContext],
                customer_reply_requires_notice: true,
            });
        }
        Some(EmailActionPlan {
            message_id: message_id.to_string(),
            justified_without_reprompt: true,
            steps: vec![
                EmailAction::CorrelateSupportCases,
                EmailAction::CheckMeridianTelemetry,
                EmailAction::CreateOrUpdateIncidentTask,
                EmailAction::StartDeepCapabilityIfNeeded,
                EmailAction::VerifyResolution,
            ],
            // Existing communication authority still governs the last step.
            customer_reply_requires_notice: true,
        })
    }

    pub fn complaint_clusters(&self, within_ms: u64) -> Vec<ComplaintCluster> {
        let newest = self
            .messages
            .iter()
            .map(|message| message.received_at_unix_ms)
            .max()
            .unwrap_or_default();
        let mut grouped: BTreeMap<String, Vec<&EmailMessage>> = BTreeMap::new();
        for message in self
            .messages
            .iter()
            .filter(|message| newest.saturating_sub(message.received_at_unix_ms) <= within_ms)
        {
            let terms = concepts(&message.searchable_text());
            if !terms.contains("complaint") || !terms.contains("malfunction") {
                continue;
            }
            let key = message
                .related_incident_ids
                .first()
                .map(|incident| format!("incident:{incident}"))
                .or_else(|| primary_operational_topic(&terms).map(|topic| format!("topic:{topic}")))
                .unwrap_or_else(|| "topic:unknown".into());
            grouped.entry(key).or_default().push(message);
        }
        grouped
            .into_iter()
            .filter(|(_, messages)| messages.len() >= 2)
            .map(|(defect_key, messages)| ComplaintCluster {
                defect_key,
                message_ids: messages
                    .iter()
                    .map(|message| message.message_id.clone())
                    .collect(),
                merchant_ids: messages
                    .iter()
                    .filter_map(|message| message.merchant_id.clone())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
            })
            .collect()
    }

    pub fn event_disposition(&self, message_id: &str) -> Option<EmailEventDisposition> {
        let message = self
            .messages
            .iter()
            .find(|message| message.message_id == message_id)?;
        let security = message.original_alias == "security@mymeridian.io";
        if message.importance == EmailImportance::Critical
            || !message.related_incident_ids.is_empty()
            || (security && message.importance >= EmailImportance::High)
        {
            return Some(EmailEventDisposition::Investigate);
        }
        if message.importance >= EmailImportance::High {
            return Some(EmailEventDisposition::Wake);
        }
        Some(EmailEventDisposition::ContextOnly)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EmailResolutionContext {
    pub now_unix_ms: u64,
    pub current_conversation: String,
    pub active_task: String,
    pub current_incident_ids: BTreeSet<String>,
    pub referent_ttl_ms: u64,
}

impl EmailResolutionContext {
    pub fn at(now_unix_ms: u64) -> Self {
        Self {
            now_unix_ms,
            current_conversation: String::new(),
            active_task: String::new(),
            current_incident_ids: BTreeSet::new(),
            referent_ttl_ms: 24 * 60 * 60 * 1_000,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EmailCandidate {
    pub message_id: String,
    pub thread_id: String,
    pub original_alias: String,
    pub subject: String,
    pub sender: String,
    pub received_at_unix_ms: u64,
    pub score: i32,
    pub reasons: Vec<String>,
    pub short_label: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReferenceResolution {
    Matched {
        candidate: EmailCandidate,
        action: Option<EmailActionPlan>,
    },
    Ambiguous {
        candidates: Vec<EmailCandidate>,
        clarification: String,
    },
    NotFound {
        clarification: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EmailAction {
    MaintainContext,
    CorrelateSupportCases,
    CheckMeridianTelemetry,
    CreateOrUpdateIncidentTask,
    StartDeepCapabilityIfNeeded,
    VerifyResolution,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EmailActionPlan {
    pub message_id: String,
    pub justified_without_reprompt: bool,
    pub steps: Vec<EmailAction>,
    pub customer_reply_requires_notice: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComplaintCluster {
    pub defect_key: String,
    pub message_ids: Vec<String>,
    pub merchant_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EmailEventDisposition {
    ContextOnly,
    Wake,
    Investigate,
}

fn score_candidate(
    message: &EmailMessage,
    context: &EmailResolutionContext,
    reference: &BTreeSet<&'static str>,
    context_terms: &BTreeSet<&'static str>,
    deictic: bool,
    previous_message_id: Option<&str>,
) -> EmailCandidate {
    let message_terms = concepts(&message.searchable_text());
    let mut score = 0;
    let mut reasons = Vec::new();
    let reference_overlap = reference.intersection(&message_terms).count().min(4) as i32;
    if reference_overlap > 0 {
        score += reference_overlap * 10;
        reasons.push("semantic content matches Connor's wording".into());
    }
    let context_overlap = context_terms.intersection(&message_terms).count().min(4) as i32;
    if context_overlap > 0 {
        score += context_overlap * 6;
        reasons.push("matches the active conversation or task".into());
    }
    if message
        .related_incident_ids
        .iter()
        .any(|incident| context.current_incident_ids.contains(incident))
    {
        score += 32;
        reasons.push("linked to the active Meridian incident".into());
    }
    if deictic && previous_message_id == Some(message.message_id.as_str()) {
        score += 50;
        reasons.push("continues the current cross-channel referent".into());
    }
    let age = context
        .now_unix_ms
        .saturating_sub(message.received_at_unix_ms);
    score += match age {
        0..=900_000 => 16,
        900_001..=3_600_000 => 12,
        3_600_001..=86_400_000 => 8,
        86_400_001..=604_800_000 => 4,
        _ => 0,
    };
    score += match message.importance {
        EmailImportance::Low => 0,
        EmailImportance::Normal => 4,
        EmailImportance::High => 10,
        EmailImportance::Critical => 16,
    };
    if !message.read {
        score += 3;
    }
    if alias_hint(reference, &message.original_alias) {
        score += 14;
        reasons.push("the receiving alias matches the requested context".into());
    }
    EmailCandidate {
        message_id: message.message_id.clone(),
        thread_id: message.thread_id.clone(),
        original_alias: message.original_alias.clone(),
        subject: message.subject.clone(),
        sender: message.sender.clone(),
        received_at_unix_ms: message.received_at_unix_ms,
        score,
        reasons,
        short_label: short_label(&message_terms, &message.subject),
    }
}

fn is_deictic_reference(text: &str) -> bool {
    let lowered = text.to_ascii_lowercase();
    ["that", "it", "the one", "what happened", "ended up"]
        .iter()
        .any(|needle| lowered.contains(needle))
}

fn alias_hint(reference: &BTreeSet<&'static str>, alias: &str) -> bool {
    (alias.starts_with("support@") && reference.contains("support"))
        || (alias.starts_with("billing@") && reference.contains("billing"))
        || (alias.starts_with("security@") && reference.contains("security"))
        || (alias.starts_with("eevee@") && reference.contains("direct"))
}

fn short_label(terms: &BTreeSet<&'static str>, subject: &str) -> String {
    for (term, label) in [
        ("checkout", "checkout complaint"),
        ("billing", "billing one"),
        ("onboarding", "onboarding complaint"),
        ("security", "security email"),
        ("webhook", "webhook email"),
    ] {
        if terms.contains(term) {
            return label.into();
        }
    }
    let fallback = subject
        .split_whitespace()
        .take(5)
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if fallback.is_empty() {
        "recent email".into()
    } else {
        fallback
    }
}

fn primary_operational_topic(terms: &BTreeSet<&'static str>) -> Option<&'static str> {
    ["checkout", "onboarding", "billing", "webhook", "security"]
        .into_iter()
        .find(|term| terms.contains(term))
}

/// Small deterministic concept map used only for candidate retrieval. Final
/// conversational judgment remains with E.E.V.E.E.; this prevents profanity,
/// paraphrase, or a subject/body wording mismatch from turning a clear
/// reference into an unnecessary interrogation.
fn concepts(text: &str) -> BTreeSet<&'static str> {
    let normalized = text
        .to_ascii_lowercase()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '@' {
                character
            } else {
                ' '
            }
        })
        .collect::<String>();
    let words = normalized.split_whitespace().collect::<BTreeSet<_>>();
    let mut concepts = BTreeSet::new();
    let contains = |needles: &[&str]| needles.iter().any(|needle| words.contains(needle));
    if contains(&[
        "pissed",
        "angry",
        "furious",
        "upset",
        "frustrated",
        "unacceptable",
        "complaint",
        "complaining",
    ]) {
        concepts.insert("complaint");
    }
    if contains(&[
        "broken", "failing", "failed", "failure", "blocked", "cannot", "stuck", "down", "error",
        "errors", "working", "work",
    ]) || normalized.contains("not working")
    {
        concepts.insert("malfunction");
    }
    for (concept, needles) in [
        ("checkout", &["checkout", "purchase", "cart"][..]),
        ("onboarding", &["onboarding", "signup", "activation"][..]),
        ("billing", &["billing", "invoice", "payment", "charged"][..]),
        ("webhook", &["webhook", "webhooks", "callback"][..]),
        ("security", &["security", "breach", "vulnerability"][..]),
        ("support", &["support", "customer", "merchant", "case"][..]),
        ("direct", &["eevee", "e.e.v.e.e"][..]),
    ] {
        if contains(needles) {
            concepts.insert(concept);
        }
    }
    concepts
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 10_000_000;

    fn email(id: &str, alias: &str, subject: &str, body: &str, age_ms: u64) -> EmailMessage {
        EmailMessage {
            message_id: id.into(),
            thread_id: format!("thread-{id}"),
            sender: format!("{id}@merchant.test"),
            recipients: vec![alias.into()],
            original_alias: alias.into(),
            subject: subject.into(),
            body: body.into(),
            received_at_unix_ms: NOW - age_ms,
            read: false,
            importance: EmailImportance::Normal,
            attachments: Vec::new(),
            merchant_id: Some(format!("merchant-{id}")),
            customer_identity: None,
            support_case_id: Some(format!("case-{id}")),
            related_incident_ids: Vec::new(),
        }
    }

    fn context() -> EmailResolutionContext {
        EmailResolutionContext::at(NOW)
    }

    #[test]
    fn unauthorized_mailboxes_are_never_ingested_or_searched() {
        let mut state = EmailAwarenessState::default();
        let unauthorized = email("x", "private@example.com", "Checkout broken", "help", 10);
        assert!(
            state
                .ingest(&AuthorizedMailboxes::meridian_defaults(), unauthorized)
                .is_err()
        );
        assert!(state.messages().is_empty());
    }

    #[test]
    fn one_obvious_recent_email_resolves_before_clarification() {
        let mut state = EmailAwarenessState::default();
        let authorized = AuthorizedMailboxes::meridian_defaults();
        state
            .ingest(
                &authorized,
                email(
                    "checkout",
                    "support@mymeridian.io",
                    "Checkout is not working",
                    "This is the third time today.",
                    60_000,
                ),
            )
            .unwrap();
        let resolved = state.resolve("Did you see that email?", &context());
        assert!(matches!(
            resolved,
            ReferenceResolution::Matched { candidate, .. } if candidate.message_id == "checkout"
        ));
    }

    #[test]
    fn content_paraphrase_resolves_without_requiring_the_subject_line() {
        let mut state = EmailAwarenessState::default();
        let authorized = AuthorizedMailboxes::meridian_defaults();
        state
            .ingest(
                &authorized,
                email(
                    "activation",
                    "support@mymeridian.io",
                    "Activation queue latency",
                    "Several merchants cannot finish onboarding.",
                    120_000,
                ),
            )
            .unwrap();
        state
            .ingest(
                &authorized,
                email(
                    "newer",
                    "hello@mymeridian.io",
                    "Introduction",
                    "A general partnership question.",
                    30_000,
                ),
            )
            .unwrap();
        let resolved = state.resolve("What happened with the signup failure?", &context());
        assert!(matches!(
            resolved,
            ReferenceResolution::Matched { candidate, .. } if candidate.message_id == "activation"
        ));
    }

    #[test]
    fn profanity_and_emotional_paraphrase_match_non_verbatim_complaint_language() {
        let mut state = EmailAwarenessState::default();
        let authorized = AuthorizedMailboxes::meridian_defaults();
        state
            .ingest(
                &authorized,
                email(
                    "onboarding",
                    "support@mymeridian.io",
                    "Merchants blocked during activation",
                    "This is unacceptable. Three accounts cannot finish signup.",
                    600_000,
                ),
            )
            .unwrap();
        state
            .ingest(
                &authorized,
                email(
                    "hello",
                    "hello@mymeridian.io",
                    "Partnership inquiry",
                    "Would love to talk next month.",
                    60_000,
                ),
            )
            .unwrap();
        let resolved = state.resolve(
            "Did you see that email where people were pissed because the app isn't working?",
            &context(),
        );
        assert!(matches!(
            resolved,
            ReferenceResolution::Matched { candidate, .. } if candidate.message_id == "onboarding"
        ));
    }

    #[test]
    fn active_incident_beats_an_unrelated_newer_message_across_aliases() {
        let mut state = EmailAwarenessState::default();
        let authorized = AuthorizedMailboxes::meridian_defaults();
        let mut checkout = email(
            "checkout",
            "support@mymeridian.io",
            "Customers cannot check out",
            "Payments are failing.",
            900_000,
        );
        checkout.related_incident_ids = vec!["incident-42".into()];
        state.ingest(&authorized, checkout).unwrap();
        state
            .ingest(
                &authorized,
                email(
                    "newer",
                    "hello@mymeridian.io",
                    "Hello",
                    "General question.",
                    10_000,
                ),
            )
            .unwrap();
        let mut context = context();
        context.current_incident_ids.insert("incident-42".into());
        context.current_conversation = "production checkout incident".into();
        let resolved = state.resolve("What happened with that support email?", &context);
        assert!(matches!(
            resolved,
            ReferenceResolution::Matched { candidate, .. } if candidate.message_id == "checkout"
        ));
    }

    #[test]
    fn a_meridian_production_incident_wakes_investigation_not_just_retrieval() {
        let mut state = EmailAwarenessState::default();
        let authorized = AuthorizedMailboxes::meridian_defaults();
        let mut message = email(
            "production",
            "support@mymeridian.io",
            "Checkout failures in production",
            "Merchants report that payments are failing.",
            60_000,
        );
        message.related_incident_ids = vec!["incident-production-checkout".into()];
        state.ingest(&authorized, message).unwrap();
        assert_eq!(
            state.event_disposition("production"),
            Some(EmailEventDisposition::Investigate)
        );
        assert!(
            state
                .action_plan_for_id("production")
                .is_some_and(|plan| plan.justified_without_reprompt)
        );
    }

    #[test]
    fn genuine_ambiguity_asks_only_the_short_distinction() {
        let mut state = EmailAwarenessState::default();
        let authorized = AuthorizedMailboxes::meridian_defaults();
        state
            .ingest(
                &authorized,
                email(
                    "checkout",
                    "support@mymeridian.io",
                    "Checkout complaint",
                    "Checkout is broken and the customer is upset.",
                    60_000,
                ),
            )
            .unwrap();
        state
            .ingest(
                &authorized,
                email(
                    "billing",
                    "billing@mymeridian.io",
                    "Billing complaint",
                    "Billing is broken and the customer is upset.",
                    60_000,
                ),
            )
            .unwrap();
        let resolved = state.resolve("What happened with that email?", &context());
        assert!(matches!(
            resolved,
            ReferenceResolution::Ambiguous { clarification, .. }
                if clarification == "The billing one or the checkout complaint?"
                    || clarification == "The checkout complaint or the billing one?"
        ));
    }

    #[test]
    fn a_referent_survives_imessage_to_voice_channel_change() {
        let mut state = EmailAwarenessState::default();
        let authorized = AuthorizedMailboxes::meridian_defaults();
        state
            .ingest(
                &authorized,
                email(
                    "checkout",
                    "support@mymeridian.io",
                    "Checkout is broken",
                    "Customers are frustrated.",
                    60_000,
                ),
            )
            .unwrap();
        assert!(matches!(
            state.resolve("Did you see that checkout email?", &context()),
            ReferenceResolution::Matched { .. }
        ));
        let later = EmailResolutionContext::at(NOW + 3_600_000);
        assert!(matches!(
            state.resolve("What ended up happening with that?", &later),
            ReferenceResolution::Matched { candidate, .. } if candidate.message_id == "checkout"
        ));
    }

    #[test]
    fn several_customer_complaints_are_correlated_to_one_defect() {
        let mut state = EmailAwarenessState::default();
        let authorized = AuthorizedMailboxes::meridian_defaults();
        for (index, age) in [10_000, 20_000, 30_000].into_iter().enumerate() {
            let mut message = email(
                &format!("m{index}"),
                "support@mymeridian.io",
                "Onboarding failure",
                "Merchant is furious because signup is stuck.",
                age,
            );
            message.related_incident_ids = vec!["onboarding-17".into()];
            state.ingest(&authorized, message).unwrap();
        }
        let clusters = state.complaint_clusters(86_400_000);
        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0].message_ids.len(), 3);
        assert_eq!(clusters[0].merchant_ids.len(), 3);
    }

    #[test]
    fn newer_unrelated_mail_does_not_displace_a_semantically_matching_email() {
        let mut state = EmailAwarenessState::default();
        let authorized = AuthorizedMailboxes::meridian_defaults();
        state
            .ingest(
                &authorized,
                email(
                    "checkout",
                    "support@mymeridian.io",
                    "Cart purchase failure",
                    "Customers cannot complete checkout.",
                    900_000,
                ),
            )
            .unwrap();
        state
            .ingest(
                &authorized,
                email(
                    "newsletter",
                    "hello@mymeridian.io",
                    "August newsletter",
                    "Here are this month's product updates.",
                    10_000,
                ),
            )
            .unwrap();
        let resolved = state.resolve("Did you see the checkout failure email?", &context());
        assert!(matches!(
            resolved,
            ReferenceResolution::Matched { candidate, .. } if candidate.message_id == "checkout"
        ));
    }

    #[test]
    fn receiving_alias_metadata_is_preserved_exactly() {
        let mut state = EmailAwarenessState::default();
        let authorized = AuthorizedMailboxes::meridian_defaults();
        let message = email(
            "security",
            "security@mymeridian.io",
            "Webhook security failure",
            "Production webhook verification is failing.",
            60_000,
        );
        state.ingest(&authorized, message).unwrap();
        assert_eq!(state.messages()[0].original_alias, "security@mymeridian.io");
        assert_eq!(state.messages()[0].recipients, ["security@mymeridian.io"]);
    }

    #[test]
    fn resolved_operational_email_transitions_directly_into_justified_action() {
        let mut state = EmailAwarenessState::default();
        let authorized = AuthorizedMailboxes::meridian_defaults();
        let mut message = email(
            "security",
            "security@mymeridian.io",
            "Webhook security failure",
            "Production webhook verification is failing.",
            60_000,
        );
        message.importance = EmailImportance::Critical;
        state.ingest(&authorized, message).unwrap();
        assert_eq!(
            state.event_disposition("security"),
            Some(EmailEventDisposition::Investigate)
        );
        let plan = state.action_plan_for_id("security").unwrap();
        assert!(plan.justified_without_reprompt);
        assert!(plan.steps.contains(&EmailAction::CheckMeridianTelemetry));
        assert!(plan.customer_reply_requires_notice);
    }
}
