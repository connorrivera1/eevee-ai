use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceChannel {
    Voice,
    DesktopUi,
    IMessage,
    Email,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ContinuityReference {
    pub id: String,
    pub workspace_id: Option<String>,
    pub project_id: Option<String>,
    pub goal_id: Option<String>,
    pub topic: String,
    pub last_channel: PresenceChannel,
    pub last_active_at_unix_ms: u64,
    pub private_to_channels: BTreeSet<PresenceChannel>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ContextResolutionInput {
    pub text: String,
    pub channel: PresenceChannel,
    pub current_workspace_id: Option<String>,
    pub current_project_id: Option<String>,
    pub latest_relevant_email_reference: Option<String>,
    pub selected_screen_object_id: Option<String>,
    pub now_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextResolution {
    Resolved {
        reference_id: String,
        confidence_milli: u16,
    },
    Ambiguous {
        candidate_ids: Vec<String>,
    },
    NoMatch,
}

pub fn resolve_context<'a>(
    input: &ContextResolutionInput,
    candidates: impl Iterator<Item = &'a ContinuityReference>,
) -> ContextResolution {
    let lower = input.text.to_lowercase();
    let pronoun_like = ["it", "that", "this", "luck", "there", "email"]
        .iter()
        .any(|term| {
            lower
                .split_whitespace()
                .any(|word| word.trim_matches(|c: char| !c.is_alphanumeric()) == *term)
        });
    let mut scored: Vec<(u16, String)> = candidates
        .filter(|candidate| {
            candidate.private_to_channels.is_empty()
                || candidate.private_to_channels.contains(&input.channel)
        })
        .map(|candidate| {
            let mut score = if lower.contains(&candidate.topic.to_lowercase()) {
                500
            } else {
                0
            };
            if candidate.workspace_id == input.current_workspace_id
                && candidate.workspace_id.is_some()
            {
                score += 180;
            }
            if candidate.project_id == input.current_project_id && candidate.project_id.is_some() {
                score += 220;
            }
            if candidate.last_channel == input.channel {
                score += 40;
            }
            if input
                .now_unix_ms
                .saturating_sub(candidate.last_active_at_unix_ms)
                <= 3_600_000
            {
                score += 160;
            }
            if pronoun_like {
                score += 50;
            }
            (score.min(1_000), candidate.id.clone())
        })
        .filter(|(score, _)| *score >= 300)
        .collect();
    scored.sort_by(|left, right| right.cmp(left));
    let Some((best, id)) = scored.first().cloned() else {
        return ContextResolution::NoMatch;
    };
    if scored
        .get(1)
        .is_some_and(|(next, _)| best.saturating_sub(*next) < 100)
    {
        return ContextResolution::Ambiguous {
            candidate_ids: scored.into_iter().take(3).map(|(_, id)| id).collect(),
        };
    }
    ContextResolution::Resolved {
        reference_id: id,
        confidence_milli: best,
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteDeliveryState {
    Queued,
    Attempted,
    ProviderAccepted,
    Acknowledged,
    Failed,
    Blocked,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RemoteDelivery {
    pub operation_id: String,
    pub channel: PresenceChannel,
    pub recipient_reference: String,
    pub payload_digest: String,
    pub state: RemoteDeliveryState,
    pub provider_receipt: Option<String>,
    pub acknowledgement_receipt: Option<String>,
    pub attempt_count: u16,
    pub last_error: Option<String>,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
}

impl RemoteDelivery {
    pub fn validate(&self) -> Result<(), String> {
        validate_id(&self.operation_id)?;
        if matches!(
            self.state,
            RemoteDeliveryState::ProviderAccepted | RemoteDeliveryState::Acknowledged
        ) && self.provider_receipt.is_none()
        {
            return Err("Accepted remote delivery requires a provider receipt".into());
        }
        if self.state == RemoteDeliveryState::Acknowledged && self.acknowledgement_receipt.is_none()
        {
            return Err("Acknowledged remote delivery requires an acknowledgement receipt".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RemotePresenceState {
    #[serde(default)]
    pub continuity: BTreeMap<String, ContinuityReference>,
    #[serde(default)]
    pub deliveries: BTreeMap<String, RemoteDelivery>,
    pub updated_at_unix_ms: u64,
}

impl RemotePresenceState {
    pub fn upsert_continuity(&mut self, reference: ContinuityReference) -> Result<(), String> {
        validate_id(&reference.id)?;
        if reference.topic.trim().is_empty() || reference.topic.chars().count() > 240 {
            return Err("Remote continuity topic must be present and bounded".into());
        }
        self.updated_at_unix_ms = self
            .updated_at_unix_ms
            .max(reference.last_active_at_unix_ms);
        self.continuity.insert(reference.id.clone(), reference);
        Ok(())
    }

    pub fn enqueue(&mut self, delivery: RemoteDelivery) -> Result<bool, String> {
        delivery.validate()?;
        if let Some(existing) = self.deliveries.get(&delivery.operation_id) {
            if existing.payload_digest != delivery.payload_digest
                || existing.channel != delivery.channel
                || existing.recipient_reference != delivery.recipient_reference
            {
                return Err("Remote operation id was reused for a different effect".into());
            }
            return Ok(false);
        }
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(delivery.updated_at_unix_ms);
        self.deliveries
            .insert(delivery.operation_id.clone(), delivery);
        Ok(true)
    }

    pub fn acknowledge(
        &mut self,
        operation_id: &str,
        provider_receipt: String,
        acknowledgement_receipt: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let delivery = self
            .deliveries
            .get_mut(operation_id)
            .ok_or_else(|| "Unknown remote delivery".to_string())?;
        if provider_receipt.trim().is_empty() || acknowledgement_receipt.trim().is_empty() {
            return Err("Remote acknowledgement receipts must not be empty".into());
        }
        delivery.provider_receipt = Some(provider_receipt);
        delivery.acknowledgement_receipt = Some(acknowledgement_receipt);
        delivery.state = RemoteDeliveryState::Acknowledged;
        delivery.updated_at_unix_ms = now_unix_ms;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(())
    }

    /// Advance one durable transport operation without collapsing provider
    /// acceptance into human acknowledgement. Messages automation returning
    /// successfully proves only that the provider accepted the request.
    pub fn transition_delivery(
        &mut self,
        operation_id: &str,
        state: RemoteDeliveryState,
        provider_receipt: Option<String>,
        last_error: Option<String>,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let delivery = self
            .deliveries
            .get_mut(operation_id)
            .ok_or_else(|| "Unknown remote delivery".to_string())?;
        if state == RemoteDeliveryState::Acknowledged {
            return Err("Use acknowledge() when a human acknowledgement receipt exists".into());
        }
        if matches!(state, RemoteDeliveryState::ProviderAccepted)
            && provider_receipt.as_deref().is_none_or(str::is_empty)
        {
            return Err("Provider-accepted delivery requires a provider receipt".into());
        }
        if matches!(
            state,
            RemoteDeliveryState::Failed | RemoteDeliveryState::Blocked
        ) && last_error.as_deref().is_none_or(str::is_empty)
        {
            return Err("Failed or blocked remote delivery requires an error".into());
        }
        if matches!(delivery.state, RemoteDeliveryState::Acknowledged)
            || (matches!(delivery.state, RemoteDeliveryState::ProviderAccepted)
                && matches!(
                    state,
                    RemoteDeliveryState::Queued | RemoteDeliveryState::Attempted
                ))
        {
            return Err("Remote delivery cannot move backward".into());
        }
        let previous_state = delivery.state;
        delivery.state = state;
        delivery.provider_receipt = provider_receipt.or_else(|| delivery.provider_receipt.clone());
        delivery.last_error = last_error;
        delivery.updated_at_unix_ms = now_unix_ms;
        if state == RemoteDeliveryState::Attempted
            || (state == RemoteDeliveryState::ProviderAccepted
                && previous_state != RemoteDeliveryState::Attempted)
        {
            delivery.attempt_count = delivery.attempt_count.saturating_add(1);
        }
        delivery.validate()?;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        for delivery in self.deliveries.values() {
            delivery.validate()?;
        }
        Ok(())
    }
}

fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 180
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err("Remote operation id must be a 1-180 character identifier".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_crosses_channels_but_private_payloads_do_not() {
        let reference = ContinuityReference {
            id: "context-1".into(),
            workspace_id: Some("Meridian".into()),
            project_id: Some("meridian".into()),
            goal_id: Some("goal-1".into()),
            topic: "profit discrepancy".into(),
            last_channel: PresenceChannel::Voice,
            last_active_at_unix_ms: 9_000,
            private_to_channels: BTreeSet::from([
                PresenceChannel::Voice,
                PresenceChannel::DesktopUi,
            ]),
        };
        let input = ContextResolutionInput {
            text: "Any luck?".into(),
            channel: PresenceChannel::IMessage,
            current_workspace_id: Some("Meridian".into()),
            current_project_id: Some("meridian".into()),
            latest_relevant_email_reference: None,
            selected_screen_object_id: None,
            now_unix_ms: 10_000,
        };
        assert_eq!(
            resolve_context(&input, [&reference].into_iter()),
            ContextResolution::NoMatch
        );
    }

    #[test]
    fn remote_retries_dedupe_and_completion_requires_acknowledgement() {
        let delivery = RemoteDelivery {
            operation_id: "delivery-1".into(),
            channel: PresenceChannel::IMessage,
            recipient_reference: "owner".into(),
            payload_digest: "sha256:x".into(),
            state: RemoteDeliveryState::Queued,
            provider_receipt: None,
            acknowledgement_receipt: None,
            attempt_count: 0,
            last_error: None,
            created_at_unix_ms: 1,
            updated_at_unix_ms: 1,
        };
        let mut state = RemotePresenceState::default();
        assert!(state.enqueue(delivery.clone()).unwrap());
        assert!(!state.enqueue(delivery).unwrap());
        assert_ne!(
            state.deliveries["delivery-1"].state,
            RemoteDeliveryState::Acknowledged
        );
        state
            .acknowledge("delivery-1", "provider".into(), "ack".into(), 2)
            .unwrap();
        assert_eq!(
            state.deliveries["delivery-1"].state,
            RemoteDeliveryState::Acknowledged
        );
    }

    #[test]
    fn provider_acceptance_is_not_human_acknowledgement() {
        let mut state = RemotePresenceState::default();
        state
            .enqueue(RemoteDelivery {
                operation_id: "remote.reply.1".into(),
                channel: PresenceChannel::IMessage,
                recipient_reference: "owner:configured-imessage-handle".into(),
                payload_digest: "a".repeat(64),
                state: RemoteDeliveryState::Queued,
                provider_receipt: None,
                acknowledgement_receipt: None,
                attempt_count: 0,
                last_error: None,
                created_at_unix_ms: 10,
                updated_at_unix_ms: 10,
            })
            .unwrap();
        state
            .transition_delivery(
                "remote.reply.1",
                RemoteDeliveryState::ProviderAccepted,
                Some("messages-automation:receipt-1".into()),
                None,
                20,
            )
            .unwrap();
        let delivery = &state.deliveries["remote.reply.1"];
        assert_eq!(delivery.state, RemoteDeliveryState::ProviderAccepted);
        assert!(delivery.acknowledgement_receipt.is_none());
        assert_eq!(delivery.attempt_count, 1);
    }

    #[test]
    fn provider_acceptance_without_receipt_is_rejected() {
        let mut state = RemotePresenceState::default();
        state
            .enqueue(RemoteDelivery {
                operation_id: "remote.reply.2".into(),
                channel: PresenceChannel::IMessage,
                recipient_reference: "owner:configured-imessage-handle".into(),
                payload_digest: "b".repeat(64),
                state: RemoteDeliveryState::Queued,
                provider_receipt: None,
                acknowledgement_receipt: None,
                attempt_count: 0,
                last_error: None,
                created_at_unix_ms: 10,
                updated_at_unix_ms: 10,
            })
            .unwrap();
        assert!(
            state
                .transition_delivery(
                    "remote.reply.2",
                    RemoteDeliveryState::ProviderAccepted,
                    None,
                    None,
                    20,
                )
                .is_err()
        );
    }
}
