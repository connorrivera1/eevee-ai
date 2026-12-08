export type AgentExecutionStatus =
  | "queued"
  | "running"
  | "verifying"
  | "awaiting_approval"
  | "blocked"
  | "failed"
  | "completed"
  | "cancelled"
  | "interrupted";

export type AgentCostAvailability = "metered" | "unavailable";

export interface AgentCostView {
  availability: AgentCostAvailability;
  currency?: string | null;
  accrued_microunits?: number | null;
  unavailable_reason?: string | null;
}

export interface AgentExecutionView {
  execution_id: string;
  goal_id: string;
  step_id: string;
  objective: string;
  worker_id: string;
  worker_version: string;
  status: AgentExecutionStatus;
  attempt_count: number;
  max_attempts: number;
  wall_clock_used_ms: number;
  wall_clock_budget_ms: number;
  tool_calls_used: number;
  tool_calls_budget: number;
  output_bytes_used: number;
  output_bytes_budget: number;
  cost: AgentCostView;
  verified_evidence_ids: string[];
  failure_code?: string | null;
  failure_summary?: string | null;
  blocker_code?: string | null;
  blocker_summary?: string | null;
  updated_at_unix_ms: number;
}

const attentionOrder: Record<AgentExecutionStatus, number> = {
  awaiting_approval: 0,
  blocked: 1,
  failed: 2,
  interrupted: 3,
  running: 4,
  verifying: 5,
  queued: 6,
  completed: 7,
  cancelled: 8,
};

export function isTerminalAgentExecution(
  status: AgentExecutionStatus,
): boolean {
  return status === "completed" || status === "failed" || status === "cancelled";
}

export function agentExecutionStatusLabel(
  status: AgentExecutionStatus,
): string {
  return status.replaceAll("_", " ").toUpperCase();
}

export function orderedAgentExecutions(
  executions: readonly AgentExecutionView[],
): AgentExecutionView[] {
  return [...executions].sort((left, right) => {
    const rank = attentionOrder[left.status] - attentionOrder[right.status];
    if (rank !== 0) return rank;
    if (right.updated_at_unix_ms !== left.updated_at_unix_ms) {
      return right.updated_at_unix_ms - left.updated_at_unix_ms;
    }
    return left.execution_id.localeCompare(right.execution_id);
  });
}

export function visibleAgentExecutions(
  executions: readonly AgentExecutionView[],
  historyLimit = 8,
): {
  executions: AgentExecutionView[];
  hiddenHistoryCount: number;
} {
  const ordered = orderedAgentExecutions(executions);
  const active = ordered.filter(
    (execution) => !isTerminalAgentExecution(execution.status),
  );
  const history = ordered.filter((execution) =>
    isTerminalAgentExecution(execution.status),
  );
  return {
    executions: [...active, ...history.slice(0, Math.max(0, historyLimit))],
    hiddenHistoryCount: Math.max(0, history.length - historyLimit),
  };
}

export function boundedBudgetPercent(used: number, budget: number): number {
  if (!Number.isFinite(used) || !Number.isFinite(budget) || budget <= 0) {
    return 0;
  }
  return Math.min(100, Math.max(0, (used / budget) * 100));
}

export function durationLabel(milliseconds: number): string {
  const bounded = Math.max(0, Number.isFinite(milliseconds) ? milliseconds : 0);
  if (bounded < 1_000) return `${Math.round(bounded)} ms`;
  return `${(bounded / 1_000).toFixed(bounded < 10_000 ? 1 : 0)} s`;
}

export function byteCountLabel(bytes: number): string {
  const bounded = Math.max(0, Number.isFinite(bytes) ? bytes : 0);
  if (bounded < 1_024) return `${Math.round(bounded)} B`;
  if (bounded < 1_024 * 1_024) return `${(bounded / 1_024).toFixed(1)} KB`;
  return `${(bounded / (1_024 * 1_024)).toFixed(1)} MB`;
}

export function agentCostLabel(cost: AgentCostView): string {
  if (cost.availability === "unavailable") {
    return cost.unavailable_reason?.trim() || "Cost accounting unavailable";
  }
  if (
    !cost.currency ||
    cost.accrued_microunits === null ||
    cost.accrued_microunits === undefined
  ) {
    return "Metered cost pending";
  }
  const amount = cost.accrued_microunits / 1_000_000;
  return `${cost.currency} ${amount.toFixed(6)}`;
}

export function hasVerifiedAgentCompletion(
  execution: AgentExecutionView,
): boolean {
  return (
    execution.status !== "completed" ||
    execution.verified_evidence_ids.length > 0
  );
}
