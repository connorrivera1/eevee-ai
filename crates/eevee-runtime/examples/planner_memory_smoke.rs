//! Shows what memory actually reaches goal planning, against a real
//! `EeveeRuntime` and the real owner-settings gate.
//!
//! ```sh
//! cargo run -p eevee-runtime --example planner_memory_smoke
//! ```

use eevee_runtime::{
    EeveeRuntime, GOAL_PLANNER_PROVIDER_ID, MemoryCategory, MemoryKind, MemoryProvenance,
    MemoryProviderExposure, MemoryScope, MemorySensitivity, MemorySourceBasis, MemorySourceType,
    MemoryVerification, OwnerMemorySettings, StoreMemoryInput,
};
use std::collections::BTreeSet;

fn exposed_scope() -> MemoryScope {
    MemoryScope {
        provider_exposure: MemoryProviderExposure::AllowList,
        allowed_provider_ids: BTreeSet::from([GOAL_PLANNER_PROVIDER_ID.to_string()]),
        ..MemoryScope::default()
    }
}

fn memory(
    subject: &str,
    content: &str,
    sensitivity: MemorySensitivity,
    scope: MemoryScope,
    now: u64,
) -> StoreMemoryInput {
    StoreMemoryInput {
        category: MemoryCategory::Operational,
        kind: MemoryKind::Fact,
        subject: subject.into(),
        project: None,
        content: content.into(),
        structured_payload: serde_json::json!({}),
        confidence: Some(900),
        verification_status: Some(MemoryVerification::Verified),
        outcome: None,
        expires_at_unix_ms: None,
        stale_after_unix_ms: None,
        provenance: MemoryProvenance {
            source_type: MemorySourceType::Owner,
            basis: MemorySourceBasis::Explicit,
            actor_id: "owner".into(),
            observed_at_unix_ms: now,
            ..MemoryProvenance::default()
        },
        sensitivity,
        lifecycle: eevee_runtime::MemoryLifecycle::Confirmed,
        scope,
        related_job_id: None,
        related_incident_id: None,
        pinned: false,
    }
}

fn report(label: &str, runtime: &mut EeveeRuntime, objective: &str) {
    let recalled = runtime.recall_for_goal_planning(objective);
    println!("\n── {label} ──");
    println!("  objective: {objective}");
    if recalled.is_empty() {
        println!("  (no memory authorized for the planning provider)");
        return;
    }
    for entry in recalled {
        println!(
            "  [{basis:?}] {subject}: {content}  (confidence {confidence})",
            basis = entry.basis,
            subject = entry.subject,
            content = entry.content,
            confidence = entry.confidence,
        );
    }
}

fn main() {
    let mut runtime = EeveeRuntime::start();
    let now = 1_700_000_000_000;

    // Three memories: one public and provider-exposable, one public but not
    // marked for provider exposure, one personal.
    for (subject, content, sensitivity, scope) in [
        (
            "deployment window",
            "Deploys happen after 6pm on weekdays",
            MemorySensitivity::Public,
            exposed_scope(),
        ),
        (
            "deployment runbook",
            "The deployment runbook lives in docs/ops",
            MemorySensitivity::Public,
            MemoryScope::default(),
        ),
        (
            "deployment contact",
            "Deployment escalations go to the owner's personal phone",
            MemorySensitivity::Personal,
            exposed_scope(),
        ),
    ] {
        match runtime.store_owner_memory(memory(subject, content, sensitivity, scope, now)) {
            Ok(entry) => println!("stored {} ({:?})", entry.subject, entry.sensitivity),
            Err(error) => println!("refused to store {subject}: {error}"),
        }
    }

    report(
        "Stock owner settings (provider recall off)",
        &mut runtime,
        "plan a deployment window",
    );

    let revision = runtime.snapshot().snapshot_revision;
    runtime
        .update_owner_memory_settings(
            OwnerMemorySettings {
                allow_provider_recall: true,
                allowed_provider_ids: BTreeSet::from([GOAL_PLANNER_PROVIDER_ID.to_string()]),
                ..OwnerMemorySettings::default()
            },
            revision,
        )
        .expect("the owner should be able to authorize the planner");

    report(
        "Owner authorized the planning provider",
        &mut runtime,
        "plan a deployment window",
    );
    report(
        "An unrelated objective",
        &mut runtime,
        "render a video thumbnail",
    );
}
