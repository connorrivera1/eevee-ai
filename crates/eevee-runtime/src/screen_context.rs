//! Privacy-bounded working context for the screen in front of Connor.
//!
//! This is working memory, not a screenshot archive. The desktop supplies
//! bounded Accessibility facts and, only while following a manual UI
//! walkthrough, an occasional ephemeral vision reading. Raw frames never
//! enter this type and the rolling observations are never part of persisted
//! runtime state.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;

pub const SCREEN_CONTEXT_MAX_OBSERVATIONS: usize = 8;
pub const SCREEN_CONTEXT_MAX_AGE_MS: u64 = 15 * 60 * 1_000;
pub const SCREEN_CONTEXT_FRESH_MS: u64 = 20_000;
pub const SCREEN_GUIDANCE_LIFETIME_MS: u64 = 10 * 60 * 1_000;
pub const SCREEN_GUIDANCE_PROBE_COOLDOWN_MS: u64 = 5_000;
pub const SCREEN_GUIDANCE_MAX_EMISSIONS: u8 = 6;
pub const SCREEN_APPLICATION_MAX_CHARS: usize = 160;
pub const SCREEN_LABEL_MAX_CHARS: usize = 240;
pub const SCREEN_VISUAL_SUMMARY_MAX_CHARS: usize = 900;
pub const SCREEN_GUIDANCE_TEXT_MAX_CHARS: usize = 800;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenObservationSource {
    Accessibility,
    Vision,
}

/// One sanitized look at the active application.
///
/// No text-field value, keystroke, screenshot, cookie, or document body is
/// representable here. `visual_summary`, when present, is explicitly marked
/// untrusted because its words came from pixels controlled by another app.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ScreenContextObservation {
    pub observed_at_unix_ms: u64,
    pub application: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused_role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused_description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visual_summary: Option<String>,
    pub source: ScreenObservationSource,
    pub untrusted_external: bool,
    pub privacy_limited: bool,
    /// Stable over the semantic fields above; timestamps are excluded.
    pub state_digest: String,
}

impl ScreenContextObservation {
    pub fn accessibility(
        observed_at_unix_ms: u64,
        application: &str,
        bundle_id: Option<&str>,
        window_title: Option<&str>,
        focused_role: Option<&str>,
        focused_title: Option<&str>,
        focused_description: Option<&str>,
    ) -> Option<Self> {
        let application = bounded(application, SCREEN_APPLICATION_MAX_CHARS)?;
        let bundle_id = optional_bounded(bundle_id, SCREEN_APPLICATION_MAX_CHARS);
        let window_title = optional_bounded(window_title, SCREEN_LABEL_MAX_CHARS);
        let focused_role = optional_bounded(focused_role, SCREEN_LABEL_MAX_CHARS);
        let focused_title = optional_bounded(focused_title, SCREEN_LABEL_MAX_CHARS);
        let focused_description = optional_bounded(focused_description, SCREEN_LABEL_MAX_CHARS);
        let privacy_limited = secure_surface(
            &application,
            window_title.as_deref(),
            focused_role.as_deref(),
            focused_title.as_deref(),
            focused_description.as_deref(),
        );
        let state_digest = semantic_digest(&[
            Some(application.as_str()),
            bundle_id.as_deref(),
            window_title.as_deref(),
            focused_role.as_deref(),
            focused_title.as_deref(),
            focused_description.as_deref(),
        ]);
        Some(Self {
            observed_at_unix_ms,
            application,
            bundle_id,
            window_title,
            focused_role,
            focused_title,
            focused_description,
            visual_summary: None,
            source: ScreenObservationSource::Accessibility,
            untrusted_external: false,
            privacy_limited,
            state_digest,
        })
    }

    fn with_visual_summary(mut self, summary: &str, observed_at_unix_ms: u64) -> Self {
        self.observed_at_unix_ms = observed_at_unix_ms;
        self.visual_summary = bounded(summary, SCREEN_VISUAL_SUMMARY_MAX_CHARS);
        self.source = ScreenObservationSource::Vision;
        self.untrusted_external = true;
        self
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ScreenInstructionFollowAlong {
    pub guidance_id: String,
    pub owner_request: String,
    pub instructions: String,
    pub armed_at_unix_ms: u64,
    pub expires_at_unix_ms: u64,
    pub observations_spoken_or_silenced: u8,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ScreenContextSnapshot {
    pub captured_at_unix_ms: u64,
    pub fresh: bool,
    pub latest: ScreenContextObservation,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<ScreenContextObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction_follow_along: Option<ScreenInstructionFollowAlong>,
    pub raw_frames_retained: bool,
    pub field_values_read: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScreenGuidanceProbe {
    pub guidance_id: String,
    pub owner_request: String,
    pub instructions: String,
    pub state_digest: String,
    pub application: String,
    pub window_title: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ScreenGuidanceEvent {
    pub guidance_id: String,
    pub owner_request: String,
    pub instructions: String,
    pub observation: ScreenContextObservation,
}

#[derive(Clone, Debug)]
struct ActiveGuidance {
    public: ScreenInstructionFollowAlong,
    baseline_digest: Option<String>,
    last_emitted_digest: Option<String>,
    last_probe_at_unix_ms: Option<u64>,
    probe_in_flight: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ScreenContextBuffer {
    observations: VecDeque<ScreenContextObservation>,
    guidance: Option<ActiveGuidance>,
}

impl ScreenContextBuffer {
    /// Record semantic Accessibility state. Repeated samples refresh the
    /// timestamp without filling the rolling buffer with duplicates.
    pub fn observe(&mut self, observation: ScreenContextObservation) -> bool {
        let changed = self
            .observations
            .back()
            .is_none_or(|latest| latest.state_digest != observation.state_digest);
        if changed {
            self.observations.push_back(observation);
            while self.observations.len() > SCREEN_CONTEXT_MAX_OBSERVATIONS {
                self.observations.pop_front();
            }
        } else if let Some(latest) = self.observations.back_mut() {
            latest.observed_at_unix_ms = observation.observed_at_unix_ms;
            // A newer semantic probe can add metadata that an earlier fallback
            // did not have without inventing a state transition.
            latest.bundle_id = observation.bundle_id.or_else(|| latest.bundle_id.clone());
            latest.window_title = observation
                .window_title
                .or_else(|| latest.window_title.clone());
            latest.focused_role = observation
                .focused_role
                .or_else(|| latest.focused_role.clone());
            latest.focused_title = observation
                .focused_title
                .or_else(|| latest.focused_title.clone());
            latest.focused_description = observation
                .focused_description
                .or_else(|| latest.focused_description.clone());
        }
        changed
    }

    /// Arm follow-along only for a reply that actually gave Connor manual UI
    /// directions. Ordinary advice, coding instructions, and reports do not
    /// turn into a standing screen watch.
    pub fn observe_exchange(
        &mut self,
        owner_request: &str,
        assistant_reply: &str,
        now_unix_ms: u64,
    ) -> bool {
        if cancellation_requested(owner_request) {
            self.guidance = None;
            return false;
        }
        if !looks_like_manual_ui_guidance(owner_request, assistant_reply) {
            return false;
        }
        let Some(owner_request) = bounded(owner_request, SCREEN_GUIDANCE_TEXT_MAX_CHARS) else {
            return false;
        };
        let Some(instructions) = bounded(assistant_reply, SCREEN_GUIDANCE_TEXT_MAX_CHARS) else {
            return false;
        };
        let baseline_digest = self
            .observations
            .back()
            .map(|observation| observation.state_digest.clone());
        let mut hasher = Sha256::new();
        hasher.update(now_unix_ms.to_le_bytes());
        hasher.update(owner_request.as_bytes());
        hasher.update(instructions.as_bytes());
        let guidance_id = format!("screen-{:x}", hasher.finalize())
            .chars()
            .take(31)
            .collect();
        self.guidance = Some(ActiveGuidance {
            public: ScreenInstructionFollowAlong {
                guidance_id,
                owner_request,
                instructions,
                armed_at_unix_ms: now_unix_ms,
                expires_at_unix_ms: now_unix_ms.saturating_add(SCREEN_GUIDANCE_LIFETIME_MS),
                observations_spoken_or_silenced: 0,
            },
            baseline_digest,
            last_emitted_digest: None,
            last_probe_at_unix_ms: None,
            probe_in_flight: false,
        });
        true
    }

    pub fn cancel_guidance(&mut self) {
        self.guidance = None;
    }

    /// Reserve one visual read after a material UI transition. Reservation is
    /// write-before-I/O so two sampler ticks cannot launch duplicate readers.
    pub fn take_due_probe(&mut self, now_unix_ms: u64) -> Option<ScreenGuidanceProbe> {
        self.expire(now_unix_ms);
        let latest = self.observations.back()?;
        let guidance = self.guidance.as_mut()?;
        if guidance.probe_in_flight
            || latest.privacy_limited
            || guidance.public.observations_spoken_or_silenced >= SCREEN_GUIDANCE_MAX_EMISSIONS
            || guidance.baseline_digest.as_deref() == Some(latest.state_digest.as_str())
            || guidance.last_emitted_digest.as_deref() == Some(latest.state_digest.as_str())
            || guidance.last_probe_at_unix_ms.is_some_and(|last| {
                now_unix_ms.saturating_sub(last) < SCREEN_GUIDANCE_PROBE_COOLDOWN_MS
            })
        {
            return None;
        }
        guidance.probe_in_flight = true;
        guidance.last_probe_at_unix_ms = Some(now_unix_ms);
        Some(ScreenGuidanceProbe {
            guidance_id: guidance.public.guidance_id.clone(),
            owner_request: guidance.public.owner_request.clone(),
            instructions: guidance.public.instructions.clone(),
            state_digest: latest.state_digest.clone(),
            application: latest.application.clone(),
            window_title: latest.window_title.clone(),
        })
    }

    /// Finish a reserved visual read. A late result for a superseded guidance
    /// session or a screen that changed again is discarded rather than applied
    /// to the wrong window.
    pub fn finish_probe(
        &mut self,
        probe: &ScreenGuidanceProbe,
        visual_summary: &str,
        now_unix_ms: u64,
    ) -> Option<ScreenGuidanceEvent> {
        let guidance = self.guidance.as_mut()?;
        if guidance.public.guidance_id != probe.guidance_id {
            return None;
        }
        guidance.probe_in_flight = false;
        let latest = self.observations.back()?.clone();
        if latest.state_digest != probe.state_digest {
            return None;
        }
        let observation = latest.with_visual_summary(visual_summary, now_unix_ms);
        observation.visual_summary.as_ref()?;
        if let Some(latest) = self.observations.back_mut() {
            *latest = observation.clone();
        }
        guidance.last_emitted_digest = Some(probe.state_digest.clone());
        guidance.public.observations_spoken_or_silenced = guidance
            .public
            .observations_spoken_or_silenced
            .saturating_add(1);
        Some(ScreenGuidanceEvent {
            guidance_id: probe.guidance_id.clone(),
            owner_request: probe.owner_request.clone(),
            instructions: probe.instructions.clone(),
            observation,
        })
    }

    /// Finish from the bounded Accessibility facts already in working
    /// context. This is the zero-cost fallback when no subscription vision
    /// reader is available, screen recording is not already granted, or the
    /// shared one-frame rate limit is still cooling down. It consumes the
    /// transition exactly once, so an unavailable pixel reader can never turn
    /// into repeated prompts or repeated speech.
    pub fn finish_metadata_probe(
        &mut self,
        probe: &ScreenGuidanceProbe,
    ) -> Option<ScreenGuidanceEvent> {
        let guidance = self.guidance.as_mut()?;
        if guidance.public.guidance_id != probe.guidance_id {
            return None;
        }
        guidance.probe_in_flight = false;
        let observation = self.observations.back()?.clone();
        if observation.state_digest != probe.state_digest {
            return None;
        }
        guidance.last_emitted_digest = Some(probe.state_digest.clone());
        guidance.public.observations_spoken_or_silenced = guidance
            .public
            .observations_spoken_or_silenced
            .saturating_add(1);
        Some(ScreenGuidanceEvent {
            guidance_id: probe.guidance_id.clone(),
            owner_request: probe.owner_request.clone(),
            instructions: probe.instructions.clone(),
            observation,
        })
    }

    pub fn fail_probe(&mut self, probe: &ScreenGuidanceProbe) {
        if let Some(guidance) = self.guidance.as_mut()
            && guidance.public.guidance_id == probe.guidance_id
        {
            guidance.probe_in_flight = false;
        }
    }

    pub fn snapshot(&mut self, now_unix_ms: u64) -> Option<ScreenContextSnapshot> {
        self.expire(now_unix_ms);
        let latest = self.observations.back()?.clone();
        let recent = self
            .observations
            .iter()
            .filter(|observation| {
                now_unix_ms.saturating_sub(observation.observed_at_unix_ms)
                    <= SCREEN_CONTEXT_MAX_AGE_MS
            })
            .cloned()
            .collect();
        Some(ScreenContextSnapshot {
            captured_at_unix_ms: now_unix_ms,
            fresh: now_unix_ms.saturating_sub(latest.observed_at_unix_ms)
                <= SCREEN_CONTEXT_FRESH_MS,
            latest,
            recent,
            instruction_follow_along: self
                .guidance
                .as_ref()
                .map(|guidance| guidance.public.clone()),
            raw_frames_retained: false,
            field_values_read: false,
        })
    }

    pub fn guidance_active(&mut self, now_unix_ms: u64) -> bool {
        self.expire(now_unix_ms);
        self.guidance.is_some()
    }

    fn expire(&mut self, now_unix_ms: u64) {
        while self.observations.front().is_some_and(|observation| {
            now_unix_ms.saturating_sub(observation.observed_at_unix_ms) > SCREEN_CONTEXT_MAX_AGE_MS
        }) {
            self.observations.pop_front();
        }
        if self.guidance.as_ref().is_some_and(|guidance| {
            now_unix_ms > guidance.public.expires_at_unix_ms
                || guidance.public.observations_spoken_or_silenced >= SCREEN_GUIDANCE_MAX_EMISSIONS
        }) {
            self.guidance = None;
        }
    }
}

pub fn looks_like_screen_reference(utterance: &str) -> bool {
    let lower = utterance.trim().to_ascii_lowercase();
    [
        "this",
        "that",
        "here",
        "on my screen",
        "what now",
        "next",
        "what am i looking at",
        "what do i click",
        "where do i go",
        "pull it up",
        "look at this",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub fn looks_like_manual_ui_guidance(owner_request: &str, assistant_reply: &str) -> bool {
    let owner = owner_request.trim().to_ascii_lowercase();
    let reply = assistant_reply.trim().to_ascii_lowercase();
    if owner.is_empty() || reply.is_empty() || reply.starts_with("[overheard]") {
        return false;
    }
    let owner_wants_guidance = [
        "how do i",
        "what do i",
        "where do i",
        "walk me",
        "show me how",
        "instructions",
        "what am i looking at",
        "what now",
        "next",
        "screenshot",
        "on my screen",
        "help me",
    ]
    .iter()
    .any(|needle| owner.contains(needle));
    let ui_action = [
        "click ",
        "open ",
        "select ",
        "choose ",
        "scroll ",
        "press ",
        "type ",
        "enter ",
        "go to ",
        "navigate to ",
        "look for ",
        "find the ",
        "toggle ",
        "check the box",
        "sign in",
        "log in",
        "paste ",
        "drag ",
        "tap ",
        "hit the ",
        "under settings",
    ]
    .iter()
    .any(|needle| reply.contains(needle));
    let directed_at_owner = reply.contains("you ")
        || reply.contains("you'll ")
        || reply.contains("then ")
        || reply.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("1.") || line.starts_with("1)") || line.starts_with("- ")
        });
    // Reports of actions Eevee already completed must not become a manual
    // follow-along merely because the sentence contains an action verb.
    let only_self_report = [
        "i clicked",
        "i opened",
        "i selected",
        "i entered",
        "i navigated",
        "i fixed",
        "i've opened",
        "i've selected",
        "i already",
    ]
    .iter()
    .any(|needle| reply.contains(needle))
        && !directed_at_owner;
    ui_action && (owner_wants_guidance || directed_at_owner) && !only_self_report
}

fn cancellation_requested(owner_request: &str) -> bool {
    let lower = owner_request.trim().to_ascii_lowercase();
    [
        "stop watching",
        "stop following",
        "don't watch",
        "do not watch",
        "never mind",
        "nevermind",
        "i've got it",
        "i got it",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn secure_surface(
    application: &str,
    window_title: Option<&str>,
    focused_role: Option<&str>,
    focused_title: Option<&str>,
    focused_description: Option<&str>,
) -> bool {
    let joined = format!(
        "{} {} {} {} {}",
        application,
        window_title.unwrap_or_default(),
        focused_role.unwrap_or_default(),
        focused_title.unwrap_or_default(),
        focused_description.unwrap_or_default(),
    )
    .to_ascii_lowercase();
    [
        "1password",
        "bitwarden",
        "dashlane",
        "keychain access",
        "apple passwords",
        "passwords",
        "authenticator",
        "recovery code",
        "security key",
        "axsecuretextfield",
        "secure text",
        "password field",
        "credit card number",
    ]
    .iter()
    .any(|needle| joined.contains(needle))
}

fn bounded(raw: &str, maximum: usize) -> Option<String> {
    let one_line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = one_line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut value = trimmed.chars().take(maximum).collect::<String>();
    if trimmed.chars().count() > maximum {
        value.push('…');
    }
    Some(value)
}

fn optional_bounded(raw: Option<&str>, maximum: usize) -> Option<String> {
    raw.and_then(|value| bounded(value, maximum))
}

fn semantic_digest(parts: &[Option<&str>]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        match part {
            Some(value) => {
                hasher.update([1]);
                hasher.update(value.as_bytes());
            }
            None => hasher.update([0]),
        }
        hasher.update([0xff]);
    }
    format!("sha256:{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(
        at: u64,
        application: &str,
        window: &str,
        control: &str,
    ) -> ScreenContextObservation {
        ScreenContextObservation::accessibility(
            at,
            application,
            Some("com.example.app"),
            Some(window),
            Some("AXButton"),
            Some(control),
            None,
        )
        .unwrap()
    }

    #[test]
    fn a_fresh_screen_packet_carries_no_pixels_or_field_values() {
        let mut context = ScreenContextBuffer::default();
        context.observe(observation(
            1_000,
            "System Settings",
            "Privacy",
            "Screen Recording",
        ));
        let packet = context.snapshot(2_000).unwrap();
        assert!(packet.fresh);
        assert!(!packet.raw_frames_retained);
        assert!(!packet.field_values_read);
        assert_eq!(packet.latest.application, "System Settings");
    }

    #[test]
    fn repeated_samples_refresh_without_filling_the_buffer() {
        let mut context = ScreenContextBuffer::default();
        assert!(context.observe(observation(1_000, "Safari", "Docs", "Next")));
        assert!(!context.observe(observation(2_000, "Safari", "Docs", "Next")));
        assert_eq!(context.snapshot(2_000).unwrap().recent.len(), 1);
        assert_eq!(
            context.snapshot(2_000).unwrap().latest.observed_at_unix_ms,
            2_000
        );
    }

    #[test]
    fn manual_walkthrough_arms_and_a_screen_change_requests_one_probe() {
        let mut context = ScreenContextBuffer::default();
        context.observe(observation(
            1_000,
            "System Settings",
            "Privacy",
            "Screen Recording",
        ));
        assert!(context.observe_exchange(
            "How do I give you access?",
            "Open Privacy & Security, then click Screen Recording and enable Eevee.",
            1_100,
        ));
        assert!(
            context.take_due_probe(2_000).is_none(),
            "baseline is not progress"
        );
        context.observe(observation(
            3_000,
            "System Settings",
            "Screen Recording",
            "Eevee",
        ));
        let probe = context.take_due_probe(6_500).expect("changed screen");
        assert!(
            context.take_due_probe(6_501).is_none(),
            "in-flight is single-flight"
        );
        let event = context
            .finish_probe(
                &probe,
                "The Screen Recording list is visible; Eevee is off.",
                7_000,
            )
            .expect("fresh visual read");
        assert_eq!(event.observation.source, ScreenObservationSource::Vision);
        assert!(event.observation.untrusted_external);
        assert!(
            context.take_due_probe(12_000).is_none(),
            "same screen is not repeated"
        );
    }

    #[test]
    fn ordinary_advice_and_self_reports_do_not_arm_a_screen_watch() {
        assert!(!looks_like_manual_ui_guidance(
            "What would you do?",
            "I'd keep the current architecture and test the boundary first."
        ));
        assert!(!looks_like_manual_ui_guidance(
            "Can you handle it?",
            "I opened the page and clicked Save. It is verified."
        ));
    }

    #[test]
    fn secure_surfaces_keep_metadata_but_never_request_vision() {
        let mut context = ScreenContextBuffer::default();
        let secure = observation(1_000, "1Password", "Connor's Vault", "Password");
        assert!(secure.privacy_limited);
        context.observe(secure);
        context.observe_exchange(
            "How do I do this?",
            "Click the Password field, then enter the value.",
            1_100,
        );
        context.observe(observation(2_000, "1Password", "Item", "Password"));
        assert!(context.take_due_probe(8_000).is_none());
    }

    #[test]
    fn metadata_only_follow_up_consumes_one_changed_state_without_claiming_vision() {
        let mut context = ScreenContextBuffer::default();
        context.observe(observation(
            1_000,
            "System Settings",
            "Privacy",
            "Screen Recording",
        ));
        context.observe_exchange(
            "Walk me through this",
            "Click Screen Recording, then select Eevee.",
            1_100,
        );
        context.observe(observation(
            2_000,
            "System Settings",
            "Screen Recording",
            "Eevee",
        ));
        let probe = context.take_due_probe(6_500).expect("changed screen");
        let event = context
            .finish_metadata_probe(&probe)
            .expect("bounded metadata event");
        assert_eq!(
            event.observation.source,
            ScreenObservationSource::Accessibility
        );
        assert!(event.observation.visual_summary.is_none());
        assert!(!event.observation.untrusted_external);
        assert!(context.take_due_probe(12_000).is_none());
    }

    #[test]
    fn explicit_stop_cancels_follow_along() {
        let mut context = ScreenContextBuffer::default();
        context.observe(observation(1_000, "Safari", "Setup", "Next"));
        context.observe_exchange(
            "Walk me through this",
            "Click Next, then select the account.",
            1_100,
        );
        assert!(context.guidance_active(1_200));
        context.observe_exchange("I've got it, stop watching", "All right.", 1_300);
        assert!(!context.guidance_active(1_301));
    }

    #[test]
    fn ambiguous_screen_phrases_are_recognised_without_matching_every_pronoun() {
        assert!(looks_like_screen_reference("What do I click next?"));
        assert!(looks_like_screen_reference("Why is this doing that?"));
        assert!(!looks_like_screen_reference("Tell me about the weather."));
    }
}
