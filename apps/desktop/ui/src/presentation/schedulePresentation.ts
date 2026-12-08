import type { MissionControlSnapshot } from "../types";
import type {
  PresentationClaim,
  PresentationEvidence,
  PresentationPlan,
  TimelineEntry,
} from "./presentationTypes";

/** The most entries a timeline will draw before it summarises the rest. */
export const MAX_TIMELINE_ENTRIES = 8;

const scheduleIntents = new Set([
  "what's scheduled",
  "whats scheduled",
  "what is scheduled",
  "what's on my schedule",
  "whats on my schedule",
  "what's coming up",
  "whats coming up",
  "what is coming up",
  "show me my schedule",
  "show my schedule",
  "show me the schedule",
  "what's next",
  "whats next",
  "what is next",
  "show me the timeline",
  "show the timeline",
  "what's planned",
  "whats planned",
  "what do i have coming up",
]);

/**
 * True when the owner asked a schedule-shaped question.
 *
 * Deliberately an exact-match allowlist, matching how status briefings are
 * recognised. A fuzzy matcher would let arbitrary text trigger a presentation
 * surface, and untrusted text must never steer the UI on its own.
 */
export function isSchedulePresentationIntent(input: string): boolean {
  const normalized = input
    .trim()
    .toLowerCase()
    .replace(/[.!?]+$/, "")
    .replace(/\s+/g, " ");
  return scheduleIntents.has(normalized);
}

function planToken(value: string): string {
  const token = value.replace(/[^A-Za-z0-9]/g, "");
  return token.length > 0 ? token.slice(0, 64) : "observed";
}

function consequenceLabel(
  consequence: string,
  requiresApproval: boolean,
): string {
  const readable = consequence.replaceAll("_", " ");
  return requiresApproval ? `${readable}, needs your approval` : readable;
}

/**
 * Builds a timeline presentation from the Runtime's own scheduling projection.
 *
 * Every entry is an observed schedule or queued job. Nothing is inferred, and
 * an entry with no scheduled time is shown as unscheduled rather than being
 * given a plausible one. Returns null when there is nothing observed to show,
 * so the caller can fall back to an ordinary answer instead of presenting an
 * empty stage.
 */
export function buildSchedulePresentationPlan(
  snapshot: MissionControlSnapshot | null,
  nowMs: number,
): PresentationPlan | null {
  const scheduling = snapshot?.scheduling;
  if (!scheduling) {
    return null;
  }

  const schedules = scheduling.schedules ?? [];
  const jobs = scheduling.jobs ?? [];

  const scheduleEntries = schedules
    .filter((schedule) => !schedule.cancelled)
    .map<TimelineEntry>((schedule) => ({
      id: `schedule-${schedule.schedule_id}`,
      label: schedule.title,
      atUnixMs: schedule.next_run_unix_ms,
      status: schedule.enabled ? "scheduled" : "paused",
      requiresApproval: schedule.requires_approval,
      consequence: consequenceLabel(
        schedule.consequence,
        schedule.requires_approval,
      ),
      claimId: `claim-schedule-${planToken(schedule.schedule_id)}`,
    }));

  const jobEntries = jobs.map<TimelineEntry>((job) => ({
    id: `job-${job.job_id}`,
    label: job.tool_id,
    atUnixMs: job.scheduled_for_unix_ms,
    status: job.status,
    requiresApproval: job.approval_required,
    consequence: job.blocker_code
      ? `blocked: ${job.blocker_code.replaceAll("_", " ")}`
      : consequenceLabel("scheduled run", job.approval_required),
    claimId: `claim-job-${planToken(job.job_id)}`,
  }));

  const entries = [...scheduleEntries, ...jobEntries].sort((left, right) => {
    // Unscheduled items sort last: they have no time to place them by.
    if (left.atUnixMs === null && right.atUnixMs === null) {
      return left.label.localeCompare(right.label);
    }
    if (left.atUnixMs === null) return 1;
    if (right.atUnixMs === null) return -1;
    return left.atUnixMs - right.atUnixMs;
  });

  if (entries.length === 0) {
    return null;
  }

  const shown = entries.slice(0, MAX_TIMELINE_ENTRIES);

  // Every timeline entry is bound to a claim and to the evidence record that
  // observed it, exactly like the other approved scene types.
  const claims: PresentationClaim[] = shown.map((entry) => ({
    id: entry.claimId,
    label: entry.label,
    statement:
      entry.atUnixMs === null
        ? `${entry.label} is ${entry.status} with no scheduled time.`
        : `${entry.label} is ${entry.status} for ${new Date(
            entry.atUnixMs,
          ).toISOString()}.`,
    verification: "confirmed",
    health: entry.status === "blocked" ? "unhealthy" : "healthy",
    evidenceIds: [`evidence-${entry.id}`],
  }));

  const evidence: PresentationEvidence[] = shown.map((entry) => ({
    id: `evidence-${entry.id}`,
    kind: "scheduler_projection",
    label: entry.label,
    summary: `Observed in the Runtime scheduling projection as ${entry.status}.`,
    verification: "confirmed",
    basis: "direct",
    source: "eevee_runtime_scheduling",
    observedAt: new Date(nowMs).toISOString(),
    artifactAvailable: false,
  }));

  const sceneId = "scene-schedule-timeline";
  const claimIds = claims.map((claim) => claim.id);
  const awaiting = shown.filter((entry) => entry.requiresApproval).length;

  return {
    schemaVersion: 1,
    id: `plan-schedule-${snapshot?.snapshot_revision ?? 0}`,
    title: "What's scheduled",
    scopeLabel: "Runtime scheduling",
    kindLabel: "Schedule",
    generatedAt: new Date(nowMs).toISOString(),
    sourceRevision: snapshot?.snapshot_revision ?? null,
    evidence,
    claims,
    scenes: [
      {
        id: sceneId,
        type: "timeline",
        title: "What's scheduled",
        claimIds,
        data: {
          scope: "schedule",
          timezone: schedules.at(0)?.timezone ?? "UTC",
          entries: shown,
        },
      },
    ],
    relationships: [],
    narration: [
      {
        id: "narration-schedule-timeline",
        sceneId,
        text:
          awaiting > 0
            ? `${shown.length} scheduled ${
                shown.length === 1 ? "item" : "items"
              }, ${awaiting} waiting on your approval.`
            : `${shown.length} scheduled ${
                shown.length === 1 ? "item" : "items"
              }, none waiting on you.`,
        claimIds,
      },
    ],
    supportingViews: [],
  };
}
