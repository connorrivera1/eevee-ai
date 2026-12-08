//! Drives a real `EeveeRuntime` through a registered goal and prints the
//! narration the owner would actually see.
//!
//! This exists so narration can be exercised end to end against the real
//! runtime rather than only against unit-test fixtures.
//!
//! ```sh
//! cargo run -p eevee-runtime --example narration_smoke
//! ```

use eevee_runtime::{EeveeRuntime, RegisteredGoalRequest};
use serde_json::json;

fn print_narration(label: &str, runtime: &EeveeRuntime) {
    let snapshot = runtime.snapshot();
    println!("\n── {label} ──");
    if snapshot.narration.is_empty() {
        println!("  (nothing to narrate)");
        return;
    }
    for entry in &snapshot.narration {
        println!(
            "  [{kind:^18}] {line}\n     active={active} approval_gated={gated} evidence_backed={evidence} tool={tool}",
            kind = format!("{:?}", entry.kind),
            line = entry.line,
            active = entry.active,
            gated = entry.approval_gated,
            evidence = entry.evidence_backed,
            tool = entry.tool_id.as_deref().unwrap_or("-"),
        );
    }
}

fn main() {
    let mut runtime = EeveeRuntime::start();
    print_narration("Boot — no goals yet", &runtime);

    // A read-only, low-stakes action. Per the Constitution this must dispatch
    // without an approval dialog, and narration must say so.
    let dispatch = runtime
        .create_registered_goal(RegisteredGoalRequest {
            owner_request: "Check that you're healthy".into(),
            objective: "Confirm the runtime and Kernel are ready".into(),
            tool_id: "eevee.runtime.inspect".into(),
            arguments: json!({}),
            exact_scope: Some("runtime:read".into()),
            consequence: Some("Reads Eevee's local runtime health without changing it".into()),
            context_fingerprint: Some("runtime-ready".into()),
        })
        .expect("the read-only goal should dispatch");

    println!("\ndispatch => {dispatch:?}");
    print_narration("Read-only goal in flight", &runtime);

    // A high-consequence action. The canonical approval gate must hold, and
    // narration must present it as waiting on the owner, never as progress.
    let gated = runtime.create_registered_goal(RegisteredGoalRequest {
        owner_request: "Write the summary out".into(),
        objective: "Write the run summary to a workspace artifact".into(),
        tool_id: "eevee.goal.write_artifact".into(),
        arguments: json!({
            "relative_path": "reports/narration-smoke.md",
            "content": "narration smoke"
        }),
        exact_scope: Some("workspace:write".into()),
        consequence: Some("Writes one file into the goal artifacts directory".into()),
        context_fingerprint: Some("artifact-write".into()),
    });

    match gated {
        Ok(dispatch) => println!("\nconsequential dispatch => {dispatch:?}"),
        Err(error) => println!("\nconsequential goal rejected => {error}"),
    }
    print_narration("After requesting a consequential action", &runtime);

    let snapshot = runtime.snapshot();
    println!("\npending approvals: {}", snapshot.pending_approvals.len());
    println!("narration entries: {}", snapshot.narration.len());

    // `--json` emits the exact wire snapshot the desktop UI consumes, so the
    // interface can be reviewed against real runtime output instead of a
    // hand-written fixture that might drift from the contract.
    if std::env::args().any(|argument| argument == "--json") {
        println!(
            "\n{}",
            serde_json::to_string(&snapshot).expect("the snapshot should serialize")
        );
    }
}
