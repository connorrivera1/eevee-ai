use serde::{Deserialize, Serialize};

/// The single application-level state projected to every Eevee surface.
/// Worker task states remain separate; this state describes Eevee's current
/// relationship to the owner and the work it is coordinating.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EeveeApplicationState {
    #[default]
    Dormant,
    Waking,
    Greeting,
    Idle,
    Listening,
    Thinking,
    Dispatching,
    Monitoring,
    Speaking,
    AwaitingApproval,
    Assisting,
    Warning,
    Error,
    Sleeping,
}

impl EeveeApplicationState {
    pub const ALL: [Self; 14] = [
        Self::Dormant,
        Self::Waking,
        Self::Greeting,
        Self::Idle,
        Self::Listening,
        Self::Thinking,
        Self::Dispatching,
        Self::Monitoring,
        Self::Speaking,
        Self::AwaitingApproval,
        Self::Assisting,
        Self::Warning,
        Self::Error,
        Self::Sleeping,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Dormant => "DORMANT",
            Self::Waking => "WAKING",
            Self::Greeting => "GREETING",
            Self::Idle => "READY",
            Self::Listening => "LISTENING",
            Self::Thinking => "THINKING",
            Self::Dispatching => "DISPATCHING",
            Self::Monitoring => "MONITORING",
            Self::Speaking => "SPEAKING",
            Self::AwaitingApproval => "APPROVAL REQUIRED",
            Self::Assisting => "ASSISTING",
            Self::Warning => "ATTENTION REQUIRED",
            Self::Error => "SYSTEM ERROR",
            Self::Sleeping => "SLEEPING",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EeveeStateEvent {
    Boot,
    RuntimeReady,
    GreetingFinished,
    ListeningStarted,
    ListeningStopped,
    InputReceived,
    DispatchStarted,
    WorkerStarted,
    WorkVerified,
    SpeechStarted,
    SpeechFinished,
    ApprovalRequested,
    ApprovalResolved,
    AssistStarted,
    AssistFinished,
    WarningRaised,
    FailureRaised,
    Recovered,
    SleepRequested,
    WakeRequested,
    ShutdownRequested,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ApplicationStateSnapshot {
    pub state: EeveeApplicationState,
    pub sequence: u64,
    pub reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InvalidStateTransition {
    pub from: EeveeApplicationState,
    pub event: EeveeStateEvent,
}

impl std::fmt::Display for InvalidStateTransition {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "invalid Eevee state transition: {:?} cannot handle {:?}",
            self.from, self.event
        )
    }
}

#[derive(Clone, Debug)]
pub struct EeveeStateMachine {
    snapshot: ApplicationStateSnapshot,
}

impl Default for EeveeStateMachine {
    fn default() -> Self {
        Self {
            snapshot: ApplicationStateSnapshot {
                state: EeveeApplicationState::Dormant,
                sequence: 0,
                reason: "application has not started".into(),
            },
        }
    }
}

impl EeveeStateMachine {
    pub fn snapshot(&self) -> ApplicationStateSnapshot {
        self.snapshot.clone()
    }

    pub fn transition(
        &mut self,
        event: EeveeStateEvent,
        reason: impl Into<String>,
    ) -> Result<ApplicationStateSnapshot, InvalidStateTransition> {
        let from = self.snapshot.state;
        let Some(to) = transition_target(from, event) else {
            return Err(InvalidStateTransition { from, event });
        };
        let reason = reason.into();
        self.snapshot = ApplicationStateSnapshot {
            state: to,
            sequence: self.snapshot.sequence.saturating_add(1),
            reason: reason.clone(),
        };
        eprintln!(
            "[state] {{\"sequence\":{},\"from\":\"{:?}\",\"event\":\"{:?}\",\"to\":\"{:?}\",\"reason\":{:?}}}",
            self.snapshot.sequence, from, event, to, reason
        );
        Ok(self.snapshot())
    }

    /// Restore only stable intent. Transient work/listening/speaking states
    /// cannot safely resume after a process restart.
    pub fn restore(&mut self, persisted: EeveeApplicationState) {
        self.snapshot.state = match persisted {
            EeveeApplicationState::Sleeping => EeveeApplicationState::Sleeping,
            EeveeApplicationState::Dormant => EeveeApplicationState::Dormant,
            EeveeApplicationState::AwaitingApproval => EeveeApplicationState::AwaitingApproval,
            EeveeApplicationState::Warning | EeveeApplicationState::Error => {
                EeveeApplicationState::Warning
            }
            _ => EeveeApplicationState::Dormant,
        };
        self.snapshot.reason = "restored safe application state".into();
    }

    #[cfg(any(test, debug_assertions))]
    pub fn set_development_state(&mut self, state: EeveeApplicationState) {
        let from = self.snapshot.state;
        self.snapshot = ApplicationStateSnapshot {
            state,
            sequence: self.snapshot.sequence.saturating_add(1),
            reason: "development-only state inspection".into(),
        };
        eprintln!(
            "[state] {{\"sequence\":{},\"from\":\"{:?}\",\"event\":\"DevelopmentOverride\",\"to\":\"{:?}\"}}",
            self.snapshot.sequence, from, state
        );
    }
}

fn transition_target(
    from: EeveeApplicationState,
    event: EeveeStateEvent,
) -> Option<EeveeApplicationState> {
    use EeveeApplicationState as S;
    use EeveeStateEvent as E;
    match (from, event) {
        (S::Dormant | S::Sleeping, E::Boot | E::WakeRequested) => Some(S::Waking),
        (S::Waking, E::RuntimeReady) => Some(S::Greeting),
        (S::Greeting, E::GreetingFinished) => Some(S::Idle),
        (S::Idle | S::Greeting, E::ListeningStarted) => Some(S::Listening),
        (S::Listening, E::ListeningStopped) => Some(S::Idle),
        // Stopping something already stopped is a no-op, not a fault.
        //
        // `ListeningStopped` was legal only from `Listening`, so any second
        // stop — the microphone disarming on a quiet room after the wake
        // helper already gave up, a stop racing a stop — reached the owner as
        // a red banner across her face reading "invalid Eevee state
        // transition: Idle cannot handle ListeningStopped". He saw it on a
        // machine whose microphone grant had simply lapsed: nothing was
        // broken, she just could not arm, and the honest state was exactly
        // the `Idle` she was already in.
        //
        // Idempotent rather than accepted-and-ignored: the state it lands in
        // IS `Idle`, so a caller reading the snapshot back gets the truth.
        (S::Idle, E::ListeningStopped) => Some(S::Idle),
        (S::Idle | S::Greeting | S::Listening | S::Monitoring | S::Speaking, E::InputReceived) => {
            Some(S::Thinking)
        }
        (S::Thinking | S::Idle, E::DispatchStarted) => Some(S::Dispatching),
        (S::Dispatching | S::Thinking | S::Monitoring, E::WorkerStarted) => Some(S::Monitoring),
        (S::Dispatching | S::Monitoring | S::Thinking, E::WorkVerified) => Some(S::Idle),
        (
            S::Greeting | S::Idle | S::Thinking | S::Monitoring | S::Warning | S::Error,
            E::SpeechStarted,
        ) => Some(S::Speaking),
        (S::Speaking, E::SpeechFinished) => Some(S::Idle),
        (
            S::Thinking
            | S::Dispatching
            | S::Monitoring
            | S::AwaitingApproval
            | S::Warning
            | S::Error,
            E::SpeechFinished,
        ) => Some(from),
        (
            S::Idle | S::Thinking | S::Dispatching | S::Monitoring | S::AwaitingApproval,
            E::ApprovalRequested,
        ) => Some(S::AwaitingApproval),
        (S::AwaitingApproval, E::ApprovalResolved) => Some(S::Monitoring),
        (S::Idle | S::Listening, E::AssistStarted) => Some(S::Assisting),
        (S::Assisting, E::AssistFinished) => Some(S::Idle),
        (_, E::WarningRaised) if !matches!(from, S::Sleeping | S::Dormant) => Some(S::Warning),
        (_, E::FailureRaised) if !matches!(from, S::Sleeping | S::Dormant) => Some(S::Error),
        (S::Warning | S::Error, E::Recovered) => Some(S::Idle),
        (_, E::SleepRequested | E::ShutdownRequested) => Some(S::Sleeping),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> EeveeStateMachine {
        let mut machine = EeveeStateMachine::default();
        machine.transition(EeveeStateEvent::Boot, "test").unwrap();
        machine
            .transition(EeveeStateEvent::RuntimeReady, "test")
            .unwrap();
        machine
            .transition(EeveeStateEvent::GreetingFinished, "test")
            .unwrap();
        machine
    }

    #[test]
    fn default_and_startup_are_deterministic() {
        let machine = ready();
        assert_eq!(machine.snapshot().state, EeveeApplicationState::Idle);
    }

    #[test]
    fn rejects_contradictory_transitions() {
        let mut machine = ready();
        let error = machine
            .transition(EeveeStateEvent::WorkerStarted, "no dispatch")
            .unwrap_err();
        assert_eq!(error.from, EeveeApplicationState::Idle);
        assert_eq!(machine.snapshot().state, EeveeApplicationState::Idle);
    }

    #[test]
    fn error_recovers_only_through_recovery() {
        let mut machine = ready();
        machine
            .transition(EeveeStateEvent::FailureRaised, "worker failed")
            .unwrap();
        assert!(
            machine
                .transition(EeveeStateEvent::WorkVerified, "invalid")
                .is_err()
        );
        machine
            .transition(EeveeStateEvent::Recovered, "health restored")
            .unwrap();
        assert_eq!(machine.snapshot().state, EeveeApplicationState::Idle);
    }

    #[test]
    fn approval_flow_returns_to_monitoring_then_idle() {
        let mut machine = ready();
        machine
            .transition(EeveeStateEvent::InputReceived, "command")
            .unwrap();
        machine
            .transition(EeveeStateEvent::DispatchStarted, "launch")
            .unwrap();
        machine
            .transition(EeveeStateEvent::WorkerStarted, "running")
            .unwrap();
        machine
            .transition(EeveeStateEvent::ApprovalRequested, "gate")
            .unwrap();
        machine
            .transition(EeveeStateEvent::ApprovalResolved, "approved")
            .unwrap();
        machine
            .transition(EeveeStateEvent::WorkVerified, "evidence accepted")
            .unwrap();
        assert_eq!(machine.snapshot().state, EeveeApplicationState::Idle);
    }

    #[test]
    fn operations_manager_can_accept_more_work_while_monitoring() {
        let mut machine = ready();
        machine
            .transition(EeveeStateEvent::InputReceived, "first command")
            .unwrap();
        machine
            .transition(EeveeStateEvent::DispatchStarted, "first dispatch")
            .unwrap();
        machine
            .transition(EeveeStateEvent::WorkerStarted, "first worker")
            .unwrap();
        machine
            .transition(EeveeStateEvent::InputReceived, "parallel command")
            .unwrap();
        machine
            .transition(EeveeStateEvent::DispatchStarted, "parallel dispatch")
            .unwrap();
        assert_eq!(machine.snapshot().state, EeveeApplicationState::Dispatching);
    }

    #[test]
    fn owner_input_interrupts_speech_without_losing_new_work_state() {
        let mut machine = ready();
        machine
            .transition(EeveeStateEvent::SpeechStarted, "speaking")
            .unwrap();
        machine
            .transition(EeveeStateEvent::InputReceived, "owner interrupted")
            .unwrap();
        machine
            .transition(EeveeStateEvent::DispatchStarted, "dispatch")
            .unwrap();
        machine
            .transition(EeveeStateEvent::SpeechFinished, "stale playback completion")
            .unwrap();
        assert_eq!(machine.snapshot().state, EeveeApplicationState::Dispatching);
    }

    #[test]
    fn every_state_has_a_stable_wire_name() {
        for state in EeveeApplicationState::ALL {
            assert!(!state.label().is_empty());
        }
    }

    #[test]
    fn stopping_listening_twice_is_not_an_error_he_has_to_look_at() {
        // What he actually saw, 2026-08-05: a red banner across her face —
        // "invalid Eevee state transition: Idle cannot handle
        // ListeningStopped" — on a machine whose microphone grant had lapsed.
        // She could not arm, so she was Idle, and the stop that followed was
        // reported as a fault.
        //
        // It is not only cosmetic: the UI computes `connected` as
        // `Boolean(snapshot) && !runtimeError`, so this same error was what
        // put `[ link:down ]` in her status bar while the runtime was fine.
        let mut machine = EeveeStateMachine::default();
        machine
            .transition(EeveeStateEvent::Boot, "boot")
            .and_then(|_| machine.transition(EeveeStateEvent::RuntimeReady, "ready"))
            .and_then(|_| machine.transition(EeveeStateEvent::GreetingFinished, "greeted"))
            .expect("reaches Idle");
        assert_eq!(machine.snapshot().state, EeveeApplicationState::Idle);

        machine
            .transition(EeveeStateEvent::ListeningStopped, "the microphone disarmed")
            .expect("a redundant stop is a no-op, not a fault");
        assert_eq!(machine.snapshot().state, EeveeApplicationState::Idle);

        // And the real path still works: start, stop, back to Idle.
        machine
            .transition(EeveeStateEvent::ListeningStarted, "armed")
            .expect("still able to listen");
        assert_eq!(machine.snapshot().state, EeveeApplicationState::Listening);
        machine
            .transition(EeveeStateEvent::ListeningStopped, "quiet room")
            .expect("stops");
        assert_eq!(machine.snapshot().state, EeveeApplicationState::Idle);
    }
}
