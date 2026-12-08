import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import ReelWidgetLayer from "./ReelWidgetLayer";
import type { MissionControlSnapshot } from "./types";

function snapshotFixture(): MissionControlSnapshot {
  return {
    conversation_log: [
      {
        id: "owner-turn",
        speaker: "owner",
        message: "Show me the latest status.",
        entry_type: "user",
      },
      {
        id: "eevee-turn",
        speaker: "eevee",
        message: "Opening the latest status.",
        entry_type: "assistant",
      },
    ],
  } as unknown as MissionControlSnapshot;
}

function renderWidgets(
  props: Partial<Parameters<typeof ReelWidgetLayer>[0]> = {},
): string {
  return renderToStaticMarkup(
    <ReelWidgetLayer
      chatOpen
      musicOpen={false}
      snapshot={snapshotFixture()}
      onCloseChat={() => undefined}
      onCloseMusic={() => undefined}
      onSend={async () => true}
      onStop={() => undefined}
      invokeMusic={async () => ({
        player: "Spotify",
        now_playing: "Fixture Track by Fixture Artist",
        playing: true,
      })}
      {...props}
    />,
  );
}

describe("ReelWidgetLayer chat widget", () => {
  it("renders the Reel transcript contract and message controls", () => {
    const markup = renderWidgets({ liveReply: "Still working…" });

    expect(markup).toContain('aria-label="Eevee widgets"');
    expect(markup).toContain('aria-label="Chat widget"');
    expect(markup).toContain('class="is-owner">$ Show me the latest status.</p>');
    expect(markup).toContain('class="is-eevee">► Opening the latest status.</p>');
    expect(markup).toContain('class="is-eevee is-live">► Still working…</p>');
    expect(markup).toContain('placeholder="enter message..."');
    expect(markup).toContain("[+ img]");
    expect(markup).toContain("[send ↵]");
  });

  it("shows stop only while a turn is active", () => {
    expect(renderWidgets({ active: false })).not.toContain("[stop]");

    const active = renderWidgets({ active: true });
    expect(active).toContain("reel-chat-progress is-active");
    expect(active).toContain("[stop]");
  });

  it("renders no layer when both compact widgets are closed", () => {
    expect(renderWidgets({ chatOpen: false, musicOpen: false })).toBe("");
  });
});

describe("ReelWidgetLayer music widget", () => {
  it("renders the compact Spotify transport with repeat", () => {
    const markup = renderWidgets({ chatOpen: false, musicOpen: true });

    expect(markup).toContain('aria-label="Spotify widget"');
    expect(markup).toContain("SPOTIFY_JSON");
    expect(markup).toContain('role="group" aria-label="Playback"');
    expect(markup).toContain('aria-label="Previous track"');
    expect(markup).toContain('aria-label="Play"');
    expect(markup).toContain('aria-label="Next track"');
    expect(markup).toContain('aria-label="Toggle repeat"');
    expect(markup).toContain('aria-pressed="false"');
    expect(markup).toContain('<svg viewBox="0 0 20 20" aria-hidden="true">');
  });

  it("can render chat and music together in the shared floating layer", () => {
    const markup = renderWidgets({ chatOpen: true, musicOpen: true });

    expect(markup).toContain('aria-label="Chat widget"');
    expect(markup).toContain('aria-label="Spotify widget"');
    expect(markup).toContain("--reel-widget-enter-delay:500ms");
    expect(markup).toContain("--reel-widget-enter-delay:0ms");
  });
});
