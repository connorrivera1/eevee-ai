// The provider is compiled straight into this test binary so its parsers can
// be exercised without a Tauri app around them. Tauri commands are unreachable
// here by construction — nothing invokes them — so their dead-code warnings
// are noise about the harness, not about the module.
#![allow(dead_code)]

#[path = "../src/ambient_hud.rs"]
mod ambient_hud;

// The production crate persists the news rundown into Core. This isolated
// parser harness has no RuntimeState, so it supplies the same boundary as a
// no-op and keeps its tests focused on feed parsing.
fn sync_news_surface_state(
    _app: &tauri::AppHandle,
    _snapshot: &ambient_hud::AmbientHudSnapshot,
    _updated_at_unix_ms: u64,
) -> Result<(), String> {
    Ok(())
}
