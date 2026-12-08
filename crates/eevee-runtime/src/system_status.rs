//! Mission Control's System Status projection.
//!
//! `mission-control-specification.md` requires System Status to distinguish
//! healthy, degraded, and offline services, and requires every panel to
//! "say so clearly rather than hiding the absence" when a subsystem is
//! unavailable. This module implements both halves.
//!
//! Two rules govern it:
//!
//! 1. **Deny by default.** A subsystem the runtime cannot observe is reported
//!    `Unknown`, never assumed healthy. Silence is not health.
//! 2. **Absence is stated, not hidden.** A subsystem with no implementation is
//!    reported `NotIntegrated` with the reason, rather than omitted from the
//!    panel or filled with plausible-looking data.

use serde::Serialize;
use std::collections::BTreeMap;

/// Host-owned facts the runtime cannot observe for itself. The desktop shell
/// may report exactly these and nothing else.
pub const REPORTABLE_SUBSYSTEMS: [&str; 5] = [
    "voice.elevenlabs",
    "provider.hermes",
    "provider.openai",
    "voice.wake_word",
    // The EventKit grant, reported by the shell since the panel stopped
    // hardcoding calendar as unimplemented.
    "calendar",
];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SubsystemKind {
    Runtime,
    Kernel,
    EventSystem,
    Provider,
    Voice,
    Scheduler,
    DataSource,
    Plugin,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SubsystemAvailability {
    Healthy,
    Degraded {
        reason: String,
    },
    Offline {
        reason: String,
    },
    /// No implementation exists. Stated plainly so the panel shows the gap.
    NotIntegrated {
        reason: String,
    },
    /// Observable in principle, but nothing has reported it yet.
    Unknown {
        reason: String,
    },
}

impl SubsystemAvailability {
    pub fn is_healthy(&self) -> bool {
        matches!(self, Self::Healthy)
    }

    /// True when the owner should be able to see something is wrong.
    pub fn needs_attention(&self) -> bool {
        matches!(self, Self::Degraded { .. } | Self::Offline { .. })
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Degraded { .. } => "degraded",
            Self::Offline { .. } => "offline",
            Self::NotIntegrated { .. } => "not_integrated",
            Self::Unknown { .. } => "unknown",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SubsystemStatus {
    pub id: String,
    pub name: String,
    pub kind: SubsystemKind,
    pub availability: SubsystemAvailability,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SystemStatusProjection {
    pub subsystems: Vec<SubsystemStatus>,
    pub healthy_count: usize,
    /// Degraded or offline: things that are broken right now.
    pub attention_count: usize,
    /// Subsystems with no implementation at all.
    pub not_integrated_count: usize,
    pub unknown_count: usize,
}

/// One host-reported subsystem fact.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubsystemHealthReport {
    pub id: String,
    pub availability: SubsystemAvailability,
}

/// Host-reported subsystem health, keyed by subsystem ID.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ReportedSubsystemHealth {
    reports: BTreeMap<String, SubsystemAvailability>,
}

impl ReportedSubsystemHealth {
    /// Records a host-owned fact.
    ///
    /// The ID must be on the allowlist. An arbitrary caller cannot invent a
    /// subsystem and declare it healthy, which would let the panel assert
    /// something the architecture never granted.
    pub fn record(&mut self, report: SubsystemHealthReport) -> Result<(), String> {
        if !REPORTABLE_SUBSYSTEMS.contains(&report.id.as_str()) {
            return Err(format!(
                "'{}' is not a reportable subsystem; the runtime derives the rest from its own state",
                report.id
            ));
        }
        self.reports.insert(report.id, report.availability);
        Ok(())
    }

    fn get(&self, id: &str, unknown_reason: &str) -> SubsystemAvailability {
        self.reports
            .get(id)
            .cloned()
            .unwrap_or_else(|| SubsystemAvailability::Unknown {
                reason: unknown_reason.into(),
            })
    }
}

/// What the runtime knows about itself when composing System Status.
pub(crate) struct SystemStatusInputs<'a> {
    pub runtime_status: &'a str,
    pub kernel_status: &'a str,
    pub event_system_status: &'a str,
    pub scheduler_degraded: bool,
    /// Registered tools that the executor reports as unavailable.
    pub unavailable_tool_count: usize,
    pub total_tool_count: usize,
    pub reported: &'a ReportedSubsystemHealth,
}

fn core_availability(status: &str, subsystem: &str) -> SubsystemAvailability {
    match status {
        "ready" => SubsystemAvailability::Healthy,
        "degraded" => SubsystemAvailability::Degraded {
            reason: format!("The {subsystem} reported a degraded state"),
        },
        other => SubsystemAvailability::Offline {
            reason: format!("The {subsystem} is {other}"),
        },
    }
}

pub(crate) fn build_system_status(inputs: SystemStatusInputs<'_>) -> SystemStatusProjection {
    let mut subsystems = vec![
        SubsystemStatus {
            id: "runtime".into(),
            name: "Runtime".into(),
            kind: SubsystemKind::Runtime,
            availability: core_availability(inputs.runtime_status, "runtime"),
        },
        SubsystemStatus {
            id: "kernel".into(),
            name: "Kernel".into(),
            kind: SubsystemKind::Kernel,
            availability: core_availability(inputs.kernel_status, "Kernel"),
        },
        SubsystemStatus {
            id: "event_system".into(),
            name: "Event system".into(),
            kind: SubsystemKind::EventSystem,
            availability: core_availability(inputs.event_system_status, "event system"),
        },
        SubsystemStatus {
            id: "scheduler".into(),
            name: "Scheduler".into(),
            kind: SubsystemKind::Scheduler,
            availability: if inputs.scheduler_degraded {
                SubsystemAvailability::Degraded {
                    reason: "The scheduler supervisor reported a degraded state".into(),
                }
            } else {
                SubsystemAvailability::Healthy
            },
        },
        SubsystemStatus {
            id: "tool_registry".into(),
            name: "Tool registry".into(),
            kind: SubsystemKind::Provider,
            availability: if inputs.unavailable_tool_count == 0 {
                SubsystemAvailability::Healthy
            } else {
                SubsystemAvailability::Degraded {
                    reason: format!(
                        "{} of {} registered tools are unavailable to the executor",
                        inputs.unavailable_tool_count, inputs.total_tool_count
                    ),
                }
            },
        },
        SubsystemStatus {
            id: "provider.hermes".into(),
            name: "Claude gateway".into(),
            kind: SubsystemKind::Provider,
            availability: inputs.reported.get(
                "provider.hermes",
                "The desktop shell has not reported gateway reachability",
            ),
        },
        SubsystemStatus {
            id: "voice.elevenlabs".into(),
            name: "Voice".into(),
            kind: SubsystemKind::Voice,
            availability: inputs.reported.get(
                "voice.elevenlabs",
                "The desktop shell has not reported voice readiness",
            ),
        },
        // Whether she is actually listening for her name, as opposed to
        // configured to.
        //
        // `wake_word_status` has answered this since it was written and NOTHING
        // has ever invoked it — the reason a wake word is not armed went into a
        // field with no reader, which is the same shape as the bug it was added
        // to fix. This panel is the reader: it exists to state a gap plainly
        // instead of letting a feature be silently absent.
        SubsystemStatus {
            id: "voice.wake_word".into(),
            name: "Wake word".into(),
            kind: SubsystemKind::Voice,
            availability: inputs.reported.get(
                "voice.wake_word",
                "The desktop shell has not reported whether she is listening",
            ),
        },
        // The key that opens the realtime socket and runs the live lookup.
        //
        // Reported here because it is the one credential with no surface at
        // all: `openai_api_key_configured` and `save_openai_api_key` are both
        // registered commands with no caller anywhere in the app, so a missing
        // key showed up only as Eevee going quiet when summoned and answering
        // "I could not look that up" — with nothing naming the cause.
        SubsystemStatus {
            id: "provider.openai".into(),
            name: "OpenAI key".into(),
            kind: SubsystemKind::Provider,
            availability: inputs.reported.get(
                "provider.openai",
                "The desktop shell has not reported credential readiness",
            ),
        },
    ];

    // Panels the specification names that have no implementation behind them.
    // They are listed rather than omitted, so the gap is visible instead of
    // looking like a subsystem that simply had nothing to say.
    subsystems.push(SubsystemStatus {
        id: "calendar".into(),
        name: "Calendar".into(),
        kind: SubsystemKind::DataSource,
        // Reported by the desktop shell from the real EventKit grant. This was
        // hardcoded `NotIntegrated` ("No calendar source is authorized or
        // implemented") long after the EventKit bridge shipped — a dashboard
        // describing a gap that had been closed, which is exactly the kind of
        // always-slightly-red panel nobody reads when something real breaks.
        availability: inputs.reported.get(
            "calendar",
            "The desktop shell has not reported calendar readiness",
        ),
    });
    subsystems.push(SubsystemStatus {
        id: "apple_news".into(),
        name: "Apple news".into(),
        kind: SubsystemKind::DataSource,
        availability: SubsystemAvailability::NotIntegrated {
            reason: "No news ingestion is implemented".into(),
        },
    });
    subsystems.push(SubsystemStatus {
        id: "plugins".into(),
        name: "Plugins".into(),
        kind: SubsystemKind::Plugin,
        availability: SubsystemAvailability::NotIntegrated {
            reason: "No plugin lifecycle is implemented; only static MCP server config exists"
                .into(),
        },
    });

    let healthy_count = subsystems
        .iter()
        .filter(|subsystem| subsystem.availability.is_healthy())
        .count();
    let attention_count = subsystems
        .iter()
        .filter(|subsystem| subsystem.availability.needs_attention())
        .count();
    let not_integrated_count = subsystems
        .iter()
        .filter(|subsystem| {
            matches!(
                subsystem.availability,
                SubsystemAvailability::NotIntegrated { .. }
            )
        })
        .count();
    let unknown_count = subsystems
        .iter()
        .filter(|subsystem| {
            matches!(
                subsystem.availability,
                SubsystemAvailability::Unknown { .. }
            )
        })
        .count();

    SystemStatusProjection {
        subsystems,
        healthy_count,
        attention_count,
        not_integrated_count,
        unknown_count,
    }
}

impl SystemStatusProjection {
    /// A one-line summary for compact surfaces.
    pub fn headline(&self) -> String {
        if self.attention_count > 0 {
            format!("{} subsystems need attention", self.attention_count)
        } else if self.unknown_count > 0 {
            format!("{} subsystems unreported", self.unknown_count)
        } else {
            format!("{} subsystems healthy", self.healthy_count)
        }
    }

    pub fn status_label(&self, id: &str) -> Option<&'static str> {
        self.subsystems
            .iter()
            .find(|subsystem| subsystem.id == id)
            .map(|subsystem| subsystem.availability.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs<'a>(reported: &'a ReportedSubsystemHealth) -> SystemStatusInputs<'a> {
        SystemStatusInputs {
            runtime_status: "ready",
            kernel_status: "ready",
            event_system_status: "ready",
            scheduler_degraded: false,
            unavailable_tool_count: 0,
            total_tool_count: 12,
            reported,
        }
    }

    #[test]
    fn an_unreported_subsystem_is_unknown_and_never_assumed_healthy() {
        let reported = ReportedSubsystemHealth::default();

        let status = build_system_status(inputs(&reported));

        assert_eq!(status.status_label("voice.elevenlabs"), Some("unknown"));
        assert_eq!(status.status_label("provider.hermes"), Some("unknown"));
        assert_eq!(status.status_label("provider.openai"), Some("unknown"));
        assert_eq!(status.status_label("voice.wake_word"), Some("unknown"));
        // Calendar joined the reportable set when the panel stopped hardcoding
        // it as unimplemented — unreported, it is unknown like the rest, never
        // "not integrated": that label described a bridge that did not exist,
        // and it exists.
        assert_eq!(status.status_label("calendar"), Some("unknown"));
        assert_eq!(status.unknown_count, REPORTABLE_SUBSYSTEMS.len());
        assert_eq!(status.headline(), "5 subsystems unreported");
    }

    #[test]
    fn missing_subsystems_are_stated_rather_than_hidden() {
        let reported = ReportedSubsystemHealth::default();

        let status = build_system_status(inputs(&reported));

        for id in ["apple_news", "plugins"] {
            let subsystem = status
                .subsystems
                .iter()
                .find(|subsystem| subsystem.id == id)
                .unwrap_or_else(|| panic!("{id} must be listed, not omitted"));
            match &subsystem.availability {
                SubsystemAvailability::NotIntegrated { reason } => {
                    assert!(!reason.trim().is_empty(), "{id} must explain the absence");
                }
                other => panic!("{id} must be not_integrated, got {other:?}"),
            }
        }
        // Two now, not three: calendar left this list for the reported set the
        // day the panel stopped claiming its bridge was unimplemented.
        assert_eq!(status.not_integrated_count, 2);
    }

    #[test]
    fn a_missing_subsystem_never_counts_as_healthy_or_as_a_failure() {
        let reported = ReportedSubsystemHealth::default();

        let status = build_system_status(inputs(&reported));

        // Runtime, Kernel, event system, scheduler, tool registry.
        assert_eq!(status.healthy_count, 5);
        assert_eq!(status.attention_count, 0);
    }

    #[test]
    fn only_allowlisted_subsystems_may_be_reported_by_the_host() {
        let mut reported = ReportedSubsystemHealth::default();

        assert!(
            reported
                .record(SubsystemHealthReport {
                    id: "voice.elevenlabs".into(),
                    availability: SubsystemAvailability::Healthy,
                })
                .is_ok()
        );

        let error = reported
            .record(SubsystemHealthReport {
                id: "apple_news".into(),
                availability: SubsystemAvailability::Healthy,
            })
            .unwrap_err();
        assert!(error.contains("not a reportable subsystem"));

        // And calendar is on the reportable side of the line now — the shell
        // reads the real EventKit grant and says so.
        assert!(
            reported
                .record(SubsystemHealthReport {
                    id: "calendar".into(),
                    availability: SubsystemAvailability::Healthy,
                })
                .is_ok()
        );

        let status = build_system_status(inputs(&reported));
        assert_eq!(status.status_label("voice.elevenlabs"), Some("healthy"));
        assert_eq!(status.status_label("calendar"), Some("healthy"));
    }

    #[test]
    fn degraded_and_offline_core_services_are_distinguished() {
        let reported = ReportedSubsystemHealth::default();
        let status = build_system_status(SystemStatusInputs {
            runtime_status: "degraded",
            kernel_status: "starting",
            ..inputs(&reported)
        });

        assert_eq!(status.status_label("runtime"), Some("degraded"));
        assert_eq!(status.status_label("kernel"), Some("offline"));
        assert_eq!(status.attention_count, 2);
        assert_eq!(status.headline(), "2 subsystems need attention");
    }

    #[test]
    fn an_unavailable_tool_degrades_the_registry_with_its_real_count() {
        let reported = ReportedSubsystemHealth::default();
        let status = build_system_status(SystemStatusInputs {
            unavailable_tool_count: 4,
            total_tool_count: 12,
            ..inputs(&reported)
        });

        let registry = status
            .subsystems
            .iter()
            .find(|subsystem| subsystem.id == "tool_registry")
            .unwrap();
        match &registry.availability {
            SubsystemAvailability::Degraded { reason } => {
                assert_eq!(
                    reason,
                    "4 of 12 registered tools are unavailable to the executor"
                );
            }
            other => panic!("expected degraded, got {other:?}"),
        }
    }

    #[test]
    fn a_degraded_scheduler_is_surfaced() {
        let reported = ReportedSubsystemHealth::default();
        let status = build_system_status(SystemStatusInputs {
            scheduler_degraded: true,
            ..inputs(&reported)
        });

        assert_eq!(status.status_label("scheduler"), Some("degraded"));
    }

    #[test]
    fn a_reported_offline_provider_carries_its_reason() {
        let mut reported = ReportedSubsystemHealth::default();
        reported
            .record(SubsystemHealthReport {
                id: "provider.hermes".into(),
                availability: SubsystemAvailability::Offline {
                    reason: "The local gateway is not running".into(),
                },
            })
            .unwrap();

        let status = build_system_status(inputs(&reported));

        assert_eq!(status.status_label("provider.hermes"), Some("offline"));
        assert_eq!(status.attention_count, 1);
    }
}
