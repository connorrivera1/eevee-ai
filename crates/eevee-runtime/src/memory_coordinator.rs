use eevee_events::{
    AuditEvent, CorrelationId, DomainEvent, EventEnvelope, EventPayload, ProjectionEvent,
};
use serde::{Deserialize, Serialize};

use super::{
    EeveeRuntime, MemoryCategory, MemoryCorrectionInput, MemoryEntry, MemoryKind, MemoryLifecycle,
    MemoryProvenance, MemorySensitivity, OwnerMemorySettings, now_unix_ms,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerMemoryMutationAction {
    Confirm,
    Reject,
    Expire,
    Delete,
    Pin,
    Unpin,
    Correct,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MemoryRecordUiSummary {
    pub id: String,
    pub kind: MemoryKind,
    pub category: MemoryCategory,
    pub subject: String,
    pub project: Option<String>,
    pub content: String,
    pub source: String,
    pub provenance: MemoryProvenance,
    pub sensitivity: MemorySensitivity,
    pub lifecycle: MemoryLifecycle,
    pub confidence: u16,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    pub last_used_at_unix_ms: Option<u64>,
    pub expires_at_unix_ms: Option<u64>,
    pub pinned: bool,
    pub revision: u32,
}

impl MemoryRecordUiSummary {
    fn from_owner_visible_entry(entry: MemoryEntry) -> Self {
        let protected = matches!(
            entry.sensitivity,
            MemorySensitivity::Secret | MemorySensitivity::HighRisk
        );
        let provenance = if protected {
            MemoryProvenance {
                actor_id: "protected".into(),
                source_reference: None,
                ..entry.provenance
            }
        } else {
            entry.provenance
        };
        Self {
            id: entry.id,
            kind: entry.kind,
            category: entry.category,
            subject: if protected {
                "Protected memory".into()
            } else {
                entry.subject
            },
            project: if protected { None } else { entry.project },
            content: if protected {
                String::new()
            } else {
                entry.content
            },
            source: if protected {
                "protected".into()
            } else {
                entry.source
            },
            provenance,
            sensitivity: entry.sensitivity,
            lifecycle: entry.lifecycle,
            confidence: entry.confidence,
            created_at_unix_ms: entry.created_at_unix_ms,
            updated_at_unix_ms: entry.updated_at_unix_ms,
            last_used_at_unix_ms: entry.last_used_at_unix_ms,
            expires_at_unix_ms: entry.expires_at_unix_ms,
            pinned: entry.pinned,
            revision: entry.revision,
        }
    }
}

impl EeveeRuntime {
    pub fn owner_memory_settings(&self) -> &OwnerMemorySettings {
        self.memory.owner_memory_settings()
    }

    pub fn owner_memory_records(&self) -> Vec<MemoryRecordUiSummary> {
        self.memory
            .inspect_memories(true)
            .into_iter()
            .filter(|entry| entry.scope.owner_visible)
            .map(MemoryRecordUiSummary::from_owner_visible_entry)
            .collect()
    }

    pub fn update_owner_memory_settings(
        &mut self,
        settings: OwnerMemorySettings,
        expected_revision: u64,
    ) -> Result<(), String> {
        self.require_memory_snapshot_revision(expected_revision)?;
        let memory_enabled = settings.memory_enabled;
        let learning_enabled = settings.learning_enabled;
        self.memory.set_owner_memory_settings(settings)?;
        self.latest_event_summary = "Owner memory settings updated".into();
        let correlation_id = CorrelationId::new(format!(
            "owner-memory-settings-{}",
            self.snapshot_revision.saturating_add(1)
        ));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::MemorySettingsChanged {
                memory_enabled,
                learning_enabled,
            }),
            "owner",
            "eevee-memory",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "owner",
            "eevee-memory",
            correlation_id,
        ));
        Ok(())
    }

    pub fn mutate_owner_memory_record(
        &mut self,
        memory_id: &str,
        action: OwnerMemoryMutationAction,
        correction_content: Option<String>,
        reason: Option<String>,
        expected_revision: u64,
    ) -> Result<MemoryEntry, String> {
        self.mutate_owner_memory_record_at(
            memory_id,
            action,
            correction_content,
            reason,
            expected_revision,
            now_unix_ms(),
        )
    }

    pub fn mutate_owner_memory_record_at(
        &mut self,
        memory_id: &str,
        action: OwnerMemoryMutationAction,
        correction_content: Option<String>,
        reason: Option<String>,
        expected_revision: u64,
        now: u64,
    ) -> Result<MemoryEntry, String> {
        self.require_memory_snapshot_revision(expected_revision)?;
        let entry = match action {
            OwnerMemoryMutationAction::Confirm => {
                self.memory.confirm_memory(memory_id, "owner", now)?
            }
            OwnerMemoryMutationAction::Reject => {
                self.memory.reject_memory(memory_id, "owner", now)?
            }
            OwnerMemoryMutationAction::Expire => {
                self.memory.expire_memory(memory_id, "owner", now)?
            }
            OwnerMemoryMutationAction::Delete => {
                self.memory.delete_memory(memory_id, "owner", now)?
            }
            OwnerMemoryMutationAction::Pin => self
                .memory
                .set_memory_pinned(memory_id, true, "owner", now)?,
            OwnerMemoryMutationAction::Unpin => self
                .memory
                .set_memory_pinned(memory_id, false, "owner", now)?,
            OwnerMemoryMutationAction::Correct => {
                let content = correction_content
                    .filter(|content| !content.trim().is_empty())
                    .ok_or_else(|| "Replacement memory content is required".to_string())?;
                let reason = reason
                    .filter(|reason| !reason.trim().is_empty())
                    .ok_or_else(|| "A memory correction reason is required".to_string())?;
                let current = self
                    .memory
                    .inspect_memory(memory_id)
                    .ok_or_else(|| format!("Unknown memory '{memory_id}'"))?;
                self.memory.correct_memory(
                    memory_id,
                    MemoryCorrectionInput {
                        content,
                        structured_payload: current.structured_payload,
                        reason,
                        actor_id: "owner".into(),
                        confidence: None,
                        owner_confirmed: true,
                    },
                    now,
                )?
            }
        };

        let action_label = owner_memory_action_label(action);
        let lifecycle = memory_lifecycle_label(entry.lifecycle);
        self.latest_event_summary = format!("Owner memory {action_label} recorded");
        let correlation_id =
            CorrelationId::new(format!("owner-memory-{}-{}", action_label, entry.id));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::MemoryRecordChanged {
                memory_id: entry.id.clone(),
                action: action_label.into(),
                lifecycle: lifecycle.into(),
                revision: entry.revision,
            }),
            "owner",
            "eevee-memory",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::MemoryMutationRecorded {
                memory_id: entry.id.clone(),
                action: action_label.into(),
                lifecycle: lifecycle.into(),
                revision: entry.revision,
            }),
            "owner",
            "eevee-memory",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
            "owner",
            "eevee-memory",
            correlation_id,
        ));
        Ok(entry)
    }

    fn require_memory_snapshot_revision(&self, expected_revision: u64) -> Result<(), String> {
        if self.snapshot_revision == expected_revision {
            Ok(())
        } else {
            Err(format!(
                "Memory state changed: expected snapshot revision {expected_revision}, current revision is {}",
                self.snapshot_revision
            ))
        }
    }
}

fn owner_memory_action_label(action: OwnerMemoryMutationAction) -> &'static str {
    match action {
        OwnerMemoryMutationAction::Confirm => "confirm",
        OwnerMemoryMutationAction::Reject => "reject",
        OwnerMemoryMutationAction::Expire => "expire",
        OwnerMemoryMutationAction::Delete => "delete",
        OwnerMemoryMutationAction::Pin => "pin",
        OwnerMemoryMutationAction::Unpin => "unpin",
        OwnerMemoryMutationAction::Correct => "correct",
    }
}

pub(crate) fn memory_lifecycle_label(lifecycle: MemoryLifecycle) -> &'static str {
    match lifecycle {
        MemoryLifecycle::Observed => "observed",
        MemoryLifecycle::Candidate => "candidate",
        MemoryLifecycle::Inferred => "inferred",
        MemoryLifecycle::Proposed => "proposed",
        MemoryLifecycle::Confirmed => "confirmed",
        MemoryLifecycle::Active => "active",
        MemoryLifecycle::Stale => "stale",
        MemoryLifecycle::Expired => "expired",
        MemoryLifecycle::Rejected => "rejected",
        MemoryLifecycle::Deleted => "deleted",
    }
}

#[cfg(test)]
mod tests {
    use eevee_events::{AuditEvent, DomainEvent, EventPayload};

    use super::*;

    #[test]
    fn owner_memory_mutation_is_revision_bound_and_metadata_only() {
        let mut runtime = EeveeRuntime::start();
        let entry = runtime
            .remember_preference(
                "answer style".into(),
                None,
                "Concise".into(),
                "owner".into(),
            )
            .unwrap();
        let revision = runtime.snapshot_revision;
        let corrected = runtime
            .mutate_owner_memory_record_at(
                &entry.id,
                OwnerMemoryMutationAction::Correct,
                Some("Direct".into()),
                Some("Owner correction".into()),
                revision,
                20_000,
            )
            .unwrap();
        assert_eq!(corrected.lifecycle, MemoryLifecycle::Confirmed);
        assert_eq!(corrected.content, "Direct");

        let serialized_events = runtime
            .event_log
            .iter()
            .filter(|event| {
                matches!(
                    event.payload,
                    EventPayload::Domain(DomainEvent::MemoryRecordChanged { .. })
                        | EventPayload::Audit(AuditEvent::MemoryMutationRecorded { .. })
                )
            })
            .map(|event| serde_json::to_string(event).unwrap())
            .collect::<String>();
        assert!(!serialized_events.contains("Direct"));
        assert!(!serialized_events.contains("Owner correction"));

        let stale = runtime.mutate_owner_memory_record_at(
            &entry.id,
            OwnerMemoryMutationAction::Pin,
            None,
            None,
            revision,
            20_001,
        );
        assert!(stale.unwrap_err().contains("Memory state changed"));
    }

    #[test]
    fn disabling_recall_preserves_owner_inspection_and_durable_settings() {
        let mut runtime = EeveeRuntime::start();
        runtime
            .remember_preference(
                "briefing style".into(),
                None,
                "Guided".into(),
                "owner".into(),
            )
            .unwrap();
        let revision = runtime.snapshot_revision;
        let mut settings = runtime.owner_memory_settings().clone();
        settings.memory_enabled = false;
        runtime
            .update_owner_memory_settings(settings.clone(), revision)
            .unwrap();

        assert_eq!(runtime.owner_memory_settings(), &settings);
        assert_eq!(runtime.owner_memory_records().len(), 1);
        assert!(runtime.memory.entries().is_empty());

        let restored = EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        assert_eq!(restored.owner_memory_settings(), &settings);
        assert_eq!(restored.owner_memory_records().len(), 1);
    }
}
