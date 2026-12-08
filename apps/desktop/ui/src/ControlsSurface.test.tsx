import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import ControlsSurface from "./ControlsSurface";
import type { ControlsSurfaceProps } from "./ControlsSurface";
import { FIXTURE_NOW_UNIX_MS, buildControlsFixture } from "./controlsFixture";

/*
 * The control room's guards. What matters here is honesty: the standing law
 * reads exactly as the owner set it, the one real switch appears only while
 * it can actually do something, live numbers come from the snapshot rather
 * than from copy, and absence (no runtime yet) is stated instead of dressed
 * up. And the vocabulary rule — agents, never the other word — is enforced
 * on the rendered output, where it counts.
 */

function render(overrides: Partial<ControlsSurfaceProps> = {}): string {
  const fixture = buildControlsFixture();
  return renderToStaticMarkup(
    <ControlsSurface
      snapshot={fixture.snapshot}
      nightActive={false}
      nightVoiceMuted={false}
      onFlipNightVoice={vi.fn()}
      ambientConsentAvailable={true}
      ambientConsent={{ active: false, expiresAtUnixMs: null }}
      ambientConsentBusy={false}
      ambientConsentError={null}
      ambientListeningAvailable={true}
      ambientListening={{ phase: "off", expiresAtUnixMs: null, error: null }}
      onBeginAmbientConsent={vi.fn()}
      onWithdrawAmbientConsent={vi.fn()}
      onStartAmbientListening={vi.fn()}
      onStopAmbientListening={vi.fn()}
      safety={{
        machine_access_enabled: true,
        machine_access_reason: "enabled",
        all_work_paused: false,
        emergency_shutdown_requested: false,
      }}
      onPauseAllWork={vi.fn()}
      onSetMachineAccess={vi.fn()}
      onEmergencyShutdown={vi.fn()}
      onClearEmergencyShutdown={vi.fn()}
      onRevokeAuthorization={vi.fn()}
      scheduling={fixture.scheduling}
      entering={false}
      nowUnixMs={FIXTURE_NOW_UNIX_MS}
      formatClock={vi.fn((unixMs: number) => `clock:${unixMs}`)}
      onExit={vi.fn()}
      {...overrides}
    />,
  );
}

describe("ControlsSurface", () => {
  it("states the quiet-hours law as standing fact", () => {
    const html = render();

    expect(html).toContain(
      "Silent 00:00–08:00, and until you open the app; findings queue for morning. Life-safety alarms are the only exception.",
    );
    // The law has no dial; the honest path to changing it is named instead.
    expect(html).toContain("ask her");
  });

  it("renders tonight's voice switch only while the night watch is on, reflecting its state both ways", () => {
    const day = render();
    expect(day).not.toContain("[night:");

    const muted = render({ nightActive: true, nightVoiceMuted: true });
    expect(muted).toContain("[night:text-only]");
    expect(muted).not.toContain("[night:voice on]");
    expect(muted).toContain("this night only");

    const voiced = render({ nightActive: true, nightVoiceMuted: false });
    expect(voiced).toContain("[night:voice on]");
    expect(voiced).not.toContain("[night:text-only]");
  });

  it("shows the live approvals debt and inks it as warning only when someone is waiting", () => {
    const html = render();
    expect(html).toContain("waiting on you: 2");
    expect(html).toContain('class="controls-count is-warn"');

    const fixture = buildControlsFixture();
    const clear = render({
      snapshot: { ...fixture.snapshot, pending_approvals: [] },
    });
    expect(clear).toContain("waiting on you: 0");
    expect(clear).not.toContain("controls-count is-warn");
  });

  it("keeps room context off until both explicit confirmations are supplied", () => {
    const html = render();

    expect(html).toContain("I’m Connor, and I’m starting this session.");
    expect(html).toContain(
      "Everyone else present has agreed to room context.",
    );
    expect(html).toContain("Start room context");
    expect(html).toContain("disabled");
    expect(html).toContain("does not turn on the microphone");
    expect(html).toContain("Listening remains a separate control");
  });

  it("shows the bounded expiry and destructive withdrawal while consent is active", () => {
    const html = render({
      ambientConsent: {
        active: true,
        expiresAtUnixMs: FIXTURE_NOW_UNIX_MS + 3_600_000,
      },
    });

    expect(html).toContain(
      `Consented room context is active until clock:${FIXTURE_NOW_UNIX_MS + 3_600_000}.`,
    );
    expect(html).toContain("Stop and discard other-person context");
    expect(html).toContain("Start local listening");
    expect(html).toContain("microphone remains off");
    expect(html).not.toContain("Everyone else present has agreed");
  });

  it("shows active local observation without claiming every sentence is addressed", () => {
    const html = render({
      ambientConsent: {
        active: true,
        expiresAtUnixMs: FIXTURE_NOW_UNIX_MS + 3_600_000,
      },
      ambientListening: {
        phase: "listening",
        expiresAtUnixMs: FIXTURE_NOW_UNIX_MS + 3_600_000,
        error: null,
      },
    });

    expect(html).toContain("Stop local listening");
    expect(html).toContain("Silence remains the default");
    expect(html).toContain("until you address E.E.V.E.");
  });

  it("fails closed when the desktop runtime is unavailable", () => {
    const html = render({
      ambientConsentAvailable: false,
      ambientConsent: null,
    });

    expect(html).toContain("desktop runtime is unavailable");
    expect(html).not.toContain("Start room context");
  });

  it("renders the scheduler's schedules, jobs and notifications from the runtime summary", () => {
    const html = render();

    expect(html).toContain("Fixture schedule: nightly sweep");
    expect(html).toContain("Fixture schedule: weekly digest");
    expect(html).toContain("fixture.sweep");
    expect(html).toContain("Job Failed");
    expect(html).toContain("unacknowledged");
    // Failed jobs carry the fault ink.
    expect(html).toContain("controls-row is-fault");
    expect(html).toContain("fixture_tool_failed");
    // Timestamps go through the HUD clock, never raw toISOString.
    expect(html).toContain(`clock:${FIXTURE_NOW_UNIX_MS + 300_000}`);
    expect(html).not.toContain(".000Z");
  });

  it("tells the truth when the runtime has not reported", () => {
    const html = render({ snapshot: null });

    expect(html).toContain("The runtime hasn’t reported yet.");
    expect(html).toContain("waiting on you: unreported");
  });

  it("counts registered tools from the snapshot", () => {
    const html = render();
    expect(html).toContain("3 tools registered");
  });

  it("includes local business login enrollment with a non-overridable spend wall", () => {
    const html = render();
    expect(html).toContain("Business Login");
    expect(html).toContain("Store in Keychain");
    expect(html).toContain("disabled and cannot be approved");
  });

  it("renders immediate hard controls without claiming emergency transport", () => {
    const html = render();
    expect(html).toContain("Pause all work");
    expect(html).toContain("Stop computer control");
    expect(html).toContain("Emergency shutdown");
    expect(html).toContain("update Core immediately");
  });

  it("speaks of agents, never the retired word", () => {
    const surfaces = [
      render(),
      render({ nightActive: true, nightVoiceMuted: true }),
      render({ snapshot: null }),
    ];
    for (const html of surfaces) {
      expect(html.toLowerCase()).not.toContain("deput");
    }
    expect(surfaces[0]).toContain("agent");
  });

  it("carries its own way out", () => {
    const html = render();
    expect(html).toContain("[ &gt; exit ]");
    expect(html).toContain('aria-label="Controls"');
  });
});
