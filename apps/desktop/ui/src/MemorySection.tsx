import { useMemo, useState, type FormEvent } from "react";
import {
  isInferredMemory,
  isProtectedMemory,
  memoryConfidenceLabel,
  memoryExpirationLabel,
  memoryWireLabel,
  mutationActionLabel,
  orderedOwnerMemories,
  validateMemoryCorrection,
  visibleMemoryContent,
  visibleMemorySource,
  visibleMemorySubject,
  type MemoryMutationAction,
} from "./memoryModel";
import type {
  MemoryRecordView,
  OwnerMemorySettings,
} from "./types";

interface MemorySectionProps {
  memories: readonly MemoryRecordView[];
  settings: OwnerMemorySettings;
  nowUnixMs?: number;
  disabled?: boolean;
  onSettingsChange: (settings: OwnerMemorySettings) => void | Promise<void>;
  onMutate: (
    memoryId: string,
    action: MemoryMutationAction,
    correctionContent?: string,
    reason?: string,
  ) => void | Promise<void>;
}

/**
 * The owner's memory switches.
 *
 * `nothingToGovern` marks a switch whose gate is real and whose subject does
 * not exist yet — the code reads the flag, but nothing in the store or in any
 * recall path can currently satisfy the condition it guards. Shown rather than
 * hidden, because the setting still governs the moment such a path is built and
 * removing it would take away a control he might want; labelled, because seven
 * switches presented as equals when two of them cannot change a single answer
 * gives him a false sense of having tightened or loosened something.
 */
const settingRows: readonly {
  key: keyof OwnerMemorySettings;
  label: string;
  description: string;
  nothingToGovern?: string;
}[] = [
  {
    key: "memory_enabled",
    label: "Memory",
    description: "Allow Eevee to recall stored owner context.",
  },
  {
    key: "learning_enabled",
    label: "Learning",
    description: "Allow new memory candidates to be recorded.",
  },
  {
    key: "allow_sensitive_storage",
    label: "Sensitive storage",
    description: "Allow sensitive, but never secret, context to be stored.",
  },
  {
    key: "allow_sensitive_recall",
    label: "Sensitive recall",
    description: "Permit sensitive context when it is relevant.",
  },
  {
    key: "allow_external_recall",
    label: "External context",
    description: "Permit relevant memories sourced from external providers.",
    // Nothing writes `ExternalProvider` or `MemorySourceBasis::External` —
    // every capture is Owner/Explicit — so no stored memory is currently
    // subject to this gate. It denies by default, so nothing is being let
    // through while that stays true.
    nothingToGovern: "No memory on record has this provenance yet.",
  },
  {
    key: "allow_agent_recall",
    label: "Agent recall",
    description: "Permit explicitly scoped agents to retrieve memory.",
    // Recall only ever happens as `MemoryRequester::Runtime` or `::Provider`;
    // `::Agent` is constructed nowhere outside the tests, and the one function
    // that sets `MemoryQuery.agent_id` has no callers.
    nothingToGovern: "Nothing recalls memory as an agent yet.",
  },
  {
    key: "allow_provider_recall",
    label: "Provider recall",
    description: "Permit allow-listed providers to receive scoped memory.",
  },
] as const;

function isReviewable(memory: MemoryRecordView): boolean {
  return ["observed", "candidate", "inferred", "proposed"].includes(
    memory.lifecycle,
  );
}

function isTerminal(memory: MemoryRecordView): boolean {
  return ["expired", "rejected", "deleted"].includes(memory.lifecycle);
}

export function MemorySection({
  memories,
  settings,
  nowUnixMs = Date.now(),
  disabled = false,
  onSettingsChange,
  onMutate,
}: MemorySectionProps) {
  const ordered = useMemo(() => orderedOwnerMemories(memories), [memories]);
  const [pendingAction, setPendingAction] = useState<string>();
  const [settingsError, setSettingsError] = useState<string>();
  const [actionErrors, setActionErrors] = useState<Record<string, string>>({});
  const [correctionTarget, setCorrectionTarget] = useState<string>();
  const [correctionContent, setCorrectionContent] = useState("");
  const [correctionReason, setCorrectionReason] = useState("");
  const [deleteTarget, setDeleteTarget] = useState<string>();

  const changeSetting = async (
    key: keyof OwnerMemorySettings,
    value: boolean,
  ) => {
    if (pendingAction || disabled) return;
    setPendingAction(`settings:${key}`);
    setSettingsError(undefined);
    try {
      await onSettingsChange({ ...settings, [key]: value });
    } catch (error) {
      setSettingsError(error instanceof Error ? error.message : String(error));
    } finally {
      setPendingAction(undefined);
    }
  };

  const runMutation = async (
    memory: MemoryRecordView,
    action: MemoryMutationAction,
    content?: string,
    reason?: string,
  ) => {
    if (pendingAction || disabled) return false;
    const actionKey = `${memory.id}:${action}`;
    setPendingAction(actionKey);
    setActionErrors((current) => {
      const next = { ...current };
      delete next[memory.id];
      return next;
    });
    try {
      await onMutate(memory.id, action, content, reason);
      if (action === "correct") {
        setCorrectionTarget(undefined);
        setCorrectionContent("");
        setCorrectionReason("");
      }
      if (action === "delete") setDeleteTarget(undefined);
      return true;
    } catch (error) {
      setActionErrors((current) => ({
        ...current,
        [memory.id]: error instanceof Error ? error.message : String(error),
      }));
      return false;
    } finally {
      setPendingAction(undefined);
    }
  };

  const submitCorrection = (
    event: FormEvent<HTMLFormElement>,
    memory: MemoryRecordView,
  ) => {
    event.preventDefault();
    const validationError = validateMemoryCorrection(
      correctionContent,
      correctionReason,
    );
    if (validationError) {
      setActionErrors((current) => ({
        ...current,
        [memory.id]: validationError,
      }));
      return;
    }
    void runMutation(
      memory,
      "correct",
      correctionContent.trim(),
      correctionReason.trim(),
    );
  };

  return (
    <section className="drawer-section memory-section" aria-label="Owner memory">
      <header className="drawer-section-heading">
        <span>Memory</span>
        <small>{ordered.length} records</small>
      </header>

      <details className="memory-settings">
        <summary>
          <span>Owner controls</span>
          <small>{settings.memory_enabled ? "Enabled" : "Disabled"}</small>
        </summary>
        <div className="memory-settings-list">
          {settingRows.map((setting) => (
            <label className="memory-setting-row" key={setting.key}>
              <span>
                <strong>{setting.label}</strong>
                <small>{setting.description}</small>
                {setting.nothingToGovern && (
                  <small className="memory-setting-inert">
                    Not in effect — {setting.nothingToGovern}
                  </small>
                )}
              </span>
              <input
                type="checkbox"
                role="switch"
                aria-label={setting.label}
                checked={settings[setting.key]}
                disabled={disabled || Boolean(pendingAction)}
                onChange={(event) => {
                  void changeSetting(setting.key, event.currentTarget.checked);
                }}
              />
            </label>
          ))}
        </div>
      </details>

      {!settings.memory_enabled && (
        <p className="memory-disabled-notice" role="status">
          Memory and recall are disabled. Existing records remain available for
          owner review and deletion.
        </p>
      )}
      {settingsError && (
        <p className="drawer-error" role="alert">
          {settingsError}
        </p>
      )}

      {ordered.length === 0 ? (
        <p className="conversation-empty">No owner-visible memory records.</p>
      ) : (
        <div className="memory-list">
          {ordered.map((memory) => {
            const protectedMemory = isProtectedMemory(memory);
            const correcting = correctionTarget === memory.id;
            const confirmingDelete = deleteTarget === memory.id;
            const recordDisabled = disabled || Boolean(pendingAction);
            const deleteHelpId =
              `memory-delete-help-${encodeURIComponent(memory.id)}`;
            const expirationReached =
              Boolean(memory.expires_at_unix_ms) &&
              (memory.expires_at_unix_ms ?? 0) <= nowUnixMs;

            return (
              <details
                className={`memory-card ${memory.lifecycle}`}
                key={memory.id}
              >
                <summary>
                  <span className="memory-pin" aria-hidden="true">
                    {memory.pinned ? "◆" : "◇"}
                  </span>
                  <span>
                    <strong>{visibleMemorySubject(memory)}</strong>
                    <small>
                      {memoryWireLabel(memory.kind)}
                      {" · "}
                      {memoryWireLabel(memory.lifecycle)}
                    </small>
                  </span>
                  <span className={`evidence-status ${memory.lifecycle}`}>
                    {memoryWireLabel(memory.sensitivity)}
                  </span>
                </summary>

                <div className="memory-body">
                  <p className={protectedMemory ? "memory-content protected" : "memory-content"}>
                    {visibleMemoryContent(memory)}
                  </p>

                  {isInferredMemory(memory) && (
                    <p className="memory-review-notice" role="status">
                      Inferred memory — confirm or reject it before trusted use.
                    </p>
                  )}

                  <dl className="memory-metadata">
                    <div>
                      <dt>Source</dt>
                      <dd>{visibleMemorySource(memory)}</dd>
                    </div>
                    <div>
                      <dt>Basis</dt>
                      <dd>{memoryWireLabel(memory.provenance.basis)}</dd>
                    </div>
                    <div>
                      <dt>Confidence</dt>
                      <dd>{memoryConfidenceLabel(memory.confidence)}</dd>
                    </div>
                    <div>
                      <dt>Sensitivity</dt>
                      <dd>{memoryWireLabel(memory.sensitivity)}</dd>
                    </div>
                    <div>
                      <dt>Expiration</dt>
                      <dd className={expirationReached ? "warning" : undefined}>
                        {memoryExpirationLabel(memory, nowUnixMs)}
                      </dd>
                    </div>
                    <div>
                      <dt>Updated</dt>
                      <dd>{new Date(memory.updated_at_unix_ms).toLocaleString()}</dd>
                    </div>
                  </dl>

                  {actionErrors[memory.id] && (
                    <p className="drawer-error" role="alert">
                      {actionErrors[memory.id]}
                    </p>
                  )}

                  {correcting && (
                    <form
                      className="memory-correction-form"
                      onSubmit={(event) => submitCorrection(event, memory)}
                    >
                      <label>
                        <span>Corrected memory</span>
                        <textarea
                          aria-label="Corrected memory"
                          value={correctionContent}
                          disabled={recordDisabled}
                          onChange={(event) =>
                            setCorrectionContent(event.currentTarget.value)
                          }
                        />
                      </label>
                      <label>
                        <span>Correction reason</span>
                        <input
                          aria-label="Correction reason"
                          value={correctionReason}
                          disabled={recordDisabled}
                          onChange={(event) =>
                            setCorrectionReason(event.currentTarget.value)
                          }
                        />
                      </label>
                      <div className="memory-inline-actions">
                        <button
                          type="submit"
                          className="button-primary"
                          disabled={recordDisabled}
                        >
                          {pendingAction === `${memory.id}:correct`
                            ? "Saving…"
                            : "Save correction"}
                        </button>
                        <button
                          type="button"
                          className="button-secondary"
                          disabled={recordDisabled}
                          onClick={() => {
                            setCorrectionTarget(undefined);
                            setCorrectionContent("");
                            setCorrectionReason("");
                          }}
                        >
                          Cancel
                        </button>
                      </div>
                    </form>
                  )}

                  {confirmingDelete && (
                    <div className="memory-delete-warning" role="alert">
                      <strong>Delete this memory?</strong>
                      <span>
                        It will be removed from future recall. This cannot be
                        undone from the owner controls.
                      </span>
                      <div className="memory-inline-actions">
                        <button
                          type="button"
                          className="button-danger"
                          disabled={recordDisabled}
                          onClick={() => void runMutation(memory, "delete")}
                        >
                          {pendingAction === `${memory.id}:delete`
                            ? "Deleting…"
                            : "Confirm delete"}
                        </button>
                        <button
                          type="button"
                          className="button-secondary"
                          disabled={recordDisabled}
                          onClick={() => setDeleteTarget(undefined)}
                        >
                          Keep memory
                        </button>
                      </div>
                    </div>
                  )}

                  {!correcting && !confirmingDelete && (
                    <div className="memory-actions">
                      {isReviewable(memory) && (
                        <>
                          <button
                            type="button"
                            className="button-primary"
                            disabled={recordDisabled}
                            onClick={() => void runMutation(memory, "confirm")}
                          >
                            Confirm
                          </button>
                          <button
                            type="button"
                            className="button-secondary"
                            disabled={recordDisabled}
                            onClick={() => void runMutation(memory, "reject")}
                          >
                            Reject
                          </button>
                        </>
                      )}
                      {!isTerminal(memory) && (
                        <button
                          type="button"
                          className="button-secondary"
                          disabled={recordDisabled}
                          onClick={() => void runMutation(memory, "expire")}
                        >
                          Expire
                        </button>
                      )}
                      {memory.lifecycle !== "deleted" && (
                        <>
                          <button
                            type="button"
                            className="button-secondary"
                            disabled={recordDisabled}
                            onClick={() =>
                              void runMutation(
                                memory,
                                memory.pinned ? "unpin" : "pin",
                              )
                            }
                          >
                            {mutationActionLabel(
                              memory.pinned ? "unpin" : "pin",
                            )}
                          </button>
                          <button
                            type="button"
                            className="button-secondary"
                            disabled={recordDisabled}
                            onClick={() => {
                              setDeleteTarget(undefined);
                              setCorrectionTarget(memory.id);
                              setCorrectionContent(
                                protectedMemory ? "" : memory.content,
                              );
                              setCorrectionReason("");
                            }}
                          >
                            Correct
                          </button>
                          <button
                            type="button"
                            className="button-danger"
                            aria-describedby={deleteHelpId}
                            disabled={recordDisabled}
                            onClick={() => {
                              setCorrectionTarget(undefined);
                              setDeleteTarget(memory.id);
                            }}
                          >
                            Delete
                          </button>
                        </>
                      )}
                    </div>
                  )}
                  {memory.lifecycle !== "deleted" && (
                    <small
                      className="memory-delete-help"
                      id={deleteHelpId}
                    >
                      Delete removes this memory from future recall.
                    </small>
                  )}
                </div>
              </details>
            );
          })}
        </div>
      )}
    </section>
  );
}
