//! One channel-neutral entry to E.E.V.E.E.'s conversational Presence.
//!
//! Text, ambient voice, push-to-talk, and remote messages retain their channel
//! metadata, but they do not select separate cognition or identities. The
//! provider route is internal runtime state and never appears in owner text.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use eevee_intelligence::conversation::{
    ConversationError, ConversationTurn, ConversationalProvider, ConversationalProviderStatus,
    PresenceResponse,
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PresenceProviderRoute {
    Primary,
    ReasoningFallback,
    CompatibilityFallback,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct PresenceIngressReceipt {
    pub response: PresenceResponse,
    pub route: PresenceProviderRoute,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PresenceIngressPolicy {
    pub allow_reasoning_fallback: bool,
    pub allow_compatibility_fallback: bool,
}

impl Default for PresenceIngressPolicy {
    fn default() -> Self {
        Self {
            allow_reasoning_fallback: true,
            allow_compatibility_fallback: true,
        }
    }
}

pub(crate) struct ConversationIngress {
    primary: Arc<dyn ConversationalProvider>,
    reasoning_fallback: Option<Arc<dyn ConversationalProvider>>,
    compatibility: Option<Arc<dyn ConversationalProvider>>,
    policy: PresenceIngressPolicy,
    session_routes: Mutex<BTreeMap<String, PresenceProviderRoute>>,
}

impl ConversationIngress {
    pub(crate) fn new(
        primary: Arc<dyn ConversationalProvider>,
        reasoning_fallback: Option<Arc<dyn ConversationalProvider>>,
        compatibility: Option<Arc<dyn ConversationalProvider>>,
        policy: PresenceIngressPolicy,
    ) -> Self {
        Self {
            primary,
            reasoning_fallback,
            compatibility,
            policy,
            session_routes: Mutex::new(BTreeMap::new()),
        }
    }

    pub(crate) async fn submit(
        &self,
        turn: ConversationTurn,
    ) -> Result<PresenceIngressReceipt, ConversationError> {
        turn.validate()?;
        let session_id = turn.session_id.clone();
        let pinned = self
            .session_routes
            .lock()
            .expect("presence session route lock")
            .get(&session_id)
            .copied();
        let (response, route) = match pinned {
            Some(PresenceProviderRoute::Primary) => {
                match self.primary.respond(turn.clone()).await {
                    Ok(response) => (response, PresenceProviderRoute::Primary),
                    Err(error) => {
                        let reason = recoverable_provider_failure(error)?;
                        self.submit_unpinned_fallback(
                            turn,
                            format!("pinned session failed forward: {reason}"),
                        )
                        .await?
                    }
                }
            }
            Some(PresenceProviderRoute::ReasoningFallback) => {
                let mut reasons = Vec::new();
                match self.reasoning_fallback.as_ref() {
                    Some(provider) => match provider.status() {
                        ConversationalProviderStatus::Ready { .. } => {
                            match provider.respond(turn.clone()).await {
                                Ok(response) => {
                                    (response, PresenceProviderRoute::ReasoningFallback)
                                }
                                Err(error) => {
                                    reasons.push(format!(
                                        "pinned reasoning fallback: {}",
                                        recoverable_provider_failure(error)?
                                    ));
                                    self.submit_compatibility_fallback(turn, reasons).await?
                                }
                            }
                        }
                        ConversationalProviderStatus::Unavailable { reason } => {
                            reasons.push(format!("pinned reasoning fallback: {reason}"));
                            self.submit_compatibility_fallback(turn, reasons).await?
                        }
                    },
                    None => {
                        reasons
                            .push("pinned reasoning fallback is no longer configured".to_string());
                        self.submit_compatibility_fallback(turn, reasons).await?
                    }
                }
            }
            Some(PresenceProviderRoute::CompatibilityFallback) => {
                let provider = self.compatibility.as_ref().ok_or_else(|| {
                    ConversationError::Unavailable(
                        "the pinned compatibility provider is no longer configured".into(),
                    )
                })?;
                (
                    provider.respond(turn).await?,
                    PresenceProviderRoute::CompatibilityFallback,
                )
            }
            None => match self.primary.status() {
                ConversationalProviderStatus::Ready { .. } => {
                    match self.primary.respond(turn.clone()).await {
                        Ok(response) => (response, PresenceProviderRoute::Primary),
                        Err(
                            ConversationError::Unavailable(reason)
                            | ConversationError::Request(reason)
                            | ConversationError::InvalidResponse(reason),
                        ) => self.submit_unpinned_fallback(turn, reason).await?,
                        Err(error) => return Err(error),
                    }
                }
                ConversationalProviderStatus::Unavailable { reason } => {
                    self.submit_unpinned_fallback(turn, reason).await?
                }
            },
        };
        if response.session_id != session_id {
            return Err(ConversationError::InvalidResponse(
                "provider changed the authoritative conversation session id".into(),
            ));
        }
        self.session_routes
            .lock()
            .expect("presence session route lock")
            .insert(session_id, route);
        Ok(PresenceIngressReceipt { response, route })
    }

    async fn submit_unpinned_fallback(
        &self,
        turn: ConversationTurn,
        primary_reason: String,
    ) -> Result<(PresenceResponse, PresenceProviderRoute), ConversationError> {
        let mut reasons = vec![format!("local primary: {primary_reason}")];
        if self.policy.allow_reasoning_fallback
            && let Some(provider) = &self.reasoning_fallback
        {
            match provider.status() {
                ConversationalProviderStatus::Ready { .. } => {
                    match provider.respond(turn.clone()).await {
                        Ok(response) => {
                            return Ok((response, PresenceProviderRoute::ReasoningFallback));
                        }
                        Err(
                            ConversationError::Unavailable(reason)
                            | ConversationError::Request(reason)
                            | ConversationError::InvalidResponse(reason),
                        ) => reasons.push(format!("reasoning fallback: {reason}")),
                        Err(error) => return Err(error),
                    }
                }
                ConversationalProviderStatus::Unavailable { reason } => {
                    reasons.push(format!("reasoning fallback: {reason}"));
                }
            }
        }
        self.submit_compatibility_fallback(turn, reasons).await
    }

    async fn submit_compatibility_fallback(
        &self,
        turn: ConversationTurn,
        mut reasons: Vec<String>,
    ) -> Result<(PresenceResponse, PresenceProviderRoute), ConversationError> {
        if self.policy.allow_compatibility_fallback
            && let Some(provider) = &self.compatibility
        {
            match provider.status() {
                ConversationalProviderStatus::Ready { .. } => {
                    return provider
                        .respond(turn)
                        .await
                        .map(|response| (response, PresenceProviderRoute::CompatibilityFallback));
                }
                ConversationalProviderStatus::Unavailable { reason } => {
                    reasons.push(format!("compatibility fallback: {reason}"));
                }
            }
        }
        Err(ConversationError::Unavailable(format!(
            "no conversational Presence provider is available ({})",
            reasons.join("; ")
        )))
    }

    pub(crate) async fn interrupt(&self, session_id: &str) -> Result<(), ConversationError> {
        let route = self
            .session_routes
            .lock()
            .expect("presence session route lock")
            .get(session_id)
            .copied();
        match route {
            Some(PresenceProviderRoute::CompatibilityFallback) => {
                self.compatibility
                    .as_ref()
                    .ok_or_else(|| {
                        ConversationError::Unavailable(
                            "the pinned compatibility provider is no longer configured".into(),
                        )
                    })?
                    .interrupt(session_id)
                    .await
            }
            Some(PresenceProviderRoute::ReasoningFallback) => {
                self.reasoning_fallback
                    .as_ref()
                    .ok_or_else(|| {
                        ConversationError::Unavailable(
                            "the pinned reasoning fallback is no longer configured".into(),
                        )
                    })?
                    .interrupt(session_id)
                    .await
            }
            Some(PresenceProviderRoute::Primary) | None => self.primary.interrupt(session_id).await,
        }
    }

    pub(crate) async fn close(&self, session_id: &str) -> Result<(), ConversationError> {
        let route = self
            .session_routes
            .lock()
            .expect("presence session route lock")
            .remove(session_id);
        match route {
            Some(PresenceProviderRoute::CompatibilityFallback) => {
                self.compatibility
                    .as_ref()
                    .ok_or_else(|| {
                        ConversationError::Unavailable(
                            "the pinned compatibility provider is no longer configured".into(),
                        )
                    })?
                    .close(session_id)
                    .await
            }
            Some(PresenceProviderRoute::ReasoningFallback) => {
                self.reasoning_fallback
                    .as_ref()
                    .ok_or_else(|| {
                        ConversationError::Unavailable(
                            "the pinned reasoning fallback is no longer configured".into(),
                        )
                    })?
                    .close(session_id)
                    .await
            }
            Some(PresenceProviderRoute::Primary) | None => self.primary.close(session_id).await,
        }
    }
}

fn recoverable_provider_failure(error: ConversationError) -> Result<String, ConversationError> {
    match error {
        ConversationError::Unavailable(reason) => Ok(format!("unavailable: {reason}")),
        ConversationError::Request(reason) => Ok(format!("request failed: {reason}")),
        ConversationError::InvalidResponse(reason) => Ok(format!("invalid response: {reason}")),
        error => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use eevee_intelligence::conversation::{
        ConversationChannel, ConversationalProviderStatus, RoutingHint,
    };
    use std::collections::VecDeque;

    struct FakeProvider {
        status: ConversationalProviderStatus,
        label: &'static str,
        sessions: Mutex<Vec<String>>,
        turns: Mutex<Vec<ConversationTurn>>,
    }

    #[async_trait]
    impl ConversationalProvider for FakeProvider {
        fn status(&self) -> ConversationalProviderStatus {
            self.status.clone()
        }

        async fn respond(
            &self,
            turn: ConversationTurn,
        ) -> Result<PresenceResponse, ConversationError> {
            self.sessions.lock().unwrap().push(turn.session_id.clone());
            self.turns.lock().unwrap().push(turn.clone());
            Ok(PresenceResponse {
                session_id: turn.session_id,
                turn_id: turn.turn_id,
                speak: format!("{} response", self.label),
                display: String::new(),
                intent: None,
                routing_hint: RoutingHint::StayLocal,
                confidence_basis_points: 9_000,
            })
        }

        async fn interrupt(&self, session_id: &str) -> Result<(), ConversationError> {
            self.sessions
                .lock()
                .unwrap()
                .push(format!("interrupt:{session_id}"));
            Ok(())
        }
    }

    fn provider(label: &'static str, status: ConversationalProviderStatus) -> Arc<FakeProvider> {
        Arc::new(FakeProvider {
            status,
            label,
            sessions: Mutex::new(Vec::new()),
            turns: Mutex::new(Vec::new()),
        })
    }

    struct ScriptedProvider {
        status: ConversationalProviderStatus,
        turns: Mutex<Vec<ConversationTurn>>,
        outcomes: Mutex<VecDeque<Result<&'static str, ConversationError>>>,
    }

    #[async_trait]
    impl ConversationalProvider for ScriptedProvider {
        fn status(&self) -> ConversationalProviderStatus {
            self.status.clone()
        }

        async fn respond(
            &self,
            turn: ConversationTurn,
        ) -> Result<PresenceResponse, ConversationError> {
            self.turns.lock().unwrap().push(turn.clone());
            let label = self
                .outcomes
                .lock()
                .unwrap()
                .pop_front()
                .expect("scripted provider outcome")?;
            Ok(PresenceResponse {
                session_id: turn.session_id,
                turn_id: turn.turn_id,
                speak: format!("{label} response"),
                display: String::new(),
                intent: None,
                routing_hint: RoutingHint::StayLocal,
                confidence_basis_points: 9_000,
            })
        }

        async fn interrupt(&self, _session_id: &str) -> Result<(), ConversationError> {
            Ok(())
        }
    }

    fn scripted_provider(
        outcomes: Vec<Result<&'static str, ConversationError>>,
    ) -> Arc<ScriptedProvider> {
        Arc::new(ScriptedProvider {
            status: ConversationalProviderStatus::Ready {
                model: "scripted-primary".into(),
                weights_sha256: "d".repeat(64),
            },
            turns: Mutex::new(Vec::new()),
            outcomes: Mutex::new(outcomes.into()),
        })
    }

    fn turn(channel: ConversationChannel, turn_id: &str) -> ConversationTurn {
        ConversationTurn {
            session_id: "one-session".into(),
            turn_id: turn_id.into(),
            channel,
            utterance: "Hello".into(),
            context: Vec::new(),
            available_capability_ids: Vec::new(),
        }
    }

    #[tokio::test]
    async fn text_and_voice_share_one_primary_session_and_provider() {
        let primary = provider(
            "primary",
            ConversationalProviderStatus::Ready {
                model: eevee_intelligence::DEFAULT_PRIMARY_MODEL.into(),
                weights_sha256: "a".repeat(64),
            },
        );
        let fallback = provider(
            "fallback",
            ConversationalProviderStatus::Ready {
                model: "compatibility".into(),
                weights_sha256: "b".repeat(64),
            },
        );
        let ingress = ConversationIngress::new(
            primary.clone(),
            Some(fallback.clone()),
            None,
            PresenceIngressPolicy::default(),
        );
        assert_eq!(
            ingress
                .submit(turn(ConversationChannel::Text, "turn-1"))
                .await
                .unwrap()
                .route,
            PresenceProviderRoute::Primary
        );
        assert_eq!(
            ingress
                .submit(turn(ConversationChannel::Voice, "turn-2"))
                .await
                .unwrap()
                .route,
            PresenceProviderRoute::Primary
        );
        assert_eq!(
            primary.sessions.lock().unwrap().as_slice(),
            ["one-session", "one-session"]
        );
        assert!(fallback.sessions.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn fallback_is_explicit_and_pinned_for_session_continuity() {
        let primary = provider(
            "primary",
            ConversationalProviderStatus::Unavailable {
                reason: "not installed".into(),
            },
        );
        let fallback = provider(
            "fallback",
            ConversationalProviderStatus::Ready {
                model: "compatibility".into(),
                weights_sha256: "b".repeat(64),
            },
        );
        let ingress = ConversationIngress::new(
            primary,
            Some(fallback.clone()),
            None,
            PresenceIngressPolicy {
                allow_reasoning_fallback: true,
                allow_compatibility_fallback: true,
            },
        );
        let receipt = ingress
            .submit(turn(ConversationChannel::Text, "turn-1"))
            .await
            .unwrap();
        assert_eq!(receipt.route, PresenceProviderRoute::ReasoningFallback);
        assert_eq!(receipt.response.speak, "fallback response");
        ingress.interrupt("one-session").await.unwrap();
        assert!(
            fallback
                .sessions
                .lock()
                .unwrap()
                .contains(&"interrupt:one-session".into())
        );
    }

    #[tokio::test]
    async fn unavailable_primary_fails_closed_when_fallback_is_disabled() {
        let primary = provider(
            "primary",
            ConversationalProviderStatus::Unavailable {
                reason: "not installed".into(),
            },
        );
        let ingress = ConversationIngress::new(
            primary,
            None,
            None,
            PresenceIngressPolicy {
                allow_reasoning_fallback: false,
                allow_compatibility_fallback: false,
            },
        );
        assert!(matches!(
            ingress
                .submit(turn(ConversationChannel::Text, "turn-1"))
                .await,
            Err(ConversationError::Unavailable(_))
        ));
    }

    #[tokio::test]
    async fn first_turn_transport_failure_can_use_explicit_fallback() {
        struct FailingProvider;
        #[async_trait]
        impl ConversationalProvider for FailingProvider {
            fn status(&self) -> ConversationalProviderStatus {
                ConversationalProviderStatus::Ready {
                    model: "primary".into(),
                    weights_sha256: "a".repeat(64),
                }
            }
            async fn respond(
                &self,
                _turn: ConversationTurn,
            ) -> Result<PresenceResponse, ConversationError> {
                Err(ConversationError::Request("connection dropped".into()))
            }
            async fn interrupt(&self, _session_id: &str) -> Result<(), ConversationError> {
                Ok(())
            }
        }
        let fallback = provider(
            "fallback",
            ConversationalProviderStatus::Ready {
                model: "compatibility".into(),
                weights_sha256: "b".repeat(64),
            },
        );
        let ingress = ConversationIngress::new(
            Arc::new(FailingProvider),
            Some(fallback),
            None,
            PresenceIngressPolicy::default(),
        );
        assert_eq!(
            ingress
                .submit(turn(ConversationChannel::Text, "turn-1"))
                .await
                .unwrap()
                .route,
            PresenceProviderRoute::ReasoningFallback
        );
    }

    #[tokio::test]
    async fn pinned_primary_failure_fails_forward_without_restarting_session() {
        let primary = scripted_provider(vec![
            Ok("primary"),
            Err(ConversationError::InvalidResponse(
                "response omitted speak".into(),
            )),
        ]);
        let reasoning = provider(
            "reasoning",
            ConversationalProviderStatus::Ready {
                model: "reasoning".into(),
                weights_sha256: "b".repeat(64),
            },
        );
        let ingress = ConversationIngress::new(
            primary.clone(),
            Some(reasoning.clone()),
            None,
            PresenceIngressPolicy::default(),
        );

        assert_eq!(
            ingress
                .submit(turn(ConversationChannel::Text, "turn-1"))
                .await
                .unwrap()
                .route,
            PresenceProviderRoute::Primary
        );
        let mut failed_forward_turn = turn(ConversationChannel::Voice, "turn-2");
        failed_forward_turn.utterance = "Continue the same work".into();
        failed_forward_turn.available_capability_ids = vec!["project.inspect".into()];
        let receipt = ingress.submit(failed_forward_turn.clone()).await.unwrap();
        assert_eq!(receipt.route, PresenceProviderRoute::ReasoningFallback);
        assert_eq!(receipt.response.session_id, "one-session");
        assert_eq!(
            reasoning.turns.lock().unwrap().as_slice(),
            [failed_forward_turn]
        );

        assert_eq!(
            ingress
                .submit(turn(ConversationChannel::Text, "turn-3"))
                .await
                .unwrap()
                .route,
            PresenceProviderRoute::ReasoningFallback
        );
        assert_eq!(primary.turns.lock().unwrap().len(), 2);
        assert_eq!(reasoning.turns.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn unpinned_invalid_primary_response_uses_reasoning_fallback() {
        let primary = scripted_provider(vec![Err(ConversationError::InvalidResponse(
            "malformed structured output".into(),
        ))]);
        let reasoning = provider(
            "reasoning",
            ConversationalProviderStatus::Ready {
                model: "reasoning".into(),
                weights_sha256: "b".repeat(64),
            },
        );
        let ingress = ConversationIngress::new(
            primary,
            Some(reasoning),
            None,
            PresenceIngressPolicy::default(),
        );

        assert_eq!(
            ingress
                .submit(turn(ConversationChannel::Text, "turn-1"))
                .await
                .unwrap()
                .route,
            PresenceProviderRoute::ReasoningFallback
        );
    }

    #[tokio::test]
    async fn pinned_reasoning_failure_fails_forward_to_compatibility() {
        let primary = provider(
            "primary",
            ConversationalProviderStatus::Unavailable {
                reason: "local service is down".into(),
            },
        );
        let reasoning = scripted_provider(vec![
            Ok("reasoning"),
            Err(ConversationError::Request("provider disconnected".into())),
        ]);
        let compatibility = provider(
            "compatibility",
            ConversationalProviderStatus::Ready {
                model: "legacy-compatibility".into(),
                weights_sha256: "c".repeat(64),
            },
        );
        let ingress = ConversationIngress::new(
            primary,
            Some(reasoning),
            Some(compatibility.clone()),
            PresenceIngressPolicy::default(),
        );

        assert_eq!(
            ingress
                .submit(turn(ConversationChannel::Text, "turn-1"))
                .await
                .unwrap()
                .route,
            PresenceProviderRoute::ReasoningFallback
        );
        let second_turn = turn(ConversationChannel::Voice, "turn-2");
        assert_eq!(
            ingress.submit(second_turn.clone()).await.unwrap().route,
            PresenceProviderRoute::CompatibilityFallback
        );
        assert_eq!(
            compatibility.turns.lock().unwrap().as_slice(),
            [second_turn]
        );
    }

    #[tokio::test]
    async fn compatibility_is_used_only_after_local_and_reasoning_are_unavailable() {
        let primary = provider(
            "local",
            ConversationalProviderStatus::Unavailable {
                reason: "local service is down".into(),
            },
        );
        let reasoning = provider(
            "reasoning",
            ConversationalProviderStatus::Unavailable {
                reason: "reasoning provider is down".into(),
            },
        );
        let compatibility = provider(
            "compatibility",
            ConversationalProviderStatus::Ready {
                model: "legacy-compatibility".into(),
                weights_sha256: "c".repeat(64),
            },
        );
        let ingress = ConversationIngress::new(
            primary,
            Some(reasoning),
            Some(compatibility.clone()),
            PresenceIngressPolicy::default(),
        );

        let receipt = ingress
            .submit(turn(ConversationChannel::Text, "turn-1"))
            .await
            .unwrap();
        assert_eq!(receipt.route, PresenceProviderRoute::CompatibilityFallback);
        assert_eq!(receipt.response.speak, "compatibility response");
        assert_eq!(
            compatibility.sessions.lock().unwrap().as_slice(),
            ["one-session"]
        );
    }
}
