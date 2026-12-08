import { useMemo, useState } from "react";
import type { PointerEvent as ReactPointerEvent } from "react";
import type { ArchitectureGraphView } from "./architectureModel";
import { edgeGeometry, nodeById } from "./architectureModel";
import "./architectureSurface.css";

interface ArchitectureSurfaceProps {
  graph: ArchitectureGraphView;
  alternatives?: readonly ArchitectureGraphView[];
  onSelectNode?: (nodeId: string) => void;
  onMoveNode?: (nodeId: string, xMilli: number, yMilli: number) => void;
  onCompare?: () => void;
  onChooseAlternative?: (graph: ArchitectureGraphView) => void;
  onValidate?: () => void;
  onDismiss?: () => void;
}

const VALIDATION_LABELS: Record<ArchitectureGraphView["validationLevel"], string> = {
  conceptual: "Conceptual",
  statically_validated: "Statically validated",
  simulated: "Simulated",
  prototype_verified: "Prototype verified",
  production_verified: "Production verified",
};

export function ArchitectureSurface({
  graph,
  alternatives = [],
  onSelectNode,
  onMoveNode,
  onCompare,
  onChooseAlternative,
  onValidate,
  onDismiss,
}: ArchitectureSurfaceProps) {
  const [comparisonOpen, setComparisonOpen] = useState(false);
  const selected = graph.selectedNodeIds.length === 1
    ? nodeById(graph, graph.selectedNodeIds[0])
    : undefined;
  const edges = useMemo(
    () => graph.edges.flatMap((edge) => {
      const geometry = edgeGeometry(graph, edge);
      return geometry === null ? [] : [{ edge, geometry }];
    }),
    [graph],
  );
  const moveNode = (
    event: ReactPointerEvent<HTMLButtonElement>,
    nodeId: string,
  ) => {
    if (event.buttons !== 1 || onMoveNode === undefined) return;
    const canvas = event.currentTarget.closest<HTMLElement>(".architecture-canvas");
    if (canvas === null) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    const bounds = canvas.getBoundingClientRect();
    if (bounds.width <= 0 || bounds.height <= 0) return;
    const clamp = (value: number) => Math.max(40, Math.min(960, Math.round(value)));
    onMoveNode(
      nodeId,
      clamp(((event.clientX - bounds.left) / bounds.width) * 1_000),
      clamp(((event.clientY - bounds.top) / bounds.height) * 1_000),
    );
  };
  const nudgeNode = (nodeId: string, xMilli: number, yMilli: number) => {
    const clamp = (value: number) => Math.max(40, Math.min(960, value));
    onMoveNode?.(nodeId, clamp(xMilli), clamp(yMilli));
  };

  return (
    <section className="architecture-surface" aria-label="Architecture workspace">
      <header className="architecture-command-rail">
        <div>
          <span className="architecture-kicker">System model · Revision {graph.revision}</span>
          <h1>{graph.title}</h1>
        </div>
        <div className="architecture-command-actions">
          <button
            type="button"
            onClick={() => {
              setComparisonOpen(true);
              onCompare?.();
            }}
            disabled={alternatives.length !== 3}
          >
            Compare three
          </button>
          <button type="button" onClick={onValidate}>Validate</button>
          <button type="button" className="architecture-dismiss" onClick={onDismiss} aria-label="Close architecture workspace">×</button>
        </div>
      </header>

      <div className="architecture-workbench">
        <aside className="architecture-validation-spine" aria-label="Validation status">
          <span className={graph.validationPassed ? "validation-orbit passed" : "validation-orbit"} aria-hidden="true">
            <i /><i /><i />
          </span>
          <strong>{VALIDATION_LABELS[graph.validationLevel]}</strong>
          <small>{graph.validationPassed ? "Evidence cleared" : "Evidence required"}</small>
          <dl>
            <div><dt>Nodes</dt><dd>{graph.nodes.length}</dd></div>
            <div><dt>Links</dt><dd>{graph.edges.length}</dd></div>
            <div><dt>Open constraints</dt><dd>{graph.unresolvedConstraints}</dd></div>
          </dl>
        </aside>

        <div className="architecture-canvas" role="application" aria-label="Architecture graph">
          {graph.nodes.length === 0 ? (
            <div className="architecture-empty">
              <span aria-hidden="true">⌁</span>
              <strong>Describe the system to begin</strong>
              <p>Eevee will turn the request into components, boundaries, constraints, and evidence.</p>
            </div>
          ) : (
            <>
              <svg className="architecture-links" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
                {edges.map(({ edge, geometry }) => (
                  <g key={edge.id} className={`architecture-link is-${edge.kind}`}>
                    <line {...geometry} />
                    <circle cx={(geometry.x1 + geometry.x2) / 2} cy={(geometry.y1 + geometry.y2) / 2} r="0.7" />
                  </g>
                ))}
              </svg>
              {graph.nodes.map((node) => {
                const selectedNode = graph.selectedNodeIds.includes(node.id);
                return (
                  <button
                    key={node.id}
                    type="button"
                    className={`architecture-node is-${node.kind}${selectedNode ? " is-selected" : ""}`}
                    style={{ left: `${node.xMilli / 10}%`, top: `${node.yMilli / 10}%` }}
                    onClick={() => onSelectNode?.(node.id)}
                    onPointerMove={(event) => moveNode(event, node.id)}
                    aria-pressed={selectedNode}
                  >
                    <span className="architecture-node-index">{node.kind.replaceAll("_", " ")}</span>
                    <strong>{node.label}</strong>
                    <small>{node.description}</small>
                  </button>
                );
              })}
            </>
          )}
        </div>

        <aside className="architecture-inspector" aria-label="Selected architecture object">
          {selected ? (
            <>
              <span className="architecture-kicker">Selected component</span>
              <h2>{selected.label}</h2>
              <p>{selected.description}</p>
              <dl>
                <div><dt>Role</dt><dd>{selected.kind.replaceAll("_", " ")}</dd></div>
                <div><dt>Annotations</dt><dd>{selected.annotations.length}</dd></div>
              </dl>
              {onMoveNode !== undefined && (
                <div className="architecture-nudge-controls" role="group" aria-label={`Move ${selected.label}`}>
                  <button type="button" onClick={() => nudgeNode(selected.id, selected.xMilli, selected.yMilli - 80)}>Move up</button>
                  <button type="button" onClick={() => nudgeNode(selected.id, selected.xMilli - 80, selected.yMilli)}>Move left</button>
                  <button type="button" onClick={() => nudgeNode(selected.id, selected.xMilli + 80, selected.yMilli)}>Move right</button>
                  <button type="button" onClick={() => nudgeNode(selected.id, selected.xMilli, selected.yMilli + 80)}>Move down</button>
                </div>
              )}
              {selected.annotations.length > 0 && (
                <ul>{selected.annotations.map((annotation) => <li key={annotation}>{annotation}</li>)}</ul>
              )}
            </>
          ) : (
            <>
              <span className="architecture-kicker">Inspector</span>
              <h2>Select a component</h2>
              <p>The selected object becomes context for your next question to Eevee.</p>
            </>
          )}
        </aside>
      </div>

      {comparisonOpen && alternatives.length === 3 && (
        <div className="architecture-compare" role="dialog" aria-label="Compare architecture alternatives">
          <header>
            <div>
              <span className="architecture-kicker">Three bounded alternatives</span>
              <h2>Compare before replacing the active graph</h2>
            </div>
            <button type="button" onClick={() => setComparisonOpen(false)} aria-label="Close comparison">×</button>
          </header>
          <div className="architecture-alternative-grid">
            {alternatives.map((alternative, index) => (
              <article key={alternative.id}>
                <span>0{index + 1}</span>
                <h3>{alternative.title}</h3>
                <p>{alternative.nodes.length} components · {alternative.edges.length} links</p>
                <dl>
                  <div><dt>Validation</dt><dd>{VALIDATION_LABELS[alternative.validationLevel]}</dd></div>
                  <div><dt>Open constraints</dt><dd>{alternative.unresolvedConstraints}</dd></div>
                </dl>
                <button
                  type="button"
                  onClick={() => {
                    onChooseAlternative?.(alternative);
                    setComparisonOpen(false);
                  }}
                >
                  Use and revalidate
                </button>
              </article>
            ))}
          </div>
        </div>
      )}
    </section>
  );
}
