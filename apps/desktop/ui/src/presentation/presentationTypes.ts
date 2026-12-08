export const APPROVED_SCENE_TYPES = [
  "process_health",
  "goal_progress",
  "agent_graph",
  "evidence_card",
  "timeline",
  "route_map",
] as const;

export const APPROVED_SUPPORTING_RESOURCE_IDS = [
  "eevee_project_health_report",
] as const;

export type PresentationSceneType = (typeof APPROVED_SCENE_TYPES)[number];
export type SupportingResourceId =
  (typeof APPROVED_SUPPORTING_RESOURCE_IDS)[number];
export type VerificationState = "confirmed" | "unverified" | "rejected";
export type EvidenceBasis = "direct" | "inferred" | "unverified";
export type HealthState = "healthy" | "unhealthy" | "unknown";

export interface PresentationEvidence {
  id: string;
  kind: string;
  label: string;
  summary: string;
  verification: VerificationState;
  basis: EvidenceBasis;
  source: string;
  observedAt: string;
  fresh?: boolean;
  digest?: string;
  artifactAvailable: boolean;
}

export interface PresentationClaim {
  id: string;
  label: string;
  statement: string;
  verification: VerificationState;
  health: HealthState;
  evidenceIds: string[];
}

export interface ProcessHealthMetric {
  id: string;
  label: string;
  value: string;
  health: HealthState;
  claimId: string;
}

export interface GoalProgressStage {
  id: string;
  label: string;
  status: string;
  summary: string | null;
  claimId: string;
}

export interface AgentGraphNode {
  id: string;
  label: string;
  kind: "project" | "runtime" | "build" | "agent" | "task";
  status: string;
  claimId: string;
}

export interface AgentGraphEdge {
  id: string;
  fromNodeId: string;
  toNodeId: string;
  label: string;
  claimId: string;
}

interface SceneBase {
  id: string;
  title: string;
  claimIds: string[];
}

export interface ProcessHealthScene extends SceneBase {
  type: "process_health";
  data: {
    scope: "system" | "project";
    metrics: ProcessHealthMetric[];
  };
}

export interface GoalProgressScene extends SceneBase {
  type: "goal_progress";
  data: {
    goalId: string;
    revision: number | null;
    canCancel: boolean;
    objective: string;
    status: string;
    currentStep: string | null;
    completedSteps: number;
    totalSteps: number;
    stages: GoalProgressStage[];
  };
}

export interface AgentGraphScene extends SceneBase {
  type: "agent_graph";
  data: {
    nodes: AgentGraphNode[];
    edges: AgentGraphEdge[];
  };
}

export interface EvidenceCardScene extends SceneBase {
  type: "evidence_card";
  data: {
    evidenceIds: string[];
  };
}

/**
 * One dated item on a timeline. `atUnixMs` is null when the Runtime has no
 * scheduled time for it — the entry is still shown, marked unscheduled, rather
 * than given an invented time.
 */
export interface TimelineEntry {
  id: string;
  label: string;
  atUnixMs: number | null;
  status: string;
  /** True when the item cannot run without an explicit owner approval. */
  requiresApproval: boolean;
  consequence: string;
  claimId: string;
}

/**
 * The visual answer for schedule-shaped work. Time-ordered rather than
 * geographic: the Runtime holds real scheduled times, so a timeline can be
 * drawn entirely from observed state without inventing anything.
 */
export interface TimelineScene extends SceneBase {
  type: "timeline";
  data: {
    scope: "schedule";
    timezone: string;
    entries: TimelineEntry[];
  };
}

/**
 * One geocoded place on a route map. Coordinates come straight from the
 * geocoder's response; `region` is its admin1/country display text. Exactly
 * one place per scene carries `focus`, and it is the framing target.
 */
export interface RouteMapPlace {
  placeId: string;
  claimId: string;
  name: string;
  region: string;
  latitude: number;
  longitude: number;
  focus: boolean;
}

/**
 * The visual answer for travel-shaped requests. Every place is a geocoder
 * observation bound to a claim; the basemap underneath is public-domain
 * geometry that claims nothing about the request.
 */
export interface RouteMapScene extends SceneBase {
  type: "route_map";
  data: {
    query: string;
    places: RouteMapPlace[];
  };
}

export type PresentationScene =
  | ProcessHealthScene
  | GoalProgressScene
  | AgentGraphScene
  | EvidenceCardScene
  | TimelineScene
  | RouteMapScene;

export interface PresentationRelationship {
  id: string;
  fromSceneId: string;
  toSceneId: string;
  label: string;
  evidenceIds: string[];
}

export interface NarrationSegment {
  id: string;
  sceneId: string;
  text: string;
  claimIds: string[];
}

export interface SupportingViewRequest {
  id: string;
  sceneId: string;
  resourceId: SupportingResourceId;
  displayName: string;
  application: string;
  evidenceIds: string[];
}

export interface PresentationPlan {
  schemaVersion: 1;
  id: string;
  title: string;
  scopeLabel: string;
  /**
   * What kind of presentation this is, shown as the stage eyebrow. Defaults to
   * a project briefing so existing plans read unchanged.
   */
  kindLabel?: string;
  generatedAt: string;
  sourceRevision: number | null;
  evidence: PresentationEvidence[];
  claims: PresentationClaim[];
  scenes: PresentationScene[];
  relationships: PresentationRelationship[];
  narration: NarrationSegment[];
  supportingViews: SupportingViewRequest[];
}

type UnknownObject = Record<string, unknown>;

const forbiddenKeys = new Set([
  "html",
  "css",
  "javascript",
  "script",
  "shell",
  "command",
  "code",
  "style",
  "className",
  "dangerouslySetInnerHTML",
]);

function fail(path: string, message: string): never {
  throw new TypeError(`${path}: ${message}`);
}

function assertNoExecutableFields(value: unknown, path = "plan"): void {
  if (Array.isArray(value)) {
    value.forEach((entry, index) =>
      assertNoExecutableFields(entry, `${path}[${index}]`),
    );
    return;
  }
  if (value === null || typeof value !== "object") {
    return;
  }
  for (const [key, entry] of Object.entries(value as UnknownObject)) {
    if (forbiddenKeys.has(key) || /^on[A-Z]/.test(key)) {
      fail(`${path}.${key}`, "executable presentation fields are forbidden");
    }
    assertNoExecutableFields(entry, `${path}.${key}`);
  }
}

function object(
  value: unknown,
  path: string,
  allowedKeys: readonly string[],
): UnknownObject {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    fail(path, "expected an object");
  }
  const record = value as UnknownObject;
  const allowed = new Set(allowedKeys);
  for (const key of Object.keys(record)) {
    if (!allowed.has(key)) {
      fail(`${path}.${key}`, "unknown field");
    }
  }
  return record;
}

function array(
  value: unknown,
  path: string,
  { min = 0, max = 128 }: { min?: number; max?: number } = {},
): unknown[] {
  if (!Array.isArray(value) || value.length < min || value.length > max) {
    fail(path, `expected ${min}-${max} entries`);
  }
  return value;
}

function string(
  value: unknown,
  path: string,
  { max = 1_000 }: { max?: number } = {},
): string {
  if (typeof value !== "string" || value.trim().length === 0 || value.length > max) {
    fail(path, `expected a non-empty string no longer than ${max} characters`);
  }
  return value;
}

function id(value: unknown, path: string): string {
  const result = string(value, path, { max: 160 });
  if (!/^[A-Za-z0-9][A-Za-z0-9._:/-]*$/.test(result)) {
    fail(path, "expected a safe identifier");
  }
  return result;
}

function boolean(value: unknown, path: string): boolean {
  if (typeof value !== "boolean") {
    fail(path, "expected a boolean");
  }
  return value;
}

function integer(value: unknown, path: string): number {
  if (
    typeof value !== "number" ||
    !Number.isSafeInteger(value) ||
    value < 0
  ) {
    fail(path, "expected a non-negative safe integer");
  }
  return value;
}

function nullableInteger(value: unknown, path: string): number | null {
  return value === null ? null : integer(value, path);
}

function boundedNumber(
  value: unknown,
  path: string,
  min: number,
  max: number,
): number {
  if (
    typeof value !== "number" ||
    !Number.isFinite(value) ||
    value < min ||
    value > max
  ) {
    fail(path, `expected a number between ${min} and ${max}`);
  }
  return value;
}

function optionalBoolean(value: unknown, path: string): boolean | undefined {
  return value === undefined ? undefined : boolean(value, path);
}

function optionalString(value: unknown, path: string): string | undefined {
  return value === undefined ? undefined : string(value, path);
}

function enumeration<T extends string>(
  value: unknown,
  path: string,
  allowed: readonly T[],
): T {
  if (typeof value !== "string" || !allowed.includes(value as T)) {
    fail(path, `expected one of ${allowed.join(", ")}`);
  }
  return value as T;
}

function ids(value: unknown, path: string, min = 1): string[] {
  return array(value, path, { min }).map((entry, index) =>
    id(entry, `${path}[${index}]`),
  );
}

function unique(items: string[], path: string): void {
  if (new Set(items).size !== items.length) {
    fail(path, "identifiers must be unique");
  }
}

function parseEvidence(value: unknown, path: string): PresentationEvidence {
  const record = object(value, path, [
    "id",
    "kind",
    "label",
    "summary",
    "verification",
    "basis",
    "source",
    "observedAt",
    "fresh",
    "digest",
    "artifactAvailable",
  ]);
  return {
    id: id(record.id, `${path}.id`),
    kind: string(record.kind, `${path}.kind`, { max: 120 }),
    label: string(record.label, `${path}.label`, { max: 180 }),
    summary: string(record.summary, `${path}.summary`),
    verification: enumeration(record.verification, `${path}.verification`, [
      "confirmed",
      "unverified",
      "rejected",
    ]),
    basis: enumeration(record.basis, `${path}.basis`, [
      "direct",
      "inferred",
      "unverified",
    ]),
    source: string(record.source, `${path}.source`, { max: 500 }),
    observedAt: string(record.observedAt, `${path}.observedAt`, { max: 100 }),
    fresh: optionalBoolean(record.fresh, `${path}.fresh`),
    digest: optionalString(record.digest, `${path}.digest`),
    artifactAvailable: boolean(
      record.artifactAvailable,
      `${path}.artifactAvailable`,
    ),
  };
}

function parseClaim(value: unknown, path: string): PresentationClaim {
  const record = object(value, path, [
    "id",
    "label",
    "statement",
    "verification",
    "health",
    "evidenceIds",
  ]);
  return {
    id: id(record.id, `${path}.id`),
    label: string(record.label, `${path}.label`, { max: 180 }),
    statement: string(record.statement, `${path}.statement`),
    verification: enumeration(record.verification, `${path}.verification`, [
      "confirmed",
      "unverified",
      "rejected",
    ]),
    health: enumeration(record.health, `${path}.health`, [
      "healthy",
      "unhealthy",
      "unknown",
    ]),
    evidenceIds: ids(record.evidenceIds, `${path}.evidenceIds`),
  };
}

function parseProcessHealthScene(
  base: SceneBase,
  value: unknown,
  path: string,
): ProcessHealthScene {
  const data = object(value, path, ["scope", "metrics"]);
  const metrics = array(data.metrics, `${path}.metrics`, { min: 1 }).map(
    (entry, index): ProcessHealthMetric => {
      const metricPath = `${path}.metrics[${index}]`;
      const metric = object(entry, metricPath, [
        "id",
        "label",
        "value",
        "health",
        "claimId",
      ]);
      return {
        id: id(metric.id, `${metricPath}.id`),
        label: string(metric.label, `${metricPath}.label`, { max: 180 }),
        value: string(metric.value, `${metricPath}.value`),
        health: enumeration(metric.health, `${metricPath}.health`, [
          "healthy",
          "unhealthy",
          "unknown",
        ]),
        claimId: id(metric.claimId, `${metricPath}.claimId`),
      };
    },
  );
  unique(
    metrics.map((metric) => metric.id),
    `${path}.metrics`,
  );
  return {
    ...base,
    type: "process_health",
    data: {
      scope: enumeration(data.scope, `${path}.scope`, ["system", "project"]),
      metrics,
    },
  };
}

function parseGoalProgressScene(
  base: SceneBase,
  value: unknown,
  path: string,
): GoalProgressScene {
  const data = object(value, path, [
    "goalId",
    "revision",
    "canCancel",
    "objective",
    "status",
    "currentStep",
    "completedSteps",
    "totalSteps",
    "stages",
  ]);
  const stages = array(data.stages, `${path}.stages`).map(
    (entry, index): GoalProgressStage => {
      const stagePath = `${path}.stages[${index}]`;
      const stage = object(entry, stagePath, [
        "id",
        "label",
        "status",
        "summary",
        "claimId",
      ]);
      return {
        id: id(stage.id, `${stagePath}.id`),
        label: string(stage.label, `${stagePath}.label`, { max: 180 }),
        status: string(stage.status, `${stagePath}.status`, { max: 120 }),
        summary:
          stage.summary === null
            ? null
            : string(stage.summary, `${stagePath}.summary`),
        claimId: id(stage.claimId, `${stagePath}.claimId`),
      };
    },
  );
  const completedSteps = integer(
    data.completedSteps,
    `${path}.completedSteps`,
  );
  const totalSteps = integer(data.totalSteps, `${path}.totalSteps`);
  if (completedSteps > totalSteps || stages.length > totalSteps) {
    fail(path, "step counts are inconsistent");
  }
  unique(
    stages.map((stage) => stage.id),
    `${path}.stages`,
  );
  return {
    ...base,
    type: "goal_progress",
    data: {
      goalId: id(data.goalId, `${path}.goalId`),
      revision: nullableInteger(data.revision, `${path}.revision`),
      canCancel: boolean(data.canCancel, `${path}.canCancel`),
      objective: string(data.objective, `${path}.objective`),
      status: string(data.status, `${path}.status`, { max: 120 }),
      currentStep:
        data.currentStep === null
          ? null
          : string(data.currentStep, `${path}.currentStep`),
      completedSteps,
      totalSteps,
      stages,
    },
  };
}

function parseAgentGraphScene(
  base: SceneBase,
  value: unknown,
  path: string,
): AgentGraphScene {
  const data = object(value, path, ["nodes", "edges"]);
  const nodes = array(data.nodes, `${path}.nodes`, { min: 1 }).map(
    (entry, index): AgentGraphNode => {
      const nodePath = `${path}.nodes[${index}]`;
      const node = object(entry, nodePath, [
        "id",
        "label",
        "kind",
        "status",
        "claimId",
      ]);
      return {
        id: id(node.id, `${nodePath}.id`),
        label: string(node.label, `${nodePath}.label`, { max: 180 }),
        kind: enumeration(node.kind, `${nodePath}.kind`, [
          "project",
          "runtime",
          "build",
          "agent",
          "task",
        ]),
        status: string(node.status, `${nodePath}.status`, { max: 120 }),
        claimId: id(node.claimId, `${nodePath}.claimId`),
      };
    },
  );
  const edges = array(data.edges, `${path}.edges`).map(
    (entry, index): AgentGraphEdge => {
      const edgePath = `${path}.edges[${index}]`;
      const edge = object(entry, edgePath, [
        "id",
        "fromNodeId",
        "toNodeId",
        "label",
        "claimId",
      ]);
      return {
        id: id(edge.id, `${edgePath}.id`),
        fromNodeId: id(edge.fromNodeId, `${edgePath}.fromNodeId`),
        toNodeId: id(edge.toNodeId, `${edgePath}.toNodeId`),
        label: string(edge.label, `${edgePath}.label`, { max: 180 }),
        claimId: id(edge.claimId, `${edgePath}.claimId`),
      };
    },
  );
  unique(
    nodes.map((node) => node.id),
    `${path}.nodes`,
  );
  unique(
    edges.map((edge) => edge.id),
    `${path}.edges`,
  );
  const nodeIds = new Set(nodes.map((node) => node.id));
  for (const edge of edges) {
    if (!nodeIds.has(edge.fromNodeId) || !nodeIds.has(edge.toNodeId)) {
      fail(`${path}.edges`, "edge references an unknown node");
    }
  }
  return { ...base, type: "agent_graph", data: { nodes, edges } };
}

function parseEvidenceCardScene(
  base: SceneBase,
  value: unknown,
  path: string,
): EvidenceCardScene {
  const data = object(value, path, ["evidenceIds"]);
  return {
    ...base,
    type: "evidence_card",
    data: { evidenceIds: ids(data.evidenceIds, `${path}.evidenceIds`) },
  };
}

function parseTimelineScene(
  base: SceneBase,
  value: unknown,
  path: string,
): TimelineScene {
  const data = object(value, path, ["scope", "timezone", "entries"]);
  const entries = array(data.entries, `${path}.entries`).map(
    (entry, index): TimelineEntry => {
      const entryPath = `${path}.entries[${index}]`;
      const item = object(entry, entryPath, [
        "id",
        "label",
        "atUnixMs",
        "status",
        "requiresApproval",
        "consequence",
        "claimId",
      ]);
      return {
        id: id(item.id, `${entryPath}.id`),
        label: string(item.label, `${entryPath}.label`, { max: 180 }),
        atUnixMs: nullableInteger(item.atUnixMs, `${entryPath}.atUnixMs`),
        status: string(item.status, `${entryPath}.status`, { max: 120 }),
        requiresApproval: boolean(
          item.requiresApproval,
          `${entryPath}.requiresApproval`,
        ),
        consequence: string(item.consequence, `${entryPath}.consequence`, {
          max: 180,
        }),
        claimId: id(item.claimId, `${entryPath}.claimId`),
      };
    },
  );
  unique(
    entries.map((entry) => entry.id),
    `${path}.entries`,
  );
  return {
    ...base,
    type: "timeline",
    data: {
      scope: enumeration(data.scope, `${path}.scope`, ["schedule"]),
      timezone: string(data.timezone, `${path}.timezone`, { max: 80 }),
      entries,
    },
  };
}

function parseRouteMapScene(
  base: SceneBase,
  value: unknown,
  path: string,
): RouteMapScene {
  const data = object(value, path, ["query", "places"]);
  const places = array(data.places, `${path}.places`, { min: 1, max: 5 }).map(
    (entry, index): RouteMapPlace => {
      const placePath = `${path}.places[${index}]`;
      const place = object(entry, placePath, [
        "placeId",
        "claimId",
        "name",
        "region",
        "latitude",
        "longitude",
        "focus",
      ]);
      return {
        placeId: id(place.placeId, `${placePath}.placeId`),
        claimId: id(place.claimId, `${placePath}.claimId`),
        name: string(place.name, `${placePath}.name`, { max: 180 }),
        region: string(place.region, `${placePath}.region`, { max: 180 }),
        latitude: boundedNumber(place.latitude, `${placePath}.latitude`, -90, 90),
        longitude: boundedNumber(
          place.longitude,
          `${placePath}.longitude`,
          -180,
          180,
        ),
        focus: boolean(place.focus, `${placePath}.focus`),
      };
    },
  );
  unique(
    places.map((place) => place.placeId),
    `${path}.places`,
  );
  if (places.filter((place) => place.focus).length !== 1) {
    fail(`${path}.places`, "expected exactly one focus place");
  }
  return {
    ...base,
    type: "route_map",
    data: {
      query: string(data.query, `${path}.query`, { max: 180 }),
      places,
    },
  };
}

function parseScene(value: unknown, path: string): PresentationScene {
  const record = object(value, path, [
    "id",
    "type",
    "title",
    "claimIds",
    "data",
  ]);
  const base: SceneBase = {
    id: id(record.id, `${path}.id`),
    title: string(record.title, `${path}.title`, { max: 180 }),
    claimIds: ids(record.claimIds, `${path}.claimIds`),
  };
  const type = enumeration(record.type, `${path}.type`, APPROVED_SCENE_TYPES);
  switch (type) {
    case "process_health":
      return parseProcessHealthScene(base, record.data, `${path}.data`);
    case "goal_progress":
      return parseGoalProgressScene(base, record.data, `${path}.data`);
    case "agent_graph":
      return parseAgentGraphScene(base, record.data, `${path}.data`);
    case "evidence_card":
      return parseEvidenceCardScene(base, record.data, `${path}.data`);
    case "timeline":
      return parseTimelineScene(base, record.data, `${path}.data`);
    case "route_map":
      return parseRouteMapScene(base, record.data, `${path}.data`);
  }
}

function parseRelationship(
  value: unknown,
  path: string,
): PresentationRelationship {
  const record = object(value, path, [
    "id",
    "fromSceneId",
    "toSceneId",
    "label",
    "evidenceIds",
  ]);
  return {
    id: id(record.id, `${path}.id`),
    fromSceneId: id(record.fromSceneId, `${path}.fromSceneId`),
    toSceneId: id(record.toSceneId, `${path}.toSceneId`),
    label: string(record.label, `${path}.label`, { max: 180 }),
    evidenceIds: ids(record.evidenceIds, `${path}.evidenceIds`),
  };
}

function parseNarration(value: unknown, path: string): NarrationSegment {
  const record = object(value, path, [
    "id",
    "sceneId",
    "text",
    "claimIds",
  ]);
  return {
    id: id(record.id, `${path}.id`),
    sceneId: id(record.sceneId, `${path}.sceneId`),
    text: string(record.text, `${path}.text`, { max: 4_000 }),
    claimIds: ids(record.claimIds, `${path}.claimIds`),
  };
}

function parseSupportingView(
  value: unknown,
  path: string,
): SupportingViewRequest {
  const record = object(value, path, [
    "id",
    "sceneId",
    "resourceId",
    "displayName",
    "application",
    "evidenceIds",
  ]);
  return {
    id: id(record.id, `${path}.id`),
    sceneId: id(record.sceneId, `${path}.sceneId`),
    resourceId: enumeration(
      record.resourceId,
      `${path}.resourceId`,
      APPROVED_SUPPORTING_RESOURCE_IDS,
    ),
    displayName: string(record.displayName, `${path}.displayName`, {
      max: 180,
    }),
    application: string(record.application, `${path}.application`, {
      max: 120,
    }),
    evidenceIds: ids(record.evidenceIds, `${path}.evidenceIds`),
  };
}

function requireReferences(
  references: string[],
  allowed: Set<string>,
  path: string,
): void {
  for (const reference of references) {
    if (!allowed.has(reference)) {
      fail(path, `unknown reference ${reference}`);
    }
  }
}

export function parsePresentationPlan(value: unknown): PresentationPlan {
  assertNoExecutableFields(value);
  const record = object(value, "plan", [
    "schemaVersion",
    "id",
    "title",
    "scopeLabel",
    "generatedAt",
    "sourceRevision",
    "evidence",
    "claims",
    "scenes",
    "relationships",
    "narration",
    "supportingViews",
  ]);
  if (record.schemaVersion !== 1) {
    fail("plan.schemaVersion", "expected version 1");
  }
  const evidence = array(record.evidence, "plan.evidence", { min: 1 }).map(
    (entry, index) => parseEvidence(entry, `plan.evidence[${index}]`),
  );
  const claims = array(record.claims, "plan.claims", { min: 1 }).map(
    (entry, index) => parseClaim(entry, `plan.claims[${index}]`),
  );
  const scenes = array(record.scenes, "plan.scenes", { min: 1, max: 24 }).map(
    (entry, index) => parseScene(entry, `plan.scenes[${index}]`),
  );
  const relationships = array(
    record.relationships,
    "plan.relationships",
  ).map((entry, index) =>
    parseRelationship(entry, `plan.relationships[${index}]`),
  );
  const narration = array(record.narration, "plan.narration", {
    min: 1,
    max: 64,
  }).map((entry, index) =>
    parseNarration(entry, `plan.narration[${index}]`),
  );
  const supportingViews = array(
    record.supportingViews,
    "plan.supportingViews",
    { max: 16 },
  ).map((entry, index) =>
    parseSupportingView(entry, `plan.supportingViews[${index}]`),
  );

  unique(
    evidence.map((entry) => entry.id),
    "plan.evidence",
  );
  unique(
    claims.map((entry) => entry.id),
    "plan.claims",
  );
  unique(
    scenes.map((entry) => entry.id),
    "plan.scenes",
  );
  unique(
    relationships.map((entry) => entry.id),
    "plan.relationships",
  );
  unique(
    narration.map((entry) => entry.id),
    "plan.narration",
  );
  unique(
    supportingViews.map((entry) => entry.id),
    "plan.supportingViews",
  );

  const evidenceIds = new Set(evidence.map((entry) => entry.id));
  const claimIds = new Set(claims.map((entry) => entry.id));
  const sceneIds = new Set(scenes.map((entry) => entry.id));
  const scenesById = new Map(scenes.map((scene) => [scene.id, scene]));

  for (const claim of claims) {
    requireReferences(claim.evidenceIds, evidenceIds, `claim ${claim.id}`);
  }
  for (const scene of scenes) {
    requireReferences(scene.claimIds, claimIds, `scene ${scene.id}`);
    if (scene.type === "process_health") {
      for (const metric of scene.data.metrics) {
        requireReferences([metric.claimId], claimIds, `metric ${metric.id}`);
        requireReferences([metric.claimId], new Set(scene.claimIds), `metric ${metric.id}`);
      }
    } else if (scene.type === "goal_progress") {
      for (const stage of scene.data.stages) {
        requireReferences([stage.claimId], claimIds, `stage ${stage.id}`);
        requireReferences([stage.claimId], new Set(scene.claimIds), `stage ${stage.id}`);
      }
      if (scene.data.canCancel && scene.data.revision === null) {
        fail(`scene ${scene.id}`, "a cancellable goal requires a revision");
      }
    } else if (scene.type === "agent_graph") {
      for (const node of scene.data.nodes) {
        requireReferences([node.claimId], new Set(scene.claimIds), `node ${node.id}`);
      }
      for (const edge of scene.data.edges) {
        requireReferences([edge.claimId], new Set(scene.claimIds), `edge ${edge.id}`);
      }
    } else if (scene.type === "timeline") {
      for (const entry of scene.data.entries) {
        requireReferences([entry.claimId], claimIds, `entry ${entry.id}`);
        requireReferences([entry.claimId], new Set(scene.claimIds), `entry ${entry.id}`);
      }
    } else if (scene.type === "route_map") {
      for (const place of scene.data.places) {
        requireReferences([place.claimId], claimIds, `place ${place.placeId}`);
        requireReferences([place.claimId], new Set(scene.claimIds), `place ${place.placeId}`);
      }
    } else {
      requireReferences(
        scene.data.evidenceIds,
        evidenceIds,
        `scene ${scene.id}`,
      );
    }
  }
  for (const relationship of relationships) {
    requireReferences(
      [relationship.fromSceneId, relationship.toSceneId],
      sceneIds,
      `relationship ${relationship.id}`,
    );
    requireReferences(
      relationship.evidenceIds,
      evidenceIds,
      `relationship ${relationship.id}`,
    );
  }
  for (const segment of narration) {
    requireReferences([segment.sceneId], sceneIds, `narration ${segment.id}`);
    requireReferences(segment.claimIds, claimIds, `narration ${segment.id}`);
    requireReferences(
      segment.claimIds,
      new Set(scenesById.get(segment.sceneId)?.claimIds ?? []),
      `narration ${segment.id}`,
    );
  }
  for (const request of supportingViews) {
    requireReferences([request.sceneId], sceneIds, `supporting view ${request.id}`);
    requireReferences(
      request.evidenceIds,
      evidenceIds,
      `supporting view ${request.id}`,
    );
  }

  return {
    schemaVersion: 1,
    id: id(record.id, "plan.id"),
    title: string(record.title, "plan.title", { max: 180 }),
    scopeLabel: string(record.scopeLabel, "plan.scopeLabel", { max: 180 }),
    generatedAt: string(record.generatedAt, "plan.generatedAt", { max: 100 }),
    sourceRevision: nullableInteger(
      record.sourceRevision,
      "plan.sourceRevision",
    ),
    evidence,
    claims,
    scenes,
    relationships,
    narration,
    supportingViews,
  };
}
