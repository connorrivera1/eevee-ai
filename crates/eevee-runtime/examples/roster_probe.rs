fn main() {
    let dir = std::path::PathBuf::from(std::env::var("HOME").unwrap())
        .join("Library/Application Support/com.eevee.desktop/agents");
    let roster = eevee_runtime::roster::load_roster(&dir).unwrap();
    println!("roster size: {}", roster.len());
    let goals = [
        "His standing goals live at /vault/goals.md and have not had a pass in at least 1 hours. Open that file, work out which items are genuinely outstanding right now, and take the most valuable of them to done.",
        "Publish preflight for RankForge slot, checking spacing, sources and channel auth before the scheduled publish time",
        "Triage the inbox for anything overdue and clear the calendar backlog",
        "Investigate why the Tauri desktop app's IPC layer is dropping events between the frontend and backend",
        "Write a blog post about the history of jazz",
        "Fix the flaky CI pipeline that keeps failing on the deploy step",
        "Optimize the ffmpeg transcoding pipeline for the video upload feature",
    ];
    for goal in goals {
        let decision = eevee_runtime::roster::classify(goal, &roster);
        println!("\nGOAL: {goal}\n  -> {}", decision.describe());
    }
}
