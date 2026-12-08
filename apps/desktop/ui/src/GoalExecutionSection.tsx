import { useMemo, useState, type FormEvent } from "react";
import type {
  GoalExecutionSummary,
  PendingApproval,
  TaskPriority,
} from "./types";
import {
  goalStatusLabel,
  hasConfirmedCompletionEvidence,
  isTerminalGoalStatus,
  visibleGoals,
} from "./goalExecutionModel";

interface GoalExecutionSectionProps {
  goals: GoalExecutionSummary[];
  approvals: PendingApproval[];
  onStartGoal: (objective: string) => Promise<void>;
  onInspectRuntime: () => Promise<void>;
  onCancel: (goalId: string, expectedRevision: number) => Promise<void>;
  onPause: (goalId: string, expectedRevision: number) => Promise<void>;
  onReprioritize: (
    goalId: string,
    priority: TaskPriority,
    expectedRevision: number,
  ) => Promise<void>;
  onResume: (goalId: string, expectedRevision: number) => Promise<void>;
  onPauseAll: (expectedRevision: number) => Promise<void>;
  onResumeAll: (expectedRevision: number) => Promise<void>;
  snapshotRevision: number;
}

export function GoalExecutionSection({
  goals,
  approvals,
  onStartGoal,
  onInspectRuntime,
  onCancel,
  onPause,
  onReprioritize,
  onResume,
  onPauseAll,
  onResumeAll,
  snapshotRevision,
}: GoalExecutionSectionProps) {
  const display = useMemo(() => visibleGoals(goals), [goals]);
  const [pendingAction, setPendingAction] = useState<string>();
  const [actionErrors, setActionErrors] = useState<Record<string, string>>({});
  const [objective, setObjective] = useState("");

  const submitGoal = async (event: FormEvent) => {
    event.preventDefault();
    const plannedObjective = objective.trim();
    if (!plannedObjective || pendingAction) return;
    setPendingAction("goal:plan");
    setActionErrors((current) => {
      const next = { ...current };
      delete next.planning;
      return next;
    });
    try {
      await onStartGoal(plannedObjective);
      setObjective("");
    } catch (error) {
      setActionErrors((current) => ({
        ...current,
        planning: error instanceof Error ? error.message : String(error),
      }));
    } finally {
      setPendingAction(undefined);
    }
  };

  const runAction = async (
    goal: GoalExecutionSummary,
    action: "pause" | "cancel" | "resume",
  ) => {
    const actionKey = `${goal.goal_id}:${action}`;
    if (pendingAction) return;
    setPendingAction(actionKey);
    setActionErrors((current) => {
      const next = { ...current };
      delete next[goal.goal_id];
      return next;
    });
    try {
      if (action === "cancel") {
        await onCancel(goal.goal_id, goal.revision);
      } else if (action === "pause") {
        await onPause(goal.goal_id, goal.revision);
      } else {
        await onResume(goal.goal_id, goal.revision);
      }
    } catch (error) {
      setActionErrors((current) => ({
        ...current,
        [goal.goal_id]: error instanceof Error ? error.message : String(error),
      }));
    } finally {
      setPendingAction(undefined);
    }
  };

  return (
    <section className="drawer-section goal-execution" aria-label="Goal execution">
      <header className="drawer-section-heading">
        <span>Goals</span>
        <span>
          <small>
            {goals.filter((goal) => !isTerminalGoalStatus(goal.status)).length} active
            {display.hiddenHistoryCount > 0
              ? ` · ${display.hiddenHistoryCount} older`
              : ""}
          </small>
          <button
            type="button"
            className="drawer-icon-button"
            disabled={pendingAction === "runtime:inspect"}
            onClick={() => {
              setPendingAction("runtime:inspect");
              void onInspectRuntime()
                .catch((error) => {
                  setActionErrors((current) => ({
                    ...current,
                    runtime: error instanceof Error ? error.message : String(error),
                  }));
                })
                .finally(() => setPendingAction(undefined));
            }}
            aria-label="Run a verified Eevee health check"
            title="Verify runtime"
          >
            ↻
          </button>
        </span>
      </header>
      <div className="goal-actions" aria-label="Global work controls">
        <button
          type="button"
          className="button-secondary"
          disabled={Boolean(pendingAction)}
          onClick={() => {
            setPendingAction("goals:pause-all");
            void onPauseAll(snapshotRevision)
              .catch((error) => setActionErrors((current) => ({
                ...current,
                global: error instanceof Error ? error.message : String(error),
              })))
              .finally(() => setPendingAction(undefined));
          }}
        >
          {pendingAction === "goals:pause-all" ? "Pausing…" : "Pause all"}
        </button>
        <button
          type="button"
          className="button-secondary"
          disabled={Boolean(pendingAction)}
          onClick={() => {
            setPendingAction("goals:resume-all");
            void onResumeAll(snapshotRevision)
              .catch((error) => setActionErrors((current) => ({
                ...current,
                global: error instanceof Error ? error.message : String(error),
              })))
              .finally(() => setPendingAction(undefined));
          }}
        >
          {pendingAction === "goals:resume-all" ? "Resuming…" : "Resume all"}
        </button>
      </div>
      {actionErrors.global && (
        <p className="drawer-error" role="alert">{actionErrors.global}</p>
      )}
      {actionErrors.runtime && (
        <p className="drawer-error" role="alert">{actionErrors.runtime}</p>
      )}
      <form className="goal-planner-form" onSubmit={(event) => void submitGoal(event)}>
        <label htmlFor="goal-objective">Owner objective</label>
        <div>
          <input
            id="goal-objective"
            value={objective}
            onChange={(event) => setObjective(event.currentTarget.value)}
            placeholder="Describe a task for Eevee to complete"
            maxLength={4096}
            disabled={Boolean(pendingAction)}
          />
          <button
            type="submit"
            className="button-primary"
            disabled={!objective.trim() || Boolean(pendingAction)}
          >
            {pendingAction === "goal:plan" ? "Planning…" : "Run goal"}
          </button>
        </div>
      </form>
      {actionErrors.planning && (
        <p className="drawer-error" role="alert">{actionErrors.planning}</p>
      )}
      {display.goals.length === 0 ? (
        <p className="conversation-empty">No active goals.</p>
      ) : (
        <div className="goal-list">
          {display.goals.map((goal, index) => {
            const goalApprovals = approvals.filter(
              (approval) => approval.binding?.goal_id === goal.goal_id,
            );
            const isTerminal = isTerminalGoalStatus(goal.status);
            const completionVerified = hasConfirmedCompletionEvidence(goal);
            const body = (
              <>
                <header className="goal-card-header">
                  <span>
                    <small>{goalStatusLabel(goal.status)}</small>
                    <strong>{goal.objective}</strong>
                  </span>
                  <span className="goal-attempts">
                    {goal.attempts}/{goal.max_attempts}
                  </span>
                </header>

                {goal.current_step && (
                  <p className="goal-current-step">
                    <small>Current step</small>
                    <span>{goal.current_step.title}</span>
                  </p>
                )}

                <dl className="goal-progress">
                  <div>
                    <dt>Completed</dt>
                    <dd>{goal.completed_steps.length}</dd>
                  </div>
                  <div>
                    <dt>Evidence</dt>
                    <dd>{goal.evidence.length}</dd>
                  </div>
                  <div>
                    <dt>Approvals</dt>
                    <dd>{goalApprovals.length}</dd>
                  </div>
                </dl>

                {goal.completed_steps.length > 0 && (
                  <div className="goal-detail-group">
                    <small>Completed steps</small>
                    <ul>
                      {goal.completed_steps.map((step) => (
                        <li key={step.step_id}>{step.title}</li>
                      ))}
                    </ul>
                  </div>
                )}

                {goal.blockers.filter((blocker) => !blocker.resolved_at_unix_ms).map((blocker) => (
                  <div className="goal-blocker" key={blocker.blocker_id}>
                    <strong>{blocker.summary}</strong>
                    {blocker.smallest_owner_action && <span>{blocker.smallest_owner_action}</span>}
                  </div>
                ))}

                <div className="goal-detail-group">
                  <small>Evidence</small>
                  {goal.evidence.length === 0 ? (
                    <p>No verification evidence yet.</p>
                  ) : (
                    <ul className="goal-evidence-list">
                      {goal.evidence.slice(-4).map((evidence) => (
                        <li key={evidence.evidence_id}>
                          <span className={`evidence-status ${evidence.verification_status}`}>
                            {evidence.verification_status}
                          </span>
                          <span>
                            <strong>{evidence.label}</strong>
                            <small>{evidence.summary}</small>
                          </span>
                        </li>
                      ))}
                    </ul>
                  )}
                </div>

                {goal.status === "completed" && !completionVerified && (
                  <p className="goal-blocker">
                    Completion is unverified because no confirmed evidence is attached.
                  </p>
                )}

                {actionErrors[goal.goal_id] && (
                  <p className="drawer-error" role="alert">{actionErrors[goal.goal_id]}</p>
                )}

                {goal.allowed_actions.length > 0 && (
                  <div className="goal-actions">
                    <label>
                      <span className="sr-only">Priority for {goal.objective}</span>
                      <select
                        value={goal.priority}
                        disabled={Boolean(pendingAction)}
                        onChange={(event) => {
                          const priority = event.currentTarget.value as TaskPriority;
                          const key = `${goal.goal_id}:priority`;
                          setPendingAction(key);
                          void onReprioritize(goal.goal_id, priority, goal.revision)
                            .catch((error) => setActionErrors((current) => ({
                              ...current,
                              [goal.goal_id]: error instanceof Error
                                ? error.message
                                : String(error),
                            })))
                            .finally(() => setPendingAction(undefined));
                        }}
                        aria-label={`Priority for ${goal.objective}`}
                      >
                        <option value="critical">Critical</option>
                        <option value="high">High</option>
                        <option value="normal">Normal</option>
                        <option value="low">Low</option>
                        <option value="background">Background</option>
                      </select>
                    </label>
                    {goal.allowed_actions.includes("pause") && (
                      <button
                        type="button"
                        className="button-secondary"
                        disabled={Boolean(pendingAction)}
                        onClick={() => void runAction(goal, "pause")}
                      >
                        {pendingAction === `${goal.goal_id}:pause` ? "Pausing…" : "Pause"}
                      </button>
                    )}
                    {goal.allowed_actions.includes("resume") && (
                      <button
                        type="button"
                        className="button-primary"
                        disabled={Boolean(pendingAction)}
                        onClick={() => void runAction(goal, "resume")}
                      >
                        {pendingAction === `${goal.goal_id}:resume` ? "Resuming…" : "Resume"}
                      </button>
                    )}
                    {goal.allowed_actions.includes("cancel") && (
                      <button
                        type="button"
                        className="button-secondary"
                        disabled={Boolean(pendingAction)}
                        onClick={() => void runAction(goal, "cancel")}
                      >
                        {pendingAction === `${goal.goal_id}:cancel` ? "Cancelling…" : "Cancel"}
                      </button>
                    )}
                  </div>
                )}
              </>
            );

            return isTerminal && index > 0 ? (
              <details className={`goal-card completed ${goal.status}`} key={goal.goal_id}>
                <summary>
                  <span>{goalStatusLabel(goal.status)}</span>
                  <strong>{goal.objective}</strong>
                </summary>
                {body}
              </details>
            ) : (
              <article className={`goal-card ${goal.status}`} key={goal.goal_id}>
                {body}
              </article>
            );
          })}
        </div>
      )}
    </section>
  );
}
