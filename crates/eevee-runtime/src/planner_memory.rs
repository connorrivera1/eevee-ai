//! Memory recall for goal planning.
//!
//! The goal planner runs on Hermes, which is a **model provider**. The Memory
//! Specification allows memory into provider context only when it is relevant,
//! its sensitivity permits exposure, the provider is allowed for that context,
//! the owner or policy authorizes it, and the amount is minimized. The
//! Constitution adds that credentials may never enter model context and that
//! provider context must be minimized.
//!
//! So recall here goes through [`MemoryRequester::Provider`], which is
//! deny-by-default: memory reaches the planner only when the owner has
//! enabled provider recall, allowlisted this provider, marked the individual
//! memory for provider exposure, allowlisted this provider on that memory, and
//! the memory is `Public` sensitivity. With stock settings nothing is
//! exposed — which is the correct default, not a broken wiring.
//!
//! Recalled entries are projected into [`PlannerMemory`], a narrow shape. Raw
//! `MemoryEntry` values never reach a provider prompt: no provenance actor, no
//! scope, no structured payload, no revision history.

use crate::memory::{
    MemoryCategory, MemoryEntry, MemoryLifecycle, MemoryRequester, MemoryService,
    MemorySourceBasis, ScopedMemoryQuery,
};
use serde::{Deserialize, Serialize};

/// The provider identity the owner allowlists to let memory reach planning.
pub const GOAL_PLANNER_PROVIDER_ID: &str = "eevee.provider.hermes-planner";

/// Provider context must be minimized, so planning sees very few memories.
pub const MAX_PLANNER_MEMORIES: usize = 5;

const MAX_PLANNER_MEMORY_SUBJECT_CHARS: usize = 120;
const MAX_PLANNER_MEMORY_CONTENT_CHARS: usize = 400;

/// Whether the planner is reading an explicit owner statement or something
/// Eevee inferred. Inferred memory must stay distinguishable from user truth.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlannerMemoryBasis {
    OwnerStated,
    Inferred,
}

/// The narrow projection of a memory that a planning provider may see.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlannerMemory {
    pub memory_id: String,
    pub subject: String,
    pub content: String,
    pub basis: PlannerMemoryBasis,
    /// Confidence in basis points (0-1000).
    pub confidence: u16,
}

fn bounded(value: &str, max_chars: usize) -> String {
    let trimmed = value.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    trimmed.chars().take(max_chars).collect()
}

fn project(entry: &MemoryEntry) -> PlannerMemory {
    PlannerMemory {
        memory_id: bounded(&entry.id, 120),
        subject: bounded(&entry.subject, MAX_PLANNER_MEMORY_SUBJECT_CHARS),
        content: bounded(&entry.content, MAX_PLANNER_MEMORY_CONTENT_CHARS),
        basis: match entry.provenance.basis {
            MemorySourceBasis::Explicit => PlannerMemoryBasis::OwnerStated,
            _ => PlannerMemoryBasis::Inferred,
        },
        confidence: entry.confidence,
    }
}

/// Recalls the smallest useful memory set for planning one objective.
///
/// `objective` is matched as a search query, so only memory relevant to this
/// specific request is considered. Sensitive and external memory is excluded,
/// and only `Confirmed` or `Active` entries qualify — a candidate, inferred, or
/// proposed memory is not user truth and must not steer a plan.
pub fn recall_for_goal_planning(
    memory: &mut MemoryService,
    objective: &str,
    now_unix_ms: u64,
) -> Vec<PlannerMemory> {
    if objective.trim().is_empty() {
        return Vec::new();
    }

    memory
        .recall_scoped(&ScopedMemoryQuery {
            query: objective.to_string(),
            categories: vec![
                MemoryCategory::User,
                MemoryCategory::Operational,
                MemoryCategory::Analytical,
            ],
            limit: Some(MAX_PLANNER_MEMORIES),
            now_unix_ms: Some(now_unix_ms),
            requester: MemoryRequester::Provider {
                provider_id: GOAL_PLANNER_PROVIDER_ID.to_string(),
            },
            include_unconfirmed: false,
            allow_sensitive: false,
            allow_external: false,
            ..ScopedMemoryQuery::default()
        })
        .into_iter()
        .filter(|entry| {
            matches!(
                entry.lifecycle,
                MemoryLifecycle::Confirmed | MemoryLifecycle::Active
            )
        })
        .take(MAX_PLANNER_MEMORIES)
        .map(|entry| project(&entry))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{
        MemoryKind, MemoryProvenance, MemoryProviderExposure, MemoryScope, MemorySensitivity,
        MemorySourceType, OwnerMemorySettings, StoreMemoryInput,
    };
    use std::collections::BTreeSet;

    const NOW: u64 = 1_000_000;

    fn opted_in_settings() -> OwnerMemorySettings {
        OwnerMemorySettings {
            allow_provider_recall: true,
            allowed_provider_ids: BTreeSet::from([GOAL_PLANNER_PROVIDER_ID.to_string()]),
            ..OwnerMemorySettings::default()
        }
    }

    fn exposed_scope() -> MemoryScope {
        MemoryScope {
            provider_exposure: MemoryProviderExposure::AllowList,
            allowed_provider_ids: BTreeSet::from([GOAL_PLANNER_PROVIDER_ID.to_string()]),
            ..MemoryScope::default()
        }
    }

    /// An owner-stated, provider-exposable memory unless overridden.
    fn input(subject: &str, content: &str, sensitivity: MemorySensitivity) -> StoreMemoryInput {
        StoreMemoryInput {
            category: MemoryCategory::Operational,
            kind: MemoryKind::Fact,
            subject: subject.to_string(),
            project: None,
            content: content.to_string(),
            structured_payload: serde_json::json!({}),
            confidence: Some(900),
            verification_status: Some(crate::memory::MemoryVerification::Verified),
            outcome: None,
            expires_at_unix_ms: None,
            stale_after_unix_ms: None,
            provenance: MemoryProvenance {
                source_type: MemorySourceType::Owner,
                basis: MemorySourceBasis::Explicit,
                actor_id: "owner".into(),
                observed_at_unix_ms: NOW,
                ..MemoryProvenance::default()
            },
            sensitivity,
            lifecycle: MemoryLifecycle::Confirmed,
            scope: exposed_scope(),
            related_job_id: None,
            related_incident_id: None,
            pinned: false,
        }
    }

    fn inferred_input() -> StoreMemoryInput {
        StoreMemoryInput {
            provenance: MemoryProvenance {
                source_type: MemorySourceType::Runtime,
                basis: MemorySourceBasis::Inferred,
                actor_id: "runtime".into(),
                observed_at_unix_ms: NOW,
                ..MemoryProvenance::default()
            },
            ..input(
                "deployment window",
                "Deploys seem to happen in the evening",
                MemorySensitivity::Public,
            )
        }
    }

    fn store(memory: &mut MemoryService, input: StoreMemoryInput) -> String {
        memory
            .store_memory(input, NOW)
            .expect("the memory should store")
            .id
    }

    fn service_with_public_memory() -> MemoryService {
        let mut memory = MemoryService::default();
        memory
            .set_owner_memory_settings(opted_in_settings())
            .expect("settings should apply");
        store(
            &mut memory,
            input(
                "deployment window",
                "Deploys happen after 6pm on weekdays",
                MemorySensitivity::Public,
            ),
        );
        memory
    }

    #[test]
    fn nothing_reaches_the_planner_under_stock_owner_settings() {
        let mut memory = MemoryService::default();
        store(
            &mut memory,
            input(
                "deployment window",
                "Deploys happen after 6pm on weekdays",
                MemorySensitivity::Public,
            ),
        );

        let recalled = recall_for_goal_planning(&mut memory, "plan a deployment", NOW);

        assert!(
            recalled.is_empty(),
            "provider recall is off by default; memory must not reach a provider prompt"
        );
    }

    #[test]
    fn opted_in_public_memory_reaches_the_planner() {
        let mut memory = service_with_public_memory();

        let recalled = recall_for_goal_planning(&mut memory, "plan a deployment window", NOW);

        assert_eq!(recalled.len(), 1);
        assert_eq!(recalled[0].subject, "deployment window");
        assert_eq!(recalled[0].basis, PlannerMemoryBasis::OwnerStated);
        assert!(!recalled[0].memory_id.is_empty());
    }

    #[test]
    fn a_memory_not_marked_for_provider_exposure_is_withheld() {
        let mut memory = MemoryService::default();
        memory
            .set_owner_memory_settings(opted_in_settings())
            .expect("settings should apply");
        store(
            &mut memory,
            StoreMemoryInput {
                scope: MemoryScope::default(),
                ..input(
                    "deployment window",
                    "Deploys happen after 6pm on weekdays",
                    MemorySensitivity::Public,
                )
            },
        );

        let recalled = recall_for_goal_planning(&mut memory, "plan a deployment", NOW);

        assert!(recalled.is_empty());
    }

    #[test]
    fn personal_and_sensitive_memory_never_reaches_a_planning_provider() {
        for sensitivity in [
            MemorySensitivity::Personal,
            MemorySensitivity::Sensitive,
            MemorySensitivity::Secret,
            MemorySensitivity::HighRisk,
        ] {
            let mut memory = MemoryService::default();
            memory
                .set_owner_memory_settings(OwnerMemorySettings {
                    allow_sensitive_storage: true,
                    ..opted_in_settings()
                })
                .expect("settings should apply");
            let stored = memory.store_memory(
                input(
                    "deployment window",
                    "Deploys happen after 6pm on weekdays",
                    sensitivity,
                ),
                NOW,
            );
            if stored.is_err() {
                // Refusing to store it at all is an even stronger guarantee.
                continue;
            }

            let recalled = recall_for_goal_planning(&mut memory, "plan a deployment", NOW);

            assert!(
                recalled.is_empty(),
                "{sensitivity:?} memory must not enter provider context"
            );
        }
    }

    #[test]
    fn irrelevant_memory_is_not_pulled_into_the_plan() {
        let mut memory = service_with_public_memory();

        let recalled = recall_for_goal_planning(&mut memory, "render a video thumbnail", NOW);

        assert!(recalled.is_empty());
    }

    #[test]
    fn an_empty_objective_recalls_nothing() {
        let mut memory = service_with_public_memory();

        assert!(recall_for_goal_planning(&mut memory, "   ", NOW).is_empty());
    }

    #[test]
    fn expired_memory_is_not_recalled_for_planning() {
        let mut memory = MemoryService::default();
        memory
            .set_owner_memory_settings(opted_in_settings())
            .expect("settings should apply");
        memory
            .store_memory(
                StoreMemoryInput {
                    expires_at_unix_ms: Some(NOW - 1),
                    ..input(
                        "deployment window",
                        "Deploys happen after 6pm on weekdays",
                        MemorySensitivity::Public,
                    )
                },
                NOW - 10,
            )
            .expect("the memory should store");

        let recalled = recall_for_goal_planning(&mut memory, "plan a deployment", NOW);

        assert!(recalled.is_empty());
    }

    #[test]
    fn stale_memory_is_not_recalled_for_planning() {
        let mut memory = MemoryService::default();
        memory
            .set_owner_memory_settings(opted_in_settings())
            .expect("settings should apply");
        memory
            .store_memory(
                StoreMemoryInput {
                    stale_after_unix_ms: Some(NOW - 1),
                    ..input(
                        "deployment window",
                        "Deploys happen after 6pm on weekdays",
                        MemorySensitivity::Public,
                    )
                },
                NOW - 10,
            )
            .expect("the memory should store");

        assert!(recall_for_goal_planning(&mut memory, "plan a deployment", NOW).is_empty());
    }

    #[test]
    fn the_planner_projection_carries_no_scope_provenance_or_payload() {
        let mut memory = service_with_public_memory();

        let recalled = recall_for_goal_planning(&mut memory, "plan a deployment window", NOW);
        assert_eq!(recalled.len(), 1);
        let serialized = serde_json::to_string(&recalled).unwrap();

        for forbidden in [
            "provenance",
            "scope",
            "structured_payload",
            "revisions",
            "sensitivity",
            "allowed_provider_ids",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "planner memory leaked {forbidden}"
            );
        }
    }

    #[test]
    fn provider_context_is_bounded() {
        let mut memory = MemoryService::default();
        memory
            .set_owner_memory_settings(opted_in_settings())
            .expect("settings should apply");
        let long = "d".repeat(MAX_PLANNER_MEMORY_CONTENT_CHARS + 50);
        for index in 0..MAX_PLANNER_MEMORIES + 4 {
            store(
                &mut memory,
                input(
                    &format!("deployment window {index}"),
                    &long,
                    MemorySensitivity::Public,
                ),
            );
        }

        let recalled = recall_for_goal_planning(&mut memory, "deployment window", NOW);

        assert_eq!(recalled.len(), MAX_PLANNER_MEMORIES);
        for entry in &recalled {
            assert!(entry.content.chars().count() <= MAX_PLANNER_MEMORY_CONTENT_CHARS);
            assert!(entry.subject.chars().count() <= MAX_PLANNER_MEMORY_SUBJECT_CHARS);
        }
    }

    /// Storing an inferred memory normalizes it to `Inferred`, which is not
    /// user truth, so planning must not see it at all until the owner
    /// confirms it.
    #[test]
    fn an_unconfirmed_inferred_memory_never_reaches_the_planner() {
        let mut memory = MemoryService::default();
        memory
            .set_owner_memory_settings(opted_in_settings())
            .expect("settings should apply");
        store(&mut memory, inferred_input());

        assert!(recall_for_goal_planning(&mut memory, "plan a deployment window", NOW).is_empty());
    }

    /// Once the owner confirms it, it may inform a plan - but it must still
    /// be labelled inferred, never presented as something the owner stated.
    #[test]
    fn a_confirmed_inferred_memory_stays_labelled_inferred() {
        let mut memory = MemoryService::default();
        memory
            .set_owner_memory_settings(opted_in_settings())
            .expect("settings should apply");
        let id = store(&mut memory, inferred_input());
        memory
            .confirm_memory(&id, "owner", NOW + 1)
            .expect("the owner should be able to confirm it");

        let recalled = recall_for_goal_planning(&mut memory, "plan a deployment window", NOW + 2);

        assert_eq!(recalled.len(), 1);
        assert_eq!(recalled[0].basis, PlannerMemoryBasis::Inferred);
    }
}
