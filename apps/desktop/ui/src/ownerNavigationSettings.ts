import type {
  BriefingDisplayMode,
  OwnerNavigationSettings,
} from "./types";

export const DEFAULT_OWNER_NAVIGATION_SETTINGS: OwnerNavigationSettings = {
  show_supporting_apps_automatically: true,
  ask_before_opening_apps: false,
  briefing_display_mode: "guided",
};

const BRIEFING_DISPLAY_MODES = new Set<BriefingDisplayMode>([
  "voice_only",
  "guided",
  "workspace",
]);

export function normalizeOwnerNavigationSettings(
  settings: OwnerNavigationSettings | undefined,
): OwnerNavigationSettings {
  if (!settings) return { ...DEFAULT_OWNER_NAVIGATION_SETTINGS };
  return {
    show_supporting_apps_automatically:
      settings.show_supporting_apps_automatically !== false,
    ask_before_opening_apps: settings.ask_before_opening_apps === true,
    briefing_display_mode: BRIEFING_DISPLAY_MODES.has(settings.briefing_display_mode)
      ? settings.briefing_display_mode
      : DEFAULT_OWNER_NAVIGATION_SETTINGS.briefing_display_mode,
  };
}

export function changeOwnerNavigationSettings(
  current: OwnerNavigationSettings,
  patch: Partial<OwnerNavigationSettings>,
): OwnerNavigationSettings {
  return normalizeOwnerNavigationSettings({ ...current, ...patch });
}

export function shouldAutomaticallyOpenSupportingView(
  settings: OwnerNavigationSettings,
): boolean {
  return (
    settings.show_supporting_apps_automatically &&
    settings.briefing_display_mode !== "voice_only"
  );
}

export function shouldRequestAutomaticSupportingView(
  settings: OwnerNavigationSettings,
  state: {
    presentationPaused: boolean;
    settingsSaveInFlight: boolean;
    alreadyOpened: boolean;
  },
): boolean {
  return (
    !state.presentationPaused &&
    !state.settingsSaveInFlight &&
    !state.alreadyOpened &&
    shouldAutomaticallyOpenSupportingView(settings)
  );
}

export function shouldFailClosedAfterSettingsUpdateFailure(
  settings: OwnerNavigationSettings,
): boolean {
  return (
    !settings.show_supporting_apps_automatically ||
    settings.ask_before_opening_apps ||
    settings.briefing_display_mode === "voice_only"
  );
}
