import { useMemo, useState } from "react";
import {
  agentCostLabel,
  agentExecutionStatusLabel,
  boundedBudgetPercent,
  byteCountLabel,
  durationLabel,
  hasVerifiedAgentCompletion,
  isTerminalAgentExecution,
  visibleAgentExecutions,
} from "./agentExecutionModel";
import type { AgentExecutionView } from "./agentExecutionModel";

export interface AgentExecutionSectionProps {
  executions: readonly AgentExecutionView[];
  onInspectRuntime?: () => Promise<void>;
}

function BudgetMeter({
  label,
  used,
  budget,
  valueLabel,
}: {
  label: string;
  used: number;
  budget: number;
  valueLabel: string;
}) {
  const percent = boundedBudgetPercent(used, budget);
  return (
    <div className="agent-budget">
      <span>
        <small>{label}</small>
        <strong>{valueLabel}</strong>
      </span>
      <progress
        aria-label={`${label} budget`}
        value={percent}
        max={100}
      />
    </div>
  );
}

export function AgentExecutionSection({
  executions,
  onInspectRuntime,
}: AgentExecutionSectionProps) {
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<string>();
  const display = useMemo(
    () => visibleAgentExecutions(executions),
    [executions],
  );
  const activeCount = executions.filter(
    (execution) => !isTerminalAgentExecution(execution.status),
  ).length;

  return (
    <section
      className="drawer-section agent-execution-section"
      aria-label="Background work"
    >
      <header className="drawer-section-heading">
        <span>Background work</span>
        <span>
          <small>
            {activeCount} active
            {display.hiddenHistoryCount > 0
              ? ` · ${display.hiddenHistoryCount} older`
              : ""}
          </small>
          {onInspectRuntime && (
            <button
              type="button"
              className="drawer-icon-button"
              disabled={running}
              aria-label="Run a verified runtime inspection"
              title="Run health check"
              onClick={() => {
                setRunning(true);
                setError(undefined);
                void onInspectRuntime()
                  .catch((caught) => {
                    setError(
                      caught instanceof Error ? caught.message : String(caught),
                    );
                  })
                  .finally(() => setRunning(false));
              }}
            >
              {running ? "…" : "↗"}
            </button>
          )}
        </span>
      </header>

      {error && <p className="drawer-error" role="alert">{error}</p>}

      {display.executions.length === 0 ? (
        <p className="conversation-empty">No background work.</p>
      ) : (
        <div className="goal-list agent-execution-list">
          {display.executions.map((execution) => (
            <article
              className={`goal-card agent-execution-card ${execution.status}`}
              key={execution.execution_id}
            >
              <header className="goal-card-header">
                <span>
                  <small>{agentExecutionStatusLabel(execution.status)}</small>
                  <strong>{execution.objective}</strong>
                </span>
                <span className="goal-attempts">
                  {execution.attempt_count}/{execution.max_attempts}
                </span>
              </header>

              <dl className="goal-progress">
                <div>
                  <dt>Execution</dt>
                  <dd>EEVEE-managed</dd>
                </div>
                <div>
                  <dt>Evidence</dt>
                  <dd>{execution.verified_evidence_ids.length}</dd>
                </div>
                <div>
                  <dt>Attempt</dt>
                  <dd>{execution.attempt_count} of {execution.max_attempts}</dd>
                </div>
              </dl>

              <div className="agent-budget-grid">
                <BudgetMeter
                  label="Time"
                  used={execution.wall_clock_used_ms}
                  budget={execution.wall_clock_budget_ms}
                  valueLabel={`${durationLabel(execution.wall_clock_used_ms)} / ${durationLabel(execution.wall_clock_budget_ms)}`}
                />
                <BudgetMeter
                  label="Tool calls"
                  used={execution.tool_calls_used}
                  budget={execution.tool_calls_budget}
                  valueLabel={`${execution.tool_calls_used} / ${execution.tool_calls_budget}`}
                />
                <BudgetMeter
                  label="Output"
                  used={execution.output_bytes_used}
                  budget={execution.output_bytes_budget}
                  valueLabel={`${byteCountLabel(execution.output_bytes_used)} / ${byteCountLabel(execution.output_bytes_budget)}`}
                />
              </div>

              <p className="agent-cost">
                <small>Cost</small>
                <span>{agentCostLabel(execution.cost)}</span>
              </p>

              {execution.blocker_summary && (
                <div className="goal-blocker">
                  <strong>
                    {execution.blocker_code
                      ? agentExecutionStatusLabel("blocked")
                      : "BLOCKED"}
                  </strong>
                  <span>{execution.blocker_summary}</span>
                </div>
              )}

              {execution.failure_summary && (
                <div className="goal-blocker" role="alert">
                  <strong>{execution.failure_code ?? "EXECUTION FAILED"}</strong>
                  <span>{execution.failure_summary}</span>
                </div>
              )}

              <div className="goal-detail-group">
                <small>Verified evidence</small>
                {execution.verified_evidence_ids.length === 0 ? (
                  <p>No verified evidence yet.</p>
                ) : (
                  <ul className="goal-evidence-list">
                    {execution.verified_evidence_ids.slice(-4).map((evidenceId) => (
                      <li key={evidenceId}>
                        <span className="evidence-status confirmed">confirmed</span>
                        <code>{evidenceId}</code>
                      </li>
                    ))}
                  </ul>
                )}
              </div>

              {!hasVerifiedAgentCompletion(execution) && (
                <p className="goal-blocker" role="alert">
                  Completion is unverified because no confirmed evidence is
                  attached.
                </p>
              )}
            </article>
          ))}
        </div>
      )}
    </section>
  );
}

export type {
  AgentCostAvailability,
  AgentCostView,
  AgentExecutionStatus,
  AgentExecutionView,
} from "./agentExecutionModel";
