import { FormEvent, useEffect, useMemo, useRef, useState } from "react";
import { buildTranscript } from "./transcriptModel";
import type { MissionControlSnapshot } from "./types";
import "./chatSurface.css";

interface ChatSurfaceProps {
  snapshot: MissionControlSnapshot | null;
  /**
   * Her reply while it is still being written.
   *
   * Read here as a FLAG and never as text — see the note on the log below.
   */
  liveReply?: string | null;
  /** A tool round is underway: no draft streams, so the log shows a quiet ellipsis. */
  composing?: boolean;
  active?: boolean;
  entering?: boolean;
  onSend: (text: string) => Promise<boolean>;
  onStop: () => void;
}

/**
 * The full conversation destination. `ReelWidgetLayer` is its compact,
 * on-demand counterpart; this surface is what the Chat tab owns.
 */
export default function ChatSurface({
  snapshot,
  liveReply,
  composing = false,
  active = false,
  entering = false,
  onSend,
  onStop,
}: ChatSurfaceProps) {
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const logRef = useRef<HTMLDivElement | null>(null);
  const lines = useMemo(() => buildTranscript(snapshot), [snapshot]);
  /**
   * She is mid-sentence: either streaming a block or inside a tool round.
   *
   * One flag for both because the log makes no distinction — neither state
   * puts unfinished words on screen, and both mean the same thing to him.
   */
  const writing = Boolean(liveReply) || composing;

  useEffect(() => {
    const log = logRef.current;
    if (log !== null) log.scrollTop = log.scrollHeight;
  }, [lines, writing]);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const text = draft.trim();
    if (text === "" || sending) return;
    setDraft("");
    setSending(true);
    const sent = await onSend(text);
    setSending(false);
    if (!sent) setDraft(text);
  };

  return (
    <section
      className={`chat-surface${entering ? " is-entering" : ""}`}
      aria-label="Chat"
    >
      <div className="chat-surface-grid" aria-hidden="true" />
      <div className="chat-surface-console">
        <header className="chat-surface-tab">
          <span>EEVEE_STD // CONVERSATION</span>
          <i aria-hidden="true" />
        </header>

        {/*
          * The log only ever GAINS lines.
          *
          * It used to render `liveReply` — her reply as it streamed — as a
          * thirteenth line that was rewritten on every delta and replaced
          * wholesale at the end. A turn arrives as a run of blocks (narrate,
          * call a tool, narrate, call a tool, answer) and each block reset that
          * text, so an eighteen-tool turn typed and cleared the same line a
          * dozen times. The owner, 2026-08-07: "she keeps preparing a response,
          * deletes it, prepares a response, deletes it again ... she needs to
          * just come up with something and then say it."
          *
          * She does now, and each block she finishes is committed to the
          * transcript as its own line (`ConversationEntryType::Narration`), so
          * a long turn reads as visible progress instead of one line thrashing.
          * Nothing here draws unfinished text: while she is mid-sentence this
          * shows the ellipsis and nothing else, which is why `liveReply` is
          * read as a flag rather than printed.
          */}
        <div
          className="chat-surface-log"
          ref={logRef}
          role="log"
          tabIndex={0}
          aria-live="polite"
        >
          {lines.length === 0 && !writing && (
            <p className="is-eevee">
              <b>Eevee:</b> Standing by.
            </p>
          )}
          {lines.map((line) => (
            <p key={line.id} className={line.owner ? "is-owner" : "is-eevee"}>
              <b>{line.label}:</b> {line.text}
            </p>
          ))}
          {writing && (
            <p className="is-eevee is-live is-composing" aria-label="Eevee is composing a reply">
              <b>Eevee:</b> …
            </p>
          )}
        </div>

        <div
          className={`chat-surface-progress${active || sending ? " is-active" : ""}`}
          aria-hidden="true"
        >
          <span />
        </div>

        <form className="chat-surface-form" onSubmit={(event) => void submit(event)}>
          <label className="sr-only" htmlFor="chat-surface-command">
            Enter message
          </label>
          <span aria-hidden="true">&gt;</span>
          <input
            id="chat-surface-command"
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            placeholder="enter message..."
            autoComplete="off"
            spellCheck="false"
          />
          <div className="chat-surface-actions">
            <button type="button" disabled title="Image attachment is not connected yet">
              [+ img]
            </button>
            {(active || sending) && (
              <button type="button" className="is-stop" onClick={onStop}>
                [stop]
              </button>
            )}
            <button type="submit" disabled={sending || draft.trim() === ""}>
              [send ↵]
            </button>
          </div>
        </form>
      </div>
    </section>
  );
}
