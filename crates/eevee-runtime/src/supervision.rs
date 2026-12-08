use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Starting,
    Running,
    WaitingForTool,
    WaitingForApproval,
    Retrying,
    Blocked,
    Failed,
    Completed,
    Verified,
}

impl JobStatus {
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued
                | Self::Starting
                | Self::Running
                | Self::WaitingForTool
                | Self::WaitingForApproval
                | Self::Retrying
        )
    }

    fn allows(self, next: Self) -> bool {
        self == next
            || matches!(
                (self, next),
                (
                    Self::Queued,
                    Self::Starting | Self::Retrying | Self::Blocked | Self::Failed
                ) | (
                    Self::Starting,
                    Self::Running
                        | Self::WaitingForTool
                        | Self::WaitingForApproval
                        | Self::Retrying
                        | Self::Blocked
                        | Self::Failed
                ) | (
                    Self::Running,
                    Self::WaitingForTool
                        | Self::WaitingForApproval
                        | Self::Retrying
                        | Self::Blocked
                        | Self::Failed
                        | Self::Completed
                ) | (
                    Self::WaitingForTool,
                    Self::Running
                        | Self::WaitingForApproval
                        | Self::Retrying
                        | Self::Blocked
                        | Self::Failed
                        | Self::Completed
                ) | (
                    Self::WaitingForApproval,
                    Self::Running | Self::Retrying | Self::Blocked | Self::Failed | Self::Completed
                ) | (
                    Self::Retrying,
                    Self::Starting | Self::Running | Self::Blocked | Self::Failed
                ) | (Self::Blocked, Self::Retrying | Self::Failed)
                    | (Self::Failed, Self::Retrying)
                    | (Self::Completed, Self::Verified | Self::Failed)
            )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentHealth {
    Idle,
    Healthy,
    Stale,
    Frozen,
    Dead,
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatus {
    Pending,
    Verified,
    Rejected,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentSeverity {
    Warning,
    Error,
    Critical,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentState {
    Open,
    Recovering,
    Resolved,
    Escalated,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryAction {
    RetryJob,
    RestartWorker,
    RestartHermes,
    CancelJob,
    MarkFailed,
    Escalate,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct JobProgress {
    pub percent: Option<u8>,
    pub current_step: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SupervisedJob {
    pub job_id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub objective: String,
    pub correlation_id: String,
    pub status: JobStatus,
    pub queued_at_unix_ms: u64,
    pub started_at_unix_ms: Option<u64>,
    pub last_heartbeat_unix_ms: Option<u64>,
    pub last_progress_unix_ms: u64,
    pub progress: JobProgress,
    pub retries: u8,
    pub failures: u8,
    pub failure: Option<String>,
    pub completion_summary: Option<String>,
    pub verification_status: VerificationStatus,
    pub verification_evidence: Vec<String>,
    pub verified_at_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RecoveryAttempt {
    pub action: RecoveryAction,
    pub timestamp_unix_ms: u64,
    pub detail: String,
    pub succeeded: bool,
    pub replacement_job_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Incident {
    pub incident_id: String,
    pub timestamp_unix_ms: u64,
    pub affected_agent: String,
    pub job_id: String,
    pub failure_type: String,
    pub severity: IncidentSeverity,
    pub logs: Vec<String>,
    pub attempted_recovery: Vec<RecoveryAttempt>,
    pub current_state: IncidentState,
    pub final_outcome: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentStatus {
    pub agent_id: String,
    pub agent_name: String,
    pub health: AgentHealth,
    pub active_job_ids: Vec<String>,
    pub last_heartbeat_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentSummary {
    pub total_agents: usize,
    pub active_jobs: usize,
    pub healthy_agents: usize,
    pub idle_agents: usize,
    pub failed_agents: usize,
    pub warnings: usize,
    pub approvals: usize,
    pub completed_jobs: usize,
    pub verified_jobs: usize,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct MorningSummary {
    pub generated_at_unix_ms: u64,
    pub agents: AgentSummary,
    pub active_jobs: Vec<SupervisedJob>,
    pub recent_failures: Vec<Incident>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct SupervisionSnapshot {
    pub agents: Vec<AgentStatus>,
    pub jobs: Vec<SupervisedJob>,
    pub incidents: Vec<Incident>,
    pub summary: AgentSummary,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Supervisor {
    agents: BTreeMap<String, String>,
    jobs: BTreeMap<String, SupervisedJob>,
    incidents: Vec<Incident>,
    next_incident: u64,
}

impl Supervisor {
    pub fn configure_agents<I>(&mut self, agents: I)
    where
        I: IntoIterator<Item = (String, String)>,
    {
        self.agents = agents.into_iter().collect();
    }

    pub fn register_job(
        &mut self,
        job_id: &str,
        agent_id: &str,
        agent_name: &str,
        objective: &str,
        correlation_id: &str,
        now: u64,
    ) -> Result<(), String> {
        if !self.agents.contains_key(agent_id) {
            return Err(format!("Unknown or deprecated agent id '{agent_id}'"));
        }
        if self.jobs.contains_key(job_id) {
            return Err(format!("Job '{job_id}' is already supervised"));
        }
        self.jobs.insert(
            job_id.into(),
            SupervisedJob {
                job_id: job_id.into(),
                agent_id: agent_id.into(),
                agent_name: agent_name.into(),
                objective: objective.into(),
                correlation_id: correlation_id.into(),
                status: JobStatus::Queued,
                queued_at_unix_ms: now,
                started_at_unix_ms: None,
                last_heartbeat_unix_ms: Some(now),
                last_progress_unix_ms: now,
                progress: JobProgress {
                    percent: Some(0),
                    current_step: "Queued for Hermes".into(),
                },
                retries: 0,
                failures: 0,
                failure: None,
                completion_summary: None,
                verification_status: VerificationStatus::Pending,
                verification_evidence: Vec::new(),
                verified_at_unix_ms: None,
            },
        );
        Ok(())
    }

    pub fn transition(
        &mut self,
        job_id: &str,
        next: JobStatus,
        step: impl Into<String>,
        now: u64,
    ) -> Result<(), String> {
        let job = self
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| format!("Unknown supervised job '{job_id}'"))?;
        if !job.status.allows(next) {
            return Err(format!(
                "Invalid supervision transition for {job_id}: {:?} -> {:?}",
                job.status, next
            ));
        }
        if next == JobStatus::Starting && job.started_at_unix_ms.is_none() {
            job.started_at_unix_ms = Some(now);
        }
        job.status = next;
        job.progress.current_step = step.into();
        job.last_progress_unix_ms = now;
        let floor = match next {
            JobStatus::Queued => 0,
            JobStatus::Starting => 5,
            JobStatus::Running => 10,
            JobStatus::WaitingForTool => 25,
            JobStatus::WaitingForApproval => 50,
            JobStatus::Retrying => 5,
            JobStatus::Blocked | JobStatus::Failed => job.progress.percent.unwrap_or(0),
            JobStatus::Completed => 95,
            JobStatus::Verified => 100,
        };
        job.progress.percent = Some(job.progress.percent.unwrap_or(0).max(floor));
        Ok(())
    }

    pub fn heartbeat(&mut self, job_id: &str, now: u64) -> Result<bool, String> {
        {
            let job = self
                .jobs
                .get_mut(job_id)
                .ok_or_else(|| format!("Unknown supervised job '{job_id}'"))?;
            if job.status.is_active() {
                job.last_heartbeat_unix_ms = Some(now);
            }
        }
        Ok(self.resolve_matching_incidents(
            job_id,
            "stale_worker",
            RecoveryAction::RestartWorker,
            "Worker heartbeat resumed",
            now,
        ) > 0)
    }

    pub fn progress(
        &mut self,
        job_id: &str,
        percent: Option<u8>,
        step: impl Into<String>,
        now: u64,
    ) -> Result<bool, String> {
        let job = self
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| format!("Unknown supervised job '{job_id}'"))?;
        if !job.status.is_active() {
            return Err(format!("Job '{job_id}' is not active"));
        }
        job.progress.percent = percent.map(|value| value.min(100)).or(job.progress.percent);
        job.progress.current_step = step.into();
        job.last_progress_unix_ms = now;
        Ok(self.resolve_matching_incidents(
            job_id,
            "frozen_worker",
            RecoveryAction::RestartWorker,
            "Worker progress resumed",
            now,
        ) > 0)
    }

    pub fn evidence(&mut self, job_id: &str, evidence: impl Into<String>, now: u64) {
        if let Some(job) = self.jobs.get_mut(job_id) {
            let evidence = evidence.into();
            if !job.verification_evidence.contains(&evidence) {
                job.verification_evidence.push(evidence);
            }
            job.last_progress_unix_ms = now;
            job.progress.percent = Some(job.progress.percent.unwrap_or(0).max(80));
        }
    }

    pub fn complete_and_verify(
        &mut self,
        job_id: &str,
        summary: &str,
        now: u64,
    ) -> Result<(), String> {
        self.transition(
            job_id,
            JobStatus::Completed,
            "Completion reported; verifying evidence",
            now,
        )?;
        let valid = self
            .jobs
            .get(job_id)
            .is_some_and(|j| !summary.trim().is_empty() && !j.verification_evidence.is_empty());
        if !valid {
            if let Some(job) = self.jobs.get_mut(job_id) {
                job.verification_status = VerificationStatus::Rejected;
            }
            self.fail(
                job_id,
                "verification_failed",
                "Completion lacked structured verification evidence",
                IncidentSeverity::Error,
                now,
            )?;
            return Err(format!("Job '{job_id}' completion could not be verified"));
        }
        let job = self.jobs.get_mut(job_id).unwrap();
        job.completion_summary = Some(summary.into());
        job.verification_status = VerificationStatus::Verified;
        job.verified_at_unix_ms = Some(now);
        self.transition(
            job_id,
            JobStatus::Verified,
            "Completion independently verified",
            now,
        )
    }

    pub fn fail(
        &mut self,
        job_id: &str,
        failure_type: &str,
        detail: &str,
        severity: IncidentSeverity,
        now: u64,
    ) -> Result<String, String> {
        let (agent_id, status) = self
            .jobs
            .get(job_id)
            .map(|j| (j.agent_id.clone(), j.status))
            .ok_or_else(|| format!("Unknown supervised job '{job_id}'"))?;
        if status != JobStatus::Failed {
            self.transition(job_id, JobStatus::Failed, detail, now)?;
        }
        let job = self.jobs.get_mut(job_id).unwrap();
        job.failures = job.failures.saturating_add(1);
        job.failure = Some(detail.into());
        self.next_incident += 1;
        let incident_id = format!("inc-{now}-{}", self.next_incident);
        self.incidents.push(Incident {
            incident_id: incident_id.clone(),
            timestamp_unix_ms: now,
            affected_agent: agent_id,
            job_id: job_id.into(),
            failure_type: failure_type.into(),
            severity,
            logs: vec![detail.into()],
            attempted_recovery: Vec::new(),
            current_state: IncidentState::Open,
            final_outcome: None,
        });
        Ok(incident_id)
    }

    pub fn record_incident(
        &mut self,
        job_id: &str,
        failure_type: &str,
        detail: &str,
        severity: IncidentSeverity,
        now: u64,
    ) -> Result<String, String> {
        let agent_id = self
            .jobs
            .get(job_id)
            .map(|job| job.agent_id.clone())
            .ok_or_else(|| format!("Unknown supervised job '{job_id}'"))?;
        self.next_incident += 1;
        let incident_id = format!("inc-{now}-{}", self.next_incident);
        self.incidents.push(Incident {
            incident_id: incident_id.clone(),
            timestamp_unix_ms: now,
            affected_agent: agent_id,
            job_id: job_id.into(),
            failure_type: failure_type.into(),
            severity,
            logs: vec![detail.into()],
            attempted_recovery: Vec::new(),
            current_state: IncidentState::Open,
            final_outcome: None,
        });
        Ok(incident_id)
    }

    pub fn resolve_matching_incidents(
        &mut self,
        job_id: &str,
        failure_type: &str,
        action: RecoveryAction,
        detail: &str,
        now: u64,
    ) -> usize {
        let mut resolved = 0;
        for incident in self.incidents.iter_mut().filter(|incident| {
            incident.job_id == job_id
                && incident.failure_type == failure_type
                && !matches!(incident.current_state, IncidentState::Resolved)
        }) {
            incident.attempted_recovery.push(RecoveryAttempt {
                action,
                timestamp_unix_ms: now,
                detail: detail.into(),
                succeeded: true,
                replacement_job_id: None,
            });
            incident.current_state = IncidentState::Resolved;
            incident.final_outcome = Some(detail.into());
            resolved += 1;
        }
        resolved
    }

    pub fn recover(
        &mut self,
        job_id: &str,
        action: RecoveryAction,
        detail: &str,
        succeeded: bool,
        replacement: Option<String>,
        now: u64,
    ) -> Result<(), String> {
        let incident = self
            .incidents
            .iter_mut()
            .rev()
            .find(|i| {
                i.job_id == job_id
                    && matches!(
                        i.current_state,
                        IncidentState::Open | IncidentState::Recovering
                    )
            })
            .ok_or_else(|| format!("No open incident for job '{job_id}'"))?;
        incident.attempted_recovery.push(RecoveryAttempt {
            action,
            timestamp_unix_ms: now,
            detail: detail.into(),
            succeeded,
            replacement_job_id: replacement,
        });
        incident.current_state = if action == RecoveryAction::Escalate {
            IncidentState::Escalated
        } else if succeeded {
            IncidentState::Resolved
        } else {
            IncidentState::Recovering
        };
        if succeeded {
            incident.final_outcome = Some(detail.into());
        }
        if action == RecoveryAction::RetryJob && succeeded {
            let job = self.jobs.get_mut(job_id).unwrap();
            job.retries = job.retries.saturating_add(1);
        }
        Ok(())
    }

    pub fn mark_retrying(&mut self, job_id: &str, now: u64) -> Result<(), String> {
        self.transition(job_id, JobStatus::Retrying, "Bounded retry starting", now)
    }

    pub fn escalate_incident(&mut self, incident_id: &str, now: u64) -> Result<(), String> {
        let job_id = self
            .incidents
            .iter()
            .find(|incident| incident.incident_id == incident_id)
            .map(|incident| incident.job_id.clone())
            .ok_or_else(|| format!("Unknown incident '{incident_id}'"))?;
        self.recover(
            &job_id,
            RecoveryAction::Escalate,
            "Escalated to the configured internal recovery target",
            true,
            None,
            now,
        )
    }

    pub fn restore_after_restart(&mut self, now: u64) {
        let active: Vec<String> = self
            .jobs
            .values()
            .filter(|j| j.status.is_active())
            .map(|j| j.job_id.clone())
            .collect();
        for id in active {
            let _ = self.fail(
                &id,
                "worker_interrupted",
                "Worker was interrupted when Eevee restarted",
                IncidentSeverity::Warning,
                now,
            );
        }
    }

    pub fn detect_expired(
        &mut self,
        now: u64,
        stale_ms: u64,
        frozen_ms: u64,
        dead_ms: u64,
    ) -> Vec<String> {
        let expired: Vec<(String, &'static str, IncidentSeverity)> = self
            .jobs
            .values()
            .filter(|j| j.status.is_active())
            .filter_map(|j| {
                let heartbeat_age =
                    now.saturating_sub(j.last_heartbeat_unix_ms.unwrap_or(j.queued_at_unix_ms));
                let progress_age = now.saturating_sub(j.last_progress_unix_ms);
                if heartbeat_age >= dead_ms {
                    Some((j.job_id.clone(), "dead_worker", IncidentSeverity::Critical))
                } else if heartbeat_age >= stale_ms {
                    Some((j.job_id.clone(), "stale_worker", IncidentSeverity::Error))
                } else if progress_age >= frozen_ms {
                    Some((j.job_id.clone(), "frozen_worker", IncidentSeverity::Warning))
                } else {
                    None
                }
            })
            .collect();
        let mut incidents = Vec::new();
        for (id, kind, severity) in expired {
            if self.incidents.iter().any(|i| {
                i.job_id == id
                    && i.failure_type == kind
                    && !matches!(i.current_state, IncidentState::Resolved)
            }) {
                continue;
            }
            if kind == "dead_worker" {
                if let Ok(incident) = self.fail(&id, kind, &kind.replace('_', " "), severity, now) {
                    incidents.push(incident);
                }
            } else if let Some(job) = self.jobs.get(&id) {
                self.next_incident += 1;
                let incident_id = format!("inc-{now}-{}", self.next_incident);
                self.incidents.push(Incident {
                    incident_id: incident_id.clone(),
                    timestamp_unix_ms: now,
                    affected_agent: job.agent_id.clone(),
                    job_id: id,
                    failure_type: kind.into(),
                    severity,
                    logs: vec![kind.replace('_', " ")],
                    attempted_recovery: Vec::new(),
                    current_state: IncidentState::Open,
                    final_outcome: None,
                });
                incidents.push(incident_id);
            }
        }
        incidents
    }

    pub fn job(&self, id: &str) -> Option<&SupervisedJob> {
        self.jobs.get(id)
    }
    pub fn active_jobs(&self) -> Vec<SupervisedJob> {
        self.jobs
            .values()
            .filter(|j| j.status.is_active())
            .cloned()
            .collect()
    }
    pub fn recent_failures(&self, limit: usize) -> Vec<Incident> {
        self.incidents.iter().rev().take(limit).cloned().collect()
    }
    pub fn incident_history(&self) -> Vec<Incident> {
        self.incidents.clone()
    }

    pub fn has_open_incidents(&self) -> bool {
        self.incidents
            .iter()
            .any(|incident| !matches!(incident.current_state, IncidentState::Resolved))
    }

    pub fn snapshot(&self) -> SupervisionSnapshot {
        let mut by_agent: BTreeMap<String, Vec<&SupervisedJob>> = BTreeMap::new();
        for job in self.jobs.values() {
            by_agent.entry(job.agent_id.clone()).or_default().push(job);
        }
        let agents = self
            .agents
            .iter()
            .map(|(id, name)| {
                let jobs = by_agent.get(id).cloned().unwrap_or_default();
                let active: Vec<String> = jobs
                    .iter()
                    .filter(|j| j.status.is_active())
                    .map(|j| j.job_id.clone())
                    .collect();
                let open_kind = self
                    .incidents
                    .iter()
                    .rev()
                    .find(|i| {
                        i.affected_agent == *id
                            && !matches!(i.current_state, IncidentState::Resolved)
                    })
                    .map(|i| i.failure_type.as_str());
                let health = match open_kind {
                    Some("dead_worker") => AgentHealth::Dead,
                    Some("stale_worker") => AgentHealth::Stale,
                    Some("frozen_worker") => AgentHealth::Frozen,
                    Some(_) => AgentHealth::Failed,
                    None if jobs.iter().any(|job| job.status == JobStatus::Failed) => {
                        AgentHealth::Failed
                    }
                    None if active.is_empty() => AgentHealth::Idle,
                    None => AgentHealth::Healthy,
                };
                AgentStatus {
                    agent_id: id.clone(),
                    agent_name: name.clone(),
                    health,
                    active_job_ids: active,
                    last_heartbeat_unix_ms: jobs
                        .iter()
                        .filter_map(|j| j.last_heartbeat_unix_ms)
                        .max(),
                }
            })
            .collect::<Vec<_>>();
        let open: BTreeSet<_> = self
            .incidents
            .iter()
            .filter(|i| !matches!(i.current_state, IncidentState::Resolved))
            .map(|i| i.incident_id.as_str())
            .collect();
        let summary = AgentSummary {
            total_agents: agents.len(),
            active_jobs: self.jobs.values().filter(|j| j.status.is_active()).count(),
            healthy_agents: agents
                .iter()
                .filter(|a| a.health == AgentHealth::Healthy)
                .count(),
            idle_agents: agents
                .iter()
                .filter(|a| a.health == AgentHealth::Idle)
                .count(),
            failed_agents: agents
                .iter()
                .filter(|a| matches!(a.health, AgentHealth::Failed | AgentHealth::Dead))
                .count(),
            warnings: open.len(),
            approvals: self
                .jobs
                .values()
                .filter(|j| j.status == JobStatus::WaitingForApproval)
                .count(),
            completed_jobs: self
                .jobs
                .values()
                .filter(|j| matches!(j.status, JobStatus::Completed | JobStatus::Verified))
                .count(),
            verified_jobs: self
                .jobs
                .values()
                .filter(|j| j.status == JobStatus::Verified)
                .count(),
        };
        SupervisionSnapshot {
            agents,
            jobs: self.jobs.values().cloned().collect(),
            incidents: self.incidents.clone(),
            summary,
        }
    }

    pub fn morning_summary(&self, now: u64) -> MorningSummary {
        MorningSummary {
            generated_at_unix_ms: now,
            agents: self.snapshot().summary,
            active_jobs: self.active_jobs(),
            recent_failures: self.recent_failures(10),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn supervisor() -> Supervisor {
        let mut s = Supervisor::default();
        s.configure_agents([("operations".into(), "Operations".into())]);
        s
    }

    #[test]
    fn validates_transitions_and_verification() {
        let mut s = supervisor();
        s.register_job("j", "operations", "Operations", "safe test", "c", 1)
            .unwrap();
        assert!(s.transition("j", JobStatus::Verified, "bad", 2).is_err());
        s.transition("j", JobStatus::Starting, "start", 2).unwrap();
        s.transition("j", JobStatus::Running, "run", 3).unwrap();
        s.evidence("j", "structured report:r1", 4);
        s.complete_and_verify("j", "verified result", 5).unwrap();
        assert_eq!(s.job("j").unwrap().status, JobStatus::Verified);
    }

    #[test]
    fn rejects_unverified_completion_and_opens_incident() {
        let mut s = supervisor();
        s.register_job("j", "operations", "Operations", "safe test", "c", 1)
            .unwrap();
        s.transition("j", JobStatus::Starting, "start", 2).unwrap();
        s.transition("j", JobStatus::Running, "run", 3).unwrap();
        assert!(s.complete_and_verify("j", "claimed done", 4).is_err());
        assert_eq!(s.recent_failures(1)[0].failure_type, "verification_failed");
    }

    #[test]
    fn detects_heartbeat_failures_and_tracks_recovery() {
        let mut s = supervisor();
        s.register_job("j", "operations", "Operations", "safe test", "c", 1)
            .unwrap();
        s.transition("j", JobStatus::Starting, "start", 2).unwrap();
        s.transition("j", JobStatus::Running, "run", 3).unwrap();
        assert_eq!(s.detect_expired(100, 20, 40, 80).len(), 1);
        s.recover(
            "j",
            RecoveryAction::RetryJob,
            "retry scheduled",
            true,
            Some("j2".into()),
            101,
        )
        .unwrap();
        assert_eq!(s.job("j").unwrap().status, JobStatus::Failed);
        assert_eq!(s.job("j").unwrap().retries, 1);
    }

    #[test]
    fn restore_is_safe_and_idempotent_for_terminal_jobs() {
        let mut s = supervisor();
        s.register_job("j", "operations", "Operations", "safe test", "c", 1)
            .unwrap();
        s.restore_after_restart(2);
        s.restore_after_restart(3);
        assert_eq!(s.incident_history().len(), 1);
    }

    #[test]
    fn approval_and_recovery_flow_is_structured() {
        let mut s = supervisor();
        s.register_job("j", "operations", "Operations", "safe test", "c", 1)
            .unwrap();
        s.transition("j", JobStatus::Starting, "start", 2).unwrap();
        s.transition("j", JobStatus::Running, "run", 3).unwrap();
        s.transition("j", JobStatus::WaitingForApproval, "approval", 4)
            .unwrap();
        assert_eq!(s.snapshot().summary.approvals, 1);
        s.transition("j", JobStatus::Running, "approved", 5)
            .unwrap();
        s.evidence("j", "approval_receipt:a1", 5);
        s.complete_and_verify("j", "verified", 6).unwrap();
        assert_eq!(s.snapshot().summary.verified_jobs, 1);
    }

    #[test]
    fn distinguishes_stale_frozen_and_dead_workers() {
        let make = || {
            let mut s = supervisor();
            s.register_job("j", "operations", "Operations", "safe test", "c", 1)
                .unwrap();
            s.transition("j", JobStatus::Starting, "start", 2).unwrap();
            s.transition("j", JobStatus::Running, "run", 3).unwrap();
            s
        };
        let mut stale = make();
        stale.detect_expired(25, 20, 100, 80);
        assert_eq!(stale.incident_history()[0].failure_type, "stale_worker");
        assert!(stale.heartbeat("j", 26).unwrap());
        assert_eq!(
            stale.incident_history()[0].current_state,
            IncidentState::Resolved
        );
        let mut frozen = make();
        frozen.heartbeat("j", 50).unwrap();
        frozen.detect_expired(100, 60, 40, 120);
        assert_eq!(frozen.incident_history()[0].failure_type, "frozen_worker");
        let mut dead = make();
        dead.detect_expired(100, 20, 40, 80);
        assert_eq!(dead.incident_history()[0].failure_type, "dead_worker");
        assert_eq!(dead.job("j").unwrap().status, JobStatus::Failed);
    }

    #[test]
    fn morning_summary_contains_only_structured_data() {
        let mut s = supervisor();
        s.register_job("j", "operations", "Operations", "safe test", "c", 1)
            .unwrap();
        let summary = s.morning_summary(42);
        assert_eq!(summary.generated_at_unix_ms, 42);
        assert_eq!(summary.agents.total_agents, 1);
        assert_eq!(summary.active_jobs.len(), 1);
    }

    #[test]
    fn every_recovery_policy_records_attempt_and_outcome() {
        for (index, action) in [
            RecoveryAction::RestartWorker,
            RecoveryAction::RestartHermes,
            RecoveryAction::CancelJob,
            RecoveryAction::MarkFailed,
            RecoveryAction::Escalate,
        ]
        .into_iter()
        .enumerate()
        {
            let mut s = supervisor();
            let job_id = format!("j{index}");
            s.register_job(&job_id, "operations", "Operations", "safe test", "c", 1)
                .unwrap();
            s.fail(
                &job_id,
                "controlled_failure",
                "injected safely",
                IncidentSeverity::Error,
                2,
            )
            .unwrap();
            s.recover(&job_id, action, "policy executed", true, None, 3)
                .unwrap();
            let incident = &s.incident_history()[0];
            assert_eq!(incident.attempted_recovery[0].action, action);
            assert!(incident.final_outcome.is_some());
        }
    }
}
