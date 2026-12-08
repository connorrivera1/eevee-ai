import { FormEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { HandTracker as HandTrackerType, TrackerStatus } from "./handTracker";
import { AnalyticsSection } from "./AnalyticsSection";
import { AgentExecutionSection } from "./AgentExecutionSection";
import { GoalExecutionSection } from "./GoalExecutionSection";
import { MemorySection } from "./MemorySection";
import { RecommendationSection } from "./RecommendationSection";
import { SchedulingSection } from "./SchedulingSection";
import { SystemStatusSection } from "./SystemStatusSection";
import { EmergencyFallbackSection } from "./EmergencyFallbackSection";
import { ToolActivitySection } from "./ToolActivitySection";
import { TrailSection } from "./TrailSection";
import { useOwnerTrail } from "./useOwnerTrail";
import {
  approvalAuthorizationLabel,
  goalAttentionCount,
} from "./goalExecutionModel";
import {
  changeOwnerNavigationSettings,
  normalizeOwnerNavigationSettings,
  shouldFailClosedAfterSettingsUpdateFailure,
  shouldRequestAutomaticSupportingView,
} from "./ownerNavigationSettings";
import { isRecommendationRefreshRevisionConflict } from "./recommendationModel";
import { isVerbatim, patchLines } from "./approvalDetail";
import { DEFAULT_OWNER_MEMORY_SETTINGS } from "./memoryModel";
import { EMPTY_ANALYTICS_SUMMARY } from "./analyticsModel";
import {
  createCortexScene,
  type CortexSceneApi,
} from "./cortexScene";
import { sampleCortexRegions } from "./cortexModel";
import { CortexHud } from "./CortexHud";
import AwayBrief from "./AwayBrief";
import JarvisHud from "./JarvisHud";
import MapScene from "./MapScene";
import MusicPanel from "./MusicPanel";
import CameraSurface, { type CameraMode } from "./CameraSurface";
import { openArticle } from "./openArticle";
import {
  DESK_CAMERA_TIMING,
  deskCameraFeedIsVisible,
  deskCameraOrbPhase,
  deskCameraPhaseOwnsNavigation,
  type DeskCameraPhase,
} from "./deskCameraChoreography";
import {
  NEWS_HUD_MOTION,
  surfaceEnteringRetentionMs,
} from "./reelMotionContract";
import ChatSurface from "./ChatSurface";
import TodaySurface from "./TodaySurface";
import CalendarSurface from "./CalendarSurface";
import OpsSurface from "./OpsSurface";
import MemoryRoomSurface from "./MemoryRoomSurface";
import ControlsSurface, { type SafetyControlSnapshot } from "./ControlsSurface";
import { ArchitectureSurface } from "./surfaces/architecture/ArchitectureSurface";
import WorkspaceSurfaces, {
  type WorkspaceKind,
} from "./surfaces/workspaces/WorkspaceSurfaces";
import {
  architectureGraphFromCore,
  type CoreArchitectureGraph,
  EEVEE_ARCHITECTURE_ALTERNATIVES,
  EEVEE_ARCHITECTURE_GRAPH,
  type ArchitectureGraphView,
} from "./surfaces/architecture/architectureModel";
import {
  beginAmbientConsent,
  readAmbientConsent,
  withdrawAmbientConsent,
  type AmbientConsentStatus,
} from "./ambientConsent";
import {
  AmbientListeningController,
  type AmbientListeningSnapshot,
} from "./ambientListening";
import { type TodayPlanView } from "./todayModel";
import {
  nextUp,
  startsInLabel,
  type CalendarAgendaView,
} from "./calendarSurfaceModel";
import { prewarmMapSurface } from "./mapWarmup";
import type { MapPin } from "./mapSceneModel";
import { nightSummaryBrief, nightSummarySegments } from "./nightBrief";
import {
  usePresentationRequests,
  type PresentationWorkspace,
} from "./usePresentationRequests";
import { useMapScene } from "./useMapScene";
import {
  PLACES_SURFACE_EVENT,
  parsePlacesSurface,
  pinsFromPlaces,
} from "./placesSurface";
import ReelWidgetLayer from "./ReelWidgetLayer";
import HudWidgetLayer from "./HudWidgetLayer";
import {
  closeWidget,
  closeWidgetsOfKind,
  interleaveByKind,
  openWidgets,
  quietSafeWidgets,
  withOrigins,
  type HudWidget,
} from "./hudWidgets";
import { projectOnMap } from "./mapProjection";
import {
  isConfidentMatch,
  locationCandidates,
  mostProminentPlace,
  zoomForPlace,
} from "./storyLocation";
import {
  type CoverageRequest,
  isStopListeningIntent,
} from "./coverageRequest";
import {
  arrivalRemarkPrompt,
  describePlace,
  storyFlightTarget,
  type MapArrival,
} from "./mapSceneModel";
import {
  describeNewsScope,
  liveChannelForScope,
  NEWS_SECTIONS,
  parseNewsScope,
  placeIsInScope,
  type NewsScope,
} from "./newsScope";
import { ComposedSurfaceView } from "./ComposedSurfaceView";
import { parseComposedSurface, type ComposedSurface } from "./composedSurface";
import RadialMenu from "./RadialMenu";
import BootSplash from "./BootSplash";
import { buildRadialMenu } from "./radialMenuModel";
import { buildAwayBrief } from "./awayBriefModel";
import CrewSection from "./CrewSection";
import {
  summarizeCrew,
  type CrewJob,
  type CrewRoster,
} from "./crewModel";
import {
  authorizeMiniWidgetDemand,
  buildDock,
  claimMiniWidgetCommit,
  consumeMiniWidgetDemand,
  createMiniWidgetDemandGate,
  createMiniWidgetPreviewToken,
  dockSurfaceFor,
  invalidateMiniWidgetWall,
  miniWidgetCommitIsCurrent,
  retargetMiniWidgetCommit,
  requestedMiniWidgetKinds,
  revokeMiniWidgetDemand,
  stepDock,
  type DockItemId,
  type MiniWidgetCommitToken,
  type MiniWidgetDemandGate,
} from "./hudDockModel";
import HudDock from "./HudDock";
import SentinelFace from "./SentinelFace";
import EeveeRing from "./EeveeRing";
import {
  buildNewsNarrationSegments,
  type RundownReply,
  buildTopStories,
  breakingNewsLine,
  buildRundownPrompt,
  detectBreakingNews,
  relatedArticles,
  parseRundownReply,
  topStoriesFromItems,
  type BreakingNews,
  type TopStoryView,
  formatHudClock,
} from "./jarvisHudModel";
import { resolvePresence } from "./presenceModel";
import {
  isNightWatch,
  nightWatch,
  pruneNightLog,
  quietHoursGate,
  quietPeriodStart,
  recordDeferred,
  type DeferredNightItem,
  type NightLog,
} from "./quietHours";
import { useAmbientHud } from "./useAmbientHud";
import type {
  AmbientNewsItem,
  ChannelStream,
  GeocodeResponse,
  GeocodedPlace,
  StoryVideo,
  StoryVideoHealth,
} from "./ambientHud";
import { STORY_VIDEO_HEALTH_COMMAND } from "./ambientHud";
import {
  buildRouteMapPresentationPlan,
} from "./presentation/routeMapPresentation";
import {
  buildSchedulePresentationPlan,
} from "./presentation/schedulePresentation";
import type { CortexRegionSample } from "./cortexRegions";
import { SpatialBriefingStage } from "./presentation/SpatialBriefingStage";
import {
  buildProjectStatusPresentationPlan,
  parseProjectHealthResourceRevealReceipt,
  type ProjectHealthResourceRevealReceipt,
} from "./presentation/presentationPlanner";
import type {
  PresentationPlan,
  SupportingViewRequest,
} from "./presentation/presentationTypes";
import type {
  BriefingDisplayMode,
  MissionControlSnapshot,
  EeveeVisualState,
  OwnerNavigationSettings,
} from "./types";
import type { SchedulingView } from "./schedulingModel";
import { runtimeSurfaceReading, useEeveeRuntime } from "./useEeveeRuntime";
import { EEVEE_VISUAL_STATES, STATE_ACCENTS, STATE_COPY, STATE_DESCRIPTIONS } from "./stateVisuals";

type CameraState = "off" | "starting" | "on" | "error";

/**
 * Which surface a rundown plays on.
 *
 * "map" is the default and the owner's ask: a briefing opens the globe, flies
 * to where the story happened and hangs the coverage around it. "media" is
 * the full-screen broadcast wall, which he now reaches only by asking for it.
 */
type BriefingSurface = "map" | "media";

/** Every ambient surface the shell can hold. */
type AmbientView =
  | "sentinel"
  | "hub"
  | "today"
  | "calendar"
  | "chat"
  | "news"
  | "cortex"
  | "crew"
  | "map"
  | "camera"
  | "ops"
  | "memory"
  | "architecture"
  | "workspaces"
  | "settings"
  | "composed"
  | "audio";

/**
 * The two choreographies a move between surfaces can play (owner direction,
 * 2026-08-03). They mean different things, which is the whole reason there
 * are two of them:
 *
 * - **dolly** — the camera travelling. Waking and going back to rest: the
 *   face you are leaving comes past you and the one you are arriving at
 *   rises out of depth.
 * - **assembly** — the cockpit building itself. Raising a data surface:
 *   rules sweep out from the centre, frames snap to their corners, and the
 *   readouts arrive in sequence.
 */
type TransitKind = "dolly" | "assembly";

/** The surfaces that are instruments rather than faces. */
const DATA_SURFACES: ReadonlySet<AmbientView> = new Set<AmbientView>([
  "chat",
  "news",
  "cortex",
  "crew",
  "map",
  // The day surfaces and the control rooms are instruments too: readouts of
  // the plan, the calendar, the dispatched work, her memory, and the switches.
  "today",
  "calendar",
  "ops",
  "memory",
  "architecture",
  "workspaces",
  "settings",
  // A view she composed is instrumentation like the rest of these: it should
  // assemble itself into place rather than being travelled to, which is the
  // move reserved for changing where he is rather than what he is looking at.
  "composed",
]);

function transitFor(from: AmbientView, to: AmbientView): TransitKind {
  // The sleep face is only ever entered or left by travelling, in either
  // direction — that move is about distance, never about instrumentation.
  if (from === "sentinel" || to === "sentinel") return "dolly";
  if (from === "camera" || to === "camera") return "dolly";
  return DATA_SURFACES.has(to) || DATA_SURFACES.has(from)
    ? "assembly"
    : "dolly";
}

function compactStatus(value: string | undefined, fallback: string) {
  return String(value || fallback).replaceAll("_", " ").toUpperCase();
}

const DIALOG_FOCUSABLE =
  "button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], [tabindex]:not([tabindex='-1'])";

// ---------------------------------------------------------------------------
// The night's record, on disk
// ---------------------------------------------------------------------------
//
// `quietHoursGate.log` is module state, and the app restarts overnight for
// entirely ordinary reasons — a crash, a macOS update, a 3am reboot. Each one
// takes the whole night with it, and the morning after says "nothing overnight"
// about a night that had plenty in it, with nothing on screen to tell the two
// apart. So every deferral is written through to `eevee_db::night_log` as it
// happens, and the log is read back when the app starts.
//
// All of it is best-effort by construction: this is a copy of something the UI
// already holds, and the summary he can still hear is worth more than the copy
// he cannot, so nothing here rejects, blocks speech, or raises an error surface.
// What it does refuse to do is pretend. A night that could not be read back
// says so in the brief, because a confident short summary is the one outcome
// this layer exists to prevent.

/**
 * An id the durable log will accept, from text that was never meant to be one.
 *
 * The headline is the identity — one story owes one line however many times the
 * fifteen-second poll re-delivers it — but `night_log` refuses ids containing
 * whitespace and refuses to truncate long ones, on the grounds that a truncated
 * id silently merges two distinct items into one. So the text is slugged to
 * stay readable in a log line and carries a hash of the whole of it, which is
 * the part that actually keeps two stories apart.
 */
function deferredItemId(prefix: string, key: string): string {
  // FNV-1a, not for security: only so two headlines sharing their first eighty
  // characters cannot become one item.
  let hash = 0x811c9dc5;
  for (let index = 0; index < key.length; index += 1) {
    hash ^= key.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  const slug = key
    .toLowerCase()
    .replace(/[^a-z0-9]+/gu, "-")
    .replace(/^-+|-+$/gu, "")
    .slice(0, 80);
  return `${prefix}:${slug}-${hash.toString(16).padStart(8, "0")}`;
}

/**
 * The line Eevee says when her own record of the night is not trustworthy.
 *
 * Filed as an ordinary deferred item rather than special-cased into the summary,
 * because that is what it is: something happened overnight that he would want
 * to know. It also means an otherwise-empty night is no longer empty, so the
 * gate reports *less confidently* instead of reporting nothing — "Nothing
 * overnight" is precisely the sentence a lost log must never produce. Keyed by
 * period, so repeated failures say it once.
 */
function nightLogGapItem(periodStartUnixMs: number, nowMs: number): DeferredNightItem {
  return {
    id: `night-log-unavailable:${periodStartUnixMs}`,
    at_unix_ms: nowMs,
    text: "Eevee could not read her own record of the night, so this may not be all of it.",
    source: "Eevee runtime",
    trust: "runtime_observed",
    disposition: "informational",
  };
}

/**
 * Write one withheld item through to the durable log.
 *
 * Never awaited: the gate's copy is already correct by the time this runs, and
 * making the surface the owner is looking at wait on sqlite would trade the
 * thing that matters for the backup of it.
 */
function persistDeferredNightItem(now: Date, item: DeferredNightItem): void {
  const bridge = window.__TAURI__;
  if (!bridge) return;
  const periodStartUnixMs = quietPeriodStart(now);
  // Tauri camel-cases top-level command arguments; the nested item is the wire
  // contract with `DeferredNightItemInput`, which declines unknown fields, so
  // its own keys stay exactly as `DeferredNightItem` declares them.
  void bridge.core
    .invoke("record_deferred_night_item", { periodStartUnixMs, item })
    .catch(() => {
      // A rejected item is a gap that only the next start would meet, and it
      // would meet it as a shorter night rather than as a fault. Retrying the
      // same payload would fail the same way, so record the fact instead: the
      // marker is small and always valid, so if the store can take anything it
      // takes this, and the morning after a restart is honest about the hole.
      void bridge.core
        .invoke("record_deferred_night_item", {
          periodStartUnixMs,
          item: nightLogGapItem(periodStartUnixMs, now.getTime()),
        })
        .catch(() => undefined);
    });
}

/**
 * Recover a night this process did not live through.
 *
 * Merges rather than replaces: anything already deferred in this session is
 * every bit as owed as what is on disk, and the gate dedupes by id, so reading
 * a log twice costs nothing. `dropped` carries across as a floor, so a night
 * that overflowed before the restart still says it overflowed.
 */
async function hydrateNightLog(periodStartUnixMs: number): Promise<void> {
  const bridge = window.__TAURI__;
  if (!bridge) return;
  try {
    const stored = await bridge.core.invoke<NightLog>("load_deferred_night_log", {
      periodStartUnixMs,
    });
    const live = pruneNightLog(quietHoursGate.log, periodStartUnixMs);
    // Disk first: every stored item predates anything this session deferred.
    let merged: NightLog = {
      period_start_unix_ms: periodStartUnixMs,
      items: [...stored.items],
      dropped: stored.dropped,
    };
    for (const item of live.items) merged = recordDeferred(merged, item);
    quietHoursGate.log = {
      ...merged,
      dropped: Math.max(merged.dropped, live.dropped),
    };
  } catch {
    // Anchored to the period that was read rather than to `now`: the two agree
    // except across a midnight this promise may have straddled, where `now`
    // would file the marker under the wrong night.
    quietHoursGate.defer(
      new Date(periodStartUnixMs),
      nightLogGapItem(periodStartUnixMs, Date.now()),
    );
  }
}

/**
 * Forget a night, and only once he has actually heard it.
 *
 * A failed clear leaves the items on disk, so a restart later the same day can
 * narrate a summary he already had. That is the right way round: hearing it
 * twice is a nuisance, losing it is the failure.
 */
function clearNightLogStore(periodStartUnixMs: number): void {
  void window.__TAURI__?.core
    .invoke("clear_deferred_night_log", { periodStartUnixMs })
    .catch(() => undefined);
}

const MAX_STARTUP_RECOMMENDATION_REFRESH_REVISIONS = 3;
/**
 * How long a resolved story clip URL may be reused. Comfortably inside the
 * ~6h signature the upstream host stamps on it, so a cached URL is never
 * handed to the player after it has gone dead. See `lookupStoryClip`.
 */
const STORY_CLIP_TTL_MS = 25 * 60 * 1000;
const EMPTY_SCHEDULING_VIEW: SchedulingView = {
  supervisor: {
    status: "starting",
    degraded: false,
    last_tick_at_unix_ms: null,
    next_wake_at_unix_ms: null,
    enabled_schedules: 0,
    queued_jobs: 0,
    awaiting_approval_jobs: 0,
    blocked_jobs: 0,
  },
  schedules: [],
  jobs: [],
  notifications: [],
};

export default function App() {
  // Read from the append-only logs rather than the runtime snapshot, so the
  // trail can contradict the running process. See `useOwnerTrail`.
  const ownerTrail = useOwnerTrail();
  const sceneRoot = useRef<HTMLDivElement>(null);
  const commandInput = useRef<HTMLInputElement>(null);
  const intelButton = useRef<HTMLButtonElement>(null);
  const apiKeyInput = useRef<HTMLInputElement>(null);
  const apiKeyReturnFocus = useRef<HTMLElement | null>(null);
  const approvalPanel = useRef<HTMLElement>(null);
  const approvalDenyButton = useRef<HTMLButtonElement>(null);
  const commandSubmissionSequence = useRef(0);
  const briefingRequestSequence = useRef(0);
  const openedSupportingViews = useRef(new Set<string>());
  const briefingPresentationPaused = useRef(false);
  const briefingNarrationStopped = useRef(true);
  const briefingAudioActive = useRef(false);
  const briefingExitTimer = useRef<number | undefined>(undefined);
  const ownerSettingsSaveInFlight = useRef(false);
  const recommendationRefreshInFlight = useRef(false);
  const recommendationRefreshSucceeded = useRef(false);
  const recommendationRefreshAttemptedRevisions = useRef(new Set<number>());
  const latestSnapshotRevision = useRef<number | undefined>(undefined);
  const ownerSettingsFailClosed = useRef(false);
  const ownerSettingsRef = useRef<OwnerNavigationSettings>({
    show_supporting_apps_automatically: true,
    ask_before_opening_apps: false,
    briefing_display_mode: "guided",
  });
  const video = useRef<HTMLVideoElement>(null);
  const handOverlay = useRef<HTMLCanvasElement>(null);
  const scene = useRef<CortexSceneApi | null>(null);
  const tracker = useRef<HandTrackerType | null>(null);
  const cameraStream = useRef<MediaStream | null>(null);
  const cameraRequestSequence = useRef(0);
  const cameraPhaseTimers = useRef(new Set<{
    id: number;
    resolve: (current: boolean) => void;
  }>());
  const deskCameraPhaseRef = useRef<DeskCameraPhase>("idle");
  const deskCameraExitDestination = useRef<AmbientView>("hub");
  const deskCameraNavigationRef = useRef<(next: AmbientView) => boolean>(
    () => false,
  );
  /** Voice amplitude is read when readings refresh, never on every audio frame. */
  const audioLevelRef = useRef(0);
  const ambientListeningControllerRef = useRef<AmbientListeningController | null>(null);
  /** One slow interface clock: live region readings and surfacing both use it. */
  const [hudClockMs, setHudClockMs] = useState(() => Date.now());
  const [previewSnapshot, setPreviewSnapshot] =
    useState<MissionControlSnapshot | null>(null);
  const [camera, setCamera] = useState<CameraState>("off");
  const [cameraMode, setCameraMode] = useState<CameraMode>("desk");
  /**
   * The mode, readable from an effect that must not re-run when it changes.
   *
   * The view-departure effect below is keyed on `ambientView` on purpose —
   * adding `cameraMode` to its deps would make a mode change itself look like
   * leaving the view. It needs to READ the mode without DEPENDING on it.
   */
  const cameraModeRef = useRef<CameraMode>("desk");
  cameraModeRef.current = cameraMode;
  /** Gesture tracking was started as an input over the current view, not as a view. */
  const [gestureOverlay, setGestureOverlay] = useState(false);
  const [deskCameraPhase, setDeskCameraPhaseState] =
    useState<DeskCameraPhase>("idle");
  const [, setTrackerStatus] = useState<TrackerStatus>({ hands: 0, mode: "idle" });
  const [cameraError, setCameraError] = useState<string | null>(null);
  const [command, setCommand] = useState("");
  const [debugOverlay, setDebugOverlay] = useState(false);
  /*
   * The hub's four corner instrument plates.
   *
   * Off by default (owner, 2026-08-04: "those visuals in the corner only show
   * up when I want it to"). The resting hub is the orb on black; `c` calls
   * the readouts up and puts them away again. Deliberately not persisted —
   * "when I want it" is per-sitting, and a hub that remembered a panel he
   * raised days ago is a hub that decided for him.
   */
  const [hubInstruments, setHubInstruments] = useState(false);
  const [intelOpen, setIntelOpen] = useState(false);
  const [apiKeySetupOpen, setApiKeySetupOpen] = useState(false);
  const [apiKey, setApiKey] = useState("");
  const [apiKeyStatus, setApiKeyStatus] = useState<"checking" | "ready" | "missing" | "saving" | "error">("checking");
  const [ownerSettingsSaving, setOwnerSettingsSaving] = useState(false);
  const [ownerSettingsError, setOwnerSettingsError] = useState<string>();
  const [recommendationRefreshRetry, setRecommendationRefreshRetry] =
    useState(0);
  const [briefingPlan, setBriefingPlan] = useState<PresentationPlan | null>(null);
  const [briefingSceneId, setBriefingSceneId] = useState<string>();
  const [briefingCaption, setBriefingCaption] = useState("");
  const [briefingInterrupted, setBriefingInterrupted] = useState(false);
  const [briefingCompleted, setBriefingCompleted] = useState(false);
  const [briefingPaused, setBriefingPaused] = useState(false);
  const [briefingLoading, setBriefingLoading] = useState(false);
  const [briefingError, setBriefingError] = useState<string>();
  const [briefingCoreState, setBriefingCoreState] =
    useState<EeveeVisualState | null>(null);
  const [supportingViewReceipt, setSupportingViewReceipt] =
    useState<ProjectHealthResourceRevealReceipt | null>(null);
  /**
   * View ladder (owner-directed, HUD-STATE.md H-D5 superseding note):
   * "sentinel" is ONLY a sleep screen; waking (voice or click) goes straight
   * to "hub", the main control surface, which stays until Escape; the news
   * HUD appears only when asked; `H` swaps to the cortex for the session.
   * Deliberately not persisted — persistence would mean extending
   * runtime-owned OwnerNavigationSettings.
   */
  const [ambientView, setAmbientView] = useState<AmbientView>("hub");
  const [safetyControls, setSafetyControls] =
    useState<SafetyControlSnapshot | null>(null);
  /**
   * The same value, readable from callbacks that must not close over a stale
   * render. Seeded from the same literal and re-synced in the render body
   * below, so it is never behind the state it mirrors — including on the
   * very first move, which is the wake, and the one whose choreography it
   * would be most obvious to get wrong.
   */
  const ambientViewRef = useRef<AmbientView>("sentinel");
  // Globe → spin → street level, with nearby venues.
  const {
    status: mapStatus,
    place: mapPlace,
    pois: mapPois,
    goTo: mapGoTo,
    flyTo: mapFlyTo,
    aim: warmRegionTiles,
    clear: mapClear,
  } = useMapScene();
  /**
   * Venues from the most recent places lookup, as pins.
   *
   * Separate from `mapPois`, which is ambient furniture around a destination.
   * These are the answer to a question he asked, they carry hours and ratings,
   * and they take the camera.
   */
  const [venuePins, setVenuePins] = useState<MapPin[]>([]);
  /** Set while a view entrance animation should play. */
  const [viewEntering, setViewEntering] = useState(false);
  /** The view currently animating out, kept mounted for its exit. */
  const [leavingView, setLeavingView] =
    useState<"sentinel" | "hub" | "news" | null>(null);
  /**
   * Which choreography the move in flight is playing, published to the shell
   * as `data-transit` so every surface's own CSS can key off the SAME move
   * rather than each guessing from its enter/leave flag.
   */
  const [transit, setTransit] = useState<TransitKind | null>(null);
  const leavingTimer = useRef<number | undefined>(undefined);
  const enteringTimer = useRef<number | undefined>(undefined);
  const transitTimer = useRef<number | undefined>(undefined);

  /**
   * Moves between the ambient surfaces as one continuous gesture: the view
   * being left stays mounted long enough to fall back while the arriving one
   * grows out of it, so no swap reads as a hard cut.
   *
   * The move is not the same everywhere (owner direction, 2026-08-03 —
   * "both, per surface"). Waking and going back to rest are a depth dolly,
   * because that is the camera travelling. Raising a data surface is the
   * cockpit assembling itself. `transitFor` owns which is which, and the
   * timings below follow from it: the dolly is deliberately the slower of
   * the two, because it is the only move that is about distance.
   */
  const crossfadeTo = useCallback(
    (next: AmbientView) => {
      if (next !== "camera" && deskCameraNavigationRef.current(next)) return;
      // Classified from the ref rather than from inside the updater: the
      // updater's assignment is invisible to the checker, and the ref is the
      // same value the updater is about to be handed.
      const kind = transitFor(ambientViewRef.current, next);
      setAmbientView((current) => {
        if (current === next) return current;
        if (current === "sentinel" || current === "hub" || current === "news") {
          setLeavingView(current);
          if (leavingTimer.current !== undefined) {
            window.clearTimeout(leavingTimer.current);
          }
          leavingTimer.current = window.setTimeout(
            () => setLeavingView(null),
            kind === "dolly" ? 700 : 440,
          );
        }
        return next;
      });
      setTransit(kind);
      setViewEntering(true);
      if (enteringTimer.current !== undefined) {
        window.clearTimeout(enteringTimer.current);
      }
      enteringTimer.current = window.setTimeout(
        () => setViewEntering(false),
        surfaceEnteringRetentionMs(kind, next),
      );
      if (transitTimer.current !== undefined) {
        window.clearTimeout(transitTimer.current);
      }
      transitTimer.current = window.setTimeout(
        () => setTransit(null),
        kind === "dolly" ? 1150 : NEWS_HUD_MOTION.assemblyTransitMs,
      );
    },
    [],
  );

  const settleSurfaceTransit = useCallback(() => {
    if (leavingTimer.current !== undefined) {
      window.clearTimeout(leavingTimer.current);
      leavingTimer.current = undefined;
    }
    if (enteringTimer.current !== undefined) {
      window.clearTimeout(enteringTimer.current);
      enteringTimer.current = undefined;
    }
    if (transitTimer.current !== undefined) {
      window.clearTimeout(transitTimer.current);
      transitTimer.current = undefined;
    }
    setLeavingView(null);
    setViewEntering(false);
    setTransit(null);
  }, []);

  useEffect(
    () => () => {
      if (leavingTimer.current !== undefined) {
        window.clearTimeout(leavingTimer.current);
      }
      if (enteringTimer.current !== undefined) {
        window.clearTimeout(enteringTimer.current);
      }
      if (transitTimer.current !== undefined) {
        window.clearTimeout(transitTimer.current);
      }
    },
    [],
  );
  /** A live channel stream the owner asked for, once resolved. */
  const [channelStream, setChannelStream] = useState<ChannelStream | null>(null);
  /** The channel name while its stream is being resolved. */
  const [channelPending, setChannelPending] = useState<string | null>(null);
  /** The dial, opened over any surface. */
  const [dialOpen, setDialOpen] = useState(false);
  /** Whether he has opened "While you were away" from the dock. */
  const [awayBriefOpen, setAwayBriefOpen] = useState(false);
  /** The two compact panels measured from DXqzCjUiA-B. */
  const [chatWidgetOpen, setChatWidgetOpen] = useState(false);
  const [musicWidgetOpen, setMusicWidgetOpen] = useState(false);
  /** One-shot proof that a mini-widget request belongs to a fresh owner turn. */
  const miniWidgetDemand = useRef<MiniWidgetDemandGate>(
    createMiniWidgetDemandGate(),
  );
  /** Every deputy the runtime has a record of. See `crew_roster`. */
  const [crewJobs, setCrewJobs] = useState<CrewJob[]>([]);
  /**
   * Today's plan, parsed from the vault by the runtime. `null` is the honest
   * pre-draft state, not a loading spinner: the Today surface says so.
   */
  const [todayPlan, setTodayPlan] = useState<TodayPlanView | null>(null);
  /** His agenda, read-through from EventKit. `null` until the first fetch. */
  const [calendarAgenda, setCalendarAgenda] =
    useState<CalendarAgendaView | null>(null);
  /** Dock navigation, assigned once the dock is derived below. */
  const dockNavRef = useRef<(delta: number) => void>(() => undefined);
  /**
   * Raise a wall of coverage about a subject EEVEE chose to show.
   *
   * Assigned below, once `showCoverageFor` exists. A ref rather than a direct
   * call because the presentation bridge is memoised on first render and this
   * lives four hundred lines further down; the same reason `dockNavRef` above
   * is a ref.
   *
   * Before this, the coverage wall could only be opened by the owner's own
   * words matching `isCoverageRequest` — and a matched sentence never reaches
   * the conversational model at all. So Eevee had a wall of maps, clips and
   * articles she could not raise and did not know about. This is the handle.
   */
  const coverageRef = useRef<
    (
      subject: string,
      angle: string | null,
      token: MiniWidgetCommitToken,
    ) => Promise<boolean>
  >(() => Promise.resolve(false));
  /** The view she most recently composed, while it is on screen. */
  const [composedSurface, setComposedSurface] = useState<ComposedSurface | null>(null);
  const [architectureGraph, setArchitectureGraph] =
    useState<ArchitectureGraphView>(EEVEE_ARCHITECTURE_GRAPH);
  const [workspaceFocus, setWorkspaceFocus] = useState<WorkspaceKind>("research");
  useEffect(() => {
    const bridge = typeof window === "undefined" ? undefined : window.__TAURI__;
    if (!bridge) return;
    let live = true;
    let unlisten: (() => void) | undefined;
    void bridge.core
      .invoke<CoreArchitectureGraph>("architecture_graph_snapshot", { graphId: null })
      .then((graph) => {
        if (live) setArchitectureGraph(architectureGraphFromCore(graph));
      })
      .catch(() => undefined);
    void bridge.event
      .listen<CoreArchitectureGraph>("architecture://updated", (event) => {
        if (live) setArchitectureGraph(architectureGraphFromCore(event.payload));
      })
      .then((stop) => {
        if (live) unlisten = stop;
        else stop();
      })
      .catch(() => undefined);
    return () => {
      live = false;
      unlisten?.();
    };
  }, []);
  useEffect(() => {
    if (ambientView !== "news") return;
    const bridge = typeof window === "undefined" ? undefined : window.__TAURI__;
    if (!bridge) return;
    void bridge.core.invoke("surface_command", {
      command: {
        command_id: `news-show-${Date.now()}`,
        surface_id: "surface.news",
        action: "SHOW",
        object_ids: [],
        payload: {},
        issued_at_unix_ms: Date.now(),
      },
    }).catch(() => undefined);
  }, [ambientView]);
  /**
   * The four surfaces the regex ladder used to claim, now callable by her.
   *
   * Held in one ref for the same reason `coverageRef` is: the presentation
   * bridge is built once in a `useMemo` with no dependencies, and every one of
   * these is a `useCallback` declared further down the component. Reaching them
   * through a ref that is re-pointed each render is how this file already
   * solves that, and it keeps the bridge from being rebuilt on every keystroke.
   */
  const surfaceActionsRef = useRef<{
    chatWidget: (visible: boolean) => Promise<boolean>;
    musicWidget: (visible: boolean) => Promise<boolean>;
    camera: (mode: CameraMode) => Promise<boolean>;
    mediaWall: (channel: string | null) => Promise<boolean>;
    route: (destination: string) => Promise<boolean>;
    moreCoverage: () => Promise<boolean>;
    compose: (payload: unknown) => boolean;
    scopedNews: (
      scope: { place: string | null; section: string | null; subject: string | null },
    ) => Promise<boolean>;
    /** The unscoped rundown — the same road a scoped one takes. */
    generalNews: () => boolean;
    schedule: () => boolean;
    projectStatus: () => Promise<boolean>;
    architecture: (graphId: string | null) => boolean;
    workspace: (kind: PresentationWorkspace) => boolean;
    dismiss: () => boolean;
  }>({
    chatWidget: () => Promise.resolve(false),
    musicWidget: () => Promise.resolve(false),
    camera: () => Promise.resolve(false),
    mediaWall: () => Promise.resolve(false),
    route: () => Promise.resolve(false),
    moreCoverage: () => Promise.resolve(false),
    compose: () => false,
    scopedNews: () => Promise.resolve(false),
    generalNews: () => false,
    schedule: () => false,
    projectStatus: () => Promise.resolve(false),
    architecture: () => false,
    workspace: () => false,
    dismiss: () => false,
  });
  /** Last moment the owner was observed present, for the return brief. */
  const lastPresentRef = useRef<number | null>(null);
  /** The rundown on screen — general top stories or a topic's. */
  const [displayStories, setDisplayStories] = useState<TopStoryView[] | null>(
    null,
  );
  const [topicLabel, setTopicLabel] = useState<string | null>(null);
  /** Footage for the story Eevee is currently discussing. */
  const [storyVideo, setStoryVideo] = useState<StoryVideo | null>(null);
  const [storyHeadline, setStoryHeadline] = useState<string | null>(null);
  /** The headline he opened, if any. Its presence turns the right column into
   *  the reader and points the screen at that story's footage. */
  const [openStory, setOpenStory] = useState<AmbientNewsItem | null>(null);
  /** Readable from the key handler, which must not re-register per story. */
  const openStoryRef = useRef<AmbientNewsItem | null>(null);
  openStoryRef.current = openStory;
  /** Guards against a slow lookup overwriting a newer story's footage. */
  const storyLookupSequence = useRef(0);
  /**
   * Guards against a finishing rundown's cleanup clobbering a newer one.
   *
   * Bumped once per `presentStories` call. `activeStory` used to stay pinned
   * to the last-narrated story forever once a rundown finished speaking —
   * nothing ever set it back to null. That silently wedged two things at
   * once: the breaking-news speech gate (`!recording && activeStory === null`
   * below) can only fire when nothing is "active", so once any rundown had
   * ever played, breaking news could be detected but never announced; and the
   * wall itself never advanced past whatever clip was on screen when the
   * narration ended, which read as "stuck replaying the same clip" even
   * though the clip lookup and the video element were both working fine.
   */
  const rundownSequence = useRef(0);
  /** Clip lookups by headline; values are shared in-flight promises. */
  const [storyVideoHealth, setStoryVideoHealth] =
    useState<StoryVideoHealth | null>(null);
  // "pending" while the one-shot check is in flight, so a second visit to the
  // news view does not fire a duplicate probe.
  const storyVideoHealthRef = useRef<StoryVideoHealth | "pending" | null>(null);
  const storyClipCache = useRef(
    new Map<string, { lookup: Promise<StoryVideo | null>; resolvedAtMs: number }>(),
  );
  /** A live channel to resume (with audio) once a narration finishes. */
  const channelResumeRef = useRef<ChannelStream | null>(null);
  /** Mirror of channelStream for callbacks that must read the latest. */
  const channelStreamRef = useRef<ChannelStream | null>(null);
  /** The story Eevee is explaining right now; its article owns the panel. */
  const [activeStory, setActiveStory] = useState<TopStoryView | null>(null);
  /** Mirrors storyHeadline so the narration callback can skip re-lookups. */
  const storyHeadlineRef = useRef<string | null>(null);
  // The command ladder runs inside a ref-held closure that is rebuilt every
  // render, but the narration callback that sets the active story fires
  // outside React's render cycle — so the ladder reads these through refs to
  // be certain it sees the story that is on screen *now* rather than the one
  // that was current when its closure was built.
  const activeStoryRef = useRef<TopStoryView | null>(null);
  const topicLabelRef = useRef<string | null>(null);
  const displayStoriesRef = useRef<TopStoryView[] | null>(null);
  /** Headlines already shown, so a breaking alert only fires on new ones. */
  const seenHeadlines = useRef<Set<string>>(new Set());
  const [breaking, setBreaking] = useState<BreakingNews | null>(null);
  const { ambient } = useAmbientHud();
  /**
   * The latest HUD snapshot, for callbacks that outlive the render that made
   * them.
   *
   * `presentationBridge` below is memoised once so its listener is not torn
   * down on every state change; without this it would close over the first
   * snapshot forever and decide whether an instrument is tracked from a market
   * list minutes out of date.
   */
  const ambientRef = useRef(ambient);
  useEffect(() => {
    ambientRef.current = ambient;
  }, [ambient]);
  /**
   * Spoken commands go through the same narrow intent allowlist as typed
   * ones ("pull up the news" raises the news surface instead of a Claude
   * turn). A ref keeps the session callback stable while the handler always
   * sees current state; it is populated in an effect below once the intent
   * helpers exist.
   */
  const ownerCommandRef = useRef<(text: string) => boolean>(() => false);
  const handleOwnerCommand = useCallback(
    (text: string) => ownerCommandRef.current(text),
    [],
  );

  // The other end of the presentation bridge.
  //
  // `presentation_bridge.rs` emits a request and waits to be told whether the
  // surface appeared, rather than assuming it. Nothing was listening, so every
  // request timed out and Eevee told the owner she could not show him a map
  // she was perfectly capable of showing. Each handler below reports what
  // actually happened, so a real failure travels back with its reason.
  //
  // Memoised: `usePresentationRequests` keys its effect on this object, so a
  // fresh one each render would tear down and re-subscribe the listener on
  // every state change — and drop requests in the gap.
  /**
   * Current recording state and view, readable from inside the tour loop.
   *
   * The loop is a plain async function and closes over whatever it captured
   * when it started; reading `recording` directly would test a value that is
   * minutes stale by the last beat, so he could speak and the globe would keep
   * flying.
   */
  const recordingRef = useRef(false);

  const presentationBridge = useMemo(
    () => (typeof window === "undefined" || !window.__TAURI__
      ? null
      : {
        invoke: <T,>(command: string, args?: Record<string, unknown>) =>
          window.__TAURI__!.core.invoke<T>(command, args),
        listen: <T,>(event: string, handler: (payload: { payload: T }) => void) =>
          window.__TAURI__!.event.listen<T>(event, handler),
        surfaces: {
          setChatWidget: (visible: boolean) =>
            surfaceActionsRef.current.chatWidget(visible),
          setMusicWidget: (visible: boolean) =>
            surfaceActionsRef.current.musicWidget(visible),
          showCamera: (mode: "desk" | "gesture") =>
            surfaceActionsRef.current.camera(mode),
          /*
           * Her own rundown, on the globe, with the panels — the SAME road a
           * scoped ask takes.
           *
           * This used to fork. A scoped ask ("what's happening in Idaho")
           * went through `raiseScopedNews` -> `presentStories(surface:
           * "map")`, which flies the camera to each story's confirmed
           * coordinates and opens its coverage wall as it is spoken. An
           * UNSCOPED ask — "give me my news briefing", the thing he actually
           * says — went somewhere else entirely: a `briefingTour`, which
           * centred the map by place NAME, gathered no coverage at all, and
           * bailed to a flat list whenever no headline happened to parse a
           * location.
           *
           * So the better half of the feature was only reachable by asking a
           * narrower question, and the owner's own words for the result were
           * that she "is not using the map like she is supposed to when I ask
           * for my news briefing... supposed to zoom out on the globe, spin
           * the globe to the location, zoom in on the location, and use her
           * widget visuals".
           *
           * `raiseNewsSurface(speak, "map")` is that path, and it already
           * existed — the dock has been raising rundowns through it the whole
           * time. One briefing path now, not two.
           */
          showNews: (
            scope: { place: string | null; section: string | null; subject: string | null },
          ) => {
            // Scoped asks go down the same road `raiseScopedNews` always
            // took; only the source of the scope changed, from a gazetteer
            // reading his sentence to her naming the parts she already knows.
            if (scope.place !== null || scope.section !== null || scope.subject !== null) {
              return surfaceActionsRef.current.scopedNews(scope);
            }
            return surfaceActionsRef.current.generalNews();
          },
          showMap: async (place: string) => {
            const found = await mapGoTo(place);
            if (found === null) return false;
            enterMapView();
            return true;
          },
          showChart: (instrument: string) => {
            // Only an instrument the HUD is actually tracking; otherwise the
            // chart would come up empty and the "shown" would be a lie.
            const tracked = (ambientRef.current?.market.instruments ?? []).some(
              (candidate) => candidate.instrument_id === instrument,
            );
            if (!tracked) return false;
            // The news surface, which is where the markets live.
            //
            // This raised "cortex" — the brain visualisation — which contains
            // no market data at all. So a validated request for the S&P checked
            // that the S&P was tracked, agreed, and put up a brain.
            //
            // It used to also pin the instrument into the right column's chart
            // card. That card is gone (owner, 2026-08-05: "get rid of this card
            // at the top and let me scroll"), so what comes up is the tape,
            // which carries the price and the move for every tracked
            // instrument — this one included.
            setAmbientView("news");
            return true;
          },
          // Raised on her own surface rather than in a browser.
          //
          // This returned `false` unconditionally, with a good reason attached:
          // launching a browser is a navigation action and putting one behind a
          // spoken sentence un-gated would be wrong. But the tool stayed
          // advertised in the registry AND named in her prompt, so she offered
          // to open articles and failed every single time — the exact shape of
          // complaint this whole project keeps hitting.
          //
          // The premise was the part that was wrong. She does not need a
          // browser: the HUD already renders article panels with the headline,
          // the source and the summary, and keeping him inside the HUD is
          // better than throwing him out to Safari. So this now does the thing
          // it always claimed to do, using machinery that already existed.
          openArticle: (storyId: string, url: string) => {
            const token = claimMiniWidgetCommit(
              miniWidgetDemand.current,
              Date.now(),
              ambientViewRef.current,
            );
            if (token === null) return false;
            const item = (ambientRef.current?.news.items ?? []).find(
              (candidate) => candidate.story_id === storyId,
            );
            // Refused rather than guessed. An id the feed no longer holds means
            // the rundown has moved on, and inventing a panel out of the id
            // would put an empty card on screen and call it success.
            if (!item) return false;
            // `openHudWidgets` places the wall itself; placing first would
            // run the layout twice and stamp the entrance origins twice.
            return openHudWidgets([
              {
                kind: "article",
                id: `article-${storyId}`,
                title: item.title,
                subtitle: item.source,
                source: item.source,
                url,
                body: item.summary.trim() === ""
                  ? "This newsroom filed a headline without a summary."
                  : item.summary,
                published_at_unix_ms: item.published_at_unix_ms,
              },
            ], token);
          },
          showCoverage: (subject: string, angle: string | null) => {
            const token = claimMiniWidgetCommit(
              miniWidgetDemand.current,
              Date.now(),
              ambientViewRef.current,
            );
            if (token === null) return Promise.resolve(false);
            return coverageRef.current(subject, angle, token);
          },
          // The four surfaces the regex ladder used to claim. Each ran off a
          // pattern that read the owner's sentence and raised the view before
          // the model ever saw the words — two of them off literal sentence
          // sets, twenty phrasings and nine. They are hers to reach for now,
          // and they call exactly the same functions the ladder did.
          showMediaWall: (channel: string | null) =>
            surfaceActionsRef.current.mediaWall(channel),
          showRoute: (destination: string) =>
            surfaceActionsRef.current.route(destination),
          showMoreCoverage: () => surfaceActionsRef.current.moreCoverage(),
          compose: (payload: unknown) => surfaceActionsRef.current.compose(payload),
          showSchedule: () => surfaceActionsRef.current.schedule(),
          showProjectStatus: () => surfaceActionsRef.current.projectStatus(),
          showArchitecture: (graphId: string | null) =>
            surfaceActionsRef.current.architecture(graphId),
          showWorkspace: (workspace: PresentationWorkspace) =>
            surfaceActionsRef.current.workspace(workspace),
          dismiss: () => surfaceActionsRef.current.dismiss(),
        },
      }),
    // Deliberately empty: every value used here is read through a ref or a
    // stable callback, and re-creating this is the thing being avoided.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );
  usePresentationRequests(presentationBridge);
  const {
    snapshot: runtimeSnapshot,
    visualState,
    runtimeError,
    setDevelopmentState,
    recording,
    streamingReply,
    composing,
    liveTasks,
    submitCommand,
    toggleVoiceCapture,
    approve,
    deny,
    cancelGoalExecution,
    pauseGoalExecution,
    pauseAllGoalExecution,
    reprioritizeGoalExecution,
    resumeAllGoalExecution,
    resumeGoalExecution,
    startPlannedGoal,
    startRuntimeInspectionGoal,
    startRuntimeInspectionAgent,
    updateOwnerNavigationSettings,
    refreshRecommendations,
    setRecommendationProactivity,
    setRecommendationDisposition,
    executeRecommendation,
    presentRecommendationEvidence,
    updateOwnerMemorySettings,
    mutateMemoryRecord,
    refreshLocalAnalytics,
    createSafeHealthSchedule,
    cancelSchedule,
    cancelScheduledJob,
    loadProjectStatusBriefing,
    revealProjectHealthResource,
    narrateBriefing,
    generateUtilityText,
    deliverEmergencyConfirmationPrompt,
    deliverAmbientInterruptionPrompt,
    interruptBriefingNarration,
    interruptCurrentOutput,
    observeAmbientBargeInput,
    resetAmbientBargeInput,
    focusEeveeWindow,
    refresh,
    realtime,
    micMuted,
    toggleMicMute,
  } = useEeveeRuntime({
    onAudioLevel: useCallback((level: number) => {
      audioLevelRef.current = level;
      scene.current?.setAudioLevel(level);
      // The rings breathe with the owner's voice (eeveeRing.css keys off
      // this var under [data-hearing]). Written straight to the root at the
      // meter's own rate — a ref-style write, never React state, because it
      // changes on every audio chunk. That rate is 50Hz, not the 30Hz this
      // comment used to claim: realtimeVoice.ts's MIC_CHUNK_MS is 20. The
      // number matters, because everything keyed off this var pays it, which
      // is why eeveeRing.css keeps that side to opacity and transform only.
      // `--voice-level` is registered in styles.css so it is a typed <number>
      // rather than an untyped token stream re-parsed on every write.
      document.documentElement.style.setProperty(
        "--voice-level",
        level.toFixed(3),
      );
    }, []),
    onOwnerCommand: handleOwnerCommand,
    // What he can actually see. Without this Eevee reasons about a screen she
    // cannot observe — and told him nothing was open while a Fox News stream
    // was playing in front of him.
    // Reads current state directly: this closure is rebuilt every render and
    // the session holds it in a ref, so it always sees the latest values.
    // The feed the ambient HUD already holds, for the opening's pressing-news
    // beat. Read at the moment the opening is built, not captured at mount.
    latestNews: () => ambient?.news.items ?? [],
    onBeforeVoiceCaptureStart: () => {
      ambientListeningControllerRef.current?.stop(
        "ambient listening yielded to an addressed voice session",
      );
    },
    onScreenState: () => ({
      surface: ambientView,
      liveChannel: channelStream?.channel ?? null,
      mapPlace: mapPlace === null ? null : describePlace(mapPlace),
      pinCount: venuePins.length,
      playingClip: storyVideo?.title ?? null,
    }),
  });

  // DEV-only fixture override. The Tauri bridge does not exist in a plain
  // browser, so this is how the broadcast surfaces get reviewed before a build.
  const snapshot = import.meta.env.DEV
    ? previewSnapshot ?? runtimeSnapshot
    : runtimeSnapshot;

  const activeState = briefingCoreState ?? visualState;
  const {
    connected: runtimeConnected,
    issue: runtimeIssue,
  } = runtimeSurfaceReading(snapshot, runtimeError, realtime.error);

  useEffect(() => {
    activeStoryRef.current = activeStory;
  }, [activeStory]);
  useEffect(() => {
    topicLabelRef.current = topicLabel;
  }, [topicLabel]);
  useEffect(() => {
    displayStoriesRef.current = displayStories;
  }, [displayStories]);

  // Voice wake: a live microphone on the sleep screen raises the hub, and it
  // arrives on the same crossfade as every other surface change.
  useEffect(() => {
    if (recording && ambientView === "sentinel") crossfadeTo("hub");
  }, [recording, ambientView, crossfadeTo]);

  // Mirrored every render so the tour loop — which runs for the better part of
  // a minute and closes over whatever it captured on its first beat — tests
  // current state instead. Without this he could speak and the globe would
  // keep flying.
  recordingRef.current = recording;
  ambientViewRef.current = ambientView;

  useEffect(() => {
    if (!window.__TAURI__) {
      setApiKeyStatus("missing");
      return;
    }
    void window.__TAURI__.core.invoke<boolean>("elevenlabs_api_key_configured")
      .then((configured: boolean) => setApiKeyStatus(configured ? "ready" : "missing"))
      .catch(() => setApiKeyStatus("error"));
  }, []);

  useEffect(() => {
    if (!apiKeySetupOpen) return;
    const fallbackReturnTarget = intelButton.current;
    const frame = window.requestAnimationFrame(() => apiKeyInput.current?.focus());
    return () => {
      window.cancelAnimationFrame(frame);
      const returnTarget = apiKeyReturnFocus.current?.isConnected
        ? apiKeyReturnFocus.current
        : fallbackReturnTarget;
      window.requestAnimationFrame(() => returnTarget?.focus());
    };
  }, [apiKeySetupOpen]);

  const saveApiKey = async (event: FormEvent) => {
    event.preventDefault();
    if (!apiKey.trim()) return;
    setApiKeyStatus("saving");
    try {
      if (!window.__TAURI__) throw new Error("Eevee runtime is unavailable");
      await window.__TAURI__.core.invoke("save_elevenlabs_api_key", { apiKey });
      setApiKey("");
      setApiKeyStatus("ready");
      setApiKeySetupOpen(false);
    } catch {
      setApiKeyStatus("error");
    }
  };

  useEffect(() => {
    // The WebGL cortex only exists while it owns the screen; in HUD mode its
    // rAF loop and GPU work are released entirely.
    if (ambientView !== "cortex") return;
    if (!sceneRoot.current) return;
    const next = createCortexScene(sceneRoot.current);
    scene.current = next;
    return () => {
      tracker.current?.stop();
      tracker.current = null;
      next.dispose();
      scene.current = null;
    };
  }, [ambientView]);

  // Readings and surfacing refresh on their own cadence, so live voice
  // amplitude reaches the cortex without re-rendering at audio rate, and a
  // surfacing reason that expires with time retires on the next tick.
  useEffect(() => {
    const timer = window.setInterval(
      () => setHudClockMs(Date.now()),
      900,
    );
    return () => window.clearInterval(timer);
  }, []);

  /*
   * The crew roster, polled.
   *
   * Polled rather than pushed because the deputies live behind the runtime
   * mutex and settle inside a spawned task that has no event of its own —
   * `eevee://deputy-finished` carries a spoken BRIEF, not a record, and is
   * gated by quiet hours and by whether the voice surface is open. Driving the
   * page off it would leave the roster stale all night, and blank for a job he
   * never heard about.
   *
   * Two cadences: fast while the crew tab owns the screen, slow otherwise.
   * The tab remains reachable even with an empty roster; its honest empty
   * state is still a useful answer.
   */
  useEffect(() => {
    const bridge = window.__TAURI__;
    if (!bridge) return;
    let cancelled = false;
    const read = () => {
      void bridge.core
        .invoke<CrewRoster>("crew_roster")
        .then((roster) => {
          if (!cancelled) setCrewJobs(roster.jobs);
        })
        // Silent: a roster that cannot be read is a page that shows what it
        // last knew, not an error banner over the whole HUD.
        .catch(() => undefined);
    };
    read();
    const timer = window.setInterval(
      read,
      ambientView === "crew" ? 1_200 : 15_000,
    );
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [ambientView]);

  useEffect(() => {
    scene.current?.setVisualState(activeState);
    document.body.dataset.state = activeState;
    /*
     * BOTH poles, on the ROOT, and `--accent` itself deliberately left alone.
     *
     * This used to write `--accent` straight onto `body`, which made the
     * state accent unreachable in the dark theme twice over: an inline custom
     * property cannot be overridden by a stylesheet, and the night watch
     * scopes (`body[data-night]`, the sleep face) match `body` itself. So
     * every accent-lit control drew the light theme's INK value on a black
     * canvas. `styles.css` now owns the choice — see the `--accent` pair in
     * :root and in the dark-content block — and this only publishes what
     * there is to choose between.
     *
     * On `documentElement` rather than `body` because :root's own
     * `--accent: var(--accent-ink, ...)` resolves its var() against the
     * element it is DECLARED on. Custom properties inherit, so the dark
     * scopes further down still see both.
     */
    const accent = STATE_ACCENTS[activeState];
    const root = document.documentElement.style;
    root.setProperty("--accent-ink", accent.css);
    root.setProperty(
      "--accent-lit",
      `#${accent.primary.toString(16).padStart(6, "0")}`,
    );
  }, [activeState]);

  useEffect(() => {
    if (!import.meta.env.DEV) return;
    // Merge, never assign wholesale: useAmbientHud registers its own
    // setAmbientSnapshot on the same harness object.
    window.__EEVEE_DEV__ = {
      ...window.__EEVEE_DEV__,
      setVisualState: (state) => scene.current?.setVisualState(state),
      setAudioLevel: (level) => scene.current?.setAudioLevel(level),
      setSnapshot: setPreviewSnapshot,
      // The crew roster is a polled Tauri command, so a plain browser can
      // never show the company map without this stage door. DEV-only, like
      // every other hook on this object.
      setCrewJobs: (jobs: CrewJob[]) => setCrewJobs(jobs),
      // The day surfaces ride runtime commands the browser cannot answer.
      setTodayPlan: (plan: TodayPlanView | null) => setTodayPlan(plan),
      setCalendarAgenda: (agenda: CalendarAgendaView | null) =>
        setCalendarAgenda(agenda),
    };
    return () => {
      delete window.__EEVEE_DEV__;
    };
  }, []);

  // -------------------------------------------------------------------------
  // The day surfaces' data: today's plan and his agenda.
  // -------------------------------------------------------------------------
  //
  // Both are runtime reads, refreshed on a slow clock and re-fetched by event
  // when the runtime says they moved (the plan when the drafting agent
  // finishes or an approval lands, the agenda after she creates an event).
  // The agenda is fetched on every surface, not just the calendar, because
  // the next-up chip beside the orb reads it everywhere.
  useEffect(() => {
    if (!window.__TAURI__) return;
    const tauri = window.__TAURI__;
    let cancelled = false;
    const readPlan = async () => {
      try {
        const plan = await tauri.core.invoke<TodayPlanView | null>(
          "today_plan_view",
        );
        if (!cancelled) setTodayPlan(plan);
      } catch {
        // An older runtime without the command is a fact the surface already
        // states honestly as "no plan yet"; a console error every 5 minutes
        // would be noise on top of it.
      }
    };
    const readAgenda = async () => {
      try {
        const agenda = await tauri.core.invoke<CalendarAgendaView | null>(
          "calendar_agenda_view",
          { horizonDays: 7 },
        );
        if (!cancelled) setCalendarAgenda(agenda);
      } catch {
        // Same story as the plan read above.
      }
    };
    void readPlan();
    void readAgenda();
    const interval = window.setInterval(() => {
      void readPlan();
      void readAgenda();
    }, 5 * 60_000);
    const unlistenPlan = tauri.event.listen("eevee://today-plan", () => {
      void readPlan();
    });
    const unlistenAgenda = tauri.event.listen("eevee://calendar-updated", () => {
      void readAgenda();
    });
    return () => {
      cancelled = true;
      window.clearInterval(interval);
      void unlistenPlan.then((stop) => stop());
      void unlistenAgenda.then((stop) => stop());
    };
  }, []);

  /** The next booked thing ahead of now, for the chip beside the orb. */
  const nextUpEvent = useMemo(
    () => (calendarAgenda === null ? null : nextUp(calendarAgenda.events, hudClockMs)),
    [calendarAgenda, hudClockMs],
  );

  // Opening the calendar tab is the one deliberate act that may raise the
  // macOS permission prompt: the background refresh above never prompts, so
  // an ungranted calendar stays honestly ungranted until he actually goes
  // looking at it — at which point asking is exactly what he expects.
  useEffect(() => {
    if (ambientView !== "calendar" || !window.__TAURI__) return;
    if (calendarAgenda !== null && calendarAgenda.access !== "not_determined") {
      return;
    }
    const tauri = window.__TAURI__;
    let cancelled = false;
    void (async () => {
      try {
        const agenda = await tauri.core.invoke<CalendarAgendaView | null>(
          "calendar_agenda_view",
          { horizonDays: 7, prompt: true },
        );
        if (!cancelled) setCalendarAgenda(agenda);
      } catch {
        // The non-prompting refresh keeps reporting the honest state.
      }
    })();
    return () => {
      cancelled = true;
    };
    // Deliberately NOT keyed on calendarAgenda: one prompt per opening of
    // the tab, not one per refetch that still says "not yet".
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ambientView]);

  /**
   * The plan's ignition. Approval is a statement of intent, not a kernel
   * mutation: the runtime stamps the plan and the initiative loop picks the
   * approved items up as an observation on its next look.
   */
  const approveTodayPlan = useCallback(async () => {
    const planDate = todayPlan?.plan_date;
    if (planDate === undefined) return;
    if (!window.__TAURI__) {
      // Browser preview: reflect the press so the surface's approved state
      // is reviewable without a runtime behind it.
      setTodayPlan((current) =>
        current === null
          ? current
          : { ...current, approved_at_unix_ms: Date.now() });
      return;
    }
    try {
      const plan = await window.__TAURI__.core.invoke<TodayPlanView | null>(
        "approve_today_plan",
        { planDate },
      );
      setTodayPlan(plan);
    } catch (error) {
      console.error("approve_today_plan failed", error);
    }
  }, [todayPlan?.plan_date]);

  const setDeskCameraPhase = useCallback((phase: DeskCameraPhase) => {
    deskCameraPhaseRef.current = phase;
    setDeskCameraPhaseState(phase);
  }, []);

  const clearCameraPhaseTimers = useCallback(() => {
    for (const pending of cameraPhaseTimers.current) {
      window.clearTimeout(pending.id);
      pending.resolve(false);
    }
    cameraPhaseTimers.current.clear();
  }, []);

  const waitForDeskCameraPhase = useCallback(
    (durationMs: number, request: number) => new Promise<boolean>((resolve) => {
      const pending = {
        id: 0,
        resolve,
      };
      pending.id = window.setTimeout(() => {
        cameraPhaseTimers.current.delete(pending);
        resolve(request === cameraRequestSequence.current);
      }, durationMs);
      cameraPhaseTimers.current.add(pending);
    }),
    [],
  );

  const releaseCameraCapture = useCallback(() => {
    tracker.current?.stop();
    tracker.current = null;
    cameraStream.current?.getTracks().forEach((track) => track.stop());
    cameraStream.current = null;
    if (video.current) video.current.srcObject = null;
    setTrackerStatus({ hands: 0, mode: "idle" });
  }, []);

  const stopCamera = useCallback(() => {
    cameraRequestSequence.current += 1;
    clearCameraPhaseTimers();
    releaseCameraCapture();
    setDeskCameraPhase("idle");
    setCamera("off");
  }, [clearCameraPhaseTimers, releaseCameraCapture, setDeskCameraPhase]);

  /**
   * @param asOverlay Gesture tracking as an input device over the current
   * surface, rather than as a surface of its own. Ignored for the desk camera,
   * which is only ever a thing to look at.
   */
  const startCamera = useCallback(async (
    mode: CameraMode,
    asOverlay = false,
  ): Promise<boolean> => {
    const cameraVideo = video.current;
    if (!cameraVideo) return false;
    clearCameraPhaseTimers();
    const request = ++cameraRequestSequence.current;
    setCameraMode(mode);
    setGestureOverlay(mode === "gesture" && asOverlay);
    setCamera("starting");
    setCameraError(null);
    if (mode === "desk") {
      // Capture is prepared behind the current scene. The reference does not
      // clear Eevee or her widgets until a usable frame is ready.
      setDeskCameraPhase("preparing");
    } else {
      setDeskCameraPhase("idle");
      // `asOverlay` is hand tracking used as an INPUT: he pinches to turn the
      // cortex, so navigating to the camera view would take away the very
      // thing he is steering. Without this the shortcut worked perfectly and
      // was still useless — it turned on the camera and then showed him the
      // camera. Eevee's own `show_camera("gesture")` keeps the old behaviour,
      // because that one is her raising a surface for him to look at.
      if (!asOverlay) crossfadeTo("camera");
    }
    try {
      const stream = cameraStream.current ?? await navigator.mediaDevices.getUserMedia({
        video: { width: 1280, height: 720, facingMode: "user" },
        audio: false,
      });
      if (request !== cameraRequestSequence.current) {
        stream.getTracks().forEach((track) => track.stop());
        return false;
      }
      cameraStream.current = stream;
      cameraVideo.srcObject = stream;
      await cameraVideo.play();
      if (request !== cameraRequestSequence.current) {
        stream.getTracks().forEach((track) => track.stop());
        return false;
      }

      tracker.current?.stop();
      tracker.current = null;
      if (mode === "gesture") {
        // CameraSurface renders the full-resolution overlay after `mode`
        // changes. Yield one frame so its ref and measured backing store exist.
        await new Promise<void>((resolve) => window.requestAnimationFrame(() => resolve()));
        if (!handOverlay.current) throw new Error("Gesture overlay is unavailable");
        const { HandTracker } = await import("./handTracker");
        const next = new HandTracker(cameraVideo, handOverlay.current, {
          onRotate: (theta, phi) => scene.current?.rotateBy(theta, phi),
          onZoom: (factor) => scene.current?.zoomBy(factor),
          onStatus: setTrackerStatus,
        });
        tracker.current = next;
        await next.start(stream);
      }
      if (request !== cameraRequestSequence.current) return false;
      setCamera("on");

      if (mode === "desk") {
        // Widget exit and orb exit complete before the deliberate bare-grid
        // pause. Only then does the already-playing feed enter.
        settleSurfaceTransit();
        setChatWidgetOpen(false);
        setMusicWidgetOpen(false);
        setDeskCameraPhase("clearing");
        if (!await waitForDeskCameraPhase(DESK_CAMERA_TIMING.clearing, request)) {
          return false;
        }
        setDeskCameraPhase("preRevealGap");
        if (!await waitForDeskCameraPhase(DESK_CAMERA_TIMING.preRevealGap, request)) {
          return false;
        }
        ambientViewRef.current = "camera";
        setAmbientView("camera");
        setViewEntering(true);
        setDeskCameraPhase("revealing");
        if (!await waitForDeskCameraPhase(DESK_CAMERA_TIMING.revealing, request)) {
          return false;
        }
        setViewEntering(false);
        setDeskCameraPhase("active");
      }
      return true;
    } catch (error) {
      if (request !== cameraRequestSequence.current) return false;
      clearCameraPhaseTimers();
      releaseCameraCapture();
      setDeskCameraPhase("idle");
      setCamera("error");
      setCameraError(
        error instanceof DOMException && error.name === "NotAllowedError"
          ? "Camera access was denied"
          : mode === "gesture"
            ? "Gesture tracking could not start"
            : "Camera view could not start",
      );
      return false;
    }
  }, [
    clearCameraPhaseTimers,
    crossfadeTo,
    releaseCameraCapture,
    setDeskCameraPhase,
    settleSurfaceTransit,
    waitForDeskCameraPhase,
  ]);

  const exitDeskCamera = useCallback(async (next: AmbientView) => {
    deskCameraExitDestination.current = next;
    const phase = deskCameraPhaseRef.current;
    if (phase === "concealing" || phase === "returnGap") return;

    clearCameraPhaseTimers();
    const request = ++cameraRequestSequence.current;
    settleSurfaceTransit();
    setDeskCameraPhase("concealing");
    if (!await waitForDeskCameraPhase(DESK_CAMERA_TIMING.concealing, request)) {
      return;
    }

    // The feed has finished fading before its tracks are released.
    releaseCameraCapture();
    setCamera("off");
    ambientViewRef.current = "hub";
    setAmbientView("hub");
    setDeskCameraPhase("returnGap");
    if (!await waitForDeskCameraPhase(DESK_CAMERA_TIMING.returnGap, request)) {
      return;
    }

    const destination = deskCameraExitDestination.current;
    ambientViewRef.current = destination;
    setAmbientView(destination);
    setViewEntering(destination !== "sentinel");
    setDeskCameraPhase("reassembling");
    if (!await waitForDeskCameraPhase(DESK_CAMERA_TIMING.reassembling, request)) {
      return;
    }
    setViewEntering(false);
    setDeskCameraPhase("idle");
  }, [
    clearCameraPhaseTimers,
    releaseCameraCapture,
    setDeskCameraPhase,
    settleSurfaceTransit,
    waitForDeskCameraPhase,
  ]);

  deskCameraNavigationRef.current = (next) => {
    const phase = deskCameraPhaseRef.current;
    if (phase === "idle") return false;
    deskCameraExitDestination.current = next;
    if (deskCameraPhaseOwnsNavigation(phase)) {
      if (phase === "revealing" || phase === "active") {
        void exitDeskCamera(next);
      }
      return true;
    }

    // A destination selected before reveal cancels the pending camera rather
    // than letting it arrive over the newer tab. Reassembly may also be
    // superseded without holding navigation hostage.
    cameraRequestSequence.current += 1;
    clearCameraPhaseTimers();
    releaseCameraCapture();
    setCamera("off");
    setDeskCameraPhase("idle");
    return false;
  };

  useEffect(() => {
    if (
      ambientView !== "camera"
      // Gesture tracking is meant to outlive the view it started on — it is
      // an input device, and he is looking at the cortex while he uses it.
      // This condition is what would have torn the tracker down the instant a
      // re-render re-ran the effect: the third guard that had come to assume
      // "camera on" implies "camera view".
      && cameraModeRef.current !== "gesture"
      && cameraStream.current !== null
      && deskCameraPhaseRef.current === "idle"
    ) {
      stopCamera();
    }
  }, [ambientView, stopCamera]);

  useEffect(() => {
    const stopWhenHidden = () => {
      if (document.visibilityState === "hidden") stopCamera();
    };
    document.addEventListener("visibilitychange", stopWhenHidden);
    return () => document.removeEventListener("visibilitychange", stopWhenHidden);
  }, [stopCamera]);

  useEffect(() => () => {
    cameraRequestSequence.current += 1;
    clearCameraPhaseTimers();
    releaseCameraCapture();
  }, [clearCameraPhaseTimers, releaseCameraCapture]);

  const cycleVisualState = useCallback(() => {
    if (!import.meta.env.DEV) return;
    const current = EEVEE_VISUAL_STATES.indexOf(visualState);
    const next = EEVEE_VISUAL_STATES[(current + 1) % EEVEE_VISUAL_STATES.length];
    void setDevelopmentState(next);
  }, [setDevelopmentState, visualState]);

  const closeIntel = useCallback(() => {
    setIntelOpen(false);
    window.requestAnimationFrame(() => intelButton.current?.focus());
  }, []);

  const toggleIntel = useCallback(() => {
    setIntelOpen((open) => {
      if (open) window.requestAnimationFrame(() => intelButton.current?.focus());
      return !open;
    });
  }, []);

  // `B` walks the surfaces by hand and then puts the cortex back to rest, so
  // the owner is never stuck waiting for a reason to appear.
  const finishBriefingExit = useCallback(() => {
    if (briefingExitTimer.current !== undefined) {
      window.clearTimeout(briefingExitTimer.current);
      briefingExitTimer.current = undefined;
    }
    setBriefingPlan(null);
    setBriefingSceneId(undefined);
    setBriefingCaption("");
    setBriefingInterrupted(false);
    setBriefingCompleted(false);
    setBriefingPaused(false);
    setBriefingLoading(false);
    setSupportingViewReceipt(null);
    setBriefingCoreState(null);
    briefingAudioActive.current = false;
    briefingPresentationPaused.current = false;
    openedSupportingViews.current.clear();
    // Pulling the window to the front is a physical interruption of whatever
    // else is on screen; while she is quiet the exit ends where it stands and
    // the caret waits for him instead (C-D8).
    if (!quietHoursGate.mayInterrupt(new Date())) {
      window.requestAnimationFrame(() => commandInput.current?.focus());
      return;
    }
    void focusEeveeWindow()
      .catch(() => undefined)
      .finally(() => {
        window.requestAnimationFrame(() => commandInput.current?.focus());
      });
  }, [focusEeveeWindow]);

  /**
   * Put back the live channel a rundown borrowed the screen from.
   *
   * `presentStories` stores it in `channelResumeRef` — or stores `null` when
   * quiet hours mean it must not come back with audio — and until this existed
   * nothing ever read the ref back. Taken rather than copied, so a second
   * narration cannot resurrect a channel he has since dismissed.
   */
  const resumeHeldChannel = useCallback(() => {
    const held = channelResumeRef.current;
    channelResumeRef.current = null;
    if (!held) return;
    setChannelStream(held);
  }, []);

  const scheduleBriefingExit = useCallback(() => {
    if (briefingExitTimer.current !== undefined) {
      window.clearTimeout(briefingExitTimer.current);
    }
    const reduceMotion =
      typeof window !== "undefined" &&
      window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    briefingExitTimer.current = window.setTimeout(
      finishBriefingExit,
      reduceMotion ? 120 : 860,
    );
  }, [finishBriefingExit]);

  const dismissBriefing = useCallback(() => {
    briefingRequestSequence.current += 1;
    briefingNarrationStopped.current = true;
    briefingAudioActive.current = false;
    interruptBriefingNarration("briefing_dismissed");
    setBriefingError(undefined);
    finishBriefingExit();
  }, [finishBriefingExit, interruptBriefingNarration]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const target = event.target;
      const editing =
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        target instanceof HTMLSelectElement ||
        (target instanceof HTMLElement && target.isContentEditable);
      const interactive =
        target instanceof Element &&
        target.closest(
          "button, input, select, textarea, a[href], [role='button'], [role='dialog'], [role='alertdialog']",
        ) !== null;
      if (
        event.key !== "Escape" &&
        (editing || interactive || event.metaKey || event.ctrlKey || event.altKey)
      ) {
        return;
      }
      switch (event.key) {
        case "/":
          event.preventDefault();
          commandInput.current?.focus();
          break;
        case "+":
        case "=":
          scene.current?.zoomIn();
          break;
        case "-":
        case "_":
          scene.current?.zoomOut();
          break;
        case "r":
        case "R":
          scene.current?.resetView();
          break;
        case "s":
        case "S":
          if (import.meta.env.DEV) cycleVisualState();
          break;
        case "ArrowRight":
        case "ArrowLeft":
          // Walk the dock, skipping widgets that have nothing behind them.
          event.preventDefault();
          dockNavRef.current(event.key === "ArrowRight" ? 1 : -1);
          break;
        case "c":
        case "C":
          setHubInstruments((up) => !up);
          break;
        case "d":
        case "D":
          setDebugOverlay((visible) => !visible);
          break;
        case "g":
        case "G":
          // Hand tracking, over whatever is on screen.
          //
          // This shortcut existed, was deleted, and is back on his explicit
          // instruction (2026-08-07: "I can click the key on my keyboard, G,
          // and I activated my camera, which tracked my fingers when I pressed
          // my index and thumb together to move around the orb ... I really
          // want it back"). It was removed on the reasoning that the camera is
          // a surface Eevee raises through `show_camera`, not a keyboard
          // control — true of the DESK camera, which is a thing to look at,
          // and wrong about this one, which is an input device. Pinching to
          // turn the cortex is not a view; it is a way of driving one.
          //
          // `HandTracker` and its wiring into `scene.rotateBy`/`zoomBy` were
          // never removed, so this key is the whole of what he lost, plus the
          // two guards below that had come to assume gesture mode meant
          // standing on the camera view.
          if (cameraMode === "gesture" && camera !== "off") {
            stopCamera();
          } else {
            void startCamera("gesture", true);
          }
          break;
        case "h":
        case "H":
          crossfadeTo(ambientView === "cortex" ? "hub" : "cortex");
          break;
        case "i":
        case "I":
          toggleIntel();
          break;
        case "Escape":
          commandInput.current?.blur();
          // The reader is the topmost thing on the news wall, and closing it
          // is ALL Escape does while it is open — the same rule the key panel
          // below keeps, for the same reason: an Escape that both closes the
          // story AND falls through to the view ladder would take him off the
          // news page for wanting the headline list back.
          if (openStoryRef.current !== null) {
            setOpenStory(null);
            break;
          }
          // The key panel is the topmost thing, and closing it is ALL Escape
          // does when it is open.
          //
          // It used to be closed and then fall straight into the ladder below,
          // which is not an else-chain rooted at it. And the panel can only be
          // opened from the drawer's Voice button, which closes `intelOpen`
          // first — so `dialOpen` and `intelOpen` are both false by
          // construction and the ladder ran to the `hub` arm every time. He
          // opened Voice setup to paste an ElevenLabs key, changed his mind,
          // pressed Escape, and Eevee went to sleep and shut the microphone
          // off in the same keystroke.
          if (apiKeySetupOpen) {
            setApiKeySetupOpen(false);
            break;
          }
          // An open drawer is the topmost thing Escape should dismiss; only
          // once it is closed does Escape walk the view ladder back. News
          // steps to the hub; the hub disarms the microphone and sleeps (a
          // sleeping screen never keeps a hot mic).
          if (dialOpen) {
            setDialOpen(false);
          } else if (intelOpen) {
            closeIntel();
          } else if (ambientView === "camera") {
            crossfadeTo("hub");
          } else if (ambientView === "map") {
            // A rundown plays on the map now, so leaving it has to stop the
            // narration for the same reason leaving the news view does: a
            // voice still reading stories about a surface he just dismissed
            // is the walkie-talkie behaviour, one view over.
            interruptBriefingNarration("map_dismissed");
            crossfadeTo("hub");
          } else if (ambientView === "news") {
            // Leaving the news view stops its content so the next visit
            // starts fresh instead of resuming a stale stream or story.
            setChannelStream(null);
            setChannelPending(null);
            channelResumeRef.current = null;
            setDisplayStories(null);
            setTopicLabel(null);
            setActiveStory(null);
            setStoryVideo(null);
            setStoryHeadline(null);
            storyHeadlineRef.current = null;
            interruptBriefingNarration("news_dismissed");
            crossfadeTo("hub");
          } else if (
            ambientView === "chat"
            || ambientView === "crew"
            || ambientView === "cortex"
            || ambientView === "audio"
            || ambientView === "today"
            || ambientView === "calendar"
            || ambientView === "ops"
            || ambientView === "memory"
            || ambientView === "architecture"
            || ambientView === "workspaces"
            || ambientView === "settings"
            || ambientView === "composed"
          ) {
            crossfadeTo("hub");
          } else if (ambientView === "hub") {
            if (recording) void toggleVoiceCapture();
            crossfadeTo("sentinel");
          }
          if (briefingPlan || briefingLoading) dismissBriefing();
          break;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [
    apiKeySetupOpen,
    dialOpen,
    ambientView,
    briefingPlan,
    briefingLoading,
    camera,
    cameraMode,
    closeIntel,
    crossfadeTo,
    cycleVisualState,
    dismissBriefing,
    intelOpen,
    interruptBriefingNarration,
    recording,
    startCamera,
    stopCamera,
    toggleIntel,
    toggleVoiceCapture,
  ]);

  // Assigned every render so the key handler always walks the current dock.
  useEffect(() => {
    dockNavRef.current = (delta: number) => {
      selectWidget(stepDock(dockItems, activeDockId, delta));
    };
  });

  const approvals = useMemo(
    () => snapshot?.pending_approvals ?? [],
    [snapshot?.pending_approvals],
  );
  const goals = useMemo(
    () => snapshot?.goals ?? [],
    [snapshot?.goals],
  );
  const ownerSettings = useMemo(
    () => normalizeOwnerNavigationSettings(snapshot?.owner_settings),
    [snapshot?.owner_settings],
  );
  const recommendations = snapshot?.recommendations ?? [];
  const recommendationEvaluation = snapshot?.recommendation_evaluation ?? {
    status: "insufficient_data" as const,
  };
  const recommendationProactivity =
    snapshot?.recommendation_proactivity ?? "chief_of_staff";
  const memoryRecords = snapshot?.memory_records ?? [];
  const memorySettings =
    snapshot?.memory_settings ?? DEFAULT_OWNER_MEMORY_SETTINGS;
  const analytics = snapshot?.analytics ?? EMPTY_ANALYTICS_SUMMARY;
  const scheduling = snapshot?.scheduling ?? EMPTY_SCHEDULING_VIEW;
  const snapshotRevision = snapshot?.snapshot_revision;
  latestSnapshotRevision.current = snapshotRevision;
  useEffect(() => {
    if (
      snapshotRevision === undefined ||
      recommendationRefreshSucceeded.current ||
      recommendationRefreshInFlight.current ||
      recommendationRefreshAttemptedRevisions.current.has(
        snapshotRevision,
      ) ||
      recommendationRefreshAttemptedRevisions.current.size >=
        MAX_STARTUP_RECOMMENDATION_REFRESH_REVISIONS
    ) {
      return;
    }
    const attemptedRevision = snapshotRevision;
    recommendationRefreshAttemptedRevisions.current.add(attemptedRevision);
    recommendationRefreshInFlight.current = true;
    void refreshRecommendations(attemptedRevision).then(
      () => {
        recommendationRefreshInFlight.current = false;
        recommendationRefreshSucceeded.current = true;
      },
      (error) => {
        recommendationRefreshInFlight.current = false;
        const newestRevision = latestSnapshotRevision.current;
        if (
          isRecommendationRefreshRevisionConflict(error) &&
          newestRevision !== undefined &&
          newestRevision !== attemptedRevision &&
          !recommendationRefreshAttemptedRevisions.current.has(newestRevision)
        ) {
          setRecommendationRefreshRetry((retry) => retry + 1);
        }
      },
    );
  }, [
    recommendationRefreshRetry,
    refreshRecommendations,
    snapshotRevision,
  ]);
  if (
    !ownerSettingsSaveInFlight.current &&
    !ownerSettingsFailClosed.current
  ) {
    ownerSettingsRef.current = ownerSettings;
  }
  useEffect(() => {
    if (ownerSettings.briefing_display_mode === "voice_only") {
      briefingPresentationPaused.current = false;
    }
  }, [ownerSettings.briefing_display_mode]);
  const approval = approvals.at(0);
  const approvalId = approval?.id;
  useEffect(() => {
    if (!approvalId) return;
    const previousFocus =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    const frame = window.requestAnimationFrame(() =>
      approvalDenyButton.current?.focus(),
    );
    const containFocus = (event: KeyboardEvent) => {
      if (event.key !== "Tab" || !approvalPanel.current) return;
      const focusable = Array.from(
        approvalPanel.current.querySelectorAll<HTMLElement>(DIALOG_FOCUSABLE),
      ).filter((element) => !element.hasAttribute("disabled"));
      if (focusable.length === 0) {
        event.preventDefault();
        approvalPanel.current.focus();
        return;
      }
      const first = focusable[0];
      const last = focusable.at(-1) ?? first;
      const active = document.activeElement;
      if (event.shiftKey && (active === first || !approvalPanel.current.contains(active))) {
        event.preventDefault();
        last.focus();
      } else if (
        !event.shiftKey &&
        (active === last || !approvalPanel.current.contains(active))
      ) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", containFocus);
    return () => {
      window.cancelAnimationFrame(frame);
      document.removeEventListener("keydown", containFocus);
      window.requestAnimationFrame(() => {
        if (previousFocus?.isConnected) previousFocus.focus();
      });
    };
  }, [approvalId]);
  const attentionCount = useMemo(
    () => goalAttentionCount(goals, approvals),
    [approvals, goals],
  );
  const messages = useMemo(() => (snapshot?.conversation_log ?? []).slice(-3), [snapshot]);
  const activeTask = liveTasks.at(0);
  const statusDetail = runtimeIssue
    ? runtimeIssue
    : activeTask?.current_step || snapshot?.latest_event_summary || "Eevee is ready when you are.";

  const cortexSamples = useMemo<CortexRegionSample[]>(
    () =>
      sampleCortexRegions(snapshot ?? null, {
        state: activeState,
        recording,
        audioLevel: audioLevelRef.current,
        narrating: Boolean(briefingCaption),
        runtimeFault: Boolean(runtimeIssue),
      }),
    // `hudClockMs` is the deliberate refresh clock for live voice amplitude.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [snapshot, activeState, recording, briefingCaption, runtimeIssue, hudClockMs],
  );

  useEffect(() => {
    scene.current?.setRegionSamples(cortexSamples);
  }, [cortexSamples]);

  const latestExchange = (snapshot?.conversation_log ?? []).at(-1);
  // A reply still being written outranks the last persisted turn, so Eevee's
  // answer is on screen while it is generating rather than after it settles.
  const cortexTranscript =
    streamingReply || briefingCaption || latestExchange?.message || "";
  const cortexSpeaker = streamingReply || briefingCaption
    ? ("eevee" as const)
    : latestExchange
      ? latestExchange.entry_type === "user"
        ? ("you" as const)
        : ("eevee" as const)
      : null;

  const persistOwnerSettings = useCallback(
    async (patch: Partial<OwnerNavigationSettings>) => {
      if (!snapshot || ownerSettingsSaveInFlight.current) return;
      const nextSettings = changeOwnerNavigationSettings(ownerSettings, patch);
      ownerSettingsSaveInFlight.current = true;
      ownerSettingsRef.current = nextSettings;
      setOwnerSettingsSaving(true);
      setOwnerSettingsError(undefined);
      try {
        await updateOwnerNavigationSettings(
          nextSettings,
          snapshot.snapshot_revision,
        );
        ownerSettingsFailClosed.current = false;
        ownerSettingsRef.current = nextSettings;
      } catch (error) {
        const ownerRequestedMoreRestriction =
          shouldFailClosedAfterSettingsUpdateFailure(nextSettings);
        ownerSettingsFailClosed.current = ownerRequestedMoreRestriction;
        ownerSettingsRef.current = ownerRequestedMoreRestriction
          ? { ...nextSettings, show_supporting_apps_automatically: false }
          : ownerSettings;
        setOwnerSettingsError(error instanceof Error ? error.message : String(error));
      } finally {
        ownerSettingsSaveInFlight.current = false;
        setOwnerSettingsSaving(false);
      }
    },
    [ownerSettings, snapshot, updateOwnerNavigationSettings],
  );

  const openSupportingView = useCallback(
    async (
      request: SupportingViewRequest,
      options: { automatic?: boolean } = {},
    ) => {
      if (
        options.automatic === true &&
        openedSupportingViews.current.has(request.id)
      ) {
        return;
      }
      const requestSequence = briefingRequestSequence.current;
      let revealFailed = false;
      openedSupportingViews.current.add(request.id);
      setBriefingError(undefined);
      setBriefingCoreState("dispatching");
      try {
        const receipt = parseProjectHealthResourceRevealReceipt(
          await revealProjectHealthResource(request.resourceId),
        );
        if (requestSequence !== briefingRequestSequence.current) {
          void focusEeveeWindow().catch(() => undefined);
          return;
        }
        setSupportingViewReceipt(receipt);
      } catch (error) {
        if (requestSequence !== briefingRequestSequence.current) {
          void focusEeveeWindow().catch(() => undefined);
          return;
        }
        revealFailed = true;
        openedSupportingViews.current.delete(request.id);
        setBriefingError(
          error instanceof Error
            ? error.message
            : "Eevee could not open the supporting evidence.",
        );
        setBriefingCoreState("error");
      } finally {
        if (
          !revealFailed &&
          requestSequence === briefingRequestSequence.current &&
          !briefingNarrationStopped.current
        ) {
          setBriefingCoreState(
            briefingAudioActive.current ? "speaking" : "thinking",
          );
        }
      }
    },
    [focusEeveeWindow, revealProjectHealthResource],
  );

  const handleBriefingPauseChange = useCallback(
    (paused: boolean) => {
      briefingPresentationPaused.current = paused;
      setBriefingPaused(paused);
      if (paused || !briefingPlan || !briefingSceneId) return;
      const supportingView = briefingPlan.supportingViews.find(
        (request) => request.sceneId === briefingSceneId,
      );
      if (
        supportingView &&
        shouldRequestAutomaticSupportingView(ownerSettingsRef.current, {
          presentationPaused: false,
          settingsSaveInFlight: ownerSettingsSaveInFlight.current,
          alreadyOpened: openedSupportingViews.current.has(supportingView.id),
        })
      ) {
        void openSupportingView(supportingView, { automatic: true });
      }
    },
    [briefingPlan, briefingSceneId, openSupportingView],
  );

  const interruptBriefing = useCallback(() => {
    briefingNarrationStopped.current = true;
    briefingAudioActive.current = false;
    interruptBriefingNarration("owner_interrupted");
    setBriefingInterrupted(true);
    setBriefingCompleted(false);
    setBriefingCaption("");
    setBriefingCoreState("idle");
    scheduleBriefingExit();
  }, [interruptBriefingNarration, scheduleBriefingExit]);

  const startProjectStatusBriefing = useCallback(async () => {
    const requestSequence = ++briefingRequestSequence.current;
    if (briefingExitTimer.current !== undefined) {
      window.clearTimeout(briefingExitTimer.current);
      briefingExitTimer.current = undefined;
    }
    interruptBriefingNarration("briefing_superseded");
    briefingNarrationStopped.current = false;
    briefingAudioActive.current = false;
    briefingPresentationPaused.current = false;
    setBriefingPaused(false);
    openedSupportingViews.current.clear();
    setBriefingLoading(true);
    setBriefingError(undefined);
    setBriefingInterrupted(false);
    setBriefingCompleted(false);
    setBriefingSceneId(undefined);
    setBriefingCaption("");
    setSupportingViewReceipt(null);
    setBriefingCoreState("thinking");

    try {
      const plan = buildProjectStatusPresentationPlan(
        await loadProjectStatusBriefing(),
      );
      if (requestSequence !== briefingRequestSequence.current) return;
      setBriefingPlan(plan);
      setBriefingLoading(false);

      void narrateBriefing(
        plan.narration.map(({ id, sceneId, text }) => ({
          id,
          sceneId,
          text,
        })),
        (event) => {
          if (requestSequence !== briefingRequestSequence.current) return;
          if (briefingNarrationStopped.current) return;
          switch (event.type) {
            case "run_started":
              setBriefingInterrupted(false);
              setBriefingCoreState("thinking");
              break;
            case "segment_audio_started": {
              briefingAudioActive.current = true;
              setBriefingCoreState("speaking");
              setBriefingSceneId(event.sceneId);
              setBriefingCaption(
                plan.narration.find(
                  (segment) => segment.id === event.segmentId,
                )?.text ?? "",
              );
              const supportingView = plan.supportingViews.find(
                (request) => request.sceneId === event.sceneId,
              );
              const currentOwnerSettings = ownerSettingsRef.current;
              const shouldOpenSupportingView =
                supportingView !== undefined &&
                shouldRequestAutomaticSupportingView(currentOwnerSettings, {
                  presentationPaused: briefingPresentationPaused.current,
                  settingsSaveInFlight: ownerSettingsSaveInFlight.current,
                  alreadyOpened:
                    supportingView !== undefined &&
                    openedSupportingViews.current.has(supportingView.id),
                });
              // Raising it runs /usr/bin/open and activates Finder over
              // everything else. He asked for a briefing, never for that, so
              // it is unprompted output and waits out the quiet period (C-D8);
              // the narration itself is unaffected.
              if (
                shouldOpenSupportingView
                && supportingView !== undefined
                && quietHoursGate.mayInterrupt(new Date())
              ) {
                void openSupportingView(supportingView, { automatic: true });
              }
              break;
            }
            case "segment_audio_ended":
              briefingAudioActive.current = false;
              setBriefingCoreState("thinking");
              break;
            case "run_completed":
              briefingNarrationStopped.current = true;
              briefingAudioActive.current = false;
              setBriefingCaption("");
              setBriefingCompleted(true);
              setBriefingCoreState("idle");
              // The channel he was watching, put back.
              //
              // `presentStories` tears down a live stream to give the rundown
              // the screen, and stores it here to bring back afterwards —
              // deliberately storing `null` during quiet hours so it does not
              // come back LOUD at 2am (C-D8). Nothing read the ref. Both arms
              // of that careful decision produced the same observable result,
              // which was that the stream was simply gone and he had to ask for
              // the channel again by name.
              resumeHeldChannel();
              scheduleBriefingExit();
              break;
            case "run_interrupted":
              briefingNarrationStopped.current = true;
              briefingAudioActive.current = false;
              setBriefingInterrupted(true);
              setBriefingCaption("");
              setBriefingCoreState("idle");
              // Interrupted counts. He cut the rundown off to get back to what
              // he was watching, so not restoring it is the worse answer.
              resumeHeldChannel();
              scheduleBriefingExit();
              break;
            case "run_failed":
              briefingNarrationStopped.current = true;
              briefingAudioActive.current = false;
              setBriefingCaption("");
              setBriefingCompleted(true);
              setBriefingError(event.message);
              setBriefingCoreState("error");
              scheduleBriefingExit();
              break;
          }
        },
      ).catch((error) => {
        if (requestSequence !== briefingRequestSequence.current) return;
        if (briefingNarrationStopped.current) return;
        briefingNarrationStopped.current = true;
        briefingAudioActive.current = false;
        setBriefingError(
          error instanceof Error
            ? error.message
            : "The visual briefing is ready, but narration is unavailable.",
        );
        setBriefingCompleted(true);
        setBriefingCoreState("error");
        scheduleBriefingExit();
      });
    } catch (error) {
      if (requestSequence !== briefingRequestSequence.current) return;
      briefingNarrationStopped.current = true;
      briefingAudioActive.current = false;
      setBriefingLoading(false);
      setBriefingPlan(null);
      setBriefingCoreState("error");
      setBriefingError(
        error instanceof Error
          ? error.message
          : "Eevee could not prepare the project briefing.",
      );
      scheduleBriefingExit();
    }
  }, [
    resumeHeldChannel,
    interruptBriefingNarration,
    loadProjectStatusBriefing,
    narrateBriefing,
    openSupportingView,
    scheduleBriefingExit,
  ]);

  useEffect(() => {
    const supportingViewsOpenedByThisMount = openedSupportingViews.current;
    return () => {
      briefingRequestSequence.current += 1;
      briefingNarrationStopped.current = true;
      briefingAudioActive.current = false;
      briefingPresentationPaused.current = false;
      supportingViewsOpenedByThisMount.clear();
      if (briefingExitTimer.current !== undefined) {
        window.clearTimeout(briefingExitTimer.current);
        briefingExitTimer.current = undefined;
      }
      interruptBriefingNarration("briefing_unmounted");
    };
  }, [interruptBriefingNarration]);

  const presentLocalPlan = useCallback((plan: PresentationPlan) => {
    setBriefingError(undefined);
    setBriefingInterrupted(false);
    setBriefingCompleted(false);
    setBriefingCaption("");
    setBriefingSceneId(plan.scenes[0]?.id);
    setBriefingPlan(plan);
  }, []);

  // Travel-shaped requests get the glowing route map (HUD-STATE.md H-D3):
  // the owner's own destination phrase is geocoded on demand, and every map
  // node binds to that geocode evidence.
  const raiseRouteMap = useCallback(
    async (destination: string, announceFailure: boolean) => {
      if (!window.__TAURI__) return false;
      try {
        const geocode = await window.__TAURI__.core.invoke<GeocodeResponse>(
          "geocode_destination",
          { query: destination },
        );
        const plan = buildRouteMapPresentationPlan(
          destination,
          geocode,
          Date.now(),
        );
        if (plan) {
          presentLocalPlan(plan);
          return true;
        }
      } catch {
        // Fall through to the honest failure below.
      }
      if (announceFailure) {
        setBriefingError(
          "Eevee couldn't place that destination on the map.",
        );
      }
      return false;
    },
    [presentLocalPlan],
  );

  /**
   * Resolves a story's clip once per headline; concurrent and later callers
   * share the same in-flight promise, so a rundown's clips warm in parallel
   * and swaps are instant when narration reaches them.
   */
  /**
   * Tells the runtime what the owner is looking at.
   *
   * Fire-and-forget on purpose: a follow-up landing well is a nice-to-have,
   * and failing to record a topic must never interrupt the surface the owner
   * actually asked for. Passing no label clears it.
   */
  const reportActiveTopic = useCallback(
    (label: string | null, source: "briefing" | "map", reference?: string) => {
      if (!window.__TAURI__) return;
      void window.__TAURI__.core
        .invoke("set_active_topic", { label, source, reference: reference ?? null })
        .catch(() => undefined);
    },
    [],
  );

  /**
   * Says one line about a surface that has no narration of its own.
   *
   * Raising a surface used to be Eevee's entire answer: the command ladder
   * claims the utterance, no conversational turn starts, and she says nothing
   * at all while a map or a channel appears. For the rundown that is correct
   * — the rundown narrates itself — but for everything else it is the
   * walkie-talkie behaviour the owner asked to be rid of.
   *
   * The line is composed, never templated: a fixed "Here you go" would be
   * exactly the canned acknowledgement `eevee_core_instructions` bans. If
   * composition fails, she stays quiet rather than falling back to one.
   */
  // ── Floating widget wall ────────────────────────────────────────────
  const [hudWidgets, setHudWidgets] = useState<HudWidget[]>([]);
  /**
   * Mix the wall and give every anchored panel its launch point.
   *
   * Projection happens here, when the panels reach the screen, and never in
   * `gatherCoverage`: coverage is warmed whole segments ahead, and a point
   * projected then would be where that place sat before the camera moved.
   */
  const placeWall = useCallback(
    (widgets: readonly HudWidget[]): HudWidget[] =>
      withOrigins(interleaveByKind(widgets), projectOnMap, {
        width: window.innerWidth,
        height: window.innerHeight,
      }),
    [],
  );
  const openHudWidgets = useCallback(
    (incoming: HudWidget[], token: MiniWidgetCommitToken) => {
      if (
        incoming.length === 0
        || !miniWidgetCommitIsCurrent(
          miniWidgetDemand.current,
          token,
          Date.now(),
          ambientViewRef.current,
        )
      ) return false;
      const placed = placeWall(incoming);
      setHudWidgets((open) =>
        miniWidgetCommitIsCurrent(
          miniWidgetDemand.current,
          token,
          Date.now(),
          ambientViewRef.current,
        )
          ? openWidgets(open, placed)
          : open);
      return true;
    },
    [placeWall],
  );
  const closeAllHudWidgets = useCallback(() => {
    invalidateMiniWidgetWall(miniWidgetDemand.current);
    setHudWidgets([]);
    clipPageRef.current = null;
  }, []);
  const closeHudWidget = useCallback((id: string) => {
    invalidateMiniWidgetWall(miniWidgetDemand.current);
    setHudWidgets((open) => closeWidget(open, id));
  }, []);
  const closeAllMiniWidgets = useCallback(() => {
    closeAllHudWidgets();
    setChatWidgetOpen(false);
    setMusicWidgetOpen(false);
  }, [closeAllHudWidgets]);
  /**
   * Replace the wall with one story's coverage, launched from the map.
   *
   * The previous story's panels go rather than accumulate, so the wall tracks
   * the narration instead of becoming a pile of everything mentioned.
   *
   * The quiet period is consulted *here*, at the moment panels land, and not
   * once when the rundown was asked for: a briefing begun before eleven is
   * still opening fresh autoplaying footage well after it, and by then that
   * footage is light nobody asked for in a dark room. The silent panels — the
   * map, the articles, the notes — carry on, on exactly the reasoning that
   * keeps the breaking-news banner up while its spoken line waits (C-D8).
   */
  /**
   * The rolling channel that rides along with a rundown, once it resolves.
   *
   * Held in a ref rather than in the wall itself because the wall is REPLACED
   * per story — `openStoryWall` opens onto an empty set on purpose, so the
   * panels track the narration instead of piling up — and a live channel is
   * not coverage of any one headline. It belongs to the whole briefing, so it
   * survives the swap and is merged back in here.
   */
  const liveChannelWidgetRef = useRef<HudWidget | null>(null);
  const openStoryWall = useCallback(
    (widgets: readonly HudWidget[], token: MiniWidgetCommitToken) => {
      if (!miniWidgetCommitIsCurrent(
        miniWidgetDemand.current,
        token,
        Date.now(),
        ambientViewRef.current,
      )) return false;
      const live = liveChannelWidgetRef.current;
      const full = live === null || widgets.some((w) => w.id === live.id)
        ? widgets
        : [...widgets, live];
      const allowed = quietSafeWidgets(
        full,
        quietHoursGate.mayInterrupt(new Date()),
      );
      const placed = placeWall(allowed);
      setHudWidgets((open) =>
        miniWidgetCommitIsCurrent(
          miniWidgetDemand.current,
          token,
          Date.now(),
          ambientViewRef.current,
        )
          ? openWidgets([], placed)
          : open);
      return true;
    },
    [placeWall],
  );
  /**
   * Which subjects are expanded and how deep into their coverage we are.
   *
   * "Show me more" pages forward rather than piling on: the owner asked for
   * three at a time and then to be asked, and a wall that only ever grows
   * would hit the panel cap and start silently evicting the clips he was
   * looking at.
   */
  const clipPageRef = useRef<{ key: string; offset: number } | null>(null);
  /**
   * Coverage warmed ahead of the narration reaching a story.
   *
   * "Real time" is the whole requirement here: resolving a clip takes a
   * second or two of subprocess, so doing it when the segment starts means
   * the panels arrive after Eevee has finished talking about that story.
   * The rundown is known up front, so the work happens during the earlier
   * segments and the panels are already in hand when their turn comes.
   */
  const coverageAheadRef = useRef(new Map<string, HudWidget[]>());
  /**
   * The story whose coverage should take the wall and the camera the moment
   * it resolves.
   *
   * A claim rather than a queue: only one story is being talked about, so a
   * slower earlier lookup landing late must not pull the map back to a place
   * Eevee has already moved on from.
   */
  const awaitedCoverageRef = useRef<string | null>(null);
  /** The story whose coverage already owns the wall and the camera. */
  const shownCoverageRef = useRef<string | null>(null);

  /**
   * Resolves the first location a story actually names, or null.
   *
   * `locationCandidates` proposes; the real geocoder disposes. Candidates are
   * tried best-first and the first *confident* hit wins — a resolved name has
   * to correspond to what was asked for, or a surname becomes a village and
   * Eevee states it as where the event happened. Returning null is a
   * first-class outcome: no map beats a confidently wrong one, because the
   * owner has no way to catch the wrong one.
   */
  /**
   * Geocode one phrase, once, and remember the answer.
   *
   * The rundown geocodes constantly — every story proposes up to four
   * candidate places and every one of them is a round trip to Open-Meteo —
   * and the same phrases recur relentlessly inside a single briefing. The
   * cache is per-session: place names are short, the working set is a few
   * dozen strings a day, and the alternative is the camera waiting on a lookup
   * it already did ninety seconds ago.
   *
   * Failures are cached as `null` too. A phrase that is not a place will not
   * become one on the third attempt.
   */
  const geocodeCacheRef = useRef(new Map<string, GeocodedPlace | null>());
  const geocodeOnce = useCallback(
    async (phrase: string): Promise<GeocodedPlace | null> => {
      const key = phrase.trim().toLowerCase();
      if (key === "" || !window.__TAURI__) return null;
      const cached = geocodeCacheRef.current.get(key);
      if (cached !== undefined) return cached;
      let place: GeocodedPlace | null = null;
      try {
        const response = await window.__TAURI__.core.invoke<GeocodeResponse>(
          "geocode_destination",
          { query: phrase },
        );
        // The most prominent match, not whatever the geocoder ranked first —
        // see `mostProminentPlace` for the village in Missouri that taught
        // this lesson.
        place = mostProminentPlace(response.places);
      } catch {
        place = null;
      }
      geocodeCacheRef.current.set(key, place);
      return place;
    },
    [],
  );

  const resolveStoryPlace = useCallback(
    async (
      title: string,
      summary: string,
      scope: NewsScope | null = null,
    ): Promise<GeocodedPlace | null> => {
      if (!window.__TAURI__) return null;
      for (const candidate of locationCandidates(title, summary)) {
        const place = await geocodeOnce(candidate.phrase);
        if (place === null) continue;
        if (!isConfidentMatch(candidate.phrase, place.name)) continue;
        // Proposed, confirmed — and now checked against what he asked for.
        if (!placeIsInScope(place, scope)) continue;
        return place;
      }
      // Nothing inside the region resolved. Rather than leaving the globe
      // where it was — or flying it out of the region to a place the story
      // merely mentions — fall back to the region itself. He asked about the
      // United States; the United States is a true and useful answer to
      // "where is this", even when the particular street is unknown.
      if (scope !== null && scope.region !== null) {
        return await geocodeOnce(scope.region);
      }
      return null;
    },
    [geocodeOnce],
  );

  /**
   * Everything Eevee can find about a subject, on screen at once.
   *
   * The owner's ask, verbatim: pull up the place it happened, *and* more than
   * one clip, *and* more than one article — "as many as it needs". So this
   * fans out rather than picking a winner, and it fans out concurrently,
   * because a wall that assembles over eight seconds is a different (worse)
   * experience from one that appears.
   *
   * Fails loudly-but-quietly: anything that resolves gets a panel, anything
   * that does not is simply absent, and if *nothing* resolves the owner gets
   * a note panel saying so rather than an empty screen they have to
   * interpret. Never a placeholder that looks like a result.
   */
  /**
   * Resolve coverage for some subjects without touching the screen.
   *
   * Separate from opening it so the same work can be done *ahead* of when the
   * panels are needed — the briefing warms every story's coverage while it is
   * still narrating the first one, which is the only way the panels can be up
   * while Eevee is talking about that story rather than after.
   */
  const gatherCoverage = useCallback(
    async (
      subjects: {
        title: string;
        summary: string;
        source: string;
        /** The newsroom's own artwork, when the feed carried one. */
        image_url?: string;
        /** The article itself, so a picture can link back to its story. */
        article_url?: string;
      }[],
      topic: string | null,
      options: {
        page?: number;
        clipsPerSubject?: number;
        articlesPerSubject?: number;
        /** Overrides the search text; used when the owner named an angle. */
        query?: string;
        /**
         * What the owner scoped the request to, when he scoped it.
         *
         * Carried this far down because it decides where the *camera* goes: a
         * story about the United States that mentions Athens must resolve to
         * somewhere in the United States or to nowhere. See `placeIsInScope`.
         */
        scope?: NewsScope | null;
      } = {},
    ): Promise<HudWidget[]> => {
      if (subjects.length === 0) return [];
      const page = options.page ?? 0;
      const scope = options.scope ?? null;
      const CLIPS_PER_REQUEST = options.clipsPerSubject !== undefined
        ? options.clipsPerSubject * subjects.length
        : 3;
      // Fan out across every subject at once. Several stories each needing a
      // geocode and a clip search is exactly the case where doing it in
      // series turns "a wall appears" into "a wall assembles".
      const perSubject = await Promise.all(
        subjects.map(async (subject) => {
          const { title, summary } = subject;
          const clipBudget = Math.max(
            1,
            Math.floor(CLIPS_PER_REQUEST / subjects.length),
          );
          const [place, clips] = await Promise.all([
            resolveStoryPlace(title, summary, scope),
            window.__TAURI__
              ? window.__TAURI__.core
                  .invoke<StoryVideo[]>("find_story_videos", {
                    query: options.query ?? title,
                    topic,
                    limit: clipBudget,
                    offset: page * clipBudget,
                  })
                  .catch(() => [] as StoryVideo[])
              : Promise.resolve([] as StoryVideo[]),
          ]);
          return { subject, title, summary, place, clips };
        }),
      );

      const widgets: HudWidget[] = [];
      // Two stories about the same event return overlapping clips. The panel
      // id is the clip itself rather than story-plus-clip so the same footage
      // can never occupy two panels — which is what the owner saw.
      const seenClips = new Set<string>();
      const seenImages = new Set<string>();
      for (const { subject, title, place, clips } of perSubject) {
        const key = title.slice(0, 60).replace(/\W+/gu, "-").toLowerCase();
        // Every panel about this story carries where the story happened, so
        // the whole set can launch out of that point on the map when it
        // opens. Absent when nothing confirmed — an unanchored panel keeps
        // the plain entrance rather than flying out of a guess.
        const anchor = place === null
          ? {}
          : { anchor: { latitude: place.latitude, longitude: place.longitude } };

        if (place !== null) {
          widgets.push({
            kind: "map",
            id: `map-${key}`,
            title: place.name,
            subtitle: [place.admin1, place.country]
              .filter((part): part is string => Boolean(part))
              .join(", "),
            source: "OpenStreetMap",
            latitude: place.latitude,
            longitude: place.longitude,
            // How close depends on what kind of place it is: a country reads
            // as a country, a named district reads as streets.
            zoom: zoomForPlace(place),
            ...anchor,
          });
        }

        for (const [index, clip] of clips.entries()) {
          // A panel with no playable URL is a black rectangle that looks like
          // a bug; a clip that did not resolve is simply not shown.
          const streamUrl = clip.stream_url?.trim();
          if (streamUrl === undefined || streamUrl === "") continue;
          if (seenClips.has(clip.video_id)) continue;
          seenClips.add(clip.video_id);
          // Label the panel with the CLIP's identity, not the story's.
          //
          // This used to read `title` — the story headline — which asserts
          // that the clip *is* the story. It frequently is not: the relevance
          // gate is a single shared word (STORY_MIN_OVERLAP = 1), and when no
          // topic is supplied the topic gate is skipped entirely, so a search
          // for "Seattle shooting" can legitimately return "Seattle Seahawks —
          // full game highlights". Captioned with the headline, that reads to
          // the owner as footage of a shooting.
          //
          // The headline moves to the subtitle, prefixed, so the panel says
          // what it is playing AND why it is on screen. `clip.source` is the
          // constant "YouTube search" and is identical on every panel, so it
          // is only a fallback for an unnamed uploader.
          const clipTitle = clip.title?.trim();
          const clipChannel = clip.channel?.trim();
          widgets.push({
            kind: "video",
            id: `clip-${clip.video_id}`,
            title: clipTitle !== undefined && clipTitle !== ""
              ? clipTitle
              : `Clip ${index + 1} — ${title}`,
            subtitle: `On: ${title}`,
            source: clipChannel !== undefined && clipChannel !== ""
              ? clipChannel
              : clip.source,
            streamUrl,
            ...anchor,
          });
        }

        // The newsroom's own picture of this story.
        //
        // The owner asked for images on the wall and the data was already in
        // the process: every feed carries `media:thumbnail` or an enclosure,
        // `parse_rss_items` has always pulled it into `image_url`, and until
        // now nothing outside the news view's own layout ever read it. This is
        // the cheapest panel on the wall — no resolver subprocess, no decode —
        // and the one kind that is still honest at night.
        const artwork = subject.image_url?.trim();
        if (
          artwork !== undefined
          && /^https?:\/\//iu.test(artwork)
          && !seenImages.has(artwork)
        ) {
          seenImages.add(artwork);
          widgets.push({
            kind: "image",
            id: `image-${key}`,
            title,
            subtitle: subject.source,
            source: subject.source,
            imageUrl: artwork,
            ...(subject.article_url !== undefined
              ? { url: subject.article_url }
              : {}),
            ...anchor,
          });
        }

        // Related coverage out of the feed Eevee already holds — no extra
        // fetch, and every item carries the link the parser now reads.
        const articleBudget = options.articlesPerSubject
          ?? (subjects.length > 1 ? 1 : 3);
        for (const item of relatedArticles(ambient, title, articleBudget)) {
          widgets.push({
            kind: "article",
            id: `article-${item.story_id}`,
            title: item.title,
            subtitle: item.source,
            source: item.source,
            url: item.article_url ?? "",
            body: item.summary.trim() === ""
              ? "This newsroom filed a headline without a summary."
              : item.summary,
            published_at_unix_ms: item.published_at_unix_ms,
            ...anchor,
          });
          // ...and its picture, when it filed one. A second story's artwork is
          // a second angle on the same event, which is the point of the "also
          // see" panels in the first place.
          const relatedArt = item.image_url?.trim();
          if (
            relatedArt !== undefined
            && /^https?:\/\//iu.test(relatedArt)
            && !seenImages.has(relatedArt)
          ) {
            seenImages.add(relatedArt);
            widgets.push({
              kind: "image",
              id: `image-${item.story_id}`,
              title: item.title,
              subtitle: item.source,
              source: item.source,
              imageUrl: relatedArt,
              ...(item.article_url !== undefined
                ? { url: item.article_url }
                : {}),
              ...anchor,
            });
          }
        }
      }

      if (widgets.length === 0) {
        const title = subjects[0].title;
        const key = title.slice(0, 60).replace(/\W+/gu, "-").toLowerCase();
        widgets.push({
          kind: "note",
          id: `nothing-${key}`,
          title: "Nothing to pull up",
          source: "Eevee",
          lines: [
            `No place, clip, picture or related article resolved for "${title}".`,
            "The story names nowhere I could confirm on the map.",
          ],
        });
      }

      return interleaveByKind(widgets);
    },
    [ambient, resolveStoryPlace],
  );

  /** Gather coverage and put it on screen. */
  const expandTopic = useCallback(
    async (
      subjects: { title: string; summary: string; source: string }[],
      topic: string | null,
      page = 0,
      query?: string,
      token?: MiniWidgetCommitToken,
    ) => {
      const mixed = await gatherCoverage(subjects, topic, { page, query });
      if (
        token === undefined
        || !miniWidgetCommitIsCurrent(
          miniWidgetDemand.current,
          token,
          Date.now(),
          ambientViewRef.current,
        )
      ) return [];
      if (page > 0) {
        // A later page swaps the clips out rather than adding to them, which
        // is what "switch out the old clips for new ones" asks for — and it
        // keeps the wall from growing into its own eviction cap.
        const placed = placeWall(mixed);
        setHudWidgets((open) =>
          miniWidgetCommitIsCurrent(
            miniWidgetDemand.current,
            token,
            Date.now(),
            ambientViewRef.current,
          )
            ? openWidgets(closeWidgetsOfKind(open, "video"), placed)
            : open);
      } else {
        openHudWidgets(mixed, token);
      }
      return mixed;
    },
    [gatherCoverage, openHudWidgets, placeWall],
  );

  /**
   * Narrate the wall — what is on screen, in Eevee's own words.
   *
   * Given the actual panels rather than a summary, so she describes what the
   * owner is looking at instead of what was asked for: those differ whenever
   * a clip failed to resolve or a place could not be confirmed, and the
   * difference is exactly what he needs to hear. Composed, never templated,
   * for the same reason every other spoken line here is.
   */
  const narrateWall = useCallback(
    (widgets: HudWidget[], context: string) => {
      if (widgets.length === 0) return;
      const inventory = widgets.map((widget) => {
        switch (widget.kind) {
          case "map":
            return `- a map centred on ${widget.title}`
              + (widget.subtitle ? ` (${widget.subtitle})` : "");
          case "video":
            return `- a clip from ${widget.source ?? "an unnamed source"}:`
              + ` "${widget.title}"`;
          case "article":
            return `- an article from ${widget.source ?? "an unnamed source"}:`
              + ` "${widget.title}" — ${widget.body.slice(0, 220)}`;
          case "note":
            return `- a note: ${widget.lines.join(" ")}`;
        }
      });
      void generateUtilityText(
        [
          "Do not call tools. Reply with plain text only.",
          context,
          "These panels are now on the owner's screen:",
          ...inventory,
          "",
          "Narrate what he is looking at, in two to four spoken sentences.",
          "Name the place and say what the coverage actually shows — the"
            + " specific detail out of the article text, which newsrooms are"
            + " represented, what differs between them if anything does.",
          "If a panel is a note saying something could not be found, say that"
            + " plainly rather than talking around it.",
          "No preamble, no listing them back mechanically, no offer of"
            + " further help, and nothing that would fit equally well in front"
            + " of any other set of panels.",
        ].join("\n"),
      )
        .then((line) => {
          const text = line.trim();
          if (text === "") return;
          return narrateBriefing(
            [{ id: "wall-narration", sceneId: "wall", text }],
            () => {},
          );
        })
        .catch(() => undefined);
    },
    [generateUtilityText, narrateBriefing],
  );

  const remarkOnSurface = useCallback(
    (prompt: string) => {
      void generateUtilityText(
        [
          "Do not call tools. Reply with plain text only.",
          prompt,
          "One short spoken sentence, in your own words. State what is on"
            + " screen and one specific thing about it worth knowing.",
          "No greeting, no offer of further help, no preamble, no sign-off,"
            + " and nothing that would fit equally well in front of any other"
            + " answer.",
        ].join("\n"),
      )
        .then((line) => {
          const text = line.trim();
          if (text === "") return;
          return narrateBriefing(
            [{ id: "surface-remark", sceneId: "surface", text }],
            () => {},
          );
        })
        .catch(() => undefined);
    },
    [generateUtilityText, narrateBriefing],
  );

  const lookupStoryClip = useCallback(
    (headline: string, topic: string | null): Promise<StoryVideo | null> => {
      // Keyed with the topic: the same headline under a different topic is a
      // different search, and must not reuse the other's clip.
      const key = `${topic ?? ""}::${headline}`;
      const cached = storyClipCache.current.get(key);
      // Resolved clip URLs are not durable. yt-dlp hands back a googlevideo
      // URL carrying an `expire=` parameter roughly six hours out, bound to
      // the requesting IP. The cache used to hold one forever, so in a long
      // session the pane would quietly drop to the ambient stream for that
      // headline and never recover — indistinguishable, from the outside,
      // from "Eevee stopped pulling clips". Entries age out well inside the
      // signature's lifetime; a re-resolve costs about a second.
      if (cached !== undefined) {
        if (Date.now() - cached.resolvedAtMs < STORY_CLIP_TTL_MS) {
          return cached.lookup;
        }
        storyClipCache.current.delete(key);
      }
      const lookup: Promise<StoryVideo | null> = window.__TAURI__
        ? window.__TAURI__.core
            .invoke<StoryVideo | null>("find_story_video", {
              query: headline,
              topic,
            })
            .then((found) => {
              // Only successes are cached: a miss (throttle, timeout) gets a
              // fresh attempt the next time the story comes up.
              if (found == null || found.stream_url == null) {
                storyClipCache.current.delete(key);
                return null;
              }
              return found;
            })
            .catch(() => {
              storyClipCache.current.delete(key);
              return null;
            })
        : Promise.resolve(null);
      storyClipCache.current.set(key, { lookup, resolvedAtMs: Date.now() });
      return lookup;
    },
    [],
  );

  const prefetchStoryClip = useCallback(
    (headline: string, topic: string | null) =>
      void lookupStoryClip(headline, topic),
    [lookupStoryClip],
  );

  /**
   * Puts footage of a specific story on the media pane. Best-effort: if no
   * clip is found the pane keeps the ambient stream rather than going blank.
   */
  const showStoryFootage = useCallback(
    async (headline: string, topic: string | null) => {
      const sequence = ++storyLookupSequence.current;
      setStoryHeadline(headline);
      storyHeadlineRef.current = headline;
      const found = await lookupStoryClip(headline, topic);
      // A newer story asked for footage while this lookup was in flight.
      if (storyLookupSequence.current !== sequence) return;
      setStoryVideo(found);
    },
    [lookupStoryClip],
  );

  // The map is the in-HUD reel scene (OpenFreeMap/Liberty regraded to the
  // owner's frames) everywhere, including the desktop. The Apple-native
  // MKMapKit pane — the eventual "replica of Apple Maps, only darker" — is
  // parked OFF: its pane presents and grades correctly in isolation, but
  // compositing it beneath Tauri's webview still renders no tiles in the
  // live window (see HUD-STATE.md H-D16). Flip this to re-enable that work.
  const NATIVE_MAP_ENABLED = false;
  const tauriNative =
    NATIVE_MAP_ENABLED &&
    typeof window !== "undefined" &&
    window.__TAURI__ !== undefined;

  /**
   * Hands the screen to the map, without deciding where it should look.
   *
   * Split out from `raiseMapSurface` because the news briefing now opens on
   * the map too, and it has no place to fly to until the first story's
   * location resolves — the surface has to be up while that is happening, or
   * the owner watches an empty pause instead of a globe.
   */
  const enterMapView = useCallback(() => {
    setViewEntering(true);
    ambientViewRef.current = "map";
    setAmbientView("map");
    // The drawer would cover the surface the owner just asked for.
    setIntelOpen(false);
    // Anything that raises the map without going through `raiseMapSurface` is
    // a briefing driving the camera between segments, and that already has a
    // voice; see `mapRemarkWantedRef`.
    mapRemarkWantedRef.current = false;
    window.setTimeout(() => setViewEntering(false), 700);
  }, []);

  /**
   * True while a place request the owner made himself is travelling.
   *
   * The confirmation is spoken on *arrival* rather than on geocode, because a
   * traverse now takes seconds out to the globe and back and a line delivered
   * at the start of it talks over the move it is describing. That delay is
   * exactly why this needs a flag: by the time the camera lands, the reason it
   * moved is no longer on the stack. Consumed once — a briefing that flies the
   * map between segments must not inherit a remark meant for a spoken request.
   */
  const mapRemarkWantedRef = useRef(false);

  /**
   * Eevee's line once the camera settles. Composed at the moment it is said,
   * like every other spoken line here — see `arrivalRemarkPrompt`.
   */
  const remarkOnMapArrival = useCallback(
    (arrival: MapArrival) => {
      const wanted = mapRemarkWantedRef.current;
      mapRemarkWantedRef.current = false;
      if (!wanted) return;
      // The map is already up and answering him; the voice on top of it is
      // the unprompted part, and the quiet window governs that.
      if (!quietHoursGate.mayInterrupt(new Date())) return;
      remarkOnSurface(arrivalRemarkPrompt(arrival));
    },
    [remarkOnSurface],
  );

  // A place request takes the screen the same way a news request does.
  const raiseMapSurface = useCallback(
    (query: string, options: { remark?: boolean } = {}) => {
      enterMapView();
      mapRemarkWantedRef.current = options.remark !== false;
      // Present Apple's pane immediately — wide over the Atlantic — so the
      // opening beat is already the real map; the camera flies the moment
      // the destination geocodes.
      if (tauriNative) {
        void window.__TAURI__?.core
          .invoke("native_map_present", {
            lat: 24,
            lon: -18,
            x: 0,
            y: 0,
            w: window.innerWidth,
            h: window.innerHeight,
          })
          .catch((e: unknown) => {
            console.error("[native_map] present failed:", e);
          });
      }
      void (async () => {
        const found = await mapGoTo(query);
        // The place on screen becomes the topic in play, so "how far is that
        // from the coast" resolves without the owner naming it again. Only on
        // a real geocode: a miss leaves the previous topic alone rather than
        // pointing follow-ups at a place Eevee never found.
        if (found !== null) {
          reportActiveTopic(found.name, "map", describePlace(found));
        }
        if (found !== null && tauriNative) {
          window.setTimeout(() => {
            void window.__TAURI__?.core
              .invoke("native_map_fly", {
                lat: found.latitude,
                lon: found.longitude,
              })
              .catch(() => {});
          }, 250);
        }
      })();
    },
    [enterMapView, mapGoTo, reportActiveTopic, tauriNative],
  );

  /**
   * Fly the map to the place a story's own coverage resolved.
   *
   * The place comes out of the panels rather than from a fresh lookup: the
   * map panel in a story's coverage is already the output of
   * `locationCandidates` proposing and the geocoder confirming, so re-running
   * that here would be a second extractor that can disagree with the panel
   * sitting on screen next to it.
   *
   * Returns false and moves nothing when the story named no place it could
   * confirm. That is the whole point — a briefing that flies to the wrong
   * continent between segments is worse than one that stays put, because the
   * owner has no way to catch it.
   */
  const flyMapToCoverage = useCallback(
    (widgets: readonly HudWidget[]): boolean => {
      // By coordinate, not by name — see `storyFlightTarget`.
      const target = storyFlightTarget(widgets);
      if (target === null) return false;
      void mapFlyTo(target);
      return true;
    },
    [mapFlyTo],
  );

  /**
   * Show coverage for a request that carries its own subject.
   *
   * The whole flow in one place: find current stories about what he actually
   * said, put the place on the map at a scale that suits how specific it is,
   * pull clips and articles for it, and narrate what came up.
   *
   * Every step is allowed to come up empty and the result still has to be
   * honest — no stories, no confirmable place and no clips is a real outcome
   * for an obscure request, and saying so is better than an empty screen or,
   * worse, a confident map of somewhere the story never mentioned.
   */
  const showCoverageFor = useCallback(
    async (
      request: CoverageRequest,
      query: string,
      token: MiniWidgetCommitToken,
    ) => {
      let subjects: { title: string; summary: string; source: string }[] = [];
      if (window.__TAURI__) {
        try {
          const items = await window.__TAURI__.core.invoke<AmbientNewsItem[]>(
            "find_topic_news",
            { topic: query },
          );
          subjects = topStoriesFromItems(items, 3).map((story) => ({
            title: story.title,
            summary: story.summary,
            source: story.source,
          }));
        } catch {
          // A feed failure is not a reason to abandon the request: the clip
          // search below stands on its own.
        }
      }
      // Nothing filed about it yet? Search on his own words rather than
      // giving up — the footage may exist before the wires catch up.
      if (subjects.length === 0) {
        subjects = [{ title: query, summary: request.angle, source: "" }];
      }

      clipPageRef.current = { key: query, offset: 0 };
      const widgets = await gatherCoverage(subjects, null, { query });
      if (!miniWidgetCommitIsCurrent(
        miniWidgetDemand.current,
        token,
        Date.now(),
        ambientViewRef.current,
      )) return [];

      // The place he named outranks anything inferred from a headline: he
      // said "Seattle", so the map goes to Seattle even if the top story
      // happens to mention somewhere else more prominently.
      let named: GeocodedPlace | null = null;
      if (request.place !== null && window.__TAURI__) {
        try {
          const response = await window.__TAURI__.core.invoke<GeocodeResponse>(
            "geocode_destination",
            { query: request.place },
          );
          const candidate = response.places[0];
          if (candidate && isConfidentMatch(request.place, candidate.name)) {
            named = candidate;
          }
        } catch {
          /* fall back to whatever the stories yielded */
        }
      }

      let wall = widgets;
      let commitToken = token;
      if (named !== null) {
        if (!miniWidgetCommitIsCurrent(
          miniWidgetDemand.current,
          commitToken,
          Date.now(),
          ambientViewRef.current,
        )) return [];
        const mapWidget: HudWidget = {
          kind: "map",
          id: `map-named-${named.name.toLowerCase().replace(/\W+/gu, "-")}`,
          title: named.name,
          subtitle: [named.admin1, named.country]
            .filter((part): part is string => Boolean(part))
            .join(", "),
          source: "OpenStreetMap",
          latitude: named.latitude,
          longitude: named.longitude,
          zoom: zoomForPlace(named),
        };
        wall = interleaveByKind([
          mapWidget,
          ...widgets.filter((widget) => widget.kind !== "map"),
        ]);
        // Take the surface there too, so the pinned panel and the big map
        // agree about where "there" is.
        raiseMapSurface(named.name);
        commitToken = retargetMiniWidgetCommit(commitToken, "map");
      }

      if (!miniWidgetCommitIsCurrent(
        miniWidgetDemand.current,
        commitToken,
        Date.now(),
        ambientViewRef.current,
      )) return [];
      const placed = placeWall(wall);
      setHudWidgets((open) =>
        miniWidgetCommitIsCurrent(
          miniWidgetDemand.current,
          commitToken,
          Date.now(),
          ambientViewRef.current,
        )
          ? openWidgets([], placed)
          : open);
      narrateWall(
        wall,
        `The owner asked: "${request.angle}". You searched for "${query}".`,
      );
      return wall;
    },
    [gatherCoverage, narrateWall, placeWall, raiseMapSurface],
  );

  // Eevee's own handle on the wall, kept current every render.
  //
  // Answers honestly. `showCoverageFor` returns the panels it opened, and a
  // wall consisting only of the "Nothing to pull up" note means nothing
  // resolved — no place, no footage, no related article. Reporting that as
  // shown would leave her saying "there you go" over an apology panel, so it
  // resolves false and she says the true thing instead.
  coverageRef.current = async (
    subject: string,
    angle: string | null,
    token: MiniWidgetCommitToken,
  ) => {
    const wall = await showCoverageFor(
      { place: null, angle: angle ?? subject },
      subject,
      token,
    );
    return wall.some((widget) => widget.kind !== "note");
  };

  // Her handles on the four surfaces the ladder used to own, kept current
  // every render for the same reason `coverageRef` is.
  surfaceActionsRef.current = {
    chatWidget: async (visible: boolean) => {
      if (!consumeMiniWidgetDemand(
        miniWidgetDemand.current,
        "chat",
        visible,
        Date.now(),
      )) return false;
      if (!visible) invalidateMiniWidgetWall(miniWidgetDemand.current);
      setChatWidgetOpen(visible);
      await new Promise<void>((resolve) => window.requestAnimationFrame(() =>
        window.requestAnimationFrame(() => resolve())));
      return Boolean(document.querySelector('[aria-label="Chat widget"]')) === visible;
    },
    musicWidget: async (visible: boolean) => {
      if (!consumeMiniWidgetDemand(
        miniWidgetDemand.current,
        "music",
        visible,
        Date.now(),
      )) return false;
      if (!visible) invalidateMiniWidgetWall(miniWidgetDemand.current);
      setMusicWidgetOpen(visible);
      await new Promise<void>((resolve) => window.requestAnimationFrame(() =>
        window.requestAnimationFrame(() => resolve())));
      return Boolean(document.querySelector('[aria-label="Spotify widget"]')) === visible;
    },
    camera: (mode: CameraMode) => startCamera(mode),
    mediaWall: async (channel: string | null) => {
      if (channel !== null) {
        // `tuneChannel` reports its own outcome to the surface and resolves
        // void either way, so the wall coming up is what is being confirmed
        // here — not that the named network was reachable. She learns that
        // second fact the same way the owner does, from the pane itself.
        await tuneChannel(channel);
        return true;
      }
      raiseNewsSurface(false, "media");
      return true;
    },
    route: (destination: string) => raiseRouteMap(destination, false),
    moreCoverage: async () => {
      // Pages the stories already on screen, which is what makes this
      // different from a fresh `show_coverage` search: `expandTopic` returns
      // sources it has not shown him yet, and offset zero is the first
      // expansion of a subject that has not been paged.
      const subjects = displayStoriesRef.current
        ?? (activeStoryRef.current !== null ? [activeStoryRef.current] : []);
      if (subjects.length === 0) return false;
      const token = claimMiniWidgetCommit(
        miniWidgetDemand.current,
        Date.now(),
        ambientViewRef.current,
      );
      if (token === null) return false;
      const key = subjects.map((story) => story.title).join("|");
      const current = clipPageRef.current;
      const page = current !== null && current.key === key ? current.offset + 1 : 0;
      clipPageRef.current = { key, offset: page };
      const widgets = await expandTopic(
        subjects,
        topicLabelRef.current,
        page,
        undefined,
        token,
      );
      // Nothing new is a real answer. Reporting "shown" over a wall that did
      // not change would have her say "there you go" about the same clips.
      return widgets.some((widget) => widget.kind === "video");
    },
    scopedNews: async (scope) => {
      const token = claimMiniWidgetCommit(
        miniWidgetDemand.current,
        Date.now(),
        ambientViewRef.current,
      );
      if (token === null) return false;
      // The gazetteer still resolves the region — it holds the demonyms, the
      // short forms and the states that make "Twin Falls, Idaho" satisfy a
      // United States filter, and one copy of that list is better than two.
      // What changed is that it is handed a place she named rather than an
      // English sentence it has to find one in.
      const resolved = parseNewsScope(scope.place ?? "");
      const section = scope.section === null
        ? null
        : NEWS_SECTIONS.find(
          (candidate) => candidate === scope.section!.trim().toUpperCase(),
        ) ?? null;
      await raiseScopedNews(
        {
          ...resolved,
          topic: scope.subject ?? resolved.topic,
          section: section ?? resolved.section,
        },
        true,
        "map",
        token,
      );
      return true;
    },
    /*
     * The unscoped rundown, on the map with its coverage — see `showNews`
     * for why this exists and what it replaced. `speak` is true because this
     * is only ever reached from a spoken ask.
     */
    generalNews: () => {
      // Nothing filed yet is a real outcome, and an empty globe is not an
      // answer to it. The old tour guarded the same case with `worthTouring`
      // — "raising a globe to spin to nowhere would be theatre" — and that
      // judgement outlives the tour.
      if (buildTopStories(ambientRef.current).length === 0) {
        crossfadeTo("news");
        return true;
      }
      const token = claimMiniWidgetCommit(
        miniWidgetDemand.current,
        Date.now(),
        ambientViewRef.current,
      );
      if (token === null) return false;
      raiseNewsSurface(true, "map", token);
      return true;
    },
    compose: (payload: unknown) => {
      // Refused rather than framed. `parseComposedSurface` returns null when
      // every panel was unreadable, and raising an empty surface over that
      // would report "shown" about a blank screen.
      const surface = parseComposedSurface(payload);
      if (surface === null) return false;
      setComposedSurface(surface);
      crossfadeTo("composed");
      return true;
    },
    schedule: () => {
      const plan = buildSchedulePresentationPlan(snapshot ?? null, Date.now());
      if (!plan) return false;
      presentLocalPlan(plan);
      return true;
    },
    projectStatus: async () => {
      await startProjectStatusBriefing();
      return true;
    },
    architecture: (graphId: string | null) => {
      if (graphId !== null && graphId !== architectureGraph.id) return false;
      crossfadeTo("architecture");
      return true;
    },
    workspace: (kind: PresentationWorkspace) => {
      if (kind === "status") {
        crossfadeTo("settings");
        return true;
      }
      setWorkspaceFocus(kind);
      crossfadeTo("workspaces");
      return true;
    },
    dismiss: () => {
      // Nothing up is not a failure to put something away, but reporting
      // "shown" for a no-op would be the lie the acknowledgement exists to
      // prevent.
      const hadMiniWidgets = hudWidgets.length > 0
        || chatWidgetOpen
        || musicWidgetOpen;
      if (ambientViewRef.current === "hub" && !hadMiniWidgets) return false;
      closeAllMiniWidgets();
      if (ambientViewRef.current === "hub") return true;
      interruptBriefingNarration("map_dismissed");
      crossfadeTo("hub");
      mapClear();
      return true;
    },
  };

  // Night watch (owner, 2026-08-07): during quiet hours the room goes black
  // — `body[data-night]` joins the dark-content scopes, startup screen
  // included — and her voice is withheld. A 30s clock is plenty: the flip
  // lands within half a minute of midnight and of 8am.
  const [nightActive, setNightActive] = useState(() => isNightWatch(new Date()));
  const [nightVoiceMuted, setNightVoiceMuted] = useState(() =>
    nightWatch.voiceMuted(new Date()),
  );
  const [ambientConsent, setAmbientConsent] =
    useState<AmbientConsentStatus | null>(null);
  const [ambientConsentAvailable, setAmbientConsentAvailable] = useState(
    () => typeof window !== "undefined" && window.__TAURI__ !== undefined,
  );
  const [ambientConsentBusy, setAmbientConsentBusy] = useState(false);
  const ambientConsentBusyRef = useRef(false);
  const [ambientConsentError, setAmbientConsentError] = useState<string | null>(
    null,
  );
  const [ambientListeningRequested, setAmbientListeningRequested] = useState(false);
  const [ambientListening, setAmbientListening] = useState<AmbientListeningSnapshot>({
    phase: "off",
    expiresAtUnixMs: null,
    error: null,
  });
  const ambientListeningController = useMemo(() => {
    const bridge = typeof window === "undefined" ? undefined : window.__TAURI__?.core;
    if (!bridge) return null;
    return new AmbientListeningController({
      invoke: (command, args) => bridge.invoke(command, args),
      onAddressedTurn: async (text) => {
        if (!await submitCommand(text)) {
          throw new Error("E.E.V.E. could not accept the addressed ambient turn.");
        }
      },
      onEmergencyPrompt: async (prompt) => {
        if (!await deliverEmergencyConfirmationPrompt(prompt)) {
          throw new Error("E.E.V.E. could not deliver the emergency confirmation prompt.");
        }
      },
      onInterruptionPrompt: (prompt) => deliverAmbientInterruptionPrompt(prompt),
      onInputChunk: observeAmbientBargeInput,
      onState: (snapshot) => {
        if (snapshot.phase !== "starting" && snapshot.phase !== "listening") {
          resetAmbientBargeInput();
        }
        setAmbientListening(snapshot);
      },
      log: (message) => {
        void bridge.invoke("js_log", { message }).catch(() => undefined);
      },
    });
  }, [
    deliverAmbientInterruptionPrompt,
    deliverEmergencyConfirmationPrompt,
    observeAmbientBargeInput,
    resetAmbientBargeInput,
    submitCommand,
  ]);
  ambientListeningControllerRef.current = ambientListeningController;

  useEffect(() => () => {
    ambientListeningController?.stop("ambient listening stopped with the desktop surface");
  }, [ambientListeningController]);

  useEffect(() => {
    const expiry = ambientConsent?.active
      ? ambientConsent.expiresAtUnixMs
      : null;
    const consentIsLive = expiry !== null && expiry > Date.now();
    if (!ambientListeningRequested || !consentIsLive || recording) {
      ambientListeningController?.stop(
        recording
          ? "ambient listening paused for an addressed voice session"
          : "ambient listening stopped outside active consent",
      );
      if (ambientListeningRequested && !consentIsLive) {
        setAmbientListeningRequested(false);
      }
      return;
    }
    ambientListeningController?.start(expiry);
  }, [
    ambientConsent,
    ambientListeningController,
    ambientListeningRequested,
    recording,
  ]);

  const startAmbientListening = useCallback(() => {
    const expiry = ambientConsent?.active
      ? ambientConsent.expiresAtUnixMs
      : null;
    setAmbientListeningRequested(true);
    if (expiry !== null) ambientListeningController?.start(expiry);
  }, [ambientConsent, ambientListeningController]);

  const stopAmbientListening = useCallback(() => {
    setAmbientListeningRequested(false);
    ambientListeningController?.stop("ambient listening stopped by Connor");
  }, [ambientListeningController]);

  const refreshSafetyControls = useCallback(async () => {
    const bridge = window.__TAURI__?.core;
    if (!bridge) {
      setSafetyControls(null);
      return;
    }
    setSafetyControls(
      await bridge.invoke<SafetyControlSnapshot>("safety_control_snapshot"),
    );
  }, []);

  useEffect(() => {
    const bridge = window.__TAURI__;
    if (!bridge || ambientView !== "settings") return;
    void refreshSafetyControls().catch(() => setSafetyControls(null));
    const updated = bridge.event.listen<SafetyControlSnapshot>(
      "safety-controls://updated",
      (event) => setSafetyControls(event.payload),
    );
    return () => {
      void updated.then((unlisten) => unlisten());
    };
  }, [ambientView, refreshSafetyControls]);

  const setMachineAccess = useCallback(async (enabled: boolean) => {
    const bridge = window.__TAURI__?.core;
    if (!bridge) throw new Error("The desktop runtime is unavailable.");
    setSafetyControls(await bridge.invoke<SafetyControlSnapshot>(
      "set_machine_access_enabled",
      { enabled },
    ));
  }, []);

  const pauseAllWorkFromControls = useCallback(async () => {
    if (!snapshot) throw new Error("The runtime has not reported yet.");
    await pauseAllGoalExecution(snapshot.snapshot_revision);
    await refreshSafetyControls();
  }, [pauseAllGoalExecution, refreshSafetyControls, snapshot]);

  const engageEmergencyShutdown = useCallback(async () => {
    const bridge = window.__TAURI__?.core;
    if (!bridge) throw new Error("The desktop runtime is unavailable.");
    await bridge.invoke("emergency_shutdown");
    await refreshSafetyControls();
  }, [refreshSafetyControls]);

  const clearEmergencyShutdownFromControls = useCallback(async () => {
    const bridge = window.__TAURI__?.core;
    if (!bridge) throw new Error("The desktop runtime is unavailable.");
    setSafetyControls(await bridge.invoke<SafetyControlSnapshot>(
      "clear_emergency_shutdown",
    ));
  }, []);

  const revokeAuthorizationFromControls = useCallback(async (
    authorizationId: string,
  ) => {
    const bridge = window.__TAURI__?.core;
    if (!bridge) throw new Error("The desktop runtime is unavailable.");
    await bridge.invoke("revoke_authorization", {
      authorizationId,
    });
  }, []);

  useEffect(() => {
    const bridge = window.__TAURI__;
    if (!bridge) return;
    const stop = (reason: string, includeAddressedMic: boolean) => {
      setAmbientListeningRequested(false);
      ambientListeningController?.stop(reason);
      if (includeAddressedMic && recording) void toggleVoiceCapture();
    };
    const ambient = bridge.event.listen("eevee://stop-ambient-listening", () => {
      stop("ambient listening stopped by the owner control plane", false);
    });
    const emergency = bridge.event.listen("eevee://emergency-shutdown", () => {
      stop("all microphone capture stopped by emergency shutdown", true);
    });
    return () => {
      void ambient.then((unlisten) => unlisten());
      void emergency.then((unlisten) => unlisten());
    };
  }, [ambientListeningController, recording, toggleVoiceCapture]);

  const refreshAmbientConsent = useCallback(async () => {
    if (ambientConsentBusyRef.current) return;
    const bridge = window.__TAURI__?.core;
    if (!bridge) {
      setAmbientConsentAvailable(false);
      setAmbientConsent(null);
      setAmbientConsentError(null);
      return;
    }
    setAmbientConsentAvailable(true);
    try {
      const next = await readAmbientConsent((command, args) =>
        bridge.invoke(command, args));
      setAmbientConsent(next);
      setAmbientConsentError(null);
    } catch (error) {
      setAmbientConsent(null);
      setAmbientConsentError(
        error instanceof Error ? error.message : String(error),
      );
    }
  }, []);

  const startAmbientConsent = useCallback(async (durationMs: number) => {
    if (ambientConsentBusyRef.current) return;
    const bridge = window.__TAURI__?.core;
    if (!bridge) {
      setAmbientConsentAvailable(false);
      setAmbientConsentError("The desktop runtime is unavailable.");
      return;
    }
    ambientConsentBusyRef.current = true;
    setAmbientConsentBusy(true);
    setAmbientConsentError(null);
    try {
      const next = await beginAmbientConsent(
        (command, args) => bridge.invoke(command, args),
        durationMs,
      );
      setAmbientConsent(next);
    } catch (error) {
      setAmbientConsentError(
        error instanceof Error ? error.message : String(error),
      );
    } finally {
      ambientConsentBusyRef.current = false;
      setAmbientConsentBusy(false);
    }
  }, []);

  const stopAmbientConsent = useCallback(async () => {
    if (ambientConsentBusyRef.current) return;
    const bridge = window.__TAURI__?.core;
    if (!bridge) {
      setAmbientConsentAvailable(false);
      setAmbientConsentError("The desktop runtime is unavailable.");
      return;
    }
    ambientConsentBusyRef.current = true;
    setAmbientConsentBusy(true);
    setAmbientConsentError(null);
    setAmbientListeningRequested(false);
    ambientListeningController?.stop(
      "ambient listening stopped before room-context consent was withdrawn",
    );
    try {
      const next = await withdrawAmbientConsent((command, args) =>
        bridge.invoke(command, args));
      setAmbientConsent(next);
    } catch (error) {
      setAmbientConsentError(
        error instanceof Error ? error.message : String(error),
      );
    } finally {
      ambientConsentBusyRef.current = false;
      setAmbientConsentBusy(false);
    }
  }, [ambientListeningController]);

  useEffect(() => {
    // Keep the backend receipt authoritative while the microphone is open,
    // even after Connor leaves Settings. A withdrawal from another channel
    // must close this renderer's tracks rather than waiting for the original
    // local expiry timer.
    if (ambientView !== "settings" && !ambientListeningRequested) return;
    void refreshAmbientConsent();
    const id = window.setInterval(() => {
      void refreshAmbientConsent();
    }, 30_000);
    return () => window.clearInterval(id);
  }, [ambientListeningRequested, ambientView, refreshAmbientConsent]);

  useEffect(() => {
    const tick = () => {
      const now = new Date();
      const night = isNightWatch(now);
      if (night) document.body.setAttribute("data-night", "");
      else document.body.removeAttribute("data-night");
      setNightActive(night);
      setNightVoiceMuted(nightWatch.voiceMuted(now));
    };
    tick();
    const id = window.setInterval(tick, 30_000);
    return () => {
      window.clearInterval(id);
      document.body.removeAttribute("data-night");
    };
  }, []);

  // The native pane lives outside the DOM, so leaving the map view must
  // take it down explicitly.
  useEffect(() => {
    if (ambientView === "map") return;
    void window.__TAURI__?.core.invoke("native_map_dismiss").catch(() => {});
  }, [ambientView]);

  // And entering it by ANY path must put it up. Only `raiseMapSurface`
  // presented the pane, so a dock or briefing entry showed chrome over a
  // void. Same wide Atlantic opening the place path uses; presenting twice
  // is a reframe, not a second view.
  useEffect(() => {
    if (ambientView !== "map" || !tauriNative) return;
    void window.__TAURI__?.core
      .invoke("native_map_present", {
        lat: 24,
        lon: -18,
        x: 0,
        y: 0,
        w: window.innerWidth,
        h: window.innerHeight,
      })
      .catch((e: unknown) => {
        console.error("[native_map] present on entry failed:", e);
      });
  }, [ambientView, tauriNative]);

  // A restaurant lookup is answered with a picture, not a paragraph.
  //
  // The owner asked for exactly this: "when it looks up food and restaurants
  // and stuff too, it can take me to the map with the location, show me
  // reviews, hours, etc." The lookup already returned ratings, hours and
  // coordinates; nothing carried them to the screen. The app emits
  // `eevee://places-found` after a successful search — see
  // `conversation_tools::surface_projection` — and this is the other end.
  //
  // Raising the map is safe to do unprompted for the reason the presentation
  // policy already gives about view changes: it is read-only and reversible,
  // and prompting for it would defeat the point of a map appearing while
  // Eevee is still saying the sentence that answers him.
  useEffect(() => {
    const bridge = window.__TAURI__;
    if (!bridge) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void bridge.event
      .listen<unknown>(PLACES_SURFACE_EVENT, (event) => {
        if (disposed) return;
        const surface = parsePlacesSurface(event.payload);
        if (surface === null) return;
        const pins = pinsFromPlaces(surface.places);
        // Nothing drawable. Leave whatever he was looking at alone rather than
        // replacing it with an empty map; Eevee still says what she found.
        if (pins.length === 0) return;
        setVenuePins(pins);
        // `enterMapView` rather than a bare view switch: it also suppresses the
        // arrival remark, which is right here because Eevee is already saying
        // the sentence that answers him — the map is the illustration, not a
        // second announcement.
        enterMapView();
      })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [enterMapView]);

  /** Raises the news view with a crossfade from whatever held the screen. */
  const enterNewsView = useCallback(() => {
    crossfadeTo("news");
    // The drawer would cover the surface the owner just asked for.
    setIntelOpen(false);
    // Check the footage resolver once per visit, and never block the rundown
    // on it — this is a label on the pane, not a gate. Without it a missing
    // yt-dlp and a genuine no-match render the same empty pane, so a broken
    // install is indistinguishable from a quiet news day.
    if (storyVideoHealthRef.current === null && window.__TAURI__) {
      storyVideoHealthRef.current = "pending";
      void window.__TAURI__.core
        .invoke<StoryVideoHealth>(STORY_VIDEO_HEALTH_COMMAND)
        .then((health) => {
          storyVideoHealthRef.current = health;
          setStoryVideoHealth(health);
        })
        .catch(() => {
          // The check itself failing is not evidence about the resolver;
          // claim nothing and let the pane fall back to its generic line.
          storyVideoHealthRef.current = null;
        });
    }
  }, [crossfadeTo]);

  /**
   * Put one story's coverage on the wall, and the camera over it.
   *
   * The camera moves first because the wall stamps its launch points off the
   * live camera: panels placed before the flight is under way grow out of
   * where that place sits on screen *now*, which for a globe is the country
   * itself and for a mid-rundown switch is the edge of the frame in the
   * direction it lies. Both read as coming from the place. Stamping after the
   * flight would put every panel in the middle of the screen instead.
   */
  const revealStoryCoverage = useCallback(
    (
      title: string,
      widgets: readonly HudWidget[],
      surface: BriefingSurface,
      token: MiniWidgetCommitToken,
    ) => {
      if (widgets.length === 0) return;
      if (!miniWidgetCommitIsCurrent(
        miniWidgetDemand.current,
        token,
        Date.now(),
        ambientViewRef.current,
      )) return;
      // A story's segments — its line and its detail line — all carry the
      // same index, so this is reached more than once per story. Re-flying to
      // the place the camera is already over would restart the arc in the
      // middle of the sentence about it.
      if (shownCoverageRef.current === title) return;
      shownCoverageRef.current = title;
      if (surface === "map") flyMapToCoverage(widgets);
      openStoryWall(widgets, token);
    },
    [flyMapToCoverage, openStoryWall],
  );

  /**
   * Put one live channel on the wall beside the rundown.
   *
   * The owner asked for live streams in the same breath as articles, clips and
   * pictures. The resolver for them already existed and was only ever
   * reachable by asking for the broadcast wall by name — so a briefing, the
   * thing most likely to want a rolling channel next to it, never had one.
   *
   * Resolved once per rundown, not once per story: it is a channel, not
   * coverage of a headline, and every resolution is a yt-dlp subprocess.
   * Silent about failure, because a channel that will not resolve is not what
   * the owner asked about — the rundown is.
   */
  const resolveLiveChannelWidget = useCallback(
    async (scope: NewsScope | null, token: MiniWidgetCommitToken) => {
      liveChannelWidgetRef.current = null;
      if (!window.__TAURI__) return;
      // Footage is the loud half of a wall and a rolling channel is the
      // loudest thing on it. The same rule the rest of the wall follows.
      if (!quietHoursGate.mayInterrupt(new Date())) return;
      const channel = liveChannelForScope(scope);
      try {
        const stream = await window.__TAURI__.core.invoke<ChannelStream | null>(
          "find_channel_stream",
          { channel },
        );
        if (!miniWidgetCommitIsCurrent(
          miniWidgetDemand.current,
          token,
          Date.now(),
          ambientViewRef.current,
        )) return;
        if (stream === null || stream.stream_url.trim() === "") return;
        const widget: HudWidget = {
          kind: "video",
          id: `live-${stream.channel.toLowerCase().replace(/\W+/gu, "-")}`,
          title: stream.stream_label,
          subtitle: "Rolling coverage",
          source: stream.source,
          streamUrl: stream.stream_url,
          live: true,
        };
        liveChannelWidgetRef.current = widget;
        // Add it to whatever is already up rather than replacing the wall: by
        // the time a stream resolves, the first story's panels are usually
        // already on screen and being talked about.
        openHudWidgets([widget], token);
      } catch {
        // Nothing reachable. The rundown stands on its own.
      }
    },
    [openHudWidgets],
  );

  /**
   * Shows and explains a rundown — the general top stories or a topic's.
   * Each story owns the screen while Eevee explains it: the map flies to
   * where it happened and its coverage takes the wall, and only then does she
   * move to the next one.
   *
   * The default surface is the map (owner direction): a briefing is a tour of
   * places, so the globe is the stage and the panels are the illustration.
   * The full-screen broadcast wall is `"media"`, and reaching it now takes an
   * explicit ask — see `isMediaScreenIntent`.
   */
  const presentStories = useCallback(
    (
      stories: TopStoryView[],
      topic: string | null,
      speak: boolean,
      surface: BriefingSurface = "map",
      scope: NewsScope | null = null,
      wallToken?: MiniWidgetCommitToken,
    ) => {
      let commitToken = wallToken;
      if (surface === "map") {
        enterMapView();
        if (commitToken !== undefined) {
          commitToken = retargetMiniWidgetCommit(commitToken, "map");
        }
      } else enterNewsView();
      // The broadcast wall is its own composition and it is full-screen.
      //
      // Owner direction, 2026-08-02: "Fix the widget screens that show up when
      // I open the media feed — it should only show up when I ask, or when
      // Eevee deems it necessary." Every rundown gathered coverage and threw
      // the panel wall up over whatever surface was raised, so pressing the
      // broadcast dock item — a request to WATCH something — buried the thing
      // being watched under six floating panels.
      //
      // The panels belong to the globe, where they are the illustration for a
      // camera flight. On the media surface they are an interruption, and
      // anything that genuinely wants them there (an explicit "show me more",
      // a coverage request, Eevee's own `show_coverage` tool) opens them
      // through its own path and is unaffected by this.
      const wantsWall = surface === "map"
        && commitToken !== undefined
        && miniWidgetCommitIsCurrent(
          miniWidgetDemand.current,
          commitToken,
          Date.now(),
          ambientViewRef.current,
        );
      if (!wantsWall) closeAllHudWidgets();
      // A live channel the owner was watching yields the screen for the
      // rundown and comes back, with audio, when the narration ends — but that
      // audio is sound he did not ask for in that moment, so a quiet-hours
      // rundown lets the channel stay down rather than come back loud (C-D8).
      channelResumeRef.current = quietHoursGate.mayInterrupt(new Date())
        ? channelStreamRef.current
        : null;
      setChannelStream(null);
      setChannelPending(null);
      setTopicLabel(topic);
      setDisplayStories(stories);
      setActiveStory(stories[0] ?? null);
      if (stories[0]) void showStoryFootage(stories[0].title, topic);
      // Warm the rest of the rundown's clips in parallel so the pane swaps
      // the moment Eevee moves to the next story.
      for (const story of stories.slice(1)) {
        void prefetchStoryClip(story.title, topic);
      }
      // ...and warm the *supporting coverage* for every story on the same
      // principle. This is what makes the panels arrive while Eevee is still
      // talking about a story rather than after she has moved on: the work
      // happens now, during the lead and the first segment, and the segment
      // callback below only has to put already-resolved panels on screen.
      coverageAheadRef.current = new Map();
      // The rundown opens on its first story rather than on an empty globe:
      // whichever story is claimed here takes the wall and the camera the
      // instant its coverage resolves. That also covers the silent rundown
      // (the dock's, the dev harness's), where no segment callback ever runs.
      awaitedCoverageRef.current = stories[0]?.title ?? null;
      // A fresh rundown may lead with the story the last one ended on, and
      // the camera has been somewhere else since; it still has to fly back.
      shownCoverageRef.current = null;
      if (wantsWall) {
        for (const story of stories) {
          void gatherCoverage(
            [{
              title: story.title,
              summary: story.summary,
              source: story.source,
              image_url: story.image_url,
              article_url: story.article_url,
            }],
            topic,
            { clipsPerSubject: 2, articlesPerSubject: 1, scope },
          ).then((widgets) => {
            coverageAheadRef.current.set(story.title, widgets);
            if (awaitedCoverageRef.current !== story.title) return;
            awaitedCoverageRef.current = null;
            revealStoryCoverage(story.title, widgets, surface, commitToken!);
          }).catch(() => undefined);
        }
        // One live channel alongside the rundown, resolved once — see
        // `resolveLiveChannelWidget`.
        void resolveLiveChannelWidget(scope, commitToken!);
      }
      if (!speak || stories.length === 0) return;
      const thisRundown = ++rundownSequence.current;
      const narrate = (parsed: RundownReply | null) => {
        const segments = buildNewsNarrationSegments(
          stories,
          "news",
          parsed?.stories,
          parsed === null ? undefined : { open: parsed.open, close: parsed.close },
        );
        void narrateBriefing(segments, (event) => {
          if (event.type !== "segment_audio_started") return;
          // Matches the title, detail, and handoff lines alike, so the story
          // stays on screen for the whole time it is being explained.
          const match = /-story-(\d+)/u.exec(event.segmentId);
          if (!match) return;
          const story = stories[Number(match[1]) - 1];
          if (!story) return;
          setActiveStory(story);
          // The story being narrated right now IS the topic in play — a free,
          // exact signal that costs nothing to record and saves the owner
          // re-explaining what "that" meant a moment later.
          reportActiveTopic(story.title, "briefing", story.source);
          if (story.title !== storyHeadlineRef.current) {
            void showStoryFootage(story.title, topic);
          }
          // Supporting coverage for the story being spoken *now*: the camera
          // moves to where this one happened and its panels replace the
          // previous story's, so the screen keeps step with the sentence.
          // This is the one sync point — the footage swap above already rides
          // it, and a second timer would only be a second thing to drift.
          const warmed = coverageAheadRef.current.get(story.title);
          if (warmed !== undefined) {
            awaitedCoverageRef.current = null;
            if (commitToken !== undefined) {
              revealStoryCoverage(story.title, warmed, surface, commitToken);
            }
            return;
          }
          // Still resolving. Claim it instead of dropping it: coverage that
          // lands a second after its segment starts should still take the
          // screen, and claiming also stops an earlier story's late result
          // from yanking the camera backwards.
          awaitedCoverageRef.current = story.title;
        })
          .catch(() => undefined)
          .finally(() => {
            // Only the rundown that is still current gets to clear the
            // floor — a superseded one finishing late (or failing) must not
            // stomp on whatever the owner or Eevee already moved to.
            if (rundownSequence.current !== thisRundown) return;
            setActiveStory(null);
          });
      };
      // Eevee summarizes in her own words (wit included); the newsroom
      // blurbs are only the fallback when generation is unavailable.
      void generateUtilityText(buildRundownPrompt(stories, topic))
        .then((reply) => narrate(parseRundownReply(reply, stories.length)))
        .catch(() => narrate(null));
    },
    [
      closeAllHudWidgets,
      enterMapView,
      enterNewsView,
      gatherCoverage,
      generateUtilityText,
      reportActiveTopic,
      narrateBriefing,
      prefetchStoryClip,
      resolveLiveChannelWidget,
      revealStoryCoverage,
      showStoryFootage,
    ],
  );

  const raiseNewsSurface = useCallback(
    (
      speak: boolean,
      surface: BriefingSurface = "map",
      token?: MiniWidgetCommitToken,
    ) => {
      presentStories(buildTopStories(ambient), null, speak, surface, null, token);
    },
    [ambient, presentStories],
  );

  // DEV-only view control for visual review outside the Tauri shell, on the
  // same harness contract as setSnapshot: merged, never assigned wholesale,
  // and never present in a build.
  useEffect(() => {
    if (!import.meta.env.DEV) return;
    window.__EEVEE_DEV__ = {
      ...window.__EEVEE_DEV__,
      setView: (view) => {
        // The harness names the *view*, so "news" means the broadcast wall
        // here even though a spoken briefing no longer goes there.
        if (view === "news") raiseNewsSurface(false, "media");
        else crossfadeTo(view);
      },
      openMap: (query) => raiseMapSurface(query),
      openWidgets: (incoming: unknown[]) => openHudWidgets(
        incoming as HudWidget[],
        createMiniWidgetPreviewToken(ambientViewRef.current),
      ),
      // The *story* flight, which is a different path from `openMap`: the
      // camera flies by the coordinates coverage already confirmed, at the
      // scale that story was placed to, and the wall opens out of that point.
      // Exposed because it is the one beat of the briefing that cannot be
      // driven from outside the narration, and it is the beat the owner is
      // describing when he says "spins the globe, zooms in on the exact place".
      revealCoverage: (incoming: unknown[]) => {
        const widgets = incoming as HudWidget[];
        shownCoverageRef.current = null;
        revealStoryCoverage(
          `dev-${Date.now()}`,
          widgets,
          "map",
          createMiniWidgetPreviewToken("map"),
        );
      },
    } as NonNullable<Window["__EEVEE_DEV__"]>;
    return () => {
      if (window.__EEVEE_DEV__) {
        delete window.__EEVEE_DEV__.setView;
        delete window.__EEVEE_DEV__.openMap;
        delete window.__EEVEE_DEV__.openWidgets;
        delete window.__EEVEE_DEV__.revealCoverage;
      }
    };
  }, [crossfadeTo, raiseNewsSurface, raiseMapSurface, openHudWidgets, revealStoryCoverage]);

  // ── The newer HUD layer: dock, scenes, dial, away brief ──────────────
  // Presence is observed, not assumed: any live interaction stamps it, and
  // the return brief is built from the gap.
  useEffect(() => {
    if (recording || ambientView !== "sentinel") {
      lastPresentRef.current = Date.now();
    }
  }, [recording, ambientView, hudClockMs]);

  const awayBrief = useMemo(
    () =>
      buildAwayBrief({
        now_unix_ms: hudClockMs,
        last_present_unix_ms: lastPresentRef.current,
        snapshot: snapshot ?? null,
        ambient,
      }),
    [hudClockMs, snapshot, ambient],
  );

  const activeDockId: DockItemId =
    ambientView === "chat"
      ? "chat"
      : ambientView === "news"
        ? "broadcast"
        : ambientView === "camera"
          ? "camera"
          : ambientView === "map"
            ? "map"
            : ambientView === "cortex"
              ? "cortex"
              : ambientView === "crew"
                ? "crew"
                : ambientView === "audio"
                  ? "audio"
                  : ambientView === "today"
                    ? "today"
                    : ambientView === "calendar"
                      ? "calendar"
                      : ambientView === "ops"
                        ? "ops"
                        : ambientView === "memory"
                          ? "memory"
                          : ambientView === "architecture"
                            ? "architecture"
                            : ambientView === "workspaces"
                              ? "workspaces"
                            : ambientView === "settings"
                              ? "settings"
                              : "clock";

  /**
   * One presence reading for the shell itself, so the ambient bezel glow
   * brightens with Eevee's state on every view rather than only inside
   * the HUD (HUD-VISUAL-SPEC.md, "Ambient bezel").
   */
  const shellPresence = useMemo(
    () =>
      resolvePresence({
        snapshot: snapshot ?? null,
        state: activeState,
        connected: runtimeConnected,
        recording,
      }),
    [snapshot, activeState, runtimeConnected, recording],
  );
  const measuredDeskOrbPhase = deskCameraOrbPhase(deskCameraPhase);
  const orbPhase = ambientView === "sentinel"
    ? "hidden"
    : measuredDeskOrbPhase;
  /*
   * Gesture tracking is not a destination.
   *
   * This read `ambientView === "camera" && (...)`, which is right for the desk
   * camera — a thing to look at, so you have to be looking at it — and wrong
   * for gesture mode, whose entire purpose is to drive the surface you are
   * ALREADY on. Under that condition the overlay canvas never mounted, so
   * `startCamera("gesture")` threw "Gesture overlay is unavailable" before the
   * tracker could start: the second of the three things standing between him
   * and pinching the cortex around.
   */
  const cameraSurfaceActive = cameraMode === "gesture"
    ? camera !== "off"
    : ambientView === "camera" && deskCameraFeedIsVisible(deskCameraPhase);
  /** Gesture tracking running over some other surface: a corner feed, not a view. */
  const gesturePictureInPicture = cameraMode === "gesture"
    && camera !== "off"
    && gestureOverlay
    && ambientView !== "camera";

  const dockVariant = "tabs" as const;

  const dockItems = useMemo(
    () =>
      buildDock({
        variant: dockVariant,
        availability: {
          // The day surfaces and control rooms carry their own honest empty
          // states, so the tabs stay reachable before their first payload.
          today: true,
          calendar: true,
          ops: true,
          memory: true,
          architecture: true,
          workspaces: true,
          settings: true,
          chat: true,
          camera: true,
          // News/media and crew have honest full-screen empty states. A tab
          // remains reachable even before their first payload arrives.
          broadcast: true,
          // The map's resting state IS the globe — it is never "nothing", so
          // gating this on `mapPlace` made the dock's map icon permanently
          // dead until something else had already opened the map, which is
          // the one route that does not go through the dock. Owner report:
          // "I can't click on the map icon".
          map: true,
          away_brief: awayBrief.briefable,
          crew: true,
          dial: (snapshot?.tools ?? []).length > 0,
          // The audio widget exists now: `media_control_request` reaches the
          // same engine the model's media tool uses. It is offered whether or
          // not a player is open, because the panel's own honest-absence
          // state ("nothing is open") is the useful answer to that question
          // and a disabled icon is not.
          audio: true,
        },
        active: activeDockId,
        attention: {
          away_brief: awayBrief.attention_count,
          // Answers that came back while she had no chance to say them.
          crew: summarizeCrew(crewJobs).unheard,
        },
        reasons: {
          broadcast: "No ambient news or market data has arrived yet.",
          away_brief: "No reportable absence.",
          dial: "No tools are registered with the runtime.",
        },
      }),
    // `mapPlace` is gone from here with the gate that read it: the map is
    // always offered now, so this no longer has to recompute when the place
    // changes.
    [awayBrief, activeDockId, snapshot, crewJobs, dockVariant],
  );

  const radialMenu = useMemo(
    () => buildRadialMenu(snapshot?.tools ?? []),
    [snapshot?.tools],
  );

  /** Dock selection changes full-screen tabs; it never toggles mini widgets. */
  const selectWidget = useCallback(
    (id: DockItemId) => {
      const destination = dockSurfaceFor(id);
      // Tabs own the whole screen. A compact widget belongs only to the view
      // it was summoned over, and pending work from that view must never land
      // after the owner has moved elsewhere.
      if (destination !== null) closeAllMiniWidgets();
      switch (id) {
        case "broadcast":
          enterNewsView();
          break;
        case "chat":
          crossfadeTo("chat");
          break;
        case "camera":
          void startCamera("gesture");
          break;
        case "away_brief":
          // Show it, rather than navigating to a view that does not contain it.
          //
          // This was `crossfadeTo("hub")` — byte-identical to the `clock` case
          // above — so the badge lit up ("2 waiting on you"), he clicked it,
          // and landed on the hub with nothing shown. `AwayBrief`'s only render
          // site was inside `JarvisHud`, which mounts on the NEWS view, gated on
          // `briefable` — which can only become true on the SENTINEL view,
          // because every other view refreshes `lastPresentRef` on the 900ms
          // clock tick. The two conditions were mutually exclusive, so the
          // brief was assembled, counted, sorted and discarded every render and
          // could never appear.
          setAwayBriefOpen(true);
          break;
        case "dial":
          setDialOpen(true);
          break;
        default:
          {
            if (destination !== null) crossfadeTo(destination);
          }
          break;
      }
    },
    [closeAllMiniWidgets, crossfadeTo, enterNewsView, startCamera],
  );

  /**
   * The news, for exactly what he asked about.
   *
   * This replaces two separate paths that both got the owner's complaint wrong
   * in their own way. `raiseTopicNews` handed whatever noun phrase it found to
   * a free-text Google News *search*, which answers "united states" with every
   * story on earth that says those words — a Greek wildfire the State
   * Department commented on among them. `raiseNewsSurface` showed the ambient
   * feed, which is three fixed WORLD feeds and so, by construction, mostly not
   * about wherever he asked about.
   *
   * Now one function reads the sentence into a scope (`parseNewsScope`) and
   * the runtime picks the endpoint that already answers it — a country's own
   * edition, a subject section, a city's local feed — with the free-text
   * search only as the widest rung of a ladder. See `scoped_news_rungs`.
   *
   * The map goes up before the feed answers so the surface he asked for is
   * already there while the lookup runs, rather than after it.
   */
  const raiseScopedNews = useCallback(
    async (
      scope: NewsScope,
      speak: boolean,
      surface: BriefingSurface = "map",
      wallToken?: MiniWidgetCommitToken,
    ) => {
      if (
        wallToken !== undefined
        && !miniWidgetCommitIsCurrent(
          miniWidgetDemand.current,
          wallToken,
          Date.now(),
          ambientViewRef.current,
        )
      ) return;
      const label = describeNewsScope(scope);
      let commitToken = wallToken;
      if (surface === "map") {
        enterMapView();
        if (commitToken !== undefined) {
          commitToken = retargetMiniWidgetCommit(commitToken, "map");
        }
      }
      setTopicLabel(label);
      // Aim the still-hidden globe at the region while the feed is in flight.
      // The tiles for that part of the world are fetched during the round trip
      // rather than after it, which is most of what "the map is slow" actually
      // was on a scoped ask.
      if (scope.region !== null) void warmRegionTiles(scope.region);
      const fallback = () => {
        if (
          commitToken !== undefined
          && !miniWidgetCommitIsCurrent(
            miniWidgetDemand.current,
            commitToken,
            Date.now(),
            ambientViewRef.current,
          )
        ) return;
        // No runtime, or the lookup failed. The ambient feed is world-shaped,
        // but it is real and already in the process — better than an empty
        // globe and an apology.
        const stories = buildTopStories(ambient);
        if (stories.length === 0) {
          setBriefingError(
            label === null
              ? "Eevee couldn't reach a news feed right now."
              : `Eevee couldn't reach the news feed for “${label}.”`,
          );
          return;
        }
        presentStories(stories, label, speak, surface, scope, commitToken);
      };
      if (!window.__TAURI__) {
        fallback();
        return;
      }
      try {
        const items = await window.__TAURI__.core.invoke<AmbientNewsItem[]>(
          "find_scoped_news",
          { scope },
        );
        const stories = topStoriesFromItems(items);
        if (stories.length === 0) {
          // An honest empty is a real outcome for a narrow ask ("what's
          // happening in Kalamazoo") and saying so beats showing him world
          // headlines under his own question's label.
          setBriefingError(
            label === null
              ? "Eevee found no current stories."
              : `Eevee found no current stories about “${label}.”`,
          );
          return;
        }
        if (
          commitToken !== undefined
          && !miniWidgetCommitIsCurrent(
            miniWidgetDemand.current,
            commitToken,
            Date.now(),
            ambientViewRef.current,
          )
        ) return;
        presentStories(stories, label, speak, surface, scope, commitToken);
      } catch {
        fallback();
      }
    },
    [ambient, enterMapView, presentStories, warmRegionTiles],
  );

  /**
   * Tunes the pane to a live channel — a named network, or the resolver's
   * ladder for a bare "live news" ask. Honest while working and on failure.
   */
  const tuneChannel = useCallback(
    async (channel: string) => {
      enterNewsView();
      setActiveStory(null);
      setDisplayStories(null);
      setTopicLabel(null);
      setStoryVideo(null);
      setStoryHeadline(null);
      storyHeadlineRef.current = null;
      setChannelStream(null);
      setChannelPending(channel);
      if (!window.__TAURI__) {
        setChannelPending(null);
        return;
      }
      try {
        const stream = await window.__TAURI__.core.invoke<ChannelStream | null>(
          "find_channel_stream",
          { channel },
        );
        setChannelStream(stream ?? null);
        if (stream !== null) {
          remarkOnSurface(
            `You have just tuned the broadcast pane to ${stream.stream_label}`
              + ` (${stream.channel}) for the owner.`,
          );
        }
        if (stream === null) {
          setBriefingError(
            channel === "live news"
              ? "Eevee couldn't reach any live news stream right now."
              : `Eevee couldn't reach a live ${channel} stream right now.`,
          );
        }
      } catch {
        setChannelStream(null);
        setBriefingError("Eevee couldn't reach a live stream right now.");
      } finally {
        setChannelPending(null);
      }
    },
    [enterNewsView, remarkOnSurface],
  );

  // Keep the channel mirror current for narration callbacks.
  useEffect(() => {
    channelStreamRef.current = channelStream;
  }, [channelStream]);

  /**
   * Breaking news: the first snapshot only seeds what is already known, so
   * Eevee never announces the backlog as "breaking". After that, a recent
   * headline she has not shown yet raises a banner and, when she is not
   * mid-sentence, she says it out loud.
   */
  useEffect(() => {
    if (ambient === null) return;
    const seeded = seenHeadlines.current.size > 0;
    const found = seeded
      ? detectBreakingNews(ambient, seenHeadlines.current, Date.now())
      : null;
    for (const item of ambient.news.items) {
      seenHeadlines.current.add(item.title);
    }
    if (found === null) return;
    setBreaking(found);
    // The banner is silent, so it stays; the speech is the part that reaches a
    // dark bedroom, and no headline has ever been worth that (C-D8). At night
    // the story is recorded and read back in the morning instead.
    const now = new Date();
    if (!quietHoursGate.mayInterrupt(now)) {
      const item: DeferredNightItem = {
        // Keyed by headline rather than by tick: the ambient poll re-delivers
        // the same feed every fifteen seconds, and one story owes one line.
        id: deferredItemId("breaking", found.title),
        at_unix_ms: now.getTime(),
        text: found.title,
        source: found.source,
        // RSS. Eevee did not observe any of this, and the morning brief has
        // to say so.
        trust: "untrusted_external",
        disposition: "informational",
      };
      quietHoursGate.defer(now, item);
      // The gate's copy dies with the process, and the process does not survive
      // every night. This is the copy that does.
      persistDeferredNightItem(now, item);
      return;
    }
    if (!recording && activeStory === null) {
      // Her words, not the app's. `breakingNewsLine` composed the sentence —
      // "Breaking, from X: title." — and `narrateSegments` spoke that scaffold
      // verbatim, which made every breaking story sound identical: the exact
      // canned-line experience the owner named, on the line he hears most
      // often. The model now writes the sentence from the facts; the composed
      // scaffold survives only as the fallback when generation fails, because
      // reading a raw headline honestly beats staying silent about breaking
      // news.
      void (async () => {
        let line = "";
        try {
          line = (await generateUtilityText(
            `A story just crossed the breaking threshold. Source: ${found.source}. ` +
            `Headline: ${found.title}. Tell him, in one sentence of your own, ` +
            `that this just broke and what it is — name the source, keep the ` +
            `headline's facts exactly, add nothing you do not have.`,
          )).trim();
        } catch {
          line = "";
        }
        await narrateBriefing(
          [{ id: "breaking", sceneId: "news", text: line || breakingNewsLine(found) }],
          () => undefined,
          // She volunteered this. If she is already mid-sentence it is dropped
          // rather than stacked on top — this line arriving over the launch
          // greeting is the overlap the owner reported.
          { as: "ambient-news" },
        );
      })().catch(() => undefined);
    }
  }, [ambient, recording, activeStory, narrateBriefing, generateUtilityText]);

  /**
   * The night, recovered (C-D8).
   *
   * Keyed by the quiet period rather than by mount, so it runs once at start and
   * once more whenever the period rolls over — the two moments at which the
   * gate's in-memory log and the durable one can disagree.
   */
  const nightPeriodStartMs = quietPeriodStart(new Date(hudClockMs));
  useEffect(() => {
    void hydrateNightLog(nightPeriodStartMs);
  }, [nightPeriodStartMs]);

  /**
   * The morning debt (C-D8).
   *
   * Eight o'clock only stops the timer; what actually releases the night is the
   * owner opening the app, whenever that is. The gate hands the summary over at
   * most once per quiet period and returns null the rest of the time, so this
   * can ride the interface clock without ever repeating itself.
   */
  useEffect(() => {
    // No voice, no delivery: a plain-browser review must not consume a night it
    // has no way to speak.
    if (!window.__TAURI__) return;
    const now = new Date();
    const summary = quietHoursGate.peekSummary(now);
    if (summary === null) return;
    // `narrateSegments` resolves `false` for a run that failed or was replaced
    // and rejects only when there is no session at all, so the boolean carries
    // as much weight as the rejection. Committing on a bare resolve would
    // discard the night on exactly the speech failures the handshake exists for.
    let heard = false;
    // Her words, from the night's facts — not the sentences this file used to
    // hand her. `nightSummaryBrief` carries exactly what `nightSummarySegments`
    // would have said, as material rather than as a script, so the honesty and
    // brevity rules that decide the CONTENT are untouched and only the phrasing
    // moves to her.
    //
    // Falls back to the written segments when the model cannot be reached: a
    // morning where that call fails should still tell him what happened.
    void generateUtilityText(
      [
        "Do not call tools. Reply with plain text only.",
        nightSummaryBrief(summary),
        "No greeting, no sign-off, no offer of further help.",
      ].join("\n"),
    )
      .then((line) => {
        const spoken = line.trim();
        return spoken === ""
          ? nightSummarySegments(summary)
          : [{ id: "night-summary", sceneId: "night", text: spoken }];
      })
      .catch(() => nightSummarySegments(summary))
      .then((segments) => narrateBriefing(segments, (event) => {
      if (event.type === "run_completed") heard = true;
      // His own hand on it is delivery: he heard enough to stop her, and a
      // summary that starts over every 900ms until it is allowed to finish is
      // worse than one he cut short. Being superseded is not his act.
      if (event.type === "run_interrupted" && event.reason !== "superseded") heard = true;
    },
      // Unasked-for, like the breaking-news line: dropped rather than layered
      // if she is already speaking.
      { as: "night-summary" }))
      .then((completed) => {
        if (!completed && !heard) {
          quietHoursGate.releaseSummary();
          return;
        }
        quietHoursGate.commitSummary(now);
        clearNightLogStore(quietPeriodStart(now));
      })
      .catch(() => quietHoursGate.releaseSummary());
  }, [hudClockMs, narrateBriefing, generateUtilityText]);

  // Spoken intents mirror the typed ones. Assigned every render so the
  // handler sees current state through the stable session callback.
  useEffect(() => {
    ownerCommandRef.current = (text: string) => {
      // Closing the microphone is the one thing that must not go through her.
      //
      // Everything else that used to stand below this line is gone. What was
      // here was a ladder of twelve-plus regex branches — coverage, story
      // location, paging, follow-ups, news, travel, the media wall, the
      // schedule timeline — each of which read the owner's sentence, matched
      // it, raised a view and returned `true`. A claimed utterance never
      // started a conversational turn at all, and this file said so in its own
      // comment.
      //
      // That is the whole of the owner's "confined parameters" complaint. Say
      // "pull up the news" and it worked; say "what am I missing this morning"
      // and nothing happened, because the ladder had eaten the sentence and
      // the model never heard it. Two of the branches matched against literal
      // sentence sets — twenty phrasings for the schedule, nine for the status
      // briefing — so "what have I got on today" did nothing at all.
      //
      // Nothing was lost by deleting it. Every surface the ladder could raise
      // is now an action on `eevee.presentation.show_surface`, which means she
      // decides to raise it, out of the actual sentence, with everything she
      // knows about the moment. A pattern has to be told every phrasing in
      // advance. She does not.
      //
      // This one survives because it is a kill switch, not a request: routing
      // "stop listening" through a model round trip means she keeps listening
      // for the second and a half it takes her to decide to stop, which is
      // exactly what he is objecting to when he says it.
      if (isStopListeningIntent(text)) {
        if (recording) void toggleVoiceCapture();
        return true;
      }
      authorizeMiniWidgetDemand(
        miniWidgetDemand.current,
        Date.now(),
        requestedMiniWidgetKinds(text),
      );
      return false;
    };
  });

  /**
   * Open a headline in his own browser (owner, 2026-08-08: "I wanna be able to
   * click on the news articles to read more about it").
   *
   * Goes to the real browser rather than anywhere inside the app: the article
   * is somebody else's page, with somebody else's scripts on it, and the one
   * window Eevee has is Eevee. `openArticle` owns the check on the URL — see
   * that module for why it parses rather than prefix-matches.
   */
  /**
   * Hand an article to his real browser. The reader's LAST rung, not its
   * first: he corrected that on 2026-08-08 — "I don't want it to open the
   * browser, I want an interactive UI that shows me the details on every card
   * I click." This is the button for when the wire's own text is not enough.
   */
  const openStoryExternally = useCallback((url: string) => {
    const bridge = window.__TAURI__;
    // Outside the shell there is nothing to open with. Silent rather than
    // throwing out of a click handler.
    if (!bridge) return;
    void openArticle((command, args) => bridge.core.invoke(command, args), url)
      .then((opened) => {
        if (opened) return;
        // Worth a line: a refusal here is either a URL the guard rejected or a
        // capability that is not granted, and both look identical from the
        // outside — a button that does nothing when clicked.
        void bridge.core
          .invoke("js_log", { message: `could not open article: ${url}` })
          .catch(() => undefined);
      });
  }, []);

  /**
   * He clicked a headline. The right column becomes the story, and the screen
   * on the left goes looking for footage of it.
   *
   * `showStoryFootage` is the rundown's own clip resolver, reused rather than
   * duplicated: it already handles the lookup, the sequence guard against a
   * slow result landing after a newer click, and the not-found case.
   */
  const selectStory = useCallback((story: AmbientNewsItem) => {
    setOpenStory(story);
    void showStoryFootage(story.title, null);
    const bridge = window.__TAURI__;
    if (bridge) {
      void bridge.core.invoke("surface_command", {
        command: {
          command_id: `news-select-${Date.now()}`,
          surface_id: "surface.news",
          action: "SELECT",
          object_ids: [story.story_id],
          payload: {},
          issued_at_unix_ms: Date.now(),
        },
      }).catch(() => undefined);
    }
  }, [showStoryFootage]);

  const closeStory = useCallback(() => {
    setOpenStory(null);
    const bridge = window.__TAURI__;
    if (bridge) {
      void bridge.core.invoke("surface_command", {
        command: {
          command_id: `news-clear-selection-${Date.now()}`,
          surface_id: "surface.news",
          action: "SELECT",
          object_ids: [],
          payload: {},
          issued_at_unix_ms: Date.now(),
        },
      }).catch(() => undefined);
    }
  }, []);

  const submitOwnerCommand = useCallback(
    async (text: string): Promise<boolean> => {
      const widgetDemandGeneration = authorizeMiniWidgetDemand(
        miniWidgetDemand.current,
        Date.now(),
        requestedMiniWidgetKinds(text),
      );
      const sent = await submitCommand(text);
      if (!sent) {
        revokeMiniWidgetDemand(
          miniWidgetDemand.current,
          widgetDemandGeneration,
        );
      }
      return sent;
    },
    [submitCommand],
  );

  const onSubmit = async (event: FormEvent) => {
    event.preventDefault();
    const next = command.trim();
    if (!next) return;
    setCommand("");
    // The typed ladder stood here and mirrored the spoken one branch for
    // branch, on purpose — "so a typed request and a spoken one cannot
    // disagree about where the news belongs". That reasoning was right, and it
    // is why both are gone together: the way to keep them agreeing is for
    // neither of them to decide.
    //
    // Everything he types now reaches her, exactly as everything he says does.
    // She raises the surface, through the same tool, from the same judgment.
    const submissionSequence = ++commandSubmissionSequence.current;
    const sent = await submitOwnerCommand(next);
    if (!sent && commandSubmissionSequence.current === submissionSequence) {
      setCommand((current) => current.trim() ? current : next);
    }
  };

  return (
    <main
      className="eevee-shell"
      aria-label="Eevee personal intelligence interface"
      // The shell's ambient bezel glow and overlay weights key off which
      // surface owns the screen and how alive Eevee is right now.
      data-view={ambientView}
      data-presence={shellPresence.semantic}
      // Which choreography is in flight, so every surface animates to the
      // same move rather than each inventing one from its own flag.
      data-transit={transit ?? undefined}
      // The live-microphone flag: while he is talking, every ring on every
      // surface pulses with his voice (see eeveeRing.css).
      data-hearing={recording ? "true" : undefined}
      data-camera-mode={ambientView === "camera" ? cameraMode : undefined}
      data-camera-phase={cameraMode === "desk" && deskCameraPhase !== "idle"
        ? deskCameraPhase
        : undefined}
      data-orb-phase={orbPhase}
    >
      {/* The window's only handle. The native title bar is invisible
          (Overlay + hiddenTitle), so macOS never sees a drag: the webview
          owns every pixel and swallows the mousedown that would move the
          window. This strip gives the top edge back to the OS — Tauri's
          injected listener starts a native window drag when the mousedown
          target carries `data-tauri-drag-region`, and a double-click
          toggles zoom. Invisible by design; it must never grow chrome. */}
      <div
        className="window-drag-strip"
        data-tauri-drag-region
        aria-hidden="true"
      />
      {ambientView === "cortex" && (
        <div ref={sceneRoot} className="cortex-root" aria-hidden="true" />
      )}
      {/* A view she built for this moment. The only surface in the app whose
          content was not written by anyone here — see `composedSurface.ts`. */}
      {ambientView === "composed" && composedSurface !== null && (
        <ComposedSurfaceView surface={composedSurface} />
      )}

      {/* The room answering her ear (owner, 2026-08-05): "the blue hue you
          see … that surrounds the background only lights up when it hears you
          talking". Drawn before the wash so it is the deepest thing in the
          shell — light on the walls, not a panel. Its level is written by the
          microphone meter, so it is real: silence leaves the canvas black. */}
      <div className="voice-room" aria-hidden="true" />
      <div className="scene-wash" aria-hidden="true" />
      {/* The ruler along the top edge — a row of short vertical ticks running
          the full width, which every reference frame that shows the top of
          the screen has (4, 6, 7 and the map frames) and which this build
          did not. It is the ground plane's own scale drawn on the bezel: the
          pitch is `--grid-cell`, so a tick stands on every vertical rule of
          the grid rather than beating against it. Shared chrome, so it sits
          out here with the wash rather than being restated per surface. */}
      <div className="frame-ticks" aria-hidden="true" />
      {/* The left-edge ruler is camera-only: cam_A.jpg runs a tick column
          down the left bezel of the desk-camera scene, and no other frame
          shows one. */}
      {ambientView === "camera" && (
        <div className="frame-side-ticks is-left" aria-hidden="true" />
      )}
      <svg
        className="persistent-frame-notch"
        viewBox="0 0 460 14"
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        <path d="M0 1H150L170 12H290L310 1H460" />
      </svg>
      {/* The move itself, drawn above the surfaces and below the chrome. It
          renders nothing at rest — every layer inside is driven purely by
          the shell's `data-transit`, so an idle cockpit pays for none of
          it. Two children because the two choreographies are two different
          pictures: rules that sweep, and a bloom that travels. */}
      <div className="transit-layer" aria-hidden="true">
        <span className="transit-sweep" />
        <span className="transit-bloom" />
      </div>
      <div className="overlay-scanlines" aria-hidden="true" />
      <div className="overlay-vignette" aria-hidden="true" />
      <div className="overlay-grain" aria-hidden="true" />

      {ambientView === "cortex" && (
        <CortexHud
          samples={cortexSamples}
          transcript={cortexTranscript}
          transcriptSpeaker={cortexSpeaker}
          transcriptLive={Boolean(streamingReply)}
        />
      )}

      {/* Kept mounted so a voice-raised camera request can prepare its stream
          without racing a just-created video element. There is intentionally
          no Camera tab; capture begins only after Eevee receives the request. */}
      <CameraSurface
        active={cameraSurfaceActive}
        mode={cameraMode}
        state={camera}
        videoRef={video}
        overlayRef={handOverlay}
        error={cameraError}
        ambient={ambient}
        entering={cameraMode === "desk"
          ? deskCameraPhase === "revealing"
          : ambientView === "camera" && viewEntering}
        concealing={cameraMode === "desk" && deskCameraPhase === "concealing"}
        pictureInPicture={gesturePictureInPicture}
        onRetry={() => void startCamera(cameraMode)}
      />

      {(ambientView === "sentinel" || leavingView === "sentinel") && (
        <SentinelFace
          leaving={leavingView === "sentinel" && ambientView !== "sentinel"}
          entering={ambientView === "sentinel" && viewEntering}
          snapshot={snapshot ?? null}
          state={activeState}
          connected={runtimeConnected}
          recording={recording}
          nowMs={hudClockMs}
          // The wire tag on the sleep face reads this. Without it, the tag
          // rendered "wire:absent" every night while the ambient feed was
          // perfectly alive — and `SentinelFace`'s own comment promises "every
          // value here is real". The two other faces were passed it; this one
          // was not.
          ambient={ambient}
          muted={micMuted}
          showOrb={false}
          face="sleep"
          onWake={() => {
            // A hand on the sleep face is the other deliberate opening (C-D8):
            // he is here, so the overnight hold is over and the morning summary
            // is owed. Presence never stands in for this — a machine left
            // running in an empty room reads as present all night.
            quietHoursGate.markOpened(Date.now());
            // The map is built the moment she wakes, not the moment he asks
            // for it, so a place request meets a live engine (owner, 2026-08-05).
            prewarmMapSurface();
            crossfadeTo("hub");
            if (!recording) void toggleVoiceCapture();
          }}
        />
      )}

      {(ambientView === "hub" || leavingView === "hub") && (
        <SentinelFace
          leaving={leavingView === "hub" && ambientView !== "hub"}
          entering={ambientView === "hub" && viewEntering}
          snapshot={snapshot ?? null}
          state={activeState}
          connected={runtimeConnected}
          recording={recording}
          nowMs={hudClockMs}
          face="awake"
          ambient={ambient}
          instruments={hubInstruments}
          muted={micMuted}
          showOrb={false}
          onToggleMute={toggleMicMute}
        />
      )}

      {/* The reel keeps the widget strip on the awake face and the map too
          (frames 2–6): the same bare icon row, centred along the bottom.
          The cortex is one of its tabs, so the strip rides that view too. */}
      {/* Gated on the live view alone, as the map and cortex are:
          `leavingView` only tracks the three faces that cross-fade into one
          another, and adding a fourth to it would change their choreography
          rather than this surface's. */}
      {ambientView === "audio" && (
        <MusicPanel
          entering={viewEntering}
          muted={micMuted}
          showOrb={false}
          onToggleMute={toggleMicMute}
          onExit={() => crossfadeTo("hub")}
        />
      )}

      {ambientView === "chat" && (
        <ChatSurface
          snapshot={snapshot ?? null}
          liveReply={streamingReply || briefingCaption || null}
          composing={composing}
          active={Boolean(streamingReply) || composing}
          entering={viewEntering}
          onSend={submitOwnerCommand}
          onStop={() => {
            interruptBriefingNarration("chat_stop");
            interruptCurrentOutput();
          }}
        />
      )}

      {ambientView === "crew" && (
        <div className="crew-surface" aria-label="Crew / Agents">
          <CrewSection
            jobs={crewJobs}
            nowUnixMs={hudClockMs}
            formatClock={formatHudClock}
          />
        </div>
      )}

      {ambientView === "today" && (
        <TodaySurface
          plan={todayPlan}
          nowUnixMs={hudClockMs}
          formatClock={formatHudClock}
          entering={viewEntering}
          onApprove={approveTodayPlan}
          onExit={() => crossfadeTo("hub")}
        />
      )}

      {ambientView === "calendar" && (
        <CalendarSurface
          agenda={calendarAgenda}
          nowUnixMs={hudClockMs}
          formatClock={formatHudClock}
          entering={viewEntering}
          onExit={() => crossfadeTo("hub")}
        />
      )}

      {ambientView === "ops" && (
        <OpsSurface
          jobs={crewJobs}
          nowUnixMs={hudClockMs}
          formatClock={formatHudClock}
          entering={viewEntering}
          onExit={() => crossfadeTo("hub")}
        />
      )}

      {ambientView === "memory" && (
        <MemoryRoomSurface
          records={memoryRecords}
          settings={memorySettings}
          entering={viewEntering}
          formatClock={formatHudClock}
          onExit={() => crossfadeTo("hub")}
        />
      )}

      {ambientView === "architecture" && (
        <ArchitectureSurface
          graph={architectureGraph}
          alternatives={EEVEE_ARCHITECTURE_ALTERNATIVES}
          onSelectNode={(nodeId) => {
            setArchitectureGraph((current) => ({
              ...current,
              selectedNodeIds: [nodeId],
              revision: current.revision + 1,
            }));
            void window.__TAURI__?.core
              .invoke<CoreArchitectureGraph>("architecture_edit", {
                graphId: architectureGraph.id,
                event: { event: "select", node_ids: [nodeId] },
              })
              .then((graph) => setArchitectureGraph(architectureGraphFromCore(graph)))
              .catch(() => undefined);
          }}
          onMoveNode={(nodeId, xMilli, yMilli) => {
            setArchitectureGraph((current) => ({
              ...current,
              nodes: current.nodes.map((node) =>
                node.id === nodeId ? { ...node, xMilli, yMilli } : node),
              revision: current.revision + 1,
              validationLevel: "conceptual",
              validationPassed: false,
            }));
            void window.__TAURI__?.core
              .invoke<CoreArchitectureGraph>("architecture_edit", {
                graphId: architectureGraph.id,
                event: {
                  event: "move_node",
                  node_id: nodeId,
                  x_milli: xMilli,
                  y_milli: yMilli,
                },
              })
              .then((graph) => setArchitectureGraph(architectureGraphFromCore(graph)))
              .catch(() => undefined);
          }}
          onChooseAlternative={(alternative) => {
            setArchitectureGraph({
              ...alternative,
              revision: architectureGraph.revision + 1,
              validationLevel: "conceptual",
              validationPassed: false,
            });
            void window.__TAURI__?.core
              .invoke<CoreArchitectureGraph>("architecture_choose_graph", {
                graphId: alternative.id,
              })
              .then((graph) => setArchitectureGraph(architectureGraphFromCore(graph)))
              .catch(() => undefined);
          }}
          onValidate={() => {
            setArchitectureGraph((current) => ({
              ...current,
              validationLevel: current.unresolvedConstraints === 0
                ? "statically_validated"
                : "conceptual",
              validationPassed: current.unresolvedConstraints === 0,
              revision: current.revision + 1,
            }));
            void window.__TAURI__?.core
              .invoke<{ graph: CoreArchitectureGraph }>("architecture_validate", {
                graphId: architectureGraph.id,
                level: "statically_validated",
              })
              .then(({ graph }) => setArchitectureGraph(architectureGraphFromCore(graph)))
              .catch(() => undefined);
          }}
          onDismiss={() => crossfadeTo("hub")}
        />
      )}

      {ambientView === "workspaces" && (
        <WorkspaceSurfaces
          initialWorkspace={workspaceFocus}
          onDismiss={() => crossfadeTo("hub")}
        />
      )}

      {ambientView === "settings" && (
        <ControlsSurface
          snapshot={snapshot ?? null}
          nightActive={nightActive}
          nightVoiceMuted={nightVoiceMuted}
          onFlipNightVoice={() =>
            setNightVoiceMuted(nightWatch.flipVoice(new Date()))}
          ambientConsentAvailable={ambientConsentAvailable}
          ambientConsent={ambientConsent}
          ambientConsentBusy={ambientConsentBusy}
          ambientConsentError={ambientConsentError}
          ambientListeningAvailable={ambientListeningController !== null && !recording}
          ambientListening={ambientListening}
          onBeginAmbientConsent={(durationMs) => {
            void startAmbientConsent(durationMs);
          }}
          onWithdrawAmbientConsent={() => {
            void stopAmbientConsent();
          }}
          onStartAmbientListening={startAmbientListening}
          onStopAmbientListening={stopAmbientListening}
          safety={safetyControls}
          onPauseAllWork={pauseAllWorkFromControls}
          onSetMachineAccess={setMachineAccess}
          onEmergencyShutdown={engageEmergencyShutdown}
          onClearEmergencyShutdown={clearEmergencyShutdownFromControls}
          onRevokeAuthorization={revokeAuthorizationFromControls}
          scheduling={scheduling}
          entering={viewEntering}
          nowUnixMs={hudClockMs}
          formatClock={formatHudClock}
          onExit={() => crossfadeTo("hub")}
        />
      )}

      {(ambientView === "hub"
        || ambientView === "map"
        || ambientView === "camera"
        || ambientView === "audio"
        || ambientView === "cortex"
        || ambientView === "chat"
        || ambientView === "news"
        || ambientView === "crew"
        || ambientView === "today"
        || ambientView === "calendar"
        || ambientView === "ops"
        || ambientView === "memory"
        || ambientView === "architecture"
        || ambientView === "workspaces"
        || ambientView === "settings") && (
        <HudDock
          items={dockItems}
          onSelect={selectWidget}
          variant="tabs"
        />
      )}

      {/* The reel's bottom-right command row rides every awake reel surface
          (dash_A, cam_A, orb_clock and the map frames all carry it), not the
          map alone. Sleep stays bare. */}
      {(ambientView === "map" ||
        ambientView === "hub" ||
        ambientView === "news" ||
        ambientView === "camera" ||
        ambientView === "audio") && (
        <div className="reel-command-bar" aria-label="Eevee commands">
          {/* Her night switch. Shown only while the watch is on; flipping it
              gives her voice back for THIS night only — the override expires
              with the quiet period (see nightWatch). */}
          {nightActive && (
            <button
              type="button"
              onClick={() => setNightVoiceMuted(nightWatch.flipVoice(new Date()))}
            >
              [night:{nightVoiceMuted ? "text-only" : "voice on"}]
            </button>
          )}
          <span>[reasoning:off]</span>
          <button type="button" onClick={() => void toggleVoiceCapture()}>
            [voiceover]
          </button>
          <button
            type="button"
            onClick={() => {
              if (window.__TAURI__) {
                void window.__TAURI__.core.invoke("submit_local_command", {
                  command: "start a new conversation",
                });
              } else {
                void submitCommand("start a new conversation");
              }
            }}
          >
            [new chat]
          </button>
          <button
            type="button"
            onClick={() => {
              if (recording) void toggleVoiceCapture();
              crossfadeTo("sentinel");
            }}
          >
            [sleep]
          </button>
        </div>
      )}

      {/* Deliberately outside the view switch: the owner asked for these to
          be reachable from anywhere in the UI, so every surface keeps its own
          composition and the panels float above all of them. */}
      {/* Everywhere except the sleep screen (owner direction): a wall of live
          video over a resting face defeats the point of it resting. The
          panels are kept, not closed, so they are still there on waking. */}
      {/* "While you were away", on whatever view he opened it from.
          Its only render site used to be inside `JarvisHud` (the news view),
          gated on a `briefable` that can only be true on the sentinel view — so
          the two conditions were mutually exclusive and it could never appear.
          Rendered here it is reachable from every view the dock is on. */}
      {awayBriefOpen && awayBrief != null && (
        <div
          className="hud-away-overlay"
          role="dialog"
          aria-label="While you were away"
          onClick={() => setAwayBriefOpen(false)}
        >
          <AwayBrief brief={awayBrief} formatClock={formatHudClock} />
        </div>
      )}

      {/* One DOM node for Eevee herself. The surfaces below and above this
          layer may swap, but the ring never unmounts, so its independent arc
          clocks do not restart and a view change reads as translation rather
          than a replacement. Floating widgets sit at z20 and can occlude it,
          exactly as the Spotify panel does in DXqzCjUiA-B. */}
      <div
        className={`persistent-eevee-orb is-${shellPresence.semantic} health-${shellPresence.health}`}
        role="status"
        aria-live="polite"
        aria-label={`Eevee status: ${shellPresence.label}. ${shellPresence.detail}`}
        data-semantic={shellPresence.semantic}
        data-health={shellPresence.health}
        data-phase={orbPhase}
        aria-hidden={orbPhase === "hidden" ? true : undefined}
      >
        <EeveeRing muted={micMuted} onToggleMute={toggleMicMute} />
      </div>

      {/* The clock she keeps for him: the next booked thing, ambiently
          present beside the orb on every awake surface. The spoken lead
          ("your 2:45 is in ten minutes") is the runtime's event-lead tick;
          this is the same fact standing quietly on screen the rest of the
          time. Suggestions never ride this chip — only booked facts. */}
      {ambientView !== "sentinel" && nextUpEvent !== null && (
        <button
          type="button"
          className="next-up-chip"
          aria-label={`Next on the calendar: ${nextUpEvent.title} ${startsInLabel(nextUpEvent, hudClockMs)}`}
          onClick={() => crossfadeTo("calendar")}
        >
          <span className="next-up-chip-label">Next</span>
          <span className="next-up-chip-title">{nextUpEvent.title}</span>
          <span className="next-up-chip-when">
            {formatHudClock(nextUpEvent.starts_at_unix_ms)}
            {" · "}
            {startsInLabel(nextUpEvent, hudClockMs)}
          </span>
        </button>
      )}

      {hudWidgets.length > 0 && ambientView !== "sentinel" && (
        <HudWidgetLayer
          widgets={hudWidgets}
          onClose={closeHudWidget}
          onCloseAll={closeAllHudWidgets}
        />
      )}

      <ReelWidgetLayer
        chatOpen={
          ambientView !== "sentinel"
          && ambientView !== "camera"
          && ambientView !== "chat"
          && chatWidgetOpen
        }
        musicOpen={
          ambientView !== "sentinel"
          && ambientView !== "camera"
          && ambientView !== "audio"
          && musicWidgetOpen
        }
        snapshot={snapshot ?? null}
        liveReply={streamingReply || briefingCaption || null}
        composing={composing}
        active={Boolean(streamingReply) || composing}
        onCloseChat={() => {
          invalidateMiniWidgetWall(miniWidgetDemand.current);
          setChatWidgetOpen(false);
        }}
        onCloseMusic={() => {
          invalidateMiniWidgetWall(miniWidgetDemand.current);
          setMusicWidgetOpen(false);
        }}
        onSend={submitOwnerCommand}
        onStop={() => {
          interruptBriefingNarration("chat_stop");
          interruptCurrentOutput();
        }}
      />

      {(ambientView === "news" || leavingView === "news") && (
        <JarvisHud
          muted={micMuted}
          showOrb={false}
          onToggleMute={toggleMicMute}
          leaving={leavingView === "news" && ambientView !== "news"}
          snapshot={snapshot ?? null}
          ambient={ambient}
          state={activeState}
          connected={runtimeConnected}
          recording={recording}
          nowMs={hudClockMs}
          entering={ambientView === "news" && viewEntering}
          channelStream={channelStream}
          channelPending={channelPending}
          storyVideo={storyVideo}
          storyHeadline={storyHeadline}
          storyVideoHealth={storyVideoHealth}
          stories={displayStories}
          topicLabel={topicLabel}
          activeStory={activeStory}
          breaking={breaking}
          narrationLine={streamingReply || briefingCaption || null}
          awayBrief={awayBrief}
          onExit={() => crossfadeTo("hub")}
          openStory={openStory}
          onSelectStory={selectStory}
          onCloseStory={closeStory}
          onOpenStoryExternally={openStoryExternally}
        />
      )}

      {dialOpen && (
        <div className="hud-dial-layer">
          <RadialMenu
            menu={radialMenu}
            onSelect={() => setDialOpen(false)}
          />
        </div>
      )}

      {ambientView === "map" && (
        <MapScene
          muted={micMuted}
          showOrb={false}
          onToggleMute={toggleMicMute}
          place={mapPlace}
          pois={mapPois}
          pins={venuePins}
          status={mapStatus}
          nativeFramed={tauriNative}
          onArrive={remarkOnMapArrival}
          onExit={() => {
            interruptBriefingNarration("map_dismissed");
            crossfadeTo("hub");
            mapClear();
            // Leaving the surface ends the answer that raised it. Keeping the
            // pins would put last night's restaurants on the next destination.
            setVenuePins([]);
          }}
        />
      )}



      {intelOpen && (
        <aside
          id="eevee-intel-drawer"
          className="intel-drawer glass-panel"
          aria-labelledby="intel-drawer-title"
        >
          <header className="drawer-header">
            <span>
              <small>Eevee. / INTEL</small>
              <strong id="intel-drawer-title">System</strong>
            </span>
            <button type="button" className="drawer-close" onClick={closeIntel} aria-label="Close system drawer">×</button>
          </header>

          <section className={`drawer-section drawer-status${runtimeIssue ? " has-error" : ""}`} aria-label="Current activity">
            <header className="drawer-section-heading">
              <span>{activeTask ? "Current activity" : "Status"}</span>
              <small>{liveTasks.length ? `${liveTasks.length} active` : STATE_COPY[activeState]}</small>
            </header>
            <p className="system-detail">{statusDetail}</p>
            <dl className="system-metrics">
              <div>
                <dt>Runtime</dt>
                <dd>{compactStatus(snapshot?.runtime_status, "Boot")}</dd>
              </div>
              <div>
                <dt>Kernel</dt>
                <dd>{compactStatus(snapshot?.kernel_status, "Wait")}</dd>
              </div>
              <div>
                <dt>Events</dt>
                <dd>{snapshot?.event_count ?? 0}</dd>
              </div>
            </dl>
          </section>

          <SystemStatusSection status={snapshot?.system_status} />

          <EmergencyFallbackSection />

          <section className="drawer-section" aria-label="Project briefing">
            <header className="drawer-section-heading">
              <span>Project briefing</span>
              <small>
                {briefingLoading
                  ? "Preparing"
                  : briefingPlan
                    ? briefingCompleted || briefingInterrupted
                      ? "Closing"
                      : "Live"
                    : "Ready"}
              </small>
            </header>
            <div className="drawer-control-row">
              {briefingPlan ? (
                <>
                  <button
                    type="button"
                    className="drawer-control"
                    onClick={() => handleBriefingPauseChange(!briefingPaused)}
                    disabled={briefingCompleted || briefingInterrupted}
                  >
                    <strong>{briefingPaused ? "Resume visuals" : "Pause visuals"}</strong>
                  </button>
                  <button
                    type="button"
                    className="drawer-control"
                    onClick={dismissBriefing}
                  >
                    <strong>Dismiss briefing</strong>
                  </button>
                </>
              ) : (
                <button
                  type="button"
                  className="drawer-control"
                  onClick={() => {
                    setIntelOpen(false);
                    void startProjectStatusBriefing();
                  }}
                  disabled={briefingLoading}
                >
                  <strong>{briefingLoading ? "Preparing…" : "Begin briefing"}</strong>
                </button>
              )}
            </div>
          </section>

          <GoalExecutionSection
            goals={goals}
            approvals={approvals}
            onStartGoal={startPlannedGoal}
            onInspectRuntime={startRuntimeInspectionGoal}
            onCancel={cancelGoalExecution}
            onPause={pauseGoalExecution}
            onPauseAll={pauseAllGoalExecution}
            onReprioritize={reprioritizeGoalExecution}
            onResume={resumeGoalExecution}
            onResumeAll={resumeAllGoalExecution}
            snapshotRevision={runtimeSnapshot?.snapshot_revision ?? 0}
          />

          <AgentExecutionSection
            executions={snapshot?.agent_executions ?? []}
            onInspectRuntime={startRuntimeInspectionAgent}
          />

          <ToolActivitySection activity={snapshot?.tool_activity ?? []} />
          <TrailSection
            trail={ownerTrail.trail}
            failure={ownerTrail.failure}
            routine={ownerTrail.routine}
            onToggleRoutine={ownerTrail.toggleRoutine}
            nowUnixMs={Date.now()}
          />

          <SchedulingSection
            scheduling={scheduling}
            disabled={!snapshot}
            onCreateSafeHealthSchedule={async () => {
              if (!snapshot) return;
              await createSafeHealthSchedule(snapshot.snapshot_revision);
            }}
            onCancelSchedule={async (scheduleId) => {
              if (!snapshot) return;
              await cancelSchedule(scheduleId, snapshot.snapshot_revision);
            }}
            onCancelJob={async (jobId) => {
              if (!snapshot) return;
              await cancelScheduledJob(jobId, snapshot.snapshot_revision);
            }}
          />

          <AnalyticsSection
            summary={analytics}
            disabled={!snapshot}
            onRefreshLocal={async () => {
              if (!snapshot) return;
              await refreshLocalAnalytics(snapshot.snapshot_revision);
            }}
          />

          <RecommendationSection
            recommendations={recommendations}
            evaluation={recommendationEvaluation}
            proactivity={recommendationProactivity}
            disabled={!snapshot}
            onProactivityChange={async (proactivity) => {
              if (!snapshot) return;
              await setRecommendationProactivity(
                proactivity,
                snapshot.snapshot_revision,
              );
            }}
            onAccept={async (recommendationId) => {
              if (!snapshot) return;
              await setRecommendationDisposition(
                recommendationId,
                "accept",
                snapshot.snapshot_revision,
              );
            }}
            onReject={async (recommendationId) => {
              if (!snapshot) return;
              await setRecommendationDisposition(
                recommendationId,
                "reject",
                snapshot.snapshot_revision,
              );
            }}
            onDismiss={async (recommendationId) => {
              if (!snapshot) return;
              await setRecommendationDisposition(
                recommendationId,
                "dismiss",
                snapshot.snapshot_revision,
              );
            }}
            onExecute={async (recommendationId) => {
              if (!snapshot) return;
              await executeRecommendation(
                recommendationId,
                snapshot.snapshot_revision,
              );
            }}
            onShowEvidence={async (recommendationId) => {
              if (!snapshot) return;
              await presentRecommendationEvidence(
                recommendationId,
                snapshot.snapshot_revision,
              );
            }}
          />

          <MemorySection
            memories={memoryRecords}
            settings={memorySettings}
            disabled={!snapshot}
            onSettingsChange={async (settings) => {
              if (!snapshot) return;
              await updateOwnerMemorySettings(
                settings,
                snapshot.snapshot_revision,
              );
            }}
            onMutate={async (
              memoryId,
              action,
              correctionContent,
              reason,
            ) => {
              if (!snapshot) return;
              await mutateMemoryRecord(
                memoryId,
                action,
                snapshot.snapshot_revision,
                correctionContent,
                reason,
              );
            }}
          />

          <section className="drawer-section" aria-label="Recent conversation">
            <header className="drawer-section-heading">
              <span>Recent</span>
              <small>{messages.length || "Clear"}</small>
            </header>
            {messages.length ? (
              <div className="conversation-list">
                {messages.map((message) => {
                  const fromUser = message.entry_type === "user";
                  return (
                    <article key={message.id} className={fromUser ? "conversation-entry from-user" : "conversation-entry from-eevee"}>
                      <span className="speaker-mark" aria-hidden="true">{fromUser ? "C" : "F"}</span>
                      <p>
                        <strong>{fromUser ? "You" : "Eevee"}</strong>
                        <span>{message.message}</span>
                      </p>
                    </article>
                  );
                })}
              </div>
            ) : (
              <p className="conversation-empty">Ready for your next request.</p>
            )}
          </section>

          <section className="drawer-section owner-navigation-settings" aria-label="Briefing navigation settings">
            <header className="drawer-section-heading">
              <span>Briefing view</span>
              <small>{ownerSettingsSaving ? "Saving" : "Owner"}</small>
            </header>
            <div className="owner-settings-list">
              <label className="owner-setting-row">
                <span>
                  <strong>Show supporting apps automatically</strong>
                  <small>Bring useful briefing context forward when needed.</small>
                </span>
                <input
                  type="checkbox"
                  checked={ownerSettings.show_supporting_apps_automatically}
                  disabled={!snapshot || ownerSettingsSaving}
                  onChange={(event) => void persistOwnerSettings({
                    show_supporting_apps_automatically: event.currentTarget.checked,
                  })}
                />
              </label>
              <label className="owner-setting-row">
                <span>
                  <strong>Ask before opening apps</strong>
                  <small>Require confirmation before Eevee opens another app.</small>
                </span>
                <input
                  type="checkbox"
                  checked={ownerSettings.ask_before_opening_apps}
                  disabled={!snapshot || ownerSettingsSaving}
                  onChange={(event) => void persistOwnerSettings({
                    ask_before_opening_apps: event.currentTarget.checked,
                  })}
                />
              </label>
              <label className="owner-setting-mode">
                <span>
                  <strong>Briefing display mode</strong>
                  <small>Choose how Eevee presents each briefing.</small>
                </span>
                <select
                  value={ownerSettings.briefing_display_mode}
                  disabled={!snapshot || ownerSettingsSaving}
                  onChange={(event) => void persistOwnerSettings({
                    briefing_display_mode: event.currentTarget.value as BriefingDisplayMode,
                  })}
                >
                  <option value="voice_only">Voice only</option>
                  <option value="guided">Guided</option>
                  <option value="workspace">Workspace</option>
                </select>
              </label>
            </div>
            {ownerSettingsError && (
              <p className="drawer-error" role="alert">{ownerSettingsError}</p>
            )}
          </section>

          <section className="drawer-section drawer-controls" aria-label="Scene controls">
            <header className="drawer-section-heading">
              <span>Controls</span>
            </header>
            <div className="drawer-control-row">
              <button type="button" className="drawer-icon-button" onClick={() => scene.current?.zoomOut()} aria-label="Zoom out" title="Zoom out">−</button>
              <button type="button" className="drawer-icon-button" onClick={() => scene.current?.zoomIn()} aria-label="Zoom in" title="Zoom in">+</button>
              <button type="button" className="drawer-icon-button" onClick={() => scene.current?.resetView()} aria-label="Recenter cortex" title="Recenter cortex">↺</button>
            </div>
            {cameraError && <p className="drawer-error">{cameraError}</p>}
          </section>

          <footer className="drawer-footer">
            <button type="button" className="drawer-footer-button" onClick={() => void refresh()}>
              <span aria-hidden="true">↻</span>
              <span><strong>Refresh</strong><small>Sync runtime</small></span>
            </button>
            <button
              type="button"
              className="drawer-footer-button"
              onClick={() => {
                apiKeyReturnFocus.current =
                  document.activeElement instanceof HTMLElement
                    ? document.activeElement
                    : intelButton.current;
                setIntelOpen(false);
                setApiKeySetupOpen(true);
              }}
            >
              <span className={apiKeyStatus === "ready" ? "connection-dot ready" : "connection-dot"} aria-hidden="true" />
              <span>
                <strong>Voice</strong>
                <small>{apiKeyStatus === "ready" ? "Connected" : "Setup needed"}</small>
              </span>
            </button>
            {import.meta.env.DEV && (
              <button type="button" className="drawer-icon-button" onClick={cycleVisualState} title="Cycle development states" aria-label="Cycle development state">S</button>
            )}
          </footer>
        </aside>
      )}

      {apiKeySetupOpen && (
        <form
          className="api-key-panel glass-panel"
          role="dialog"
          aria-labelledby="eevee-api-key-dialog-title"
          onSubmit={(event) => void saveApiKey(event)}
        >
          <header>
            <span className="panel-symbol" aria-hidden="true">⌁</span>
            <span>
              <strong id="eevee-api-key-dialog-title">Connect live tools</strong>
              <small>Stored in this Mac’s Keychain</small>
            </span>
          </header>
          <p>Eevee uses ElevenLabs for Scribe Realtime v2 transcription and its configured voice.</p>
          <label htmlFor="eevee-api-key">ElevenLabs API key</label>
          <input
            ref={apiKeyInput}
            id="eevee-api-key"
            type="password"
            value={apiKey}
            onChange={(event) => setApiKey(event.target.value)}
            placeholder="ElevenLabs key"
            autoComplete="off"
            spellCheck="false"
          />
          <div className="panel-actions">
            <button type="button" className="button-secondary" onClick={() => setApiKeySetupOpen(false)}>Cancel</button>
            <button type="submit" className="button-primary" disabled={!apiKey.trim() || apiKeyStatus === "saving"}>
              {apiKeyStatus === "saving" ? "Saving…" : "Save securely"}
            </button>
          </div>
          {apiKeyStatus === "error" && <small className="ui-error">The key could not be saved. Check it and try again.</small>}
        </form>
      )}

      {approval && (
        <section
          ref={approvalPanel}
          className="approval-panel glass-panel"
          role="alertdialog"
          aria-modal="true"
          aria-labelledby="eevee-approval-title"
          tabIndex={-1}
        >
          <header>
            <span className="approval-icon" aria-hidden="true">!</span>
            <span>
              <strong id="eevee-approval-title">Your approval is required</strong>
              <small>{approval.actor} · {approval.capability}</small>
            </span>
          </header>
          {approval.binding ? (
            <>
              <p><strong>Action:</strong> {approval.binding.proposed_action}</p>
              <p><strong>Consequence:</strong> {approval.binding.consequence}</p>
              <p><strong>Exact scope:</strong> {approval.binding.exact_scope}</p>
              {/*
                The literal command, patch or process identity. Rendered in a
                <pre> because these carry meaningful line breaks and leading
                whitespace, and a <p> would collapse a diff into one
                unreadable line — which is the same as showing nothing while
                appearing to show something.
              */}
              {approval.binding.detail?.map((section) => (
                <div className="approval-detail" key={section.heading}>
                  <span className="approval-detail-heading">{section.heading}</span>
                  <pre
                    className={`approval-detail-body approval-detail-${section.kind} ${
                      isVerbatim(section) ? "approval-detail-verbatim" : "approval-detail-wrapped"
                    }`}
                  >
                    {section.kind === "diff"
                      ? patchLines(section.body).map((line, index) => (
                          <span className={`patch-${line.role}`} key={`${index}-${line.text}`}>
                            {line.text}
                            {"\n"}
                          </span>
                        ))
                      : section.body}
                  </pre>
                </div>
              ))}
              <p>
                <strong>Authorization:</strong>{" "}
                {approvalAuthorizationLabel(approval.binding.authorization)}
              </p>
              <p>
                <strong>Expires:</strong>{" "}
                <time dateTime={new Date(approval.binding.expires_at_unix_ms).toISOString()}>
                  {new Date(approval.binding.expires_at_unix_ms).toLocaleString()}
                </time>
              </p>
            </>
          ) : (
            <p><strong>Scope:</strong> {approval.scope}</p>
          )}
          <p>{approval.reason}</p>
          <div className="panel-actions">
            <button
              ref={approvalDenyButton}
              type="button"
              className="button-secondary"
              onClick={() => void deny(approval.id)}
            >
              Deny
            </button>
            <button type="button" className="button-primary" onClick={() => void approve(approval.id)}>Approve</button>
          </div>
        </section>
      )}

      {briefingPlan &&
        ownerSettings.briefing_display_mode !== "voice_only" && (
          <div
            className={`briefing-layer is-${ownerSettings.briefing_display_mode}${
              ambientView === "news" ? " in-hud" : ""
            }`}
          >
            <SpatialBriefingStage
              plan={briefingPlan}
              narrationSceneId={briefingSceneId}
              narrationInterrupted={briefingInterrupted}
              completed={briefingCompleted}
              paused={briefingPaused}
              supportingViewPreferred={
                ownerSettings.show_supporting_apps_automatically
              }
              supportingViewReceipt={supportingViewReceipt}
              onInterruptSpeech={interruptBriefing}
              onOpenSupportingView={(request) => {
                void openSupportingView(request);
              }}
              onPauseChange={handleBriefingPauseChange}
              onDismiss={dismissBriefing}
              onSupportingViewPreferenceChange={(enabled) => {
                void persistOwnerSettings({
                  show_supporting_apps_automatically: enabled,
                });
              }}
              onStopGoal={(goalId, expectedRevision) => {
                void cancelGoalExecution(goalId, expectedRevision);
              }}
            />
            {briefingCaption && (
              <p className="briefing-caption" aria-live="polite">
                {briefingCaption}
              </p>
            )}
          </div>
        )}

      {briefingError && (
        <div className="briefing-alert" role="alert">
          <span aria-hidden="true">!</span>
          <strong>{briefingError}</strong>
          <button
            type="button"
            onClick={() => setBriefingError(undefined)}
            aria-label="Dismiss briefing error"
          >
            Dismiss
          </button>
        </div>
      )}

      {/* The sentinel is voice-woken (owner direction): no dock, no chrome.
          The chat tab owns its own composer.

          News joined them on 2026-08-07. The reel puts an "enter message…"
          line on frame 7 and this followed it, but the surface has since
          become a news wall — a screen and the headlines, nothing else — and
          a half-visible text field in the corner of it was the last piece of
          the old console still hanging around. His words: "there's still a
          'type here' box if you look carefully and I want that removed."
          Talking to her from the news page still works; it goes through her
          voice, or through the Chat tab, which is where a conversation now
          lives. */}
      {ambientView !== "sentinel"
        && ambientView !== "chat"
        && ambientView !== "news" && (
      <form className="command-dock" onSubmit={(event) => void onSubmit(event)}>
        <div className="command-line">
          <span className="command-pulse" aria-hidden="true"><i /></span>
          <label className="sr-only" htmlFor="eevee-command">Ask Eevee</label>
          <input
            ref={commandInput}
            id="eevee-command"
            value={command}
            onChange={(event) => setCommand(event.target.value)}
            // The reel's "enter message…" variant went with the news view's
            // copy of this field; the remaining views all use her own prompt.
            placeholder="Ask Eevee…"
            autoComplete="off"
            spellCheck="false"
          />
          <button
            type="button"
            className={recording ? "voice-button recording" : "voice-button"}
            onClick={() => void toggleVoiceCapture()}
            aria-pressed={recording}
            aria-label={recording ? "Stop listening" : "Start voice command"}
          >
            <span className="voice-wave" aria-hidden="true"><i /><i /><i /></span>
          </button>
          {briefingPlan && !briefingCompleted && !briefingInterrupted && (
            <button
              type="button"
              className="interrupt-button"
              onClick={interruptBriefing}
              aria-label="Interrupt briefing"
              title="Interrupt"
            >
              <span aria-hidden="true" />
            </button>
          )}
          <button
            ref={intelButton}
            type="button"
            className={intelOpen ? "system-button active" : "system-button"}
            onClick={toggleIntel}
            aria-expanded={intelOpen}
            aria-controls="eevee-intel-drawer"
            aria-label={
              intelOpen
                ? "Close system drawer"
                : attentionCount > 0
                  ? `Open system drawer, ${attentionCount} item${attentionCount === 1 ? "" : "s"} need attention`
                  : "Open system drawer"
            }
            title="System"
          >
            <span className="intel-glyph" aria-hidden="true"><i /><i /><i /></span>
            {attentionCount > 0 && (
              <span className="intel-attention-count" aria-hidden="true">
                {attentionCount > 99 ? "99+" : attentionCount}
              </span>
            )}
            {apiKeyStatus !== "ready" && <span className="intel-alert-dot" aria-hidden="true" />}
          </button>
        </div>
        <span className="sr-only" aria-live="polite">
          {briefingLoading ? "Preparing project briefing." : STATE_DESCRIPTIONS[activeState]}
        </span>
      </form>
      )}

      {debugOverlay && (
        <aside className="realtime-debug glass-panel" aria-label="Eevee Presence developer diagnostics">
          <strong>Claude voice · {realtime.state} · {realtime.phase}</strong>
          <span>{realtime.engine} · {realtime.transcriptionModel}</span>
          <span>{realtime.voiceId} · {realtime.ttsModel}</span>
          <span>{realtime.latencyMs ?? 0} ms latency</span>
          <span>Scribe VAD {realtime.speechStarts} start · {realtime.speechStops} stop</span>
          <span>Mic {realtime.microphoneSettings ?? "—"}</span>
          <span>Claude tools {realtime.toolCalls.slice(-3).join(" · ") || "—"}</span>
          {realtime.error && <span className="ui-error">{realtime.error}</span>}
        </aside>
      )}

      {/* The boot splash rides above everything, once per launch. */}
      <BootSplash />
    </main>
  );
}
