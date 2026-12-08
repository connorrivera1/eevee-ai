export type ArchitectureValidationLevel =
  | "conceptual"
  | "statically_validated"
  | "simulated"
  | "prototype_verified"
  | "production_verified";

export interface ArchitectureNodeView {
  id: string;
  label: string;
  kind: string;
  description: string;
  xMilli: number;
  yMilli: number;
  annotations: readonly string[];
}

export interface ArchitectureEdgeView {
  id: string;
  source: string;
  target: string;
  kind: string;
  label: string;
}

export interface ArchitectureGraphView {
  id: string;
  title: string;
  revision: number;
  nodes: readonly ArchitectureNodeView[];
  edges: readonly ArchitectureEdgeView[];
  selectedNodeIds: readonly string[];
  validationLevel: ArchitectureValidationLevel;
  validationPassed: boolean;
  unresolvedConstraints: number;
}

interface CoreArchitectureValidationReceipt {
  level: ArchitectureValidationLevel;
  passed: boolean;
}

export interface CoreArchitectureGraph {
  id: string;
  title: string;
  revision: number;
  nodes: Record<string, {
    id: string;
    label: string;
    kind: string;
    description: string;
    x_milli: number;
    y_milli: number;
    annotations: string[];
  }>;
  edges: Record<string, {
    id: string;
    source: string;
    target: string;
    kind: string;
    label: string;
  }>;
  constraints: Record<string, { status: "unknown" | "satisfied" | "violated" }>;
  validation_history: CoreArchitectureValidationReceipt[];
  selected_node_ids: string[];
}

/** Convert Core's durable snake-case graph into the view projection. */
export function architectureGraphFromCore(
  graph: CoreArchitectureGraph,
): ArchitectureGraphView {
  const latest = graph.validation_history.at(-1);
  return {
    id: graph.id,
    title: graph.title,
    revision: graph.revision,
    nodes: Object.values(graph.nodes).map((node) => ({
      id: node.id,
      label: node.label,
      kind: node.kind,
      description: node.description,
      xMilli: node.x_milli,
      yMilli: node.y_milli,
      annotations: node.annotations,
    })),
    edges: Object.values(graph.edges),
    selectedNodeIds: graph.selected_node_ids,
    validationLevel: latest?.level ?? "conceptual",
    validationPassed: latest?.passed ?? false,
    unresolvedConstraints: Object.values(graph.constraints)
      .filter((constraint) => constraint.status !== "satisfied").length,
  };
}

export const EMPTY_ARCHITECTURE_GRAPH: ArchitectureGraphView = {
  id: "architecture.empty",
  title: "Untitled architecture",
  revision: 1,
  nodes: [],
  edges: [],
  selectedNodeIds: [],
  validationLevel: "conceptual",
  validationPassed: false,
  unresolvedConstraints: 0,
};

export const EEVEE_ARCHITECTURE_GRAPH: ArchitectureGraphView = {
  id: "architecture.eevee-core",
  title: "Eevee system architecture",
  revision: 1,
  nodes: [
    {
      id: "presence",
      label: "Presence",
      kind: "presence",
      description: "One continuous text, voice, and remote identity.",
      xMilli: 170,
      yMilli: 260,
      annotations: ["Conversation remains responsive while work continues."],
    },
    {
      id: "core",
      label: "Core",
      kind: "core",
      description: "Authoritative state, goals, authorization, and verification.",
      xMilli: 480,
      yMilli: 470,
      annotations: ["All non-trivial capability execution becomes a durable goal."],
    },
    {
      id: "workers",
      label: "Worker tiers",
      kind: "worker",
      description: "Terra, Luna, and Sol provide bounded specialist execution.",
      xMilli: 790,
      yMilli: 260,
      annotations: ["Lowest reliable tier first; escalate on evidence."],
    },
    {
      id: "evidence",
      label: "Evidence ledger",
      kind: "database",
      description: "Independent receipts prevent attempted work from becoming truth.",
      xMilli: 780,
      yMilli: 720,
      annotations: ["Production claims require production evidence."],
    },
    {
      id: "surfaces",
      label: "Capability surfaces",
      kind: "interface",
      description: "Bidirectional views expose state and return selection context.",
      xMilli: 190,
      yMilli: 720,
      annotations: ["Surface selection is durable conversational context."],
    },
  ],
  edges: [
    { id: "presence-core", source: "presence", target: "core", kind: "control", label: "intent" },
    { id: "core-workers", source: "core", target: "workers", kind: "dependency", label: "dispatch" },
    { id: "workers-evidence", source: "workers", target: "evidence", kind: "verification", label: "receipts" },
    { id: "evidence-core", source: "evidence", target: "core", kind: "verification", label: "verdict" },
    { id: "core-surfaces", source: "core", target: "surfaces", kind: "event", label: "state" },
    { id: "surfaces-presence", source: "surfaces", target: "presence", kind: "event", label: "selection" },
  ],
  selectedNodeIds: [],
  validationLevel: "conceptual",
  validationPassed: false,
  unresolvedConstraints: 2,
};

function alternative(
  id: string,
  title: string,
  adjustments: Readonly<Record<string, readonly [number, number]>>,
  unresolvedConstraints: number,
): ArchitectureGraphView {
  return {
    ...EEVEE_ARCHITECTURE_GRAPH,
    id,
    title,
    nodes: EEVEE_ARCHITECTURE_GRAPH.nodes.map((node) => {
      const position = adjustments[node.id];
      return position === undefined
        ? node
        : { ...node, xMilli: position[0], yMilli: position[1] };
    }),
    selectedNodeIds: [],
    validationLevel: "conceptual",
    validationPassed: false,
    unresolvedConstraints,
  };
}

export const EEVEE_ARCHITECTURE_ALTERNATIVES: readonly ArchitectureGraphView[] = [
  alternative(
    "architecture.eevee-core.presence-first",
    "Presence-first boundary",
    { presence: [500, 150], core: [500, 430], workers: [760, 640], surfaces: [240, 640] },
    2,
  ),
  alternative(
    "architecture.eevee-core.event-mesh",
    "Event-mesh boundary",
    { core: [500, 500], presence: [180, 500], workers: [820, 500], evidence: [650, 780], surfaces: [350, 780] },
    3,
  ),
  alternative(
    "architecture.eevee-core.evidence-first",
    "Evidence-first boundary",
    { evidence: [500, 220], core: [500, 500], workers: [780, 720], presence: [220, 720], surfaces: [180, 350] },
    1,
  ),
];

export function nodeById(
  graph: ArchitectureGraphView,
  nodeId: string,
): ArchitectureNodeView | undefined {
  return graph.nodes.find((node) => node.id === nodeId);
}

export function edgeGeometry(
  graph: ArchitectureGraphView,
  edge: ArchitectureEdgeView,
): { x1: number; y1: number; x2: number; y2: number } | null {
  const source = nodeById(graph, edge.source);
  const target = nodeById(graph, edge.target);
  if (!source || !target) return null;
  return {
    x1: source.xMilli / 10,
    y1: source.yMilli / 10,
    x2: target.xMilli / 10,
    y2: target.yMilli / 10,
  };
}
