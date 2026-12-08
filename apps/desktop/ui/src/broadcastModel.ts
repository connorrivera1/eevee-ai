// NOT WIRED. Nothing imports this module outside its own test.
//
// `JarvisHud.tsx` has its own `BroadcastPane` and builds what it shows
// directly, so `buildBroadcast` and `findChapter` run nowhere. Noted rather
// than deleted: the chapter model here is more complete than what the pane
// currently does, and it is the obvious thing to reach for when the pane grows
// up.

import {
  agentExecutionStatusLabel,
  boundedBudgetPercent,
  isTerminalAgentExecution,
  orderedAgentExecutions,
} from "./agentExecutionModel";
import {
  orderedToolActivity,
  toolActivityStatusLabel,
  toolActivityTimeLabel,
} from "./toolActivityModel";
import type { MissionControlSnapshot, ToolActivityStatus } from "./types";

/**
 * One honest inventory per Eevee subsystem, addressed by id.
 *
 * Building a chapter costs nothing and says nothing about whether it should be
 * on screen — `hudSurfacing` decides that. An empty chapter reports that it is
 * empty rather than being padded.
 */

export type BroadcastTone =
  | "running"
  | "waiting"
  | "settled"
  | "fault"
  | "resting";

export type BroadcastLayout = "cards" | "lattice";

export interface BroadcastCell {
  id: string;
  /** Tiny leading label, e.g. `TASK-03` or the tool category. */
  tag: string;
  /** The cell headline. */
  title: string;
  /** One short status line. */
  detail: string;
  tone: BroadcastTone;
  /** Progress bar fill, 0 through 100. Omitted cells draw a static rule. */
  progress?: number;
}

export interface BroadcastChapter {
  id: string;
  /** Banner headline, always upper case in the HUD. */
  title: string;
  /** The count-led subtitle beneath the banner. */
  subtitle: string;
  layout: BroadcastLayout;
  cells: BroadcastCell[];
  /** Shown in place of the grid when the subsystem is genuinely empty. */
  emptyLine: string;
}

function truncate(value: string, max: number): string {
  const trimmed = value.trim().replaceAll(/\s+/g, " ");
  if (trimmed.length <= max) return trimmed;
  return `${trimmed.slice(0, Math.max(0, max - 1))}…`;
}

function padIndex(index: number): string {
  return index.toString().padStart(2, "0");
}

function plural(count: number, singular: string, pluralForm = `${singular}s`) {
  return `${count} ${count === 1 ? singular : pluralForm}`;
}

function machineTone(status: ToolActivityStatus): BroadcastTone {
  switch (status) {
    case "running":
    case "verifying":
      return "running";
    case "verified":
      return "settled";
    case "failed":
    case "timed_out":
    case "interrupted":
      return "fault";
    default:
      return "resting";
  }
}

function agentTone(status: string): BroadcastTone {
  switch (status) {
    case "running":
    case "verifying":
      return "running";
    case "awaiting_approval":
    case "queued":
      return "waiting";
    case "failed":
    case "blocked":
    case "interrupted":
      return "fault";
    case "completed":
      return "settled";
    default:
      return "resting";
  }
}

function machineChapter(snapshot: MissionControlSnapshot | null): BroadcastChapter {
  const activity = orderedToolActivity(snapshot?.tool_activity ?? []).slice(0, 6);
  const live = (snapshot?.tool_activity ?? []).filter(
    (entry) => entry.status === "running" || entry.status === "verifying",
  ).length;
  const tools = snapshot?.tools ?? [];
  return {
    id: "machine",
    title: "ON YOUR MACHINE",
    subtitle: `${live} live · ${activity.length} recent · every call receipted`,
    layout: "cards",
    emptyLine: "Eevee has not touched anything outside itself.",
    cells: activity.map((entry) => {
      const contract = tools.find((tool) => tool.tool_id === entry.tool_id);
      return {
        id: entry.invocation_id,
        tag: contract?.server ?? entry.tool_id.split(".")[1] ?? "tool",
        title: truncate(entry.tool_name || entry.tool_id, 44),
        detail: `${toolActivityStatusLabel(entry.status).toLowerCase()} · ${toolActivityTimeLabel(
          entry,
        ).toLowerCase()} · ${plural(entry.evidence_count, "receipt")}`,
        tone: machineTone(entry.status),
      };
    }),
  };
}

function agentsChapter(snapshot: MissionControlSnapshot | null): BroadcastChapter {
  const tracked = snapshot?.agent_executions ?? [];
  const executions = orderedAgentExecutions(tracked).slice(0, 6);
  const active = tracked.filter(
    (execution) => !isTerminalAgentExecution(execution.status),
  ).length;
  return {
    id: "agents",
    title: "ACTIVE WORK · NO QUEUEING",
    subtitle: `${active} running · ${tracked.length} tracked`,
    layout: "cards",
    emptyLine: "No background work has been dispatched yet.",
    cells: executions.map((execution, position) => ({
      id: execution.execution_id,
      tag: `TASK-${padIndex(position + 1)}`,
      title: truncate(execution.objective || "Background task", 44),
      detail: `${agentExecutionStatusLabel(execution.status).toLowerCase()}…`,
      tone: agentTone(execution.status),
      progress: boundedBudgetPercent(
        execution.wall_clock_used_ms,
        execution.wall_clock_budget_ms,
      ),
    })),
  };
}

function toolsChapter(snapshot: MissionControlSnapshot | null): BroadcastChapter {
  const tools = [...(snapshot?.tools ?? [])].sort((left, right) => {
    if (left.server !== right.server) return left.server.localeCompare(right.server);
    return left.name.localeCompare(right.name);
  });
  const wired = tools.filter((tool) => tool.available).length;
  return {
    id: "tools",
    title: `${tools.length} REAL TOOLS · WIRED`,
    subtitle: `${wired} available · ${tools.length - wired} held back`,
    layout: "lattice",
    emptyLine: "The tool registry has not reported yet.",
    cells: tools.map((tool) => ({
      id: tool.tool_id,
      tag: tool.server,
      title: tool.name,
      detail: tool.available
        ? tool.approval_requirement === "never"
          ? tool.risk.replaceAll("_", " ")
          : "approval gated"
        : truncate(tool.unavailable_reason || tool.availability, 28),
      tone: tool.available
        ? tool.approval_requirement === "never"
          ? "settled"
          : "waiting"
        : "fault",
    })),
  };
}

function memoryChapter(snapshot: MissionControlSnapshot | null): BroadcastChapter {
  const records = [...(snapshot?.memory_records ?? [])]
    .sort((left, right) => right.updated_at_unix_ms - left.updated_at_unix_ms)
    .slice(0, 6);
  const summary = snapshot?.memory;
  return {
    id: "memory",
    title: "MEMORY THAT PERSISTS",
    subtitle: `${summary?.total_memories ?? 0} held · ${
      summary?.pending_corrections ?? 0
    } to correct`,
    layout: "cards",
    emptyLine: "Nothing has been committed to memory yet.",
    cells: records.map((record) => ({
      id: record.id,
      tag: record.kind.replaceAll("_", " "),
      title: truncate(record.subject || record.content, 44),
      detail: `${record.lifecycle} · ${Math.round(record.confidence / 10)}% confidence`,
      tone:
        record.lifecycle === "active" || record.lifecycle === "confirmed"
          ? "settled"
          : record.lifecycle === "proposed" || record.lifecycle === "candidate"
            ? "waiting"
            : record.lifecycle === "rejected" || record.lifecycle === "expired"
              ? "fault"
              : "resting",
      progress: Math.round(record.confidence / 10),
    })),
  };
}

function goalsChapter(snapshot: MissionControlSnapshot | null): BroadcastChapter {
  const goals = snapshot?.goals ?? [];
  const inFlight = goals.filter(
    (goal) =>
      goal.status !== "completed"
      && goal.status !== "cancelled"
      && goal.status !== "failed",
  );
  return {
    id: "goals",
    title: "GOALS THAT FINISH",
    subtitle: `${inFlight.length} in flight · ${goals.length} tracked`,
    layout: "cards",
    emptyLine: "No goal is open. Ask for something and it lands here.",
    cells: goals.slice(0, 6).map((goal, position) => ({
      id: goal.goal_id,
      tag: `GOAL-${padIndex(position + 1)}`,
      title: truncate(goal.objective || goal.owner_request, 44),
      detail: goal.current_step
        ? truncate(`${goal.status} · ${goal.current_step.title}`, 38)
        : goal.status.replaceAll("_", " "),
      tone:
        goal.status === "executing"
        || goal.status === "planning"
        || goal.status === "verifying"
          ? "running"
          : goal.status === "awaiting_approval" || goal.status === "queued"
            ? "waiting"
            : goal.status === "blocked" || goal.status === "failed"
              ? "fault"
              : "settled",
      progress: (goal.completed_steps?.length ?? 0)
        ? Math.min(
            100,
            ((goal.completed_steps?.length ?? 0)
              / ((goal.completed_steps?.length ?? 0) + (goal.current_step ? 1 : 0)))
              * 100,
          )
        : 0,
    })),
  };
}

function scheduleChapter(snapshot: MissionControlSnapshot | null): BroadcastChapter {
  const scheduling = snapshot?.scheduling;
  const schedules = scheduling?.schedules ?? [];
  const jobs = scheduling?.jobs ?? [];
  const supervisor = scheduling?.supervisor;
  return {
    id: "schedule",
    title: "AUTONOMY ON A CLOCK",
    subtitle: `${supervisor?.enabled_schedules ?? 0} armed · ${
      supervisor?.queued_jobs ?? 0
    } queued · supervisor ${supervisor?.status ?? "starting"}`,
    layout: "cards",
    emptyLine: "Nothing is scheduled. Eevee only runs when you ask.",
    cells: schedules.slice(0, 6).map((schedule, position) => {
      const pending = jobs.filter((job) => job.schedule_id === schedule.schedule_id);
      return {
        id: schedule.schedule_id,
        tag: `CRON-${padIndex(position + 1)}`,
        title: truncate(schedule.title || schedule.tool_id, 44),
        detail: schedule.cancelled
          ? "cancelled"
          : schedule.next_run_unix_ms
            ? `next ${new Date(schedule.next_run_unix_ms).toLocaleTimeString([], {
                hour: "2-digit",
                minute: "2-digit",
              })} · ${pending.length} queued`
            : `${schedule.enabled ? "armed" : "paused"} · ${pending.length} queued`,
        tone: schedule.cancelled
          ? "resting"
          : schedule.requires_approval
            ? "waiting"
            : schedule.enabled
              ? "running"
              : "resting",
      };
    }),
  };
}

function receiptsChapter(snapshot: MissionControlSnapshot | null): BroadcastChapter {
  const approvals = snapshot?.pending_approvals ?? [];
  const evidence = (snapshot?.goals ?? []).flatMap((goal) => goal.evidence ?? []);
  const verified = evidence.filter(
    (item) => item.verification_status === "confirmed",
  ).length;
  const cells: BroadcastCell[] = [
    ...approvals.slice(0, 3).map((approval) => ({
      id: approval.id,
      tag: "APPROVAL",
      title: truncate(approval.binding?.proposed_action || approval.scope, 44),
      detail: `${approval.actor} · ${approval.capability}`,
      tone: "waiting" as BroadcastTone,
    })),
    ...evidence.slice(0, 6 - Math.min(3, approvals.length)).map((item) => ({
      id: item.evidence_id,
      tag: item.kind.replaceAll("_", " "),
      title: truncate(item.label || item.summary, 44),
      detail: `${item.verification_status} · ${item.basis}`,
      tone:
        item.verification_status === "confirmed"
          ? ("settled" as BroadcastTone)
          : item.verification_status === "rejected"
            ? ("fault" as BroadcastTone)
            : ("waiting" as BroadcastTone),
    })),
  ];
  return {
    id: "receipts",
    title: "EVERY ACTION, RECEIPTED",
    subtitle: `${verified} verified · ${evidence.length} captured · ${approvals.length} awaiting you`,
    layout: "cards",
    emptyLine: "No action has needed a receipt yet.",
    cells,
  };
}

/** Surface ids in the order the owner cycles through them by hand. */
export const BROADCAST_SURFACE_IDS = [
  "machine",
  "agents",
  "tools",
  "memory",
  "goals",
  "schedule",
  "receipts",
] as const;

/** Every surface the interface can raise, addressed by id. */
export function buildBroadcast(
  snapshot: MissionControlSnapshot | null,
): BroadcastChapter[] {
  return [
    machineChapter(snapshot),
    agentsChapter(snapshot),
    toolsChapter(snapshot),
    memoryChapter(snapshot),
    goalsChapter(snapshot),
    scheduleChapter(snapshot),
    receiptsChapter(snapshot),
  ];
}

export function findChapter(
  chapters: readonly BroadcastChapter[],
  chapterId: string | null,
): BroadcastChapter | undefined {
  if (!chapterId) return undefined;
  return chapters.find((chapter) => chapter.id === chapterId);
}
