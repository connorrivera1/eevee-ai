import {
  parsePresentationPlan,
  type HealthState,
  type PresentationClaim,
  type PresentationEvidence,
  type PresentationPlan,
  type PresentationRelationship,
  type PresentationScene,
  type VerificationState,
} from "./presentationTypes";

export type ProjectFactId = "repository" | "runtime" | "build";
export type BackendVerification = "confirmed" | "unverified";

export interface EeveeProjectStatusBriefing {
  schemaVersion: "eevee.project_status_briefing/v1";
  projectId: "eevee";
  projectName: string;
  observedAt: string;
  overallStatus: "verified_healthy" | "verified_unhealthy" | "unverified";
  repository: {
    rootId: "eevee_repository_root";
    available: boolean;
    canonicalRootVerified: boolean;
    verification: BackendVerification;
  };
  runtime: {
    runtimeStatus: string;
    kernelStatus: string;
    applicationState: string;
    snapshotRevision: number;
    verification: BackendVerification;
  };
  buildReport: {
    resourceId: "eevee_project_health_report";
    sourceStatus: "running" | "passed" | "failed" | null;
    verification: BackendVerification;
    fresh: boolean;
    ageSeconds: number | null;
    unverifiedReason: string | null;
    startedAt: string | null;
    updatedAt: string | null;
    completedAt: string | null;
    failedStage: string | null;
    stages: Array<{
      stage:
        | "ui_typecheck"
        | "ui_lint"
        | "ui_tests"
        | "rust_tests"
        | "bundle_build"
        | "code_signature"
        | "install"
        | "launch";
      status: "pending" | "running" | "passed" | "failed";
      startedAt: string | null;
      updatedAt: string | null;
      completedAt: string | null;
      summary: string | null;
    }>;
  };
  facts: Array<{
    factId: ProjectFactId;
    label: string;
    summary: string;
    verification: BackendVerification;
    health: HealthState;
    evidenceIds: string[];
  }>;
  evidence: Array<{
    evidenceId: string;
    kind: "repository_root" | "runtime_snapshot" | "project_health_report";
    source: string;
    sha256: string | null;
    observedAt: string;
    fresh: boolean;
    verification: BackendVerification;
    detail: string;
  }>;
  supportingResource: {
    resourceId: "eevee_project_health_report";
    displayName: string;
    application: "Finder";
    available: boolean;
  };
}

export type PresentationSnapshot = EeveeProjectStatusBriefing;

export interface StatusBriefingRequest {
  kind?: "status" | "project_status";
}

export interface ProjectHealthResourceRevealReceipt {
  schemaVersion: "eevee.project_health_resource_reveal/v1";
  resourceId: "eevee_project_health_report";
  status:
    | "opened_verified"
    | "opened_unverified"
    | "awaiting_approval"
    | "failed";
  application: "Finder";
  finderRequestAccepted: boolean;
  exactSelectionVerified: boolean;
  resourceSha256: string | null;
  detail: string;
}

type UnknownObject = Record<string, unknown>;

function invalid(path: string, message: string): never {
  throw new TypeError(`${path}: ${message}`);
}

function record(
  value: unknown,
  path: string,
  keys: readonly string[],
): UnknownObject {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    invalid(path, "expected an object");
  }
  const result = value as UnknownObject;
  const allowed = new Set(keys);
  for (const key of Object.keys(result)) {
    if (!allowed.has(key)) {
      invalid(`${path}.${key}`, "unknown field");
    }
  }
  return result;
}

function list(
  value: unknown,
  path: string,
  minimum = 0,
  maximum = 128,
): unknown[] {
  if (
    !Array.isArray(value) ||
    value.length < minimum ||
    value.length > maximum
  ) {
    invalid(path, `expected ${minimum}-${maximum} entries`);
  }
  return value;
}

function text(value: unknown, path: string, maximum = 1_000): string {
  if (
    typeof value !== "string" ||
    value.trim().length === 0 ||
    value.length > maximum
  ) {
    invalid(path, "expected a bounded non-empty string");
  }
  return value;
}

function safeId(value: unknown, path: string): string {
  const result = text(value, path, 160);
  if (!/^[A-Za-z0-9][A-Za-z0-9._:/-]*$/.test(result)) {
    invalid(path, "expected a safe identifier");
  }
  return result;
}

function flag(value: unknown, path: string): boolean {
  if (typeof value !== "boolean") {
    invalid(path, "expected a boolean");
  }
  return value;
}

function count(value: unknown, path: string): number {
  if (
    typeof value !== "number" ||
    !Number.isSafeInteger(value) ||
    value < 0
  ) {
    invalid(path, "expected a non-negative safe integer");
  }
  return value;
}

function nullableCount(value: unknown, path: string): number | null {
  return value === null ? null : count(value, path);
}

function nullableText(value: unknown, path: string): string | null {
  return value === null ? null : text(value, path);
}

function oneOf<T extends string>(
  value: unknown,
  path: string,
  choices: readonly T[],
): T {
  if (typeof value !== "string" || !choices.includes(value as T)) {
    invalid(path, `expected one of ${choices.join(", ")}`);
  }
  return value as T;
}

function unique(values: string[], path: string): void {
  if (new Set(values).size !== values.length) {
    invalid(path, "identifiers must be unique");
  }
}

function parseRepository(value: unknown): EeveeProjectStatusBriefing["repository"] {
  const item = record(value, "briefing.repository", [
    "root_id",
    "available",
    "canonical_root_verified",
    "verification",
  ]);
  return {
    rootId: oneOf(item.root_id, "briefing.repository.root_id", [
      "eevee_repository_root",
    ]),
    available: flag(item.available, "briefing.repository.available"),
    canonicalRootVerified: flag(
      item.canonical_root_verified,
      "briefing.repository.canonical_root_verified",
    ),
    verification: oneOf(
      item.verification,
      "briefing.repository.verification",
      ["confirmed", "unverified"],
    ),
  };
}

function parseRuntime(value: unknown): EeveeProjectStatusBriefing["runtime"] {
  const item = record(value, "briefing.runtime", [
    "runtime_status",
    "kernel_status",
    "application_state",
    "snapshot_revision",
    "verification",
  ]);
  return {
    runtimeStatus: text(item.runtime_status, "briefing.runtime.runtime_status"),
    kernelStatus: text(item.kernel_status, "briefing.runtime.kernel_status"),
    applicationState: text(
      item.application_state,
      "briefing.runtime.application_state",
    ),
    snapshotRevision: count(
      item.snapshot_revision,
      "briefing.runtime.snapshot_revision",
    ),
    verification: oneOf(item.verification, "briefing.runtime.verification", [
      "confirmed",
      "unverified",
    ]),
  };
}

function parseBuildReport(
  value: unknown,
): EeveeProjectStatusBriefing["buildReport"] {
  const item = record(value, "briefing.build_report", [
    "resource_id",
    "source_status",
    "verification",
    "fresh",
    "age_seconds",
    "unverified_reason",
    "started_at",
    "updated_at",
    "completed_at",
    "failed_stage",
    "stages",
  ]);
  const stages = list(item.stages, "briefing.build_report.stages", 0, 64).map(
    (entry, index) => {
      const path = `briefing.build_report.stages[${index}]`;
      const stage = record(entry, path, [
        "stage",
        "status",
        "started_at",
        "updated_at",
        "completed_at",
        "summary",
      ]);
      return {
        stage: oneOf(stage.stage, `${path}.stage`, [
          "ui_typecheck",
          "ui_lint",
          "ui_tests",
          "rust_tests",
          "bundle_build",
          "code_signature",
          "install",
          "launch",
        ]),
        status: oneOf(stage.status, `${path}.status`, [
          "pending",
          "running",
          "passed",
          "failed",
        ]),
        startedAt: nullableText(stage.started_at, `${path}.started_at`),
        updatedAt: nullableText(stage.updated_at, `${path}.updated_at`),
        completedAt: nullableText(stage.completed_at, `${path}.completed_at`),
        summary:
          stage.summary === null ? null : text(stage.summary, `${path}.summary`),
      };
    },
  );
  return {
    resourceId: oneOf(
      item.resource_id,
      "briefing.build_report.resource_id",
      ["eevee_project_health_report"],
    ),
    sourceStatus:
      item.source_status === null
        ? null
        : oneOf(item.source_status, "briefing.build_report.source_status", [
            "running",
            "passed",
            "failed",
          ] as const),
    verification: oneOf(
      item.verification,
      "briefing.build_report.verification",
      ["confirmed", "unverified"],
    ),
    fresh: flag(item.fresh, "briefing.build_report.fresh"),
    ageSeconds: nullableCount(
      item.age_seconds,
      "briefing.build_report.age_seconds",
    ),
    unverifiedReason: nullableText(
      item.unverified_reason,
      "briefing.build_report.unverified_reason",
    ),
    startedAt: nullableText(item.started_at, "briefing.build_report.started_at"),
    updatedAt: nullableText(item.updated_at, "briefing.build_report.updated_at"),
    completedAt: nullableText(
      item.completed_at,
      "briefing.build_report.completed_at",
    ),
    failedStage: nullableText(
      item.failed_stage,
      "briefing.build_report.failed_stage",
    ),
    stages,
  };
}

function parseFacts(value: unknown): EeveeProjectStatusBriefing["facts"] {
  const facts = list(value, "briefing.facts", 1, 16).map((entry, index) => {
    const path = `briefing.facts[${index}]`;
    const fact = record(entry, path, [
      "fact_id",
      "label",
      "summary",
      "verification",
      "health",
      "evidence_ids",
    ]);
    return {
      factId: oneOf(fact.fact_id, `${path}.fact_id`, [
        "repository",
        "runtime",
        "build",
      ]),
      label: text(fact.label, `${path}.label`, 180),
      summary: text(fact.summary, `${path}.summary`),
      verification: oneOf(fact.verification, `${path}.verification`, [
        "confirmed",
        "unverified",
      ]),
      health: oneOf(fact.health, `${path}.health`, [
        "healthy",
        "unhealthy",
        "unknown",
      ]),
      evidenceIds: list(fact.evidence_ids, `${path}.evidence_ids`, 1).map(
        (evidenceId, evidenceIndex) =>
          safeId(evidenceId, `${path}.evidence_ids[${evidenceIndex}]`),
      ),
    };
  });
  unique(
    facts.map((fact) => fact.factId),
    "briefing.facts",
  );
  return facts;
}

function parseEvidence(value: unknown): EeveeProjectStatusBriefing["evidence"] {
  const evidence = list(value, "briefing.evidence", 1).map((entry, index) => {
    const path = `briefing.evidence[${index}]`;
    const item = record(entry, path, [
      "evidence_id",
      "kind",
      "source",
      "sha256",
      "observed_at",
      "fresh",
      "verification",
      "detail",
    ]);
    return {
      evidenceId: safeId(item.evidence_id, `${path}.evidence_id`),
      kind: oneOf(item.kind, `${path}.kind`, [
        "repository_root",
        "runtime_snapshot",
        "project_health_report",
      ]),
      source: text(item.source, `${path}.source`, 500),
      sha256: nullableText(item.sha256, `${path}.sha256`),
      observedAt: text(item.observed_at, `${path}.observed_at`, 100),
      fresh: flag(item.fresh, `${path}.fresh`),
      verification: oneOf(item.verification, `${path}.verification`, [
        "confirmed",
        "unverified",
      ]),
      detail: text(item.detail, `${path}.detail`),
    };
  });
  unique(
    evidence.map((item) => item.evidenceId),
    "briefing.evidence",
  );
  return evidence;
}

function parseSupportingResource(
  value: unknown,
): EeveeProjectStatusBriefing["supportingResource"] {
  const item = record(value, "briefing.supporting_resource", [
    "resource_id",
    "display_name",
    "application",
    "available",
  ]);
  return {
    resourceId: oneOf(
      item.resource_id,
      "briefing.supporting_resource.resource_id",
      ["eevee_project_health_report"],
    ),
    displayName: text(
      item.display_name,
      "briefing.supporting_resource.display_name",
      180,
    ),
    application: oneOf(
      item.application,
      "briefing.supporting_resource.application",
      ["Finder"],
    ),
    available: flag(
      item.available,
      "briefing.supporting_resource.available",
    ),
  };
}

export function parseProjectHealthResourceRevealReceipt(
  value: unknown,
): ProjectHealthResourceRevealReceipt {
  const receipt = record(value, "receipt", [
    "schema_version",
    "resource_id",
    "status",
    "application",
    "finder_request_accepted",
    "exact_selection_verified",
    "resource_sha256",
    "detail",
  ]);
  const parsed: ProjectHealthResourceRevealReceipt = {
    schemaVersion: oneOf(receipt.schema_version, "receipt.schema_version", [
      "eevee.project_health_resource_reveal/v1",
    ]),
    resourceId: oneOf(receipt.resource_id, "receipt.resource_id", [
      "eevee_project_health_report",
    ]),
    status: oneOf(receipt.status, "receipt.status", [
      "opened_verified",
      "opened_unverified",
      "awaiting_approval",
      "failed",
    ]),
    application: oneOf(receipt.application, "receipt.application", ["Finder"]),
    finderRequestAccepted: flag(
      receipt.finder_request_accepted,
      "receipt.finder_request_accepted",
    ),
    exactSelectionVerified: flag(
      receipt.exact_selection_verified,
      "receipt.exact_selection_verified",
    ),
    resourceSha256: nullableText(
      receipt.resource_sha256,
      "receipt.resource_sha256",
    ),
    detail: text(receipt.detail, "receipt.detail"),
  };
  if (
    parsed.exactSelectionVerified &&
    !parsed.finderRequestAccepted
  ) {
    invalid("receipt", "exact selection requires an accepted Finder request");
  }
  if (
    parsed.status === "opened_verified" &&
    (!parsed.finderRequestAccepted || !parsed.exactSelectionVerified)
  ) {
    invalid("receipt.status", "opened_verified requires exact Finder selection");
  }
  if (
    parsed.status === "opened_unverified" &&
    (!parsed.finderRequestAccepted || parsed.exactSelectionVerified)
  ) {
    invalid(
      "receipt.status",
      "opened_unverified requires an accepted but unverified Finder request",
    );
  }
  if (
    parsed.status === "awaiting_approval" &&
    (parsed.finderRequestAccepted || parsed.exactSelectionVerified)
  ) {
    invalid(
      "receipt.status",
      "awaiting_approval cannot report an accepted Finder request",
    );
  }
  if (
    parsed.status === "failed" &&
    (parsed.finderRequestAccepted || parsed.exactSelectionVerified)
  ) {
    invalid("receipt.status", "failed cannot report an accepted Finder request");
  }
  return parsed;
}

export function parseEeveeProjectStatusBriefing(
  value: unknown,
): EeveeProjectStatusBriefing {
  const briefing = record(value, "briefing", [
    "schema_version",
    "project_id",
    "project_name",
    "observed_at",
    "overall_status",
    "repository",
    "runtime",
    "build_report",
    "facts",
    "evidence",
    "supporting_resource",
  ]);
  const parsed: EeveeProjectStatusBriefing = {
    schemaVersion: oneOf(
      briefing.schema_version,
      "briefing.schema_version",
      ["eevee.project_status_briefing/v1"],
    ),
    projectId: oneOf(briefing.project_id, "briefing.project_id", ["eevee"]),
    projectName: text(briefing.project_name, "briefing.project_name", 180),
    observedAt: text(briefing.observed_at, "briefing.observed_at", 100),
    overallStatus: oneOf(
      briefing.overall_status,
      "briefing.overall_status",
      ["verified_healthy", "verified_unhealthy", "unverified"],
    ),
    repository: parseRepository(briefing.repository),
    runtime: parseRuntime(briefing.runtime),
    buildReport: parseBuildReport(briefing.build_report),
    facts: parseFacts(briefing.facts),
    evidence: parseEvidence(briefing.evidence),
    supportingResource: parseSupportingResource(briefing.supporting_resource),
  };
  const evidenceIds = new Set(
    parsed.evidence.map((evidence) => evidence.evidenceId),
  );
  for (const fact of parsed.facts) {
    for (const evidenceId of fact.evidenceIds) {
      if (!evidenceIds.has(evidenceId)) {
        invalid(
          `briefing.facts.${fact.factId}`,
          `unknown evidence ${evidenceId}`,
        );
      }
    }
  }
  return parsed;
}

const statusBriefingIntents = new Set([
  "status briefing",
  "project briefing",
  "project status briefing",
  "eevee status briefing",
  "give me a status briefing",
  "give me a project briefing",
  "brief me on eevee",
  "brief me on eevee status",
  "brief me on project status",
]);

export function isStatusBriefingIntent(input: string): boolean {
  const normalized = input
    .trim()
    .toLowerCase()
    .replace(/[.!?]+$/, "")
    .replace(/\s+/g, " ");
  return statusBriefingIntents.has(normalized);
}

function verification(
  value: BackendVerification,
): VerificationState {
  return value === "confirmed" ? "confirmed" : "unverified";
}

function planToken(value: string): string {
  const token = value.replace(/[^A-Za-z0-9]/g, "");
  return token.length > 0 ? token.slice(0, 64) : "observed";
}

function narrationText(
  claimIds: string[],
  claimsById: Map<string, PresentationClaim>,
): string {
  return claimIds
    .map((claimId) => claimsById.get(claimId)?.statement)
    .filter((statement): statement is string => statement !== undefined)
    .join(" ");
}

export function buildProjectStatusPresentationPlan(
  value: unknown,
): PresentationPlan {
  const briefing = parseEeveeProjectStatusBriefing(value);
  const evidence: PresentationEvidence[] = briefing.evidence.map((item) => ({
    id: item.evidenceId,
    kind: item.kind,
    label: item.kind,
    summary: item.detail,
    verification: verification(item.verification),
    basis: item.verification === "confirmed" ? "direct" : "unverified",
    source: item.source,
    observedAt: item.observedAt,
    fresh: item.fresh,
    digest: item.sha256 ?? undefined,
    artifactAvailable:
      item.kind === "project_health_report" &&
      briefing.supportingResource.available,
  }));
  const claims: PresentationClaim[] = briefing.facts.map((fact) => ({
    id: `claim:${fact.factId}`,
    label: fact.label,
    statement: fact.summary,
    verification: verification(fact.verification),
    health: fact.health,
    evidenceIds: fact.evidenceIds,
  }));
  const claimsById = new Map(claims.map((claim) => [claim.id, claim]));
  const allClaimIds = claims.map((claim) => claim.id);
  const allEvidenceIds = evidence.map((item) => item.id);
  const buildClaim = claimsById.get("claim:build");
  const buildProgressClaim =
    buildClaim !== undefined && briefing.buildReport.stages.length > 0
      ? buildClaim
      : null;
  const nonBuildFacts = briefing.facts.filter(
    (fact) => fact.factId !== "build",
  );
  const processFacts =
    buildProgressClaim !== null && nonBuildFacts.length > 0
      ? nonBuildFacts
      : briefing.facts;
  const processClaimIds = processFacts.map(
    (fact) => `claim:${fact.factId}`,
  );
  const processScene: PresentationScene = {
    id: "scene:process-health",
    type: "process_health",
    title: "Project health",
    claimIds: processClaimIds,
    data: {
      scope: "project",
      metrics: processFacts.map((fact, index) => ({
        id: `metric:${index}`,
        label: fact.label,
        value: fact.summary,
        health: fact.health,
        claimId: `claim:${fact.factId}`,
      })),
    },
  };
  const scenes: PresentationScene[] = [processScene];
  if (buildProgressClaim !== null) {
    const stages = briefing.buildReport.stages;
    const runningStage = stages.find((stage) => stage.status === "running");
    scenes.push({
      id: "scene:goal-progress",
      type: "goal_progress",
      title: "Build status",
      claimIds: [buildProgressClaim.id],
      data: {
        goalId: briefing.buildReport.resourceId,
        revision: null,
        canCancel: false,
        objective: "Project health acceptance",
        status:
          briefing.buildReport.sourceStatus ?? briefing.buildReport.verification,
        currentStep: runningStage?.stage ?? null,
        completedSteps: stages.filter((stage) => stage.status === "passed")
          .length,
        totalSteps: stages.length,
        stages: stages.map((stage, index) => ({
          id: `stage:${index}`,
          label: stage.stage,
          status: stage.status,
          summary: stage.summary,
          claimId: buildProgressClaim.id,
        })),
      },
    });
  }
  scenes.push({
    id: "scene:evidence",
    type: "evidence_card",
    title: "Supporting evidence",
    claimIds: allClaimIds,
    data: { evidenceIds: allEvidenceIds },
  });

  const relationships: PresentationRelationship[] = [];
  const buildEvidenceIds = buildClaim?.evidenceIds ?? allEvidenceIds;
  if (buildProgressClaim !== null) {
    relationships.push(
      {
        id: "relationship:health-progress",
        fromSceneId: "scene:process-health",
        toSceneId: "scene:goal-progress",
        label: "Build status",
        evidenceIds: buildEvidenceIds,
      },
      {
        id: "relationship:progress-evidence",
        fromSceneId: "scene:goal-progress",
        toSceneId: "scene:evidence",
        label: "Build evidence",
        evidenceIds: buildEvidenceIds,
      },
    );
  } else {
    relationships.push({
      id: "relationship:health-evidence",
      fromSceneId: "scene:process-health",
      toSceneId: "scene:evidence",
      label: "Project evidence",
      evidenceIds: allEvidenceIds,
    });
  }

  const narration = [
    {
      id: "narration:health",
      sceneId: "scene:process-health",
      text: narrationText(processClaimIds, claimsById),
      claimIds: processClaimIds,
    },
  ];
  if (buildProgressClaim !== null) {
    const stages = briefing.buildReport.stages;
    const passed = stages.filter((stage) => stage.status === "passed").length;
    const running = stages.find((stage) => stage.status === "running");
    const stageDetail =
      briefing.buildReport.failedStage !== null
        ? ` Failed stage: ${briefing.buildReport.failedStage}.`
        : running !== undefined
          ? ` Current stage: ${running.stage}.`
          : "";
    narration.push({
      id: "narration:progress",
      sceneId: "scene:goal-progress",
      text: `${passed} of ${stages.length} reported build stages passed.${stageDetail}`,
      claimIds: [buildProgressClaim.id],
    });
  }
  const reportEvidence = briefing.evidence.find(
    (item) => item.kind === "project_health_report",
  );
  const narratedEvidence = reportEvidence ?? briefing.evidence[0];
  const narratedEvidenceClaimIds =
    narratedEvidence === undefined
      ? []
      : claims
          .filter((claim) =>
            claim.evidenceIds.includes(narratedEvidence.evidenceId),
          )
          .map((claim) => claim.id);
  if (
    narratedEvidence !== undefined &&
    narratedEvidenceClaimIds.length > 0
  ) {
    const supportingViewDetail =
      narratedEvidence.kind === "project_health_report"
        ? briefing.supportingResource.available
          ? " Finder support is available."
          : " Finder support is unavailable."
        : "";
    narration.push({
      id: "narration:evidence",
      sceneId: "scene:evidence",
      text: `${narratedEvidence.detail} Verification is ${narratedEvidence.verification}.${supportingViewDetail}`,
      claimIds: narratedEvidenceClaimIds,
    });
  }
  const reportEvidenceIds =
    buildClaim === undefined
      ? []
      : buildClaim.evidenceIds.filter((evidenceId) => {
          const item = briefing.evidence.find(
            (candidate) => candidate.evidenceId === evidenceId,
          );
          return item?.kind === "project_health_report";
        });
  const supportingViews =
    briefing.supportingResource.available && reportEvidenceIds.length > 0
    ? [
        {
          id: "supporting-view:project-health",
          sceneId: "scene:evidence",
          resourceId: briefing.supportingResource.resourceId,
          displayName: briefing.supportingResource.displayName,
          application: briefing.supportingResource.application,
          evidenceIds: reportEvidenceIds,
        },
      ]
    : [];

  return parsePresentationPlan({
    schemaVersion: 1,
    id: `briefing:${briefing.projectId}:${planToken(briefing.observedAt)}`,
    title: `${briefing.projectName} project status`,
    scopeLabel: briefing.projectName,
    generatedAt: briefing.observedAt,
    sourceRevision: briefing.runtime.snapshotRevision,
    evidence,
    claims,
    scenes,
    relationships,
    narration,
    supportingViews,
  });
}

export function buildStatusPresentationPlan(
  snapshot: unknown,
  request: StatusBriefingRequest = {},
): PresentationPlan {
  void request;
  return buildProjectStatusPresentationPlan(snapshot);
}
