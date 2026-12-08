import type {
  GoalExecutionSummary,
  GoalStatus,
  PendingApproval,
} from "./types";

const TERMINAL_GOAL_STATES = new Set<GoalStatus>(["completed", "cancelled", "failed"]);
const ATTENTION_GOAL_STATES = new Set<GoalStatus>(["awaiting_approval", "blocked", "failed"]);
const RECENT_GOAL_HISTORY_LIMIT = 8;

export function isTerminalGoalStatus(status: GoalStatus): boolean {
  return TERMINAL_GOAL_STATES.has(status);
}

export function orderedGoals(goals: GoalExecutionSummary[]): GoalExecutionSummary[] {
  return [...goals].sort((left, right) => {
    const leftTerminal = isTerminalGoalStatus(left.status);
    const rightTerminal = isTerminalGoalStatus(right.status);
    if (leftTerminal !== rightTerminal) return leftTerminal ? 1 : -1;
    return right.updated_at_unix_ms - left.updated_at_unix_ms;
  });
}

export function visibleGoals(goals: GoalExecutionSummary[]): {
  goals: GoalExecutionSummary[];
  hiddenHistoryCount: number;
} {
  const ordered = orderedGoals(goals);
  const active = ordered.filter((goal) => !isTerminalGoalStatus(goal.status));
  const history = ordered.filter((goal) => isTerminalGoalStatus(goal.status));
  const recentHistory = history.slice(0, RECENT_GOAL_HISTORY_LIMIT);
  return {
    goals: [...active, ...recentHistory],
    hiddenHistoryCount: history.length - recentHistory.length,
  };
}

export function hasConfirmedCompletionEvidence(goal: GoalExecutionSummary): boolean {
  return goal.status !== "completed"
    || goal.evidence.some((item) => item.verification_status === "confirmed");
}

export function goalAttentionCount(
  goals: GoalExecutionSummary[],
  approvals: PendingApproval[],
): number {
  const goalIds = new Set(
    goals
      .filter((goal) =>
        ATTENTION_GOAL_STATES.has(goal.status) || !hasConfirmedCompletionEvidence(goal),
      )
      .map((goal) => goal.goal_id),
  );
  let unboundApprovals = 0;
  for (const approval of approvals) {
    if (approval.binding?.goal_id) goalIds.add(approval.binding.goal_id);
    else unboundApprovals += 1;
  }
  return goalIds.size + unboundApprovals;
}

export function goalStatusLabel(status: GoalStatus): string {
  return status.replaceAll("_", " ").toUpperCase();
}

export function approvalAuthorizationLabel(
  authorization: "single_use" | { standing: { scope_digest: string } },
): string {
  return authorization === "single_use" ? "Single use" : "Standing authorization";
}
