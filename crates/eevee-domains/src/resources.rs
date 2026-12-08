use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourcePressure {
    Normal,
    Elevated,
    Constrained,
    Critical,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceSnapshot {
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub cpu_milli: u16,
    pub gpu_milli: Option<u16>,
    pub temperature_milli_celsius: Option<u32>,
    pub inference_latency_ms: Option<u64>,
    pub database_queue_depth: u64,
    pub browser_process_count: u32,
    pub leaking_service_ids: BTreeSet<String>,
    pub measured_at_unix_ms: u64,
}

impl ResourceSnapshot {
    pub fn validate(&self) -> Result<(), String> {
        if self.memory_total_bytes == 0 || self.memory_used_bytes > self.memory_total_bytes {
            return Err("Invalid memory measurement".into());
        }
        if self.cpu_milli > 1_000 || self.gpu_milli.is_some_and(|value| value > 1_000) {
            return Err("CPU/GPU measurements must be 0-1000".into());
        }
        Ok(())
    }

    pub fn pressure(&self) -> ResourcePressure {
        let memory_milli = self.memory_used_bytes.saturating_mul(1_000) / self.memory_total_bytes;
        if memory_milli >= 950 || self.swap_used_bytes >= 8 * 1_024 * 1_024 * 1_024 {
            ResourcePressure::Critical
        } else if memory_milli >= 875 || self.swap_used_bytes >= 4 * 1_024 * 1_024 * 1_024 {
            ResourcePressure::Constrained
        } else if memory_milli >= 750 || self.swap_used_bytes >= 1_024 * 1_024 * 1_024 {
            ResourcePressure::Elevated
        } else {
            ResourcePressure::Normal
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DegradationStep {
    ReduceBackgroundVision,
    ReduceRetainedFrames,
    PauseOptionalIndexing,
    ReduceLocalModelContext,
    DeferLowPriorityTasks,
}

const DEGRADATION_ORDER: [DegradationStep; 5] = [
    DegradationStep::ReduceBackgroundVision,
    DegradationStep::ReduceRetainedFrames,
    DegradationStep::PauseOptionalIndexing,
    DegradationStep::ReduceLocalModelContext,
    DegradationStep::DeferLowPriorityTasks,
];

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceManagerState {
    pub latest: Option<ResourceSnapshot>,
    #[serde(default)]
    pub active_degradations: BTreeSet<DegradationStep>,
    #[serde(default)]
    pub preserved_services: BTreeSet<String>,
    #[serde(default)]
    pub service_leak_counts: BTreeMap<String, u16>,
    #[serde(default)]
    pub soak: ResourceSoakSummary,
    #[serde(default)]
    consecutive_normal_samples: u8,
    pub updated_at_unix_ms: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceSoakSummary {
    pub started_at_unix_ms: Option<u64>,
    pub last_sample_at_unix_ms: Option<u64>,
    pub sample_count: u64,
    pub baseline_memory_used_bytes: Option<u64>,
    pub peak_memory_used_bytes: u64,
    pub baseline_swap_used_bytes: Option<u64>,
    pub peak_swap_used_bytes: u64,
    pub peak_browser_process_count: u32,
    pub peak_inference_latency_ms: Option<u64>,
    pub peak_pressure: Option<ResourcePressure>,
    pub last_pressure: Option<ResourcePressure>,
    pub pressure_transitions: u64,
}

impl ResourceSoakSummary {
    pub fn duration_ms(&self) -> u64 {
        self.last_sample_at_unix_ms
            .zip(self.started_at_unix_ms)
            .map(|(last, first)| last.saturating_sub(first))
            .unwrap_or_default()
    }

    pub fn memory_growth_bytes(&self) -> Option<u64> {
        self.baseline_memory_used_bytes
            .map(|baseline| self.peak_memory_used_bytes.saturating_sub(baseline))
    }

    pub fn swap_growth_bytes(&self) -> Option<u64> {
        self.baseline_swap_used_bytes
            .map(|baseline| self.peak_swap_used_bytes.saturating_sub(baseline))
    }

    fn observe(&mut self, snapshot: &ResourceSnapshot) -> Result<(), String> {
        if self
            .last_sample_at_unix_ms
            .is_some_and(|last| snapshot.measured_at_unix_ms <= last)
        {
            return Err("Resource soak samples must advance monotonically".into());
        }
        let pressure = snapshot.pressure();
        if self
            .last_pressure
            .is_some_and(|previous| previous != pressure)
        {
            self.pressure_transitions = self.pressure_transitions.saturating_add(1);
        }
        self.started_at_unix_ms
            .get_or_insert(snapshot.measured_at_unix_ms);
        self.last_sample_at_unix_ms = Some(snapshot.measured_at_unix_ms);
        self.sample_count = self.sample_count.saturating_add(1);
        self.baseline_memory_used_bytes
            .get_or_insert(snapshot.memory_used_bytes);
        self.baseline_swap_used_bytes
            .get_or_insert(snapshot.swap_used_bytes);
        self.peak_memory_used_bytes = self.peak_memory_used_bytes.max(snapshot.memory_used_bytes);
        self.peak_swap_used_bytes = self.peak_swap_used_bytes.max(snapshot.swap_used_bytes);
        self.peak_browser_process_count = self
            .peak_browser_process_count
            .max(snapshot.browser_process_count);
        self.peak_inference_latency_ms = match (
            self.peak_inference_latency_ms,
            snapshot.inference_latency_ms,
        ) {
            (Some(previous), Some(current)) => Some(previous.max(current)),
            (None, Some(current)) => Some(current),
            (previous, None) => previous,
        };
        self.peak_pressure = Some(
            self.peak_pressure
                .map_or(pressure, |previous| previous.max(pressure)),
        );
        self.last_pressure = Some(pressure);
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        if self.sample_count == 0 {
            if self.started_at_unix_ms.is_some() || self.last_sample_at_unix_ms.is_some() {
                return Err("An empty resource soak cannot have timestamps".into());
            }
            return Ok(());
        }
        let started = self
            .started_at_unix_ms
            .ok_or_else(|| "Resource soak start time is missing".to_string())?;
        let last = self
            .last_sample_at_unix_ms
            .ok_or_else(|| "Resource soak last sample time is missing".to_string())?;
        if last < started
            || self.baseline_memory_used_bytes.is_none()
            || self.baseline_swap_used_bytes.is_none()
            || self.peak_pressure.is_none()
            || self.last_pressure.is_none()
        {
            return Err("Resource soak summary is incomplete".into());
        }
        Ok(())
    }
}

impl ResourceManagerState {
    pub fn observe(&mut self, snapshot: ResourceSnapshot) -> Result<Vec<DegradationStep>, String> {
        snapshot.validate()?;
        self.soak.observe(&snapshot)?;
        let required = match snapshot.pressure() {
            ResourcePressure::Normal => 0,
            ResourcePressure::Elevated => 2,
            ResourcePressure::Constrained => 4,
            ResourcePressure::Critical => 5,
        };
        if required == 0 {
            self.consecutive_normal_samples = self.consecutive_normal_samples.saturating_add(1);
        } else {
            self.consecutive_normal_samples = 0;
        }
        let current = self.active_degradations.len();
        let applied = if required >= current || current == 0 {
            required
        } else if required == 0 && self.consecutive_normal_samples < 3 {
            current
        } else {
            required
        };
        self.active_degradations = DEGRADATION_ORDER[..applied].iter().copied().collect();
        self.preserved_services = BTreeSet::from([
            "eevee.core".into(),
            "eevee.presence".into(),
            "eevee.emergency".into(),
            "eevee.task_state".into(),
        ]);
        for service in &snapshot.leaking_service_ids {
            let count = self.service_leak_counts.entry(service.clone()).or_default();
            *count = count.saturating_add(1);
        }
        self.updated_at_unix_ms = snapshot.measured_at_unix_ms;
        self.latest = Some(snapshot);
        Ok(DEGRADATION_ORDER
            .iter()
            .copied()
            .filter(|step| self.active_degradations.contains(step))
            .collect())
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(snapshot) = &self.latest {
            snapshot.validate()?;
        }
        self.soak.validate()?;
        let active: Vec<_> = DEGRADATION_ORDER
            .iter()
            .copied()
            .filter(|step| self.active_degradations.contains(step))
            .collect();
        if active != DEGRADATION_ORDER[..active.len()] {
            return Err("Resource degradation steps must remain an ordered prefix".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPriority {
    Background,
    Low,
    Normal,
    High,
    Critical,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlAction {
    Pause,
    Resume,
    Cancel,
    Reprioritize,
    RevokeAuthorization,
    Shutdown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ControlReceipt {
    pub operation_id: String,
    pub action: ControlAction,
    pub target: String,
    pub requested_priority: Option<TaskPriority>,
    pub settled: bool,
    pub affected_goal_ids: BTreeSet<String>,
    pub failure_details: Vec<String>,
    pub occurred_at_unix_ms: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ControlPlaneState {
    #[serde(default)]
    pub receipts: BTreeMap<String, ControlReceipt>,
    #[serde(default)]
    pub revoked_authorization_ids: BTreeSet<String>,
    #[serde(default)]
    pub paused_targets: BTreeSet<String>,
    #[serde(default)]
    pub priorities: BTreeMap<String, TaskPriority>,
    pub shutdown_requested: bool,
    pub updated_at_unix_ms: u64,
}

impl ControlPlaneState {
    pub fn record(&mut self, receipt: ControlReceipt) -> Result<(), String> {
        validate_id(&receipt.operation_id)?;
        validate_id(&receipt.target)?;
        if receipt.action == ControlAction::Reprioritize && receipt.requested_priority.is_none() {
            return Err("Reprioritization requires a priority".into());
        }
        if self.receipts.contains_key(&receipt.operation_id) {
            return Err("Control operation id has already been used".into());
        }
        if receipt.action == ControlAction::Shutdown && receipt.settled {
            self.shutdown_requested = true;
        }
        if receipt.settled {
            match receipt.action {
                ControlAction::Pause => {
                    self.paused_targets.insert(receipt.target.clone());
                }
                ControlAction::Resume | ControlAction::Cancel => {
                    self.paused_targets.remove(&receipt.target);
                }
                ControlAction::Reprioritize => {
                    if let Some(priority) = receipt.requested_priority {
                        self.priorities.insert(receipt.target.clone(), priority);
                    }
                }
                ControlAction::RevokeAuthorization => {
                    self.revoked_authorization_ids
                        .insert(receipt.target.clone());
                }
                ControlAction::Shutdown => {}
            }
        }
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(receipt.occurred_at_unix_ms);
        self.receipts.insert(receipt.operation_id.clone(), receipt);
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.receipts.values().any(|receipt| {
            receipt.action == ControlAction::Reprioritize && receipt.requested_priority.is_none()
        }) {
            return Err("Invalid control-plane receipt".into());
        }
        for target in self
            .paused_targets
            .iter()
            .chain(self.priorities.keys())
            .chain(self.revoked_authorization_ids.iter())
        {
            validate_id(target)?;
        }
        Ok(())
    }

    pub fn clear_shutdown(&mut self, now_unix_ms: u64) {
        self.shutdown_requested = false;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
    }
}

fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 180
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err("Control id must be a 1-180 character identifier".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(
        memory_used_bytes: u64,
        swap_used_bytes: u64,
        browser_process_count: u32,
        leaking_service_ids: BTreeSet<String>,
        measured_at_unix_ms: u64,
    ) -> ResourceSnapshot {
        ResourceSnapshot {
            memory_used_bytes,
            memory_total_bytes: 16 * 1_024 * 1_024 * 1_024,
            swap_used_bytes,
            cpu_milli: 250,
            gpu_milli: None,
            temperature_milli_celsius: None,
            inference_latency_ms: Some(120),
            database_queue_depth: 0,
            browser_process_count,
            leaking_service_ids,
            measured_at_unix_ms,
        }
    }

    #[test]
    fn critical_pressure_degrades_in_order_and_preserves_presence() {
        let mut state = ResourceManagerState::default();
        let steps = state
            .observe(ResourceSnapshot {
                memory_used_bytes: 15_500,
                memory_total_bytes: 16_000,
                swap_used_bytes: 9 * 1_024 * 1_024 * 1_024,
                cpu_milli: 900,
                gpu_milli: Some(800),
                temperature_milli_celsius: Some(80_000),
                inference_latency_ms: Some(3_000),
                database_queue_depth: 10,
                browser_process_count: 40,
                leaking_service_ids: BTreeSet::from(["browser".into()]),
                measured_at_unix_ms: 1,
            })
            .unwrap();
        assert_eq!(steps, DEGRADATION_ORDER);
        assert!(state.preserved_services.contains("eevee.presence"));
        state.validate().unwrap();
    }

    #[test]
    fn control_operations_are_idempotent_and_auditable() {
        let mut state = ControlPlaneState::default();
        let receipt = ControlReceipt {
            operation_id: "control-1".into(),
            action: ControlAction::Pause,
            target: "all".into(),
            requested_priority: None,
            settled: true,
            affected_goal_ids: BTreeSet::from(["goal-1".into()]),
            failure_details: Vec::new(),
            occurred_at_unix_ms: 1,
        };
        state.record(receipt.clone()).unwrap();
        assert!(state.record(receipt).is_err());
    }

    #[test]
    fn simulated_seventy_two_hour_soak_is_bounded_and_recovers_with_hysteresis() {
        const SAMPLE_INTERVAL_MS: u64 = 30_000;
        const SAMPLES_72_HOURS: u64 = 72 * 60 * 60 * 1_000 / SAMPLE_INTERVAL_MS;
        let gib = 1_024 * 1_024 * 1_024_u64;
        let mut state = ResourceManagerState::default();
        for index in 0..=SAMPLES_72_HOURS {
            let browser_process_count = if index == 4_000 { 42 } else { 8 };
            let leaking = if browser_process_count > 40 {
                BTreeSet::from(["browser".into()])
            } else {
                BTreeSet::new()
            };
            state
                .observe(snapshot(
                    7 * gib + index * 64 * 1_024,
                    index * 8 * 1_024,
                    browser_process_count,
                    leaking,
                    1_000 + index * SAMPLE_INTERVAL_MS,
                ))
                .unwrap();
        }
        assert!(state.soak.duration_ms() >= 72 * 60 * 60 * 1_000);
        assert_eq!(state.soak.sample_count, SAMPLES_72_HOURS + 1);
        assert_eq!(state.soak.peak_browser_process_count, 42);
        assert_eq!(state.service_leak_counts.get("browser"), Some(&1));
        assert!(state.soak.memory_growth_bytes().unwrap() > 0);
        assert!(state.soak.swap_growth_bytes().unwrap() > 0);

        let mut at = 1_000 + (SAMPLES_72_HOURS + 1) * SAMPLE_INTERVAL_MS;
        state
            .observe(snapshot(
                15 * gib + gib / 2,
                9 * gib,
                8,
                BTreeSet::new(),
                at,
            ))
            .unwrap();
        assert_eq!(state.active_degradations.len(), DEGRADATION_ORDER.len());
        assert!(state.preserved_services.contains("eevee.presence"));
        assert!(state.preserved_services.contains("eevee.emergency"));

        for recovery_sample in 1..=3 {
            at += SAMPLE_INTERVAL_MS;
            state
                .observe(snapshot(7 * gib, 0, 8, BTreeSet::new(), at))
                .unwrap();
            if recovery_sample < 3 {
                assert_eq!(state.active_degradations.len(), DEGRADATION_ORDER.len());
            }
        }
        assert!(state.active_degradations.is_empty());
        assert_eq!(state.soak.peak_pressure, Some(ResourcePressure::Critical));
        assert_eq!(state.soak.last_pressure, Some(ResourcePressure::Normal));
        assert_eq!(state.soak.pressure_transitions, 2);
        state.validate().unwrap();
    }

    #[test]
    fn resource_soak_rejects_replayed_or_out_of_order_samples() {
        let mut state = ResourceManagerState::default();
        let sample = snapshot(4_000, 0, 1, BTreeSet::new(), 100);
        state.observe(sample.clone()).unwrap();
        assert!(state.observe(sample).is_err());
        assert_eq!(state.soak.sample_count, 1);
    }
}
