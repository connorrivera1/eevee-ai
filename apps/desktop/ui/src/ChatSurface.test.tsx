import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import ChatSurface from "./ChatSurface";

describe("ChatSurface", () => {
  it("is a full-screen conversation destination, not the mini widget", () => {
    const markup = renderToStaticMarkup(
      <ChatSurface
        snapshot={null}
        onSend={async () => true}
        onStop={() => undefined}
      />,
    );

    expect(markup).toContain('aria-label="Chat"');
    expect(markup).toContain("chat-surface-console");
    expect(markup).toContain("Standing by.");
    expect(markup).toContain("[send ↵]");
    expect(markup).not.toContain('aria-label="Chat widget"');
    expect(markup).not.toContain("reel-chat-widget");
  });

  it("names the speakers instead of prefixing them with console sigils", () => {
    const markup = renderToStaticMarkup(
      <ChatSurface
        snapshot={{
          conversation_log: [
            { id: "c1", speaker: "USER", message: "Are you there?", entry_type: "user" },
            { id: "c2", speaker: "Eevee", message: "I am.", entry_type: "advisory_response" },
          ],
        } as never}
        onSend={async () => true}
        onStop={() => undefined}
      />,
    );

    expect(markup).toContain("<b>Connor:</b> Are you there?");
    expect(markup).toContain("<b>Eevee:</b> I am.");
    // The `$` he asked to be rid of, and the `►` that answered it.
    expect(markup).not.toContain("$");
    expect(markup).not.toContain("►");
    // "USER" is the runtime's word for him, not his name.
    expect(markup).not.toContain("USER");
  });

  it("never puts an unfinished reply on the log", () => {
    const markup = renderToStaticMarkup(
      <ChatSurface
        snapshot={null}
        liveReply="Working on i"
        active
        onSend={async () => true}
        onStop={() => undefined}
      />,
    );

    // The draft is a flag, not text. Printing it is what let the same line be
    // written and overwritten a dozen times in one turn; each block is
    // committed to the transcript when it is finished instead.
    expect(markup).not.toContain("Working on i");
    expect(markup).toContain("chat-surface-log");
    expect(markup).toContain("is-composing");
    expect(markup).toContain("[stop]");
  });

  // The two guarantees below moved here from `JarvisHud.test.tsx` on
  // 2026-08-07, when the news view's second copy of the transcript was removed
  // at the owner's request. They were made about the conversation, not about
  // that panel, so they follow the conversation to the surface that owns it.
  it("gives the transcript a scrollable, labelled, focusable log region", () => {
    // The owner asked to be able to scroll back through everything said. The
    // scrolling itself is CSS; what the markup has to carry is the region that
    // scrolls — reachable by keyboard and announced.
    const markup = renderToStaticMarkup(
      <ChatSurface snapshot={null} onSend={async () => true} onStop={() => undefined} />,
    );
    expect(markup).toContain('role="log"');
    expect(markup).toContain('tabindex="0"');
    expect(markup).toContain('aria-live="polite"');
  });

  it("holds the whole conversation, not a visible tail of it", () => {
    // The HUD's console once rendered `.slice(-7)`; turn 1 was unreachable.
    const markup = renderToStaticMarkup(
      <ChatSurface
        snapshot={{
          conversation_log: Array.from({ length: 30 }, (_, index) => ({
            id: `turn-${index}`,
            speaker: index % 2 === 0 ? "USER" : "Eevee",
            message: `remembered line ${index}`,
            entry_type: index % 2 === 0 ? "user" : "advisory_response",
          })),
        } as never}
        onSend={async () => true}
        onStop={() => undefined}
      />,
    );
    expect(markup).toContain("remembered line 0");
    expect(markup).toContain("remembered line 29");
    expect((markup.match(/remembered line /g) ?? []).length).toBe(30);
  });

  it("keeps sub-agent chatter out of what he and Eevee said", () => {
    const markup = renderToStaticMarkup(
      <ChatSurface
        snapshot={{
          conversation_log: [
            { id: "t1", speaker: "USER", message: "Check the repo.", entry_type: "user" },
            { id: "t2", speaker: "luna", message: "RAW WORKER TRANSCRIPT", entry_type: "agent_transcript" },
            { id: "t3", speaker: "luna", message: "STEP 3 OF 9", entry_type: "agent_progress" },
            { id: "t4", speaker: "Eevee", message: "Repo is clean.", entry_type: "agent_result" },
            { id: "t5", speaker: "Eevee", message: "Reading the manifest first.", entry_type: "narration" },
          ],
        } as never}
        onSend={async () => true}
        onStop={() => undefined}
      />,
    );
    expect(markup).toContain("Repo is clean.");
    // Her own thinking-aloud IS hers, and shows.
    expect(markup).toContain("Reading the manifest first.");
    expect(markup).not.toContain("RAW WORKER TRANSCRIPT");
    expect(markup).not.toContain("STEP 3 OF 9");
  });

  it("shows she is writing during a tool round, with her name on it", () => {
    const markup = renderToStaticMarkup(
      <ChatSurface
        snapshot={null}
        composing
        onSend={async () => true}
        onStop={() => undefined}
      />,
    );

    expect(markup).toContain('aria-label="Eevee is composing a reply"');
    expect(markup).toContain("<b>Eevee:</b> …");
    // The empty-log line must not sit under the composing line.
    expect(markup).not.toContain("Standing by.");
  });
});
