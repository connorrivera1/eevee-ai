import {
  useCallback,
  useEffect,
  useMemo,
  useState,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from "react";
import "./workspaceSurfaces.css";

type EntityMap<T> = Record<string, T>;

interface ResearchCase {
  id: string;
  objective: string;
  mode: string;
  status: string;
  sources: EntityMap<{ id: string; title: string; publisher: string; authority: string; reliability_milli: number }>;
  claims: EntityMap<{ id: string; text: string; strength: string; confidence_milli: number }>;
  evidence: EntityMap<{ id: string; claim_id: string; relation: string; summary: string }>;
  hypotheses: EntityMap<{ id: string; statement: string; disposition: string; confidence_milli: number }>;
  timeline: EntityMap<{ id: string; label: string; occurred_at_unix_ms: number }>;
  contradictions: EntityMap<{ id: string; claim_id: string; resolution: string | null }>;
  open_questions: string[];
  progress: Array<{ phase: string; summary: string; material: boolean; recorded_at_unix_ms: number }>;
  selected_object_id: string | null;
  conclusion: { summary: string; remaining_uncertainty: string[] } | null;
}

interface MeridianWorkspace {
  services: EntityMap<{ id: string; health: string; authoritative_receipt: string | null; checked_at_unix_ms: number | null }>;
  integrations: EntityMap<{ id: string; kind: string; health: string; last_failure_code: string | null }>;
  customer_cases: EntityMap<{
    id: string;
    merchant_reference: string;
    issue: string;
    severity: number;
    classification: string;
    status: string;
    response_state: string;
  }>;
  signals: EntityMap<{ id: string; kind: string; measured_milli: number; threshold_milli: number; evidence_reference: string }>;
  incidents: EntityMap<{ id: string; signal_ids: string[]; status: string; diagnosis: string | null; repair_goal_id: string | null; verification_id: string | null }>;
  engineering_goal_ids: string[];
  recent_deploy_reference: string | null;
}

interface RankForgeWorkspace {
  jobs: EntityMap<{
    id: string;
    concept: string;
    current_stage: string;
    status: string;
    artifact_references: string[];
    failures: Array<{ id: string; stage: string; code: string; detail: string; resolved: boolean }>;
    retry_count: number;
    scheduled_at_unix_ms: number | null;
    deliveries: EntityMap<{ platform: string; state: string; public_url: string | null; provider_receipt: string | null }>;
    analytics: { views: number | null; completion_milli: number | null; engagement_milli: number | null };
  }>;
  selected_job_id: string | null;
  pipeline_health: string | null;
}

interface MarketingWorkspace {
  campaigns: EntityMap<{
    id: string;
    objective: string;
    product_reference: string;
    audience: string;
    status: string;
    creative_angles: string[];
    artifact_ids: string[];
    spend_cap_micros: number | null;
    spend_authorization_id: string | null;
    publish_authorization_id: string | null;
    provider_receipt: string | null;
  }>;
  artifacts: EntityMap<{ id: string; media_kind: string; provider: string; review_state: string; local_reference: string; content_summary?: string }>;
  experiments: EntityMap<{
    id: string;
    campaign_id: string;
    angle: string;
    audience: string;
    platform: string;
    impressions: number | null;
    ctr_milli: number | null;
    conversion_milli: number | null;
    roas_milli: number | null;
    observation_receipt: string | null;
  }>;
  selected_campaign_id: string | null;
}

interface HealthWorkspace {
  reviews: EntityMap<{
    id: string;
    recording_reference: string;
    status: string;
    observations: EntityMap<{
      id: string;
      segment_start_ms: number;
      segment_end_ms: number;
      observation: string;
      source_receipt: string;
    }>;
    interpretations: EntityMap<{
      id: string;
      possible_interpretation: string;
      confidence_milli: number;
      limitations: string[];
      recommended_next_step: string;
      explicitly_non_diagnostic: boolean;
    }>;
    selected_segment_ids: string[];
    specialist_execution_id: string | null;
    independent_verification_id: string | null;
  }>;
  selected_review_id: string | null;
}

type ProjectRepository =
  | { kind: "none" }
  | { kind: "local_git" }
  | { kind: "remote_git"; provider: string; remote_url: string; private: boolean | null };

interface ProjectDefinitionView {
  id: string;
  workspace_id: string;
  name: string;
  project_type: string | { custom: string };
  status: string;
  local_root: string | null;
  repository: ProjectRepository;
  capability_ids: string[];
  metadata: Record<string, string>;
  created_at_unix_ms: number;
  updated_at_unix_ms: number;
}

interface ProjectSurfaceSnapshot {
  projects: ProjectDefinitionView[];
  active_project_id: string | null;
  active_workspace_id: string | null;
}

interface CodeDiffSurfaceSnapshot {
  project_id: string | null;
  project_name: string | null;
  local_root: string | null;
  branch: string | null;
  head: string | null;
  status: string;
  diff: string;
  clean: boolean | null;
  unavailable_reason: string | null;
}

interface CodeSelection {
  objectId: string;
  startLine: number;
  endLine: number;
  excerpt: string;
}

export interface DomainStateProjection {
  research: { cases: EntityMap<ResearchCase>; active_case_id: string | null };
  meridian: MeridianWorkspace;
  rankforge: RankForgeWorkspace;
  marketing: MarketingWorkspace;
  health: HealthWorkspace;
  updated_at_unix_ms: number;
}

export type WorkspaceKind = "projects" | "code_diff" | "research" | "meridian" | "rankforge" | "marketing" | "health";

const WORKSPACES: ReadonlyArray<{ id: WorkspaceKind; title: string; surface: string }> = [
  { id: "projects", title: "Projects", surface: "surface.project" },
  { id: "code_diff", title: "Code / Diff", surface: "surface.code_diff" },
  { id: "research", title: "Research", surface: "surface.research" },
  { id: "meridian", title: "Meridian", surface: "surface.meridian" },
  { id: "rankforge", title: "RankForge", surface: "surface.rankforge" },
  { id: "marketing", title: "Marketing", surface: "surface.marketing" },
  { id: "health", title: "Health", surface: "surface.health" },
];

const values = <T,>(record: EntityMap<T> | undefined): T[] => Object.values(record ?? {});
const label = (value: string): string => value.replaceAll("_", " ");
const percent = (milli: number): string => `${Math.round(milli / 10)}%`;
const optionalNumber = (value: number | null | undefined, suffix = ""): string =>
  value === null || value === undefined ? "Unavailable" : `${value.toLocaleString()}${suffix}`;
const projectTypeLabel = (value: ProjectDefinitionView["project_type"]): string =>
  typeof value === "string" ? label(value) : label(value.custom);
const repositoryLabel = (repository: ProjectRepository): string => {
  if (repository.kind === "none") return "No Git repository";
  if (repository.kind === "local_git") return "Local Git · no remote";
  return `${repository.provider} remote · ${repository.private === true ? "private" : repository.private === false ? "public" : "visibility unavailable"}`;
};

function EmptyState({ children }: { children: string }) {
  return <div className="workspace-empty">{children}</div>;
}

function Metric({ labelText, value }: { labelText: string; value: string | number }) {
  return (
    <div className="workspace-metric">
      <span>{labelText}</span>
      <strong>{value}</strong>
    </div>
  );
}

function SelectableRow({
  id,
  selected,
  onSelect,
  children,
}: {
  id: string;
  selected: boolean;
  onSelect: (id: string) => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      className={`workspace-row${selected ? " is-selected" : ""}`}
      aria-pressed={selected}
      onClick={() => onSelect(id)}
    >
      {children}
    </button>
  );
}

interface SurfaceProps<T> {
  workspace: T;
  selectedId: string | null;
  onSelect: (id: string) => void;
}

export function ProjectSurface({
  snapshot,
  selectedId,
  onSelect,
}: {
  snapshot: ProjectSurfaceSnapshot | null;
  selectedId: string | null;
  onSelect: (id: string) => void;
}) {
  if (!snapshot) return <EmptyState>Loading registered projects…</EmptyState>;
  const activeId = selectedId ?? snapshot.active_project_id;
  const active = snapshot.projects.find((project) => project.id === activeId) ?? snapshot.projects[0];
  return (
    <section className="workspace-domain" aria-label="Project Surface">
      <header>
        <div><p>Durable Core registry</p><h2>Projects</h2></div>
        <span className="workspace-status">{snapshot.projects.length} registered · active workspace {snapshot.active_workspace_id ?? "unavailable"}</span>
      </header>
      <div className="workspace-metrics">
        <Metric labelText="Registered" value={snapshot.projects.length} />
        <Metric labelText="Active" value={snapshot.active_project_id ? "1" : "None"} />
        <Metric labelText="Local roots" value={snapshot.projects.filter((project) => project.local_root !== null).length} />
        <Metric labelText="Remote Git" value={snapshot.projects.filter((project) => project.repository.kind === "remote_git").length} />
      </div>
      <div className="workspace-columns">
        <div className="workspace-panel">
          <h3>Project registry</h3>
          {snapshot.projects.length === 0 ? <EmptyState>No project has been registered.</EmptyState> : snapshot.projects.map((project) => (
            <SelectableRow key={project.id} id={project.id} selected={active?.id === project.id} onSelect={onSelect}>
              <span>{project.name}</span>
              <small>{projectTypeLabel(project.project_type)} · {label(project.status)} · {repositoryLabel(project.repository)}</small>
            </SelectableRow>
          ))}
        </div>
        <div className="workspace-panel">
          <h3>Selected project</h3>
          {!active ? <EmptyState>Select a registered project.</EmptyState> : (
            <dl>
              <dt>Name</dt><dd>{active.name}</dd>
              <dt>Status</dt><dd>{label(active.status)}</dd>
              <dt>Type</dt><dd>{projectTypeLabel(active.project_type)}</dd>
              <dt>Workspace</dt><dd>{active.workspace_id}</dd>
              <dt>Repository</dt><dd>{repositoryLabel(active.repository)}</dd>
              <dt>Local root</dt><dd>{active.local_root ?? "Unavailable"}</dd>
              <dt>Capabilities</dt><dd>{active.capability_ids.length === 0 ? "None registered" : active.capability_ids.join(", ")}</dd>
              <dt>Updated</dt><dd>{new Date(active.updated_at_unix_ms).toLocaleString()}</dd>
            </dl>
          )}
        </div>
      </div>
    </section>
  );
}

export function CodeDiffSurface({
  snapshot,
  projects,
  selectedProjectId,
  onSelectProject,
  onRefresh,
  onHighlight,
}: {
  snapshot: CodeDiffSurfaceSnapshot | null;
  projects: ProjectSurfaceSnapshot | null;
  selectedProjectId: string | null;
  onSelectProject: (id: string) => void;
  onRefresh: () => void;
  onHighlight: (selection: CodeSelection) => void;
}) {
  const captureSelection = useCallback((event: ReactMouseEvent<HTMLPreElement>) => {
    const selection = window.getSelection();
    const container = event.currentTarget;
    if (
      !selection
      || selection.isCollapsed
      || !selection.anchorNode
      || !selection.focusNode
      || !container.contains(selection.anchorNode)
      || !container.contains(selection.focusNode)
    ) return;
    const excerpt = selection.toString().trim().slice(0, 2_000);
    if (!excerpt) return;
    const lineAt = (node: Node, offset: number): number => {
      const range = document.createRange();
      range.selectNodeContents(container);
      range.setEnd(node, offset);
      return range.toString().split("\n").length;
    };
    const anchorLine = lineAt(selection.anchorNode, selection.anchorOffset);
    const focusLine = lineAt(selection.focusNode, selection.focusOffset);
    const startLine = Math.min(anchorLine, focusLine);
    const endLine = Math.max(anchorLine, focusLine);
    onHighlight({
      objectId: `diff-lines-${startLine}-${endLine}`,
      startLine,
      endLine,
      excerpt,
    });
  }, [onHighlight]);

  return (
    <section className="workspace-domain" aria-label="Code and Diff Surface">
      <header>
        <div><p>Read-only repository evidence</p><h2>Code / Diff</h2></div>
        <span className="workspace-status">{snapshot?.clean === true ? "Clean" : snapshot?.clean === false ? "Changes present" : "State unavailable"}</span>
      </header>
      <div className="workspace-columns">
        <div className="workspace-panel">
          <h3>Registered repositories</h3>
          {!projects || projects.projects.length === 0 ? <EmptyState>No registered project repository is available.</EmptyState> : projects.projects.map((project) => (
            <SelectableRow key={project.id} id={project.id} selected={(selectedProjectId ?? snapshot?.project_id) === project.id} onSelect={onSelectProject}>
              <span>{project.name}</span>
              <small>{project.local_root ?? "No local root"} · {repositoryLabel(project.repository)}</small>
            </SelectableRow>
          ))}
          <button type="button" className="workspace-refresh" onClick={onRefresh}>Refresh repository evidence</button>
        </div>
        <div className="workspace-panel">
          <h3>Repository state</h3>
          {!snapshot ? <EmptyState>Loading repository evidence…</EmptyState> : snapshot.unavailable_reason ? <EmptyState>{snapshot.unavailable_reason}</EmptyState> : (
            <dl>
              <dt>Project</dt><dd>{snapshot.project_name ?? "Unavailable"}</dd>
              <dt>Branch</dt><dd>{snapshot.branch ?? "Detached or unavailable"}</dd>
              <dt>HEAD</dt><dd>{snapshot.head ?? "No commit"}</dd>
              <dt>Root</dt><dd>{snapshot.local_root ?? "Unavailable"}</dd>
              <dt>Working tree</dt><dd>{snapshot.clean ? "Clean" : "Modified"}</dd>
            </dl>
          )}
        </div>
        <div className="workspace-panel workspace-panel-wide">
          <h3>Git status</h3>
          <pre className="workspace-code">{snapshot?.status || (snapshot?.clean ? "Working tree clean." : "Status unavailable.")}</pre>
          <h3>Current diff</h3>
          <pre className="workspace-code workspace-diff" onMouseUp={captureSelection}>{snapshot?.diff || "No tracked diff."}</pre>
        </div>
      </div>
    </section>
  );
}

export function ResearchSurface({ workspace, selectedId, onSelect }: SurfaceProps<DomainStateProjection["research"]>) {
  const cases = values(workspace.cases);
  const active = workspace.cases[workspace.active_case_id ?? ""] ?? cases[0];
  if (!active) return <EmptyState>No research case has been created. Sources and conclusions remain unavailable.</EmptyState>;
  const claims = values(active.claims);
  const hypotheses = values(active.hypotheses);
  return (
    <section className="workspace-domain" aria-label="Research Surface">
      <header><div><p>Research / {label(active.mode)}</p><h2>{active.objective}</h2></div><span className="workspace-status">{label(active.status)}</span></header>
      <div className="workspace-metrics">
        <Metric labelText="Sources" value={values(active.sources).length} />
        <Metric labelText="Claims" value={claims.length} />
        <Metric labelText="Evidence" value={values(active.evidence).length} />
        <Metric labelText="Contradictions" value={values(active.contradictions).length} />
      </div>
      <div className="workspace-columns">
        <div className="workspace-panel"><h3>Claims and confidence</h3>{claims.length === 0 ? <EmptyState>No claims recorded.</EmptyState> : claims.map((claim) => <SelectableRow key={claim.id} id={claim.id} selected={selectedId === claim.id} onSelect={onSelect}><span>{claim.text}</span><small>{label(claim.strength)} · {percent(claim.confidence_milli)}</small></SelectableRow>)}</div>
        <div className="workspace-panel"><h3>Hypothesis tree</h3>{hypotheses.length === 0 ? <EmptyState>No hypotheses recorded.</EmptyState> : hypotheses.map((item) => <SelectableRow key={item.id} id={item.id} selected={selectedId === item.id} onSelect={onSelect}><span>{item.statement}</span><small>{label(item.disposition)} · {percent(item.confidence_milli)}</small></SelectableRow>)}</div>
        <div className="workspace-panel"><h3>Timeline and evidence</h3>{values(active.timeline).map((item) => <SelectableRow key={item.id} id={item.id} selected={selectedId === item.id} onSelect={onSelect}><span>{item.label}</span><small>{new Date(item.occurred_at_unix_ms).toLocaleString()}</small></SelectableRow>)}{values(active.timeline).length === 0 && <EmptyState>No timeline events recorded.</EmptyState>}</div>
        <div className="workspace-panel"><h3>Open questions</h3>{active.open_questions.length === 0 ? <EmptyState>No open questions recorded.</EmptyState> : <ul>{active.open_questions.map((question) => <li key={question}>{question}</li>)}</ul>}<h3>Final finding</h3><p>{active.conclusion?.summary ?? "Not concluded."}</p></div>
      </div>
    </section>
  );
}

export function MeridianSurface({ workspace, selectedId, onSelect }: SurfaceProps<MeridianWorkspace>) {
  const services = values(workspace.services);
  const cases = values(workspace.customer_cases);
  const incidents = values(workspace.incidents);
  return (
    <section className="workspace-domain" aria-label="Meridian Surface">
      <header><div><p>Persistent operations</p><h2>MyMeridian</h2></div><span className="workspace-status">Deploy: {workspace.recent_deploy_reference ?? "Unavailable"}</span></header>
      <div className="workspace-metrics"><Metric labelText="Services" value={services.length} /><Metric labelText="Integrations" value={values(workspace.integrations).length} /><Metric labelText="Customer cases" value={cases.length} /><Metric labelText="Open incidents" value={incidents.filter((item) => item.status !== "closed").length} /></div>
      <div className="workspace-columns">
        <div className="workspace-panel"><h3>Services and integrations</h3>{services.map((service) => <SelectableRow key={service.id} id={service.id} selected={selectedId === service.id} onSelect={onSelect}><span>{service.id}</span><small>{label(service.health)} · receipt {service.authoritative_receipt ?? "unavailable"}</small></SelectableRow>)}{values(workspace.integrations).map((integration) => <SelectableRow key={integration.id} id={integration.id} selected={selectedId === integration.id} onSelect={onSelect}><span>{label(integration.kind)} / {integration.id}</span><small>{label(integration.health)}{integration.last_failure_code ? ` · ${integration.last_failure_code}` : ""}</small></SelectableRow>)}{services.length + values(workspace.integrations).length === 0 && <EmptyState>No service health receipts have arrived.</EmptyState>}</div>
        <div className="workspace-panel"><h3>Customer cases</h3>{cases.length === 0 ? <EmptyState>No customer cases recorded.</EmptyState> : cases.map((item) => <SelectableRow key={item.id} id={item.id} selected={selectedId === item.id} onSelect={onSelect}><span>{item.issue}</span><small>{item.merchant_reference} · severity {item.severity} · {label(item.classification)} · {label(item.status)} · response {label(item.response_state)}</small></SelectableRow>)}</div>
        <div className="workspace-panel"><h3>Incidents and signals</h3>{incidents.map((item) => <SelectableRow key={item.id} id={item.id} selected={selectedId === item.id} onSelect={onSelect}><span>{item.diagnosis ?? `Incident ${item.id}`}</span><small>{label(item.status)} · {item.signal_ids.length} signals · verification {item.verification_id ?? "unavailable"}</small></SelectableRow>)}{values(workspace.signals).map((item) => <SelectableRow key={item.id} id={item.id} selected={selectedId === item.id} onSelect={onSelect}><span>{label(item.kind)}</span><small>measured {item.measured_milli} · threshold {item.threshold_milli} · receipt {item.evidence_reference}</small></SelectableRow>)}{incidents.length + values(workspace.signals).length === 0 && <EmptyState>No incident or monitoring signal recorded.</EmptyState>}</div>
        <div className="workspace-panel"><h3>Engineering</h3>{workspace.engineering_goal_ids.length === 0 ? <EmptyState>No active engineering goals.</EmptyState> : <ul>{workspace.engineering_goal_ids.map((id) => <li key={id}>{id}</li>)}</ul>}</div>
      </div>
    </section>
  );
}

export function RankForgeSurface({ workspace, selectedId, onSelect }: SurfaceProps<RankForgeWorkspace>) {
  const jobs = values(workspace.jobs);
  const active = workspace.jobs[workspace.selected_job_id ?? ""] ?? jobs[0];
  return (
    <section className="workspace-domain" aria-label="RankForge Surface">
      <header><div><p>Deterministic publishing pipeline</p><h2>RankForge</h2></div><span className="workspace-status">{workspace.pipeline_health ? label(workspace.pipeline_health) : "Health unavailable"}</span></header>
      <div className="workspace-metrics"><Metric labelText="Jobs" value={jobs.length} /><Metric labelText="Failed" value={jobs.filter((job) => job.status === "failed").length} /><Metric labelText="Verified public" value={jobs.filter((job) => values(job.deliveries).some((delivery) => delivery.state === "verified_public")).length} /><Metric labelText="Retries" value={jobs.reduce((sum, job) => sum + job.retry_count, 0)} /></div>
      <div className="workspace-columns">
        <div className="workspace-panel"><h3>Jobs</h3>{jobs.length === 0 ? <EmptyState>No pipeline jobs recorded.</EmptyState> : jobs.map((job) => <SelectableRow key={job.id} id={job.id} selected={selectedId === job.id || active?.id === job.id} onSelect={onSelect}><span>{job.concept}</span><small>{label(job.current_stage)} · {label(job.status)} · {values(job.deliveries).map((delivery) => `${label(delivery.platform)} ${label(delivery.state)}`).join(" · ") || "no delivery record"}</small></SelectableRow>)}</div>
        <div className="workspace-panel"><h3>Selected job</h3>{!active ? <EmptyState>Select a job.</EmptyState> : <><p>{active.concept}</p><dl><dt>Stage</dt><dd>{label(active.current_stage)}</dd><dt>Scheduled</dt><dd>{active.scheduled_at_unix_ms ? new Date(active.scheduled_at_unix_ms).toLocaleString() : "Unavailable"}</dd><dt>Deliveries</dt><dd>{values(active.deliveries).map((delivery) => `${label(delivery.platform)}: ${delivery.public_url ?? label(delivery.state)}`).join(" · ") || "No delivery record"}</dd><dt>Artifacts</dt><dd>{active.artifact_references.length}</dd></dl></>}</div>
        <div className="workspace-panel"><h3>Failures and recovery</h3>{!active || active.failures.length === 0 ? <EmptyState>No failure receipt recorded.</EmptyState> : active.failures.map((failure) => <div className="workspace-fact" key={failure.id}><span>{failure.detail}</span><small>{label(failure.stage)} · {failure.code} · {failure.resolved ? "recovered" : "unresolved"}</small></div>)}</div>
        <div className="workspace-panel"><h3>Analytics</h3>{!active ? <EmptyState>Analytics unavailable.</EmptyState> : <dl><dt>Views</dt><dd>{optionalNumber(active.analytics.views)}</dd><dt>Completion</dt><dd>{active.analytics.completion_milli === null ? "Unavailable" : percent(active.analytics.completion_milli)}</dd><dt>Engagement</dt><dd>{active.analytics.engagement_milli === null ? "Unavailable" : percent(active.analytics.engagement_milli)}</dd></dl>}</div>
      </div>
    </section>
  );
}

export function MarketingSurface({ workspace, selectedId, onSelect }: SurfaceProps<MarketingWorkspace>) {
  const campaigns = values(workspace.campaigns);
  const active = workspace.campaigns[workspace.selected_campaign_id ?? ""] ?? campaigns[0];
  return (
    <section className="workspace-domain" aria-label="Marketing Surface">
      <header><div><p>Campaigns, creative, experiments</p><h2>Marketing</h2></div><span className="workspace-status">Spend is approval-gated</span></header>
      <div className="workspace-metrics"><Metric labelText="Campaigns" value={campaigns.length} /><Metric labelText="Artifacts" value={values(workspace.artifacts).length} /><Metric labelText="Experiments" value={values(workspace.experiments).length} /><Metric labelText="Approved assets" value={values(workspace.artifacts).filter((item) => item.review_state === "approved").length} /></div>
      <div className="workspace-columns">
        <div className="workspace-panel"><h3>Campaigns</h3>{campaigns.length === 0 ? <EmptyState>No campaign recorded.</EmptyState> : campaigns.map((campaign) => <SelectableRow key={campaign.id} id={campaign.id} selected={selectedId === campaign.id || active?.id === campaign.id} onSelect={onSelect}><span>{campaign.objective}</span><small>{campaign.product_reference} · {label(campaign.status)} · {campaign.audience}</small></SelectableRow>)}</div>
        <div className="workspace-panel"><h3>Creative and authorization</h3>{!active ? <EmptyState>Select a campaign.</EmptyState> : <><p>{active.creative_angles.length ? active.creative_angles.join(" · ") : "No creative angles recorded."}</p><dl><dt>Spend cap</dt><dd>{active.spend_cap_micros === null ? "Not authorized" : `${active.spend_cap_micros} micros`}</dd><dt>Publish</dt><dd>{active.publish_authorization_id ? "Authorized" : "Not authorized"}</dd><dt>Provider receipt</dt><dd>{active.provider_receipt ?? "Unavailable"}</dd></dl></>}</div>
        <div className="workspace-panel"><h3>Artifacts</h3>{values(workspace.artifacts).length === 0 ? <EmptyState>No generated artifact recorded.</EmptyState> : values(workspace.artifacts).map((item) => <SelectableRow key={item.id} id={item.id} selected={selectedId === item.id} onSelect={onSelect}><span>{item.media_kind} · {item.id}</span>{item.content_summary ? <p>{item.content_summary}</p> : null}<small>{item.provider} · {label(item.review_state)} · {item.local_reference}</small></SelectableRow>)}</div>
        <div className="workspace-panel"><h3>Experiments</h3>{values(workspace.experiments).length === 0 ? <EmptyState>No experiment observations recorded.</EmptyState> : values(workspace.experiments).map((item) => <SelectableRow key={item.id} id={item.id} selected={selectedId === item.id} onSelect={onSelect}><span>{item.angle}</span><small>{item.platform} · impressions {optionalNumber(item.impressions)} · CTR {item.ctr_milli === null ? "unavailable" : percent(item.ctr_milli)} · receipt {item.observation_receipt ?? "unavailable"}</small></SelectableRow>)}</div>
      </div>
    </section>
  );
}

export function HealthSurface({ workspace, selectedId, onSelect }: SurfaceProps<HealthWorkspace>) {
  const reviews = values(workspace.reviews);
  const active = workspace.reviews[workspace.selected_review_id ?? ""] ?? reviews[0];
  return (
    <section className="workspace-domain" aria-label="Health Surface">
      <header><div><p>Observations, not diagnoses</p><h2>Health Review</h2></div><span className="workspace-status">Professional evaluation remains authoritative</span></header>
      <div className="workspace-metrics"><Metric labelText="Reviews" value={reviews.length} /><Metric labelText="Observations" value={active ? values(active.observations).length : 0} /><Metric labelText="Possible interpretations" value={active ? values(active.interpretations).length : 0} /><Metric labelText="Independently verified" value={active?.independent_verification_id ? "Yes" : "No"} /></div>
      <div className="workspace-columns">
        <div className="workspace-panel"><h3>Reviews</h3>{reviews.length === 0 ? <EmptyState>No health-data connector or review is available.</EmptyState> : reviews.map((review) => <SelectableRow key={review.id} id={review.id} selected={selectedId === review.id || active?.id === review.id} onSelect={onSelect}><span>{review.recording_reference}</span><small>{label(review.status)}</small></SelectableRow>)}</div>
        <div className="workspace-panel"><h3>Observed segments</h3>{!active || values(active.observations).length === 0 ? <EmptyState>No source-backed observation recorded.</EmptyState> : values(active.observations).map((item) => <SelectableRow key={item.id} id={item.id} selected={selectedId === item.id || active.selected_segment_ids.includes(item.id)} onSelect={onSelect}><span>{item.observation}</span><small>{item.segment_start_ms}–{item.segment_end_ms} ms · receipt {item.source_receipt}</small></SelectableRow>)}</div>
        <div className="workspace-panel workspace-panel-wide"><h3>Possible interpretations</h3>{!active || values(active.interpretations).length === 0 ? <EmptyState>No specialist interpretation is available.</EmptyState> : values(active.interpretations).map((item) => <SelectableRow key={item.id} id={item.id} selected={selectedId === item.id} onSelect={onSelect}><span>{item.possible_interpretation}</span><small>{percent(item.confidence_milli)} confidence · limitations: {item.limitations.join("; ")} · next: {item.recommended_next_step} · {item.explicitly_non_diagnostic ? "non-diagnostic" : "policy violation"}</small></SelectableRow>)}</div>
      </div>
    </section>
  );
}

export default function WorkspaceSurfaces({
  initialWorkspace = "research",
  onDismiss,
}: {
  initialWorkspace?: WorkspaceKind;
  onDismiss: () => void;
}) {
  const [domain, setDomain] = useState<DomainStateProjection | null>(null);
  const [projects, setProjects] = useState<ProjectSurfaceSnapshot | null>(null);
  const [codeDiff, setCodeDiff] = useState<CodeDiffSurfaceSnapshot | null>(null);
  const [active, setActive] = useState<WorkspaceKind>(initialWorkspace);
  const [selected, setSelected] = useState<Partial<Record<WorkspaceKind, string>>>({});
  const [error, setError] = useState<string | null>(() =>
    typeof window === "undefined" || !window.__TAURI__
      ? "Core workspace data is unavailable outside the desktop runtime."
      : null,
  );

  const refreshProjects = useCallback(async () => {
    const bridge = window.__TAURI__;
    if (!bridge) return;
    const snapshot = await bridge.core.invoke<ProjectSurfaceSnapshot>("project_surface_snapshot");
    setProjects(snapshot);
  }, []);

  const refreshCodeDiff = useCallback(async (projectId?: string | null) => {
    const bridge = window.__TAURI__;
    if (!bridge) return;
    const snapshot = await bridge.core.invoke<CodeDiffSurfaceSnapshot>("code_diff_surface_snapshot", {
      projectId: projectId ?? selected.code_diff ?? null,
    });
    setCodeDiff(snapshot);
  }, [selected.code_diff]);

  useEffect(() => {
    setActive(initialWorkspace);
  }, [initialWorkspace]);

  const sendSurfaceCommand = useCallback(async (
    kind: WorkspaceKind,
    action: "SHOW" | "FOCUS" | "SELECT" | "UPDATE" | "HIGHLIGHT",
    objectIds: string[] = [],
    payload: Record<string, unknown> = {},
  ) => {
    const bridge = window.__TAURI__;
    if (!bridge) return;
    const definition = WORKSPACES.find((item) => item.id === kind);
    if (!definition) return;
    await bridge.core.invoke("surface_command", {
      command: {
        command_id: `workspace-${action.toLowerCase()}-${kind}-${Date.now()}`,
        surface_id: definition.surface,
        action,
        object_ids: objectIds,
        payload,
        issued_at_unix_ms: Date.now(),
      },
    });
  }, []);

  useEffect(() => {
    const bridge = typeof window === "undefined" ? undefined : window.__TAURI__;
    if (!bridge) return;
    let live = true;
    let unlisten: (() => void) | undefined;
    void bridge.core.invoke<DomainStateProjection>("domain_state_snapshot")
      .then((snapshot) => { if (live) { setDomain(snapshot); setError(null); } })
      .catch((reason) => { if (live) setError(reason instanceof Error ? reason.message : String(reason)); });
    void bridge.event.listen<DomainStateProjection>("domain-state://updated", (event) => {
      if (live) { setDomain(event.payload); setError(null); }
    }).then((stop) => { if (live) unlisten = stop; else stop(); }).catch(() => undefined);
    void sendSurfaceCommand(active, "SHOW").catch(() => undefined);
    void refreshProjects().catch((reason) => { if (live) setError(reason instanceof Error ? reason.message : String(reason)); });
    if (active === "code_diff") {
      void refreshCodeDiff().catch((reason) => { if (live) setError(reason instanceof Error ? reason.message : String(reason)); });
    }
    return () => { live = false; unlisten?.(); };
  }, [active, refreshCodeDiff, refreshProjects, sendSurfaceCommand]);

  const chooseWorkspace = useCallback((kind: WorkspaceKind) => {
    setActive(kind);
    setError(null);
    void sendSurfaceCommand(kind, "FOCUS").catch((reason) => setError(reason instanceof Error ? reason.message : String(reason)));
  }, [sendSurfaceCommand]);

  const chooseObject = useCallback((id: string) => {
    setSelected((current) => ({ ...current, [active]: id }));
    void sendSurfaceCommand(active, "SELECT", [id]).catch((reason) => setError(reason instanceof Error ? reason.message : String(reason)));
    if (active === "code_diff") {
      void refreshCodeDiff(id).catch((reason) => setError(reason instanceof Error ? reason.message : String(reason)));
    }
  }, [active, refreshCodeDiff, sendSurfaceCommand]);

  const highlightCode = useCallback((selection: CodeSelection) => {
    const payload = {
      kind: "code_selection",
      project_id: codeDiff?.project_id ?? null,
      start_line: selection.startLine,
      end_line: selection.endLine,
      excerpt: selection.excerpt,
    };
    void (async () => {
      await sendSurfaceCommand("code_diff", "UPDATE", [], payload);
      await sendSurfaceCommand("code_diff", "HIGHLIGHT", [selection.objectId]);
    })().catch((reason) => setError(reason instanceof Error ? reason.message : String(reason)));
  }, [codeDiff?.project_id, sendSurfaceCommand]);

  const content = useMemo(() => {
    if (active === "projects") return <ProjectSurface snapshot={projects} selectedId={selected.projects ?? null} onSelect={chooseObject} />;
    if (active === "code_diff") return <CodeDiffSurface snapshot={codeDiff} projects={projects} selectedProjectId={selected.code_diff ?? null} onSelectProject={chooseObject} onRefresh={() => { void refreshCodeDiff(); }} onHighlight={highlightCode} />;
    if (!domain) return null;
    const selectedId = selected[active] ?? null;
    switch (active) {
      case "research": return <ResearchSurface workspace={domain.research} selectedId={selectedId} onSelect={chooseObject} />;
      case "meridian": return <MeridianSurface workspace={domain.meridian} selectedId={selectedId} onSelect={chooseObject} />;
      case "rankforge": return <RankForgeSurface workspace={domain.rankforge} selectedId={selectedId} onSelect={chooseObject} />;
      case "marketing": return <MarketingSurface workspace={domain.marketing} selectedId={selectedId} onSelect={chooseObject} />;
      case "health": return <HealthSurface workspace={domain.health} selectedId={selectedId} onSelect={chooseObject} />;
    }
  }, [active, chooseObject, codeDiff, domain, highlightCode, projects, refreshCodeDiff, selected]);

  return (
    <main className="workspace-surface-shell" aria-label="Capability Workspaces">
      <div className="workspace-topbar">
        <nav aria-label="Workspace surfaces">
          {WORKSPACES.map((item) => <button key={item.id} type="button" className={active === item.id ? "is-active" : ""} aria-pressed={active === item.id} onClick={() => chooseWorkspace(item.id)}>{item.title}</button>)}
        </nav>
        <button type="button" className="workspace-close" onClick={onDismiss} aria-label="Close workspaces">×</button>
      </div>
      {error && <div className="workspace-error" role="alert">{error}</div>}
      {!domain && !error && active !== "projects" && active !== "code_diff" && <EmptyState>Loading persistent workspace state…</EmptyState>}
      {content}
    </main>
  );
}
