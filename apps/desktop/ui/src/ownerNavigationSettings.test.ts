import { describe, expect, it } from "vitest";
import {
  changeOwnerNavigationSettings,
  normalizeOwnerNavigationSettings,
  shouldAutomaticallyOpenSupportingView,
  shouldFailClosedAfterSettingsUpdateFailure,
  shouldRequestAutomaticSupportingView,
} from "./ownerNavigationSettings";

describe("owner navigation settings", () => {
  it("defaults briefing presentation to guided mode", () => {
    expect(normalizeOwnerNavigationSettings(undefined)).toEqual({
      show_supporting_apps_automatically: true,
      ask_before_opening_apps: false,
      briefing_display_mode: "guided",
    });
  });

  it("can disable automatic supporting apps without changing the other defaults", () => {
    const changed = changeOwnerNavigationSettings(
      normalizeOwnerNavigationSettings(undefined),
      { show_supporting_apps_automatically: false },
    );

    expect(changed.show_supporting_apps_automatically).toBe(false);
    expect(changed.ask_before_opening_apps).toBe(false);
    expect(changed.briefing_display_mode).toBe("guided");
  });

  it("switches between every briefing display mode", () => {
    const guided = normalizeOwnerNavigationSettings(undefined);
    const voiceOnly = changeOwnerNavigationSettings(guided, {
      briefing_display_mode: "voice_only",
    });
    const workspace = changeOwnerNavigationSettings(voiceOnly, {
      briefing_display_mode: "workspace",
    });

    expect(voiceOnly.briefing_display_mode).toBe("voice_only");
    expect(workspace.briefing_display_mode).toBe("workspace");
  });

  it("requests supporting evidence automatically while leaving approval enforcement to runtime", () => {
    const guided = normalizeOwnerNavigationSettings(undefined);

    expect(shouldAutomaticallyOpenSupportingView(guided)).toBe(true);
    expect(shouldAutomaticallyOpenSupportingView({
      ...guided,
      show_supporting_apps_automatically: false,
    })).toBe(false);
    expect(shouldAutomaticallyOpenSupportingView({
      ...guided,
      ask_before_opening_apps: true,
    })).toBe(true);
    expect(shouldAutomaticallyOpenSupportingView({
      ...guided,
      briefing_display_mode: "voice_only",
    })).toBe(false);
    expect(shouldAutomaticallyOpenSupportingView({
      ...guided,
      briefing_display_mode: "workspace",
    })).toBe(true);
  });

  it("suspends automatic evidence requests while visuals or settings are paused", () => {
    const guided = normalizeOwnerNavigationSettings(undefined);
    const ready = {
      presentationPaused: false,
      settingsSaveInFlight: false,
      alreadyOpened: false,
    };

    expect(shouldRequestAutomaticSupportingView(guided, ready)).toBe(true);
    expect(shouldRequestAutomaticSupportingView(guided, {
      ...ready,
      presentationPaused: true,
    })).toBe(false);
    expect(shouldRequestAutomaticSupportingView(guided, {
      ...ready,
      settingsSaveInFlight: true,
    })).toBe(false);
    expect(shouldRequestAutomaticSupportingView(guided, {
      ...ready,
      alreadyOpened: true,
    })).toBe(false);
  });

  it("keeps a failed restrictive owner change fail-closed", () => {
    const guided = normalizeOwnerNavigationSettings(undefined);

    expect(shouldFailClosedAfterSettingsUpdateFailure(guided)).toBe(false);
    expect(shouldFailClosedAfterSettingsUpdateFailure({
      ...guided,
      show_supporting_apps_automatically: false,
    })).toBe(true);
    expect(shouldFailClosedAfterSettingsUpdateFailure({
      ...guided,
      ask_before_opening_apps: true,
    })).toBe(true);
    expect(shouldFailClosedAfterSettingsUpdateFailure({
      ...guided,
      briefing_display_mode: "voice_only",
    })).toBe(true);
  });
});
