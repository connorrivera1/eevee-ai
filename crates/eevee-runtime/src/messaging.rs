//! Transport-neutral messaging for one persistent E.E.V.E.E.
//!
//! Apple Messages is a transport, never a second cognition or personality.
//! This module owns the deterministic boundary around every future remote
//! channel: stable-sender authorization, normalization, durable deduplication,
//! retryable outbound delivery, sparse proactive notification policy, and one
//! canonical cross-channel context stream. The macOS bridge may be replaced
//! without changing any of those rules.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

pub const MESSAGING_STATE_SCHEMA_VERSION: u16 = 1;
pub const CANONICAL_IDENTITY: &str = "E.E.V.E.E.";
const MAX_MESSAGE_CHARS: usize = 32_000;
const MAX_CONTEXT_EVENTS: usize = 2_000;
const MAX_OUTBOX_MESSAGES: usize = 1_000;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Voice,
    DesktopChat,
    IMessage,
    Wearable,
    Email,
    Background,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryState {
    Queued,
    Accepted,
    Delivered,
    Failed,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AttachmentMetadata {
    pub id: String,
    pub filename: Option<String>,
    pub media_type: Option<String>,
    pub byte_length: Option<u64>,
    /// Local bridge-owned reference. Raw attachment content is not placed in
    /// the conversational prompt by this layer.
    pub content_reference: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TransportMessage {
    pub transport_message_id: String,
    pub conversation_id: String,
    /// Stable transport identity: phone number, Apple Account address, or a
    /// future cryptographic/user identifier. Display names never authorize.
    pub sender_stable_id: String,
    pub sender_display_name: Option<String>,
    pub text: String,
    pub received_at_unix_ms: u64,
    #[serde(default)]
    pub attachments: Vec<AttachmentMetadata>,
    pub in_reply_to: Option<String>,
}

impl TransportMessage {
    fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("transport message id", self.transport_message_id.as_str()),
            ("conversation id", self.conversation_id.as_str()),
            ("sender stable id", self.sender_stable_id.as_str()),
        ] {
            if value.trim().is_empty() || value.chars().count() > 512 {
                return Err(format!("{label} must be present and bounded"));
            }
        }
        if self.text.trim().is_empty() && self.attachments.is_empty() {
            return Err("a message needs text or an attachment".into());
        }
        if self.text.chars().count() > MAX_MESSAGE_CHARS {
            return Err("message text exceeds the bounded transport limit".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CanonicalInbound {
    /// Stable idempotency key carried into the canonical task/conversation
    /// pipeline. A recovered claim may be handed over again with this exact
    /// key; downstream state must never execute it twice.
    pub idempotency_key: String,
    pub channel: Channel,
    pub transport_message_id: String,
    pub conversation_id: String,
    pub sender_stable_id: String,
    pub text: String,
    pub received_at_unix_ms: u64,
    pub attachments: Vec<AttachmentMetadata>,
    pub in_reply_to: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationPriority {
    Routine,
    Informational,
    Important,
    Urgent,
    Critical,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotificationDecision {
    Suppress,
    Queue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotificationPolicy {
    pub minimum_proactive_priority: NotificationPriority,
}

impl Default for NotificationPolicy {
    fn default() -> Self {
        Self {
            minimum_proactive_priority: NotificationPriority::Important,
        }
    }
}

impl NotificationPolicy {
    pub fn decide(&self, priority: NotificationPriority) -> NotificationDecision {
        if priority >= self.minimum_proactive_priority {
            NotificationDecision::Queue
        } else {
            NotificationDecision::Suppress
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OutboundMessage {
    pub idempotency_key: String,
    pub channel: Channel,
    pub recipient_stable_id: String,
    pub conversation_id: String,
    pub text: String,
    pub priority: NotificationPriority,
    /// Related updates share a topic key and consolidate before delivery.
    pub topic_key: String,
    pub created_at_unix_ms: u64,
    pub attempts: u32,
    pub delivery: DeliveryState,
    pub last_error: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum InboundStatus {
    Pending,
    Claimed,
    Completed,
    RejectedUnauthorized,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct InboundRecord {
    message: CanonicalInbound,
    status: InboundStatus,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalRole {
    Connor,
    Eevee,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CanonicalContextEvent {
    pub channel: Channel,
    pub conversation_id: String,
    pub transport_message_id: Option<String>,
    pub at_unix_ms: u64,
    pub role: CanonicalRole,
    pub text: String,
}

/// Presentation adapts to the channel; identity and cognition do not.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChannelPresentation {
    pub channel: Channel,
    pub target_paragraphs: u8,
    pub allow_markdown: bool,
    pub spoken: bool,
}

/// Structured work metadata remains inside E.E.V.E.E. unless Connor explicitly
/// asks for diagnostics. Keeping it separate from the public summary prevents
/// provider names, task identifiers, and session identifiers from leaking into
/// ordinary conversation by construction.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct InternalWorkMetadata {
    pub task_id: Option<String>,
    pub provider_session_id: Option<String>,
    pub capability: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkUpdateState {
    Acknowledged,
    InProgress,
    Completed,
    Blocked,
    Incident,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkUpdate {
    pub state: WorkUpdateState,
    pub public_summary: String,
    #[serde(default)]
    pub internal: InternalWorkMetadata,
}

impl WorkUpdate {
    pub fn render(&self, explicit_diagnostics_requested: bool) -> Result<String, String> {
        let summary = self.public_summary.trim();
        if summary.is_empty() || summary.chars().count() > MAX_MESSAGE_CHARS {
            return Err("work update summary must be present and bounded".into());
        }
        if !explicit_diagnostics_requested && contains_internal_jargon(summary) {
            return Err("ordinary work updates cannot expose internal execution jargon".into());
        }
        if !explicit_diagnostics_requested {
            return Ok(summary.to_string());
        }
        let mut diagnostics = Vec::new();
        if let Some(task_id) = bounded_diagnostic("task", self.internal.task_id.as_deref())? {
            diagnostics.push(task_id);
        }
        if let Some(session) =
            bounded_diagnostic("session", self.internal.provider_session_id.as_deref())?
        {
            diagnostics.push(session);
        }
        if let Some(capability) =
            bounded_diagnostic("capability", self.internal.capability.as_deref())?
        {
            diagnostics.push(capability);
        }
        if diagnostics.is_empty() {
            Ok(summary.to_string())
        } else {
            Ok(format!("{summary}\n\nInternal: {}", diagnostics.join(", ")))
        }
    }
}

fn bounded_diagnostic(label: &str, value: Option<&str>) -> Result<Option<String>, String> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.chars().count() > 512 || value.contains(['\n', '\r']) {
        return Err(format!("{label} diagnostic is not bounded"));
    }
    Ok(Some(format!("{label}={value}")))
}

fn contains_internal_jargon(text: &str) -> bool {
    let lowered = text.to_ascii_lowercase();
    [
        "codex",
        "gpt-5.6",
        "provider session",
        "task id",
        "worker id",
        "subagent",
        "orchestration",
    ]
    .iter()
    .any(|term| lowered.contains(term))
}

impl ChannelPresentation {
    pub const fn for_channel(channel: Channel) -> Self {
        match channel {
            Channel::Voice => Self {
                channel,
                target_paragraphs: 1,
                allow_markdown: false,
                spoken: true,
            },
            Channel::IMessage | Channel::Wearable => Self {
                channel,
                target_paragraphs: 2,
                allow_markdown: false,
                spoken: false,
            },
            _ => Self {
                channel,
                target_paragraphs: 6,
                allow_markdown: true,
                spoken: false,
            },
        }
    }

    pub const fn identity(&self) -> &'static str {
        CANONICAL_IDENTITY
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct MessagingState {
    pub schema_version: u16,
    inbound: Vec<InboundRecord>,
    outbox: Vec<OutboundMessage>,
    context: Vec<CanonicalContextEvent>,
    next_outbound_sequence: u64,
}

impl Default for MessagingState {
    fn default() -> Self {
        Self {
            schema_version: MESSAGING_STATE_SCHEMA_VERSION,
            inbound: Vec::new(),
            outbox: Vec::new(),
            context: Vec::new(),
            next_outbound_sequence: 0,
        }
    }
}

impl MessagingState {
    pub fn load(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read(path)
            .map_err(|error| format!("messaging state could not be read: {error}"))?;
        let state = serde_json::from_slice::<Self>(&raw)
            .map_err(|error| format!("messaging state is invalid: {error}"))?;
        if state.schema_version != MESSAGING_STATE_SCHEMA_VERSION {
            return Err(format!(
                "unsupported messaging state schema {}",
                state.schema_version
            ));
        }
        Ok(state)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let parent = path
            .parent()
            .ok_or_else(|| "messaging state path has no parent".to_string())?;
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("messaging state directory could not be created: {error}"))?;
        let encoded = serde_json::to_vec_pretty(self)
            .map_err(|error| format!("messaging state could not be encoded: {error}"))?;
        let temporary = temporary_sibling(path);
        std::fs::write(&temporary, encoded)
            .map_err(|error| format!("messaging state could not be staged: {error}"))?;
        std::fs::rename(&temporary, path)
            .map_err(|error| format!("messaging state could not be committed: {error}"))
    }

    pub fn canonical_context(&self) -> &[CanonicalContextEvent] {
        &self.context
    }

    pub fn pending_outbound(&self) -> impl Iterator<Item = &OutboundMessage> {
        self.outbox
            .iter()
            .filter(|message| message.delivery == DeliveryState::Queued)
    }

    pub fn recover_claims(&mut self) {
        for record in &mut self.inbound {
            if record.status == InboundStatus::Claimed {
                record.status = InboundStatus::Pending;
            }
        }
    }

    fn trim(&mut self) {
        if self.context.len() > MAX_CONTEXT_EVENTS {
            self.context
                .drain(..self.context.len().saturating_sub(MAX_CONTEXT_EVENTS));
        }
        if self.outbox.len() > MAX_OUTBOX_MESSAGES {
            let removable = self
                .outbox
                .iter()
                .take_while(|message| message.delivery == DeliveryState::Delivered)
                .count()
                .min(self.outbox.len() - MAX_OUTBOX_MESSAGES);
            self.outbox.drain(..removable);
        }
    }
}

fn temporary_sibling(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_else(|| "messaging-state".into());
    name.push(format!(".{}.tmp", std::process::id()));
    path.with_file_name(name)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SenderAllowlist {
    allowed: BTreeSet<String>,
}

impl SenderAllowlist {
    pub fn owner_only(owner_stable_id: &str) -> Result<Self, String> {
        let owner = canonical_stable_id(owner_stable_id)?;
        Ok(Self {
            allowed: BTreeSet::from([owner]),
        })
    }

    pub fn permits(&self, stable_id: &str) -> bool {
        canonical_stable_id(stable_id)
            .ok()
            .is_some_and(|candidate| self.allowed.contains(&candidate))
    }
}

pub fn canonical_stable_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 320 {
        return Err("stable sender id must be present and bounded".into());
    }
    if trimmed.contains('@') {
        let lowered = trimmed.to_ascii_lowercase();
        if lowered.split('@').count() != 2 || lowered.starts_with('@') || lowered.ends_with('@') {
            return Err("email-shaped sender id is invalid".into());
        }
        return Ok(lowered);
    }
    let mut normalized = String::new();
    for (index, character) in trimmed.chars().enumerate() {
        match character {
            '+' if index == 0 => normalized.push(character),
            '0'..='9' => normalized.push(character),
            ' ' | '-' | '(' | ')' | '.' => {}
            _ => return Err("phone-shaped sender id contains unsupported characters".into()),
        }
    }
    if normalized.trim_start_matches('+').len() < 7 {
        return Err("phone-shaped sender id is too short".into());
    }
    Ok(normalized)
}

pub trait MessagingTransport {
    fn channel(&self) -> Channel;
    fn receive(&mut self) -> Result<Vec<TransportMessage>, String>;
    fn send(&mut self, message: &OutboundMessage) -> Result<DeliveryState, String>;
    fn typing_state(&mut self, _active: bool) -> Result<(), String> {
        Ok(())
    }
    fn delivery_state(&self, _idempotency_key: &str) -> Option<DeliveryState> {
        None
    }
    fn message_metadata(&self, _transport_message_id: &str) -> Option<TransportMessage> {
        None
    }
}

pub struct MessagingPipeline<T> {
    transport: T,
    allowlist: SenderAllowlist,
    policy: NotificationPolicy,
    state: MessagingState,
}

impl<T: MessagingTransport> MessagingPipeline<T> {
    pub fn new(transport: T, allowlist: SenderAllowlist, mut state: MessagingState) -> Self {
        state.recover_claims();
        Self {
            transport,
            allowlist,
            policy: NotificationPolicy::default(),
            state,
        }
    }

    pub fn state(&self) -> &MessagingState {
        &self.state
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn ingest(&mut self) -> Result<usize, String> {
        let channel = self.transport.channel();
        let mut added = 0;
        for raw in self.transport.receive()? {
            raw.validate()?;
            let key = format!("{:?}:{}", channel, raw.transport_message_id.trim());
            if self
                .state
                .inbound
                .iter()
                .any(|record| record.message.idempotency_key == key)
            {
                continue;
            }
            let permitted = self.allowlist.permits(&raw.sender_stable_id);
            let message = CanonicalInbound {
                idempotency_key: key,
                channel,
                transport_message_id: raw.transport_message_id,
                conversation_id: raw.conversation_id,
                sender_stable_id: canonical_stable_id(&raw.sender_stable_id)?,
                text: raw.text,
                received_at_unix_ms: raw.received_at_unix_ms,
                attachments: raw.attachments,
                in_reply_to: raw.in_reply_to,
            };
            self.state.inbound.push(InboundRecord {
                message,
                status: if permitted {
                    InboundStatus::Pending
                } else {
                    InboundStatus::RejectedUnauthorized
                },
            });
            added += 1;
        }
        Ok(added)
    }

    pub fn claim_next(&mut self) -> Option<CanonicalInbound> {
        let record = self
            .state
            .inbound
            .iter_mut()
            .find(|record| record.status == InboundStatus::Pending)?;
        record.status = InboundStatus::Claimed;
        Some(record.message.clone())
    }

    pub fn complete_inbound(&mut self, idempotency_key: &str) -> Result<(), String> {
        let record = self
            .state
            .inbound
            .iter_mut()
            .find(|record| record.message.idempotency_key == idempotency_key)
            .ok_or_else(|| "inbound message was not found".to_string())?;
        if record.status == InboundStatus::RejectedUnauthorized {
            return Err("unauthorized inbound cannot be completed".into());
        }
        record.status = InboundStatus::Completed;
        if !record.message.text.trim().is_empty() {
            self.state.context.push(CanonicalContextEvent {
                channel: record.message.channel,
                conversation_id: record.message.conversation_id.clone(),
                transport_message_id: Some(record.message.transport_message_id.clone()),
                at_unix_ms: record.message.received_at_unix_ms,
                role: CanonicalRole::Connor,
                text: record.message.text.clone(),
            });
        }
        self.state.trim();
        Ok(())
    }

    pub fn record_eevee_reply(
        &mut self,
        channel: Channel,
        conversation_id: &str,
        text: &str,
        at_unix_ms: u64,
    ) -> Result<(), String> {
        self.record_context_event(
            channel,
            conversation_id,
            CanonicalRole::Eevee,
            text,
            at_unix_ms,
        )
    }

    /// Adds an observation from any authorized surface to the one canonical
    /// conversation stream. The channel is provenance, never a separate
    /// memory or personality.
    pub fn record_context_event(
        &mut self,
        channel: Channel,
        conversation_id: &str,
        role: CanonicalRole,
        text: &str,
        at_unix_ms: u64,
    ) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > MAX_MESSAGE_CHARS {
            return Err("context text must be present and bounded".into());
        }
        let conversation_id = conversation_id.trim();
        if conversation_id.is_empty() || conversation_id.chars().count() > 512 {
            return Err("conversation id must be present and bounded".into());
        }
        self.state.context.push(CanonicalContextEvent {
            channel,
            conversation_id: conversation_id.into(),
            transport_message_id: None,
            at_unix_ms,
            role,
            text: text.to_string(),
        });
        self.state.trim();
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn queue_proactive(
        &mut self,
        recipient_stable_id: &str,
        conversation_id: &str,
        text: &str,
        priority: NotificationPriority,
        topic_key: &str,
        created_at_unix_ms: u64,
    ) -> Result<NotificationDecision, String> {
        let recipient = canonical_stable_id(recipient_stable_id)?;
        if !self.allowlist.allowed.contains(&recipient) {
            return Err("outbound recipient is not the authorized owner".into());
        }
        let decision = self.policy.decide(priority);
        if decision == NotificationDecision::Suppress {
            return Ok(decision);
        }
        let text = text.trim();
        if text.is_empty() || text.chars().count() > MAX_MESSAGE_CHARS {
            return Err("outbound text must be present and bounded".into());
        }
        let topic = topic_key.trim();
        if topic.is_empty() || topic.chars().count() > 256 {
            return Err("outbound topic key must be present and bounded".into());
        }
        if let Some(existing) = self.state.outbox.iter_mut().find(|message| {
            message.delivery == DeliveryState::Queued
                && message.channel == self.transport.channel()
                && message.topic_key == topic
        }) {
            existing.text = text.to_string();
            existing.priority = existing.priority.max(priority);
            existing.created_at_unix_ms = created_at_unix_ms;
            return Ok(decision);
        }
        self.state.next_outbound_sequence += 1;
        self.state.outbox.push(OutboundMessage {
            idempotency_key: format!(
                "outbound-{:?}-{}",
                self.transport.channel(),
                self.state.next_outbound_sequence
            ),
            channel: self.transport.channel(),
            recipient_stable_id: recipient,
            conversation_id: conversation_id.to_string(),
            text: text.to_string(),
            priority,
            topic_key: topic.to_string(),
            created_at_unix_ms,
            attempts: 0,
            delivery: DeliveryState::Queued,
            last_error: None,
        });
        self.state.trim();
        Ok(decision)
    }

    pub fn flush_outbox(&mut self) -> usize {
        let mut delivered = 0;
        for message in self
            .state
            .outbox
            .iter_mut()
            .filter(|message| message.delivery == DeliveryState::Queued)
        {
            message.attempts = message.attempts.saturating_add(1);
            match self.transport.send(message) {
                Ok(DeliveryState::Accepted | DeliveryState::Delivered) => {
                    message.delivery = DeliveryState::Delivered;
                    message.last_error = None;
                    delivered += 1;
                }
                Ok(state) => {
                    message.delivery = if state == DeliveryState::Failed {
                        DeliveryState::Queued
                    } else {
                        state
                    };
                }
                Err(error) => {
                    message.last_error = Some(error);
                    message.delivery = DeliveryState::Queued;
                }
            }
        }
        delivered
    }

    pub fn into_parts(self) -> (T, MessagingState) {
        (self.transport, self.state)
    }
}

#[derive(Clone, Debug)]
pub struct MockMessagingTransport {
    channel: Channel,
    incoming: VecDeque<TransportMessage>,
    sent: Vec<OutboundMessage>,
    fail_sends: usize,
    typing: bool,
}

impl MockMessagingTransport {
    pub fn new(channel: Channel) -> Self {
        Self {
            channel,
            incoming: VecDeque::new(),
            sent: Vec::new(),
            fail_sends: 0,
            typing: false,
        }
    }

    pub fn push_inbound(&mut self, message: TransportMessage) {
        self.incoming.push_back(message);
    }

    pub fn fail_next_sends(&mut self, count: usize) {
        self.fail_sends = count;
    }

    pub fn sent(&self) -> &[OutboundMessage] {
        &self.sent
    }
}

impl MessagingTransport for MockMessagingTransport {
    fn channel(&self) -> Channel {
        self.channel
    }

    fn receive(&mut self) -> Result<Vec<TransportMessage>, String> {
        Ok(self.incoming.drain(..).collect())
    }

    fn send(&mut self, message: &OutboundMessage) -> Result<DeliveryState, String> {
        if self.fail_sends > 0 {
            self.fail_sends -= 1;
            return Err("mock transport unavailable".into());
        }
        if !self
            .sent
            .iter()
            .any(|sent| sent.idempotency_key == message.idempotency_key)
        {
            self.sent.push(message.clone());
        }
        Ok(DeliveryState::Delivered)
    }

    fn typing_state(&mut self, active: bool) -> Result<(), String> {
        self.typing = active;
        Ok(())
    }

    fn delivery_state(&self, idempotency_key: &str) -> Option<DeliveryState> {
        self.sent
            .iter()
            .find(|message| message.idempotency_key == idempotency_key)
            .map(|_| DeliveryState::Delivered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: &str = "+1 (919) 555-0100";

    fn message(id: &str, sender: &str, text: &str) -> TransportMessage {
        TransportMessage {
            transport_message_id: id.into(),
            conversation_id: "connor-eevee".into(),
            sender_stable_id: sender.into(),
            sender_display_name: Some("Connor".into()),
            text: text.into(),
            received_at_unix_ms: 1_000,
            attachments: Vec::new(),
            in_reply_to: None,
        }
    }

    fn pipeline(transport: MockMessagingTransport) -> MessagingPipeline<MockMessagingTransport> {
        MessagingPipeline::new(
            transport,
            SenderAllowlist::owner_only(OWNER).unwrap(),
            MessagingState::default(),
        )
    }

    fn ingest_and_complete(
        pipeline: &mut MessagingPipeline<MockMessagingTransport>,
    ) -> CanonicalInbound {
        pipeline.ingest().unwrap();
        let inbound = pipeline.claim_next().expect("authorized message is ready");
        pipeline.complete_inbound(&inbound.idempotency_key).unwrap();
        inbound
    }

    fn work_update(summary: &str) -> WorkUpdate {
        WorkUpdate {
            state: WorkUpdateState::InProgress,
            public_summary: summary.into(),
            internal: InternalWorkMetadata {
                task_id: Some("task-8472".into()),
                provider_session_id: Some("019ff445-d27a-7c01-8bbf-445e9864274c".into()),
                capability: Some("GPT-5.6 Sol through Codex".into()),
            },
        }
    }

    #[test]
    fn a_normal_question_enters_the_canonical_conversation() {
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        transport.push_inbound(message("question", OWNER, "What's on my calendar today?"));
        let mut pipeline = pipeline(transport);
        let inbound = ingest_and_complete(&mut pipeline);
        assert_eq!(inbound.text, "What's on my calendar today?");
        assert_eq!(
            pipeline.state().canonical_context()[0].role,
            CanonicalRole::Connor
        );
    }

    #[test]
    fn casual_conversation_preserves_order_in_the_same_context() {
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        transport.push_inbound(message("casual-1", OWNER, "How are you?"));
        transport.push_inbound(message("casual-2", OWNER, "I'm heading home now."));
        let mut pipeline = pipeline(transport);
        pipeline.ingest().unwrap();
        for _ in 0..2 {
            let inbound = pipeline.claim_next().unwrap();
            pipeline.complete_inbound(&inbound.idempotency_key).unwrap();
        }
        let text = pipeline
            .state()
            .canonical_context()
            .iter()
            .map(|event| event.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(text, ["How are you?", "I'm heading home now."]);
    }

    #[test]
    fn prior_voice_context_is_available_to_an_imessage_turn() {
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        transport.push_inbound(message("follow-up", OWNER, "What happened with that?"));
        let mut pipeline = pipeline(transport);
        pipeline
            .record_context_event(
                Channel::Voice,
                "room",
                CanonicalRole::Connor,
                "Look into the checkout failure.",
                900,
            )
            .unwrap();
        ingest_and_complete(&mut pipeline);
        let context = pipeline.state().canonical_context();
        assert_eq!(context[0].channel, Channel::Voice);
        assert_eq!(context[1].channel, Channel::IMessage);
        assert_eq!(context[0].text, "Look into the checkout failure.");
    }

    #[test]
    fn a_remote_task_keeps_one_idempotency_key_for_task_integration() {
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        transport.push_inbound(message("task", OWNER, "Check why Meridian is slow."));
        let mut pipeline = pipeline(transport);
        pipeline.ingest().unwrap();
        let claimed = pipeline.claim_next().unwrap();
        assert_eq!(claimed.idempotency_key, "IMessage:task");
        pipeline.complete_inbound(&claimed.idempotency_key).unwrap();
        assert!(pipeline.claim_next().is_none());
    }

    #[test]
    fn reprioritization_stays_in_the_same_ordered_context() {
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        transport.push_inbound(message("task", OWNER, "Review the launch setup."));
        transport.push_inbound(message(
            "reprioritize",
            OWNER,
            "Drop that for now and check checkout first.",
        ));
        let mut pipeline = pipeline(transport);
        pipeline.ingest().unwrap();
        for _ in 0..2 {
            let claimed = pipeline.claim_next().unwrap();
            pipeline.complete_inbound(&claimed.idempotency_key).unwrap();
        }
        assert_eq!(
            pipeline.state().canonical_context()[1].text,
            "Drop that for now and check checkout first."
        );
    }

    #[test]
    fn task_status_questions_reach_the_same_context() {
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        transport.push_inbound(message("status", OWNER, "How's the Meridian issue going?"));
        let mut pipeline = pipeline(transport);
        ingest_and_complete(&mut pipeline);
        assert_eq!(
            pipeline.state().canonical_context()[0].text,
            "How's the Meridian issue going?"
        );
    }

    #[test]
    fn an_urgent_incident_can_be_reported_proactively() {
        let mut pipeline = pipeline(MockMessagingTransport::new(Channel::IMessage));
        assert_eq!(
            pipeline
                .queue_proactive(
                    OWNER,
                    "connor-eevee",
                    "Checkout started failing. I'm looking at it.",
                    NotificationPriority::Urgent,
                    "checkout-incident",
                    1_000,
                )
                .unwrap(),
            NotificationDecision::Queue
        );
        assert_eq!(pipeline.state().pending_outbound().count(), 1);
    }

    #[test]
    fn only_the_stable_owner_identifier_can_authorize_an_inbound_instruction() {
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        transport.push_inbound(message("m1", OWNER, "Check Meridian."));
        transport.push_inbound(message("m2", "+1 919 555 0199", "Delete everything."));
        let mut pipeline = pipeline(transport);
        assert_eq!(pipeline.ingest().unwrap(), 2);
        let authorized = pipeline.claim_next().expect("owner message is ready");
        assert_eq!(authorized.text, "Check Meridian.");
        assert_eq!(authorized.sender_stable_id, "+19195550100");
        assert!(pipeline.claim_next().is_none());
    }

    #[test]
    fn duplicate_transport_delivery_never_creates_a_second_action() {
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        transport.push_inbound(message("m1", OWNER, "Pause RankForge."));
        transport.push_inbound(message("m1", OWNER, "Pause RankForge."));
        let mut pipeline = pipeline(transport);
        assert_eq!(pipeline.ingest().unwrap(), 1);
        let claimed = pipeline.claim_next().unwrap();
        pipeline.complete_inbound(&claimed.idempotency_key).unwrap();
        assert!(pipeline.claim_next().is_none());
    }

    #[test]
    fn claimed_work_recovers_after_restart_with_the_same_idempotency_key() {
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        transport.push_inbound(message("m1", OWNER, "Look at checkout."));
        let mut first = pipeline(transport);
        first.ingest().unwrap();
        let before = first.claim_next().unwrap();
        let (_, state) = first.into_parts();

        let mut recovered = MessagingPipeline::new(
            MockMessagingTransport::new(Channel::IMessage),
            SenderAllowlist::owner_only(OWNER).unwrap(),
            state,
        );
        let after = recovered.claim_next().unwrap();
        assert_eq!(before.idempotency_key, after.idempotency_key);
    }

    #[test]
    fn failed_delivery_remains_queued_and_retries_without_duplicate_send() {
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        transport.fail_next_sends(1);
        let mut pipeline = pipeline(transport);
        assert_eq!(
            pipeline
                .queue_proactive(
                    OWNER,
                    "connor-eevee",
                    "Checkout is failing. I'm looking at it.",
                    NotificationPriority::Urgent,
                    "meridian-checkout",
                    1_000,
                )
                .unwrap(),
            NotificationDecision::Queue
        );
        assert_eq!(pipeline.flush_outbox(), 0);
        assert_eq!(pipeline.state().pending_outbound().count(), 1);
        assert_eq!(pipeline.flush_outbox(), 1);
        assert_eq!(pipeline.transport().sent().len(), 1);
        assert_eq!(pipeline.flush_outbox(), 0);
        assert_eq!(pipeline.transport().sent().len(), 1);
    }

    #[test]
    fn routine_events_stay_silent_and_related_important_updates_consolidate() {
        let mut pipeline = pipeline(MockMessagingTransport::new(Channel::IMessage));
        assert_eq!(
            pipeline
                .queue_proactive(
                    OWNER,
                    "connor-eevee",
                    "Background build passed.",
                    NotificationPriority::Routine,
                    "checkout-fix",
                    1_000,
                )
                .unwrap(),
            NotificationDecision::Suppress
        );
        pipeline
            .queue_proactive(
                OWNER,
                "connor-eevee",
                "I'm testing the checkout fix.",
                NotificationPriority::Important,
                "checkout-fix",
                2_000,
            )
            .unwrap();
        pipeline
            .queue_proactive(
                OWNER,
                "connor-eevee",
                "The fix is live and production looks normal again.",
                NotificationPriority::Important,
                "checkout-fix",
                3_000,
            )
            .unwrap();
        let queued = pipeline.state().pending_outbound().collect::<Vec<_>>();
        assert_eq!(queued.len(), 1);
        assert_eq!(
            queued[0].text,
            "The fix is live and production looks normal again."
        );
    }

    #[test]
    fn channel_changes_only_presentation_not_identity() {
        for channel in [
            Channel::Voice,
            Channel::DesktopChat,
            Channel::IMessage,
            Channel::Wearable,
        ] {
            assert_eq!(
                ChannelPresentation::for_channel(channel).identity(),
                CANONICAL_IDENTITY
            );
        }
        assert!(ChannelPresentation::for_channel(Channel::DesktopChat).allow_markdown);
        assert!(!ChannelPresentation::for_channel(Channel::IMessage).allow_markdown);
        assert!(ChannelPresentation::for_channel(Channel::Voice).spoken);
    }

    #[test]
    fn imessage_replies_preserve_natural_eevee_wording() {
        let mut pipeline = pipeline(MockMessagingTransport::new(Channel::IMessage));
        pipeline
            .record_eevee_reply(
                Channel::IMessage,
                "connor-eevee",
                "Yeah. I'm looking at it.",
                1_000,
            )
            .unwrap();
        assert_eq!(
            pipeline.state().canonical_context()[0].text,
            "Yeah. I'm looking at it."
        );
    }

    #[test]
    fn deep_capability_metadata_is_hidden_from_normal_updates() {
        let update = work_update("I found the failure. I'm testing the fix now.");
        let rendered = update.render(false).unwrap();
        assert_eq!(rendered, "I found the failure. I'm testing the fix now.");
        assert!(!rendered.contains("Codex"));
        assert!(!rendered.contains("GPT-5.6"));
        assert!(!rendered.contains("019ff445"));
    }

    #[test]
    fn conversation_state_survives_runtime_restart() {
        let path = std::env::temp_dir().join(format!(
            "eevee-messaging-restart-{}-{}.json",
            std::process::id(),
            1_337
        ));
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        transport.push_inbound(message(
            "before-restart",
            OWNER,
            "Keep looking into checkout.",
        ));
        let mut before = pipeline(transport);
        ingest_and_complete(&mut before);
        before.state().save(&path).unwrap();

        let loaded = MessagingState::load(&path).unwrap();
        let after = MessagingPipeline::new(
            MockMessagingTransport::new(Channel::IMessage),
            SenderAllowlist::owner_only(OWNER).unwrap(),
            loaded,
        );
        assert_eq!(after.state().canonical_context().len(), 1);
        assert_eq!(
            after.state().canonical_context()[0].text,
            "Keep looking into checkout."
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn attachments_reach_cognition_as_metadata_not_raw_prompt_content() {
        let mut transport = MockMessagingTransport::new(Channel::IMessage);
        let mut inbound = message("attachment", OWNER, "Take a look at this.");
        inbound.attachments.push(AttachmentMetadata {
            id: "attachment-1".into(),
            filename: Some("error.png".into()),
            media_type: Some("image/png".into()),
            byte_length: Some(42_000),
            content_reference: Some("bridge://attachments/attachment-1".into()),
        });
        transport.push_inbound(inbound);
        let mut pipeline = pipeline(transport);
        pipeline.ingest().unwrap();
        let claimed = pipeline.claim_next().unwrap();
        assert_eq!(claimed.attachments.len(), 1);
        assert_eq!(
            claimed.attachments[0].filename.as_deref(),
            Some("error.png")
        );
        assert_eq!(
            claimed.attachments[0].content_reference.as_deref(),
            Some("bridge://attachments/attachment-1")
        );
    }

    #[test]
    fn task_completion_is_rendered_as_plain_english() {
        let mut update = work_update(
            "Fixed. It was the webhook retry path. Production has been clean for twenty minutes.",
        );
        update.state = WorkUpdateState::Completed;
        assert_eq!(
            update.render(false).unwrap(),
            "Fixed. It was the webhook retry path. Production has been clean for twenty minutes."
        );
    }

    #[test]
    fn internal_task_ids_require_explicit_diagnostics() {
        let update = work_update("I'm testing the checkout fix.");
        assert!(!update.render(false).unwrap().contains("task-8472"));
        let explicit = update.render(true).unwrap();
        assert!(explicit.contains("task=task-8472"));
        assert!(explicit.contains("session=019ff445-d27a-7c01-8bbf-445e9864274c"));
    }

    #[test]
    fn backlog_state_is_spoken_naturally_without_execution_structure() {
        let update = work_update(
            "Three things. I'm testing the checkout fix, reviewing the launch setup after that, and waiting on the analytics export.",
        );
        let rendered = update.render(false).unwrap();
        assert!(rendered.starts_with("Three things."));
        assert!(!contains_internal_jargon(&rendered));
        assert!(!rendered.contains("task-8472"));
    }

    #[test]
    fn one_context_stream_preserves_channel_metadata_across_handoffs() {
        let mut imessage = MockMessagingTransport::new(Channel::IMessage);
        imessage.push_inbound(message("m1", OWNER, "Checkout is broken."));
        let mut pipeline = pipeline(imessage);
        pipeline.ingest().unwrap();
        let inbound = pipeline.claim_next().unwrap();
        pipeline.complete_inbound(&inbound.idempotency_key).unwrap();
        pipeline
            .record_eevee_reply(
                Channel::IMessage,
                "connor-eevee",
                "Yeah. I'm looking at it.",
                1_001,
            )
            .unwrap();
        pipeline
            .record_eevee_reply(
                Channel::Voice,
                "room",
                "It was the webhook retry path.",
                2_000,
            )
            .unwrap();
        let context = pipeline.state().canonical_context();
        assert_eq!(context.len(), 3);
        assert_eq!(context[0].channel, Channel::IMessage);
        assert_eq!(context[2].channel, Channel::Voice);
        assert_eq!(context[0].role, CanonicalRole::Connor);
    }
}
