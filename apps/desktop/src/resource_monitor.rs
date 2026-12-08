//! Host resource observations and ordered graceful degradation.
//!
//! The sampler uses fixed macOS commands with no caller-controlled arguments.
//! GPU load and temperature remain `None` until a stable supported source is
//! available; unavailable measurements are never invented as zero.

use std::collections::BTreeSet;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eevee_runtime::domains::{DegradationStep, ResourceSnapshot};
use tauri::{AppHandle, Emitter, Manager};

const SAMPLE_INTERVAL: Duration = Duration::from_secs(30);

pub(crate) async fn run_resource_monitor_loop(app: AppHandle) {
    let mut interval = tokio::time::interval(SAMPLE_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let measured = tauri::async_runtime::spawn_blocking(sample_resource_snapshot).await;
        match measured {
            Ok(Ok(snapshot)) => commit_snapshot(&app, snapshot),
            Ok(Err(error)) => crate::note(&format!("[resources] sample unavailable: {error}")),
            Err(error) => crate::note(&format!("[resources] sampler did not finish: {error}")),
        }
    }
}

pub(crate) fn degradation_active(app: &AppHandle, step: DegradationStep) -> bool {
    app.state::<crate::RuntimeState>()
        .runtime
        .lock()
        .map(|runtime| {
            runtime
                .domain_state()
                .resources
                .active_degradations
                .contains(&step)
        })
        .unwrap_or(false)
}

pub(crate) fn work_paused(app: &AppHandle, target: &str) -> bool {
    app.state::<crate::RuntimeState>()
        .runtime
        .lock()
        .map(|runtime| {
            runtime.domain_state().controls.shutdown_requested
                || runtime
                    .domain_state()
                    .controls
                    .paused_targets
                    .contains("all")
                || runtime
                    .domain_state()
                    .controls
                    .paused_targets
                    .contains(target)
        })
        .unwrap_or(true)
}

fn commit_snapshot(app: &AppHandle, snapshot: ResourceSnapshot) {
    let state = app.state::<crate::RuntimeState>();
    let domain = {
        let Ok(mut runtime) = state.runtime.lock() else {
            return;
        };
        if runtime
            .apply_domain_mutation(|domain| domain.resources.observe(snapshot).map(|_| ()))
            .is_err()
        {
            return;
        }
        if state.store.save(&runtime.persisted_state()).is_err() {
            return;
        }
        runtime.domain_state().clone()
    };
    let _ = app.emit("domain-state://updated", domain);
}

#[cfg(target_os = "macos")]
fn sample_resource_snapshot() -> Result<ResourceSnapshot, String> {
    let total = fixed_output("/usr/sbin/sysctl", &["-n", "hw.memsize"])?
        .trim()
        .parse::<u64>()
        .map_err(|_| "hw.memsize returned an invalid value".to_string())?;
    let vm = fixed_output("/usr/bin/vm_stat", &[])?;
    let swap = fixed_output("/usr/sbin/sysctl", &["-n", "vm.swapusage"])?;
    let processes = fixed_output("/bin/ps", &["-axo", "%cpu=,comm="])?;
    let logical_cpus = fixed_output("/usr/sbin/sysctl", &["-n", "hw.logicalcpu"])
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(1);

    let page_size = vm_stat_page_size(&vm).unwrap_or(4_096);
    let pages = |label: &str| vm_stat_pages(&vm, label).unwrap_or_default() * page_size;
    let available = pages("Pages free")
        .saturating_add(pages("Pages inactive"))
        .saturating_add(pages("Pages speculative"));
    let memory_used_bytes = total.saturating_sub(available.min(total));
    let swap_used_bytes = swap_field(&swap, "used").unwrap_or_default();
    let (cpu_milli, browser_process_count) = process_measurements(&processes, logical_cpus);
    let mut leaking_service_ids = BTreeSet::new();
    if browser_process_count > 40 {
        leaking_service_ids.insert("browser".into());
    }

    Ok(ResourceSnapshot {
        memory_used_bytes,
        memory_total_bytes: total,
        swap_used_bytes,
        cpu_milli,
        gpu_milli: None,
        temperature_milli_celsius: None,
        inference_latency_ms: None,
        // Runtime persistence is synchronous and has no background DB queue.
        database_queue_depth: 0,
        browser_process_count,
        leaking_service_ids,
        measured_at_unix_ms: now_unix_ms(),
    })
}

#[cfg(not(target_os = "macos"))]
fn sample_resource_snapshot() -> Result<ResourceSnapshot, String> {
    Err("resource monitoring is available only on the production macOS host".into())
}

fn fixed_output(program: &str, arguments: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(arguments)
        .output()
        .map_err(|error| format!("{program} could not start: {error}"))?;
    if !output.status.success() {
        return Err(format!("{program} exited without a measurement"));
    }
    String::from_utf8(output.stdout).map_err(|_| format!("{program} returned non-UTF-8 output"))
}

fn vm_stat_page_size(output: &str) -> Option<u64> {
    output
        .lines()
        .next()?
        .split("page size of")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn vm_stat_pages(output: &str, label: &str) -> Option<u64> {
    output
        .lines()
        .find(|line| line.starts_with(label))?
        .split(':')
        .nth(1)?
        .trim()
        .trim_end_matches('.')
        .parse()
        .ok()
}

fn swap_field(output: &str, label: &str) -> Option<u64> {
    let token = output
        .split(&format!("{label} = "))
        .nth(1)?
        .split_whitespace()
        .next()?;
    let (number, unit) = token.split_at(token.len().checked_sub(1)?);
    let scale = match unit {
        "K" => 1_024.0,
        "M" => 1_024.0 * 1_024.0,
        "G" => 1_024.0 * 1_024.0 * 1_024.0,
        _ => return None,
    };
    number
        .parse::<f64>()
        .ok()
        .map(|value| (value * scale) as u64)
}

fn process_measurements(output: &str, logical_cpus: u64) -> (u16, u32) {
    let mut cpu_percent = 0.0_f64;
    let mut browser_process_count = 0_u32;
    for line in output.lines() {
        let line = line.trim();
        let Some((cpu, command)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        cpu_percent += cpu.parse::<f64>().unwrap_or_default().max(0.0);
        let command = command.trim().to_ascii_lowercase();
        if command.contains("google chrome")
            || command.contains("chromium")
            || command.contains("com.google.chrome")
        {
            browser_process_count = browser_process_count.saturating_add(1);
        }
    }
    let normalized_percent = cpu_percent / logical_cpus.max(1) as f64;
    let cpu_milli = (normalized_percent * 10.0).round().clamp(0.0, 1_000.0) as u16;
    (cpu_milli, browser_process_count)
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_resource_parsers_preserve_measured_units() {
        let vm = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free: 100.\nPages inactive: 200.\nPages speculative: 50.\n";
        assert_eq!(vm_stat_page_size(vm), Some(16_384));
        assert_eq!(vm_stat_pages(vm, "Pages inactive"), Some(200));
        assert_eq!(
            swap_field("total = 8.00G  used = 1.50G  free = 6.50G", "used"),
            Some(1_610_612_736)
        );
    }

    #[test]
    fn cpu_is_normalized_and_browser_processes_are_counted() {
        let output = " 50.0 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome\n 25.0 /Applications/Google Chrome.app/Contents/Frameworks/Helper\n 25.0 /usr/bin/other\n";
        assert_eq!(process_measurements(output, 10), (100, 2));
    }
}
