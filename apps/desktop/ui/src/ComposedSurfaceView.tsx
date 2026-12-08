/**
 * Draws a view Eevee composed, in the HUD's own language.
 *
 * Every panel here is styled from the tokens in `styles.css` — the amethyst
 * accent, the panel treatment, the text ladder, the semantic colours — rather
 * than from anything she sent. That is the trade the whole widget engine is
 * built on: she decides WHAT is on screen and how it is arranged, and the app
 * decides what it looks like. She cannot make something off-brand, and she does
 * not have to spend a single token describing a border.
 *
 * See `composedSurface.ts` for the wire shape and
 * `crates/eevee-runtime/src/composed_surface.rs` for why this is data rather
 * than markup.
 */

import {
  chartGeometry,
  spanColumns,
  type ComposedSurface,
  type Trend,
  type Widget,
} from "./composedSurface";

/**
 * The colour a change reads in. Absent means she did not say whether it matters.
 *
 * `--up` and `--dn` are this system's good and bad, not its up and down: `--dn`
 * resolves to `--fault-rgb`. Mapping a downward MOVEMENT onto it painted a
 * latency improvement in fault red, which is what `Trend` was renamed to fix.
 */
function trendColor(trend: Trend | null): string | undefined {
  if (trend === "positive") return "var(--up)";
  if (trend === "negative") return "var(--dn)";
  if (trend === "neutral") return "var(--text-tertiary)";
  return undefined;
}

function PanelTitle({ title }: { title: string | null }) {
  if (title === null) return null;
  return <h3 className="composed-panel-title">{title}</h3>;
}

function ChartPanel({ widget }: { widget: Extract<Widget, { widget: "chart" }> }) {
  // A fixed viewBox with `preserveAspectRatio="none"` lets the SVG stretch to
  // whatever width the grid gave the panel without the geometry needing to know
  // the pixel size — which is what keeps `chartGeometry` a pure function of the
  // numbers and therefore testable.
  const width = 100;
  const height = 42;
  const geometry = chartGeometry(widget.series, width, height);
  return (
    <>
      <PanelTitle title={widget.title} />
      <svg
        className="composed-chart"
        viewBox={`0 0 ${width} ${height}`}
        preserveAspectRatio="none"
        role="img"
        aria-label={widget.series.map((entry) => entry.label).join(", ")}
      >
        {geometry.map((entry, index) =>
          widget.kind === "bar"
            ? entry.bars.map((bar, barIndex) => (
              <rect
                key={`${entry.label}-${barIndex}`}
                x={bar.x}
                y={bar.y}
                width={bar.w}
                height={bar.h}
                fill="var(--accent)"
                opacity={1 - index * 0.28}
              />
            ))
            : (
              <polyline
                key={entry.label}
                points={entry.points}
                fill="none"
                stroke="var(--accent)"
                strokeWidth={1.4}
                strokeLinejoin="round"
                strokeLinecap="round"
                opacity={1 - index * 0.28}
                vectorEffect="non-scaling-stroke"
              />
            )
        )}
      </svg>
      {widget.labels.length > 0 && (
        <div className="composed-chart-labels">
          {widget.labels.map((label) => <span key={label}>{label}</span>)}
        </div>
      )}
      {widget.series.length > 1 && (
        <div className="composed-legend">
          {widget.series.map((entry) => <span key={entry.label}>{entry.label}</span>)}
        </div>
      )}
    </>
  );
}

function WidgetPanel({ widget }: { widget: Widget }) {
  switch (widget.widget) {
    case "stat":
      return (
        <>
          <span className="composed-stat-label">{widget.label}</span>
          <span className="composed-stat-value">
            {widget.value}
            {widget.unit !== null && <span className="composed-stat-unit">{widget.unit}</span>}
          </span>
          {widget.delta !== null && (
            <span className="composed-stat-delta" style={{ color: trendColor(widget.trend) }}>
              {widget.delta}
            </span>
          )}
        </>
      );
    case "text":
      return (
        <>
          <PanelTitle title={widget.title} />
          <p className="composed-text">{widget.body}</p>
        </>
      );
    case "list": {
      const Tag = widget.ordered ? "ol" : "ul";
      return (
        <>
          <PanelTitle title={widget.title} />
          <Tag className="composed-list">
            {widget.items.map((item, index) => (
              <li key={`${item.text}-${index}`}>
                <span>{item.text}</span>
                {item.note !== null && <span className="composed-note">{item.note}</span>}
              </li>
            ))}
          </Tag>
        </>
      );
    }
    case "key_value":
      return (
        <>
          <PanelTitle title={widget.title} />
          <dl className="composed-pairs">
            {widget.pairs.map((pair, index) => (
              <div key={`${pair.text}-${index}`}>
                <dt>{pair.text}</dt>
                <dd>{pair.note ?? ""}</dd>
              </div>
            ))}
          </dl>
        </>
      );
    case "table":
      return (
        <>
          <PanelTitle title={widget.title} />
          {/* Its own scroller: a wide table must not push the surface sideways. */}
          <div className="composed-table-scroll">
            <table className="composed-table">
              <thead>
                <tr>{widget.columns.map((column) => <th key={column}>{column}</th>)}</tr>
              </thead>
              <tbody>
                {widget.rows.map((row, rowIndex) => (
                  <tr key={rowIndex}>
                    {row.map((cell, cellIndex) => <td key={cellIndex}>{cell}</td>)}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      );
    case "chart":
      return <ChartPanel widget={widget} />;
    case "progress":
      return (
        <>
          <span className="composed-stat-label">{widget.label}</span>
          <div
            className="composed-progress"
            role="progressbar"
            aria-valuenow={Math.round(widget.value * 100)}
            aria-valuemin={0}
            aria-valuemax={100}
          >
            <div
              className="composed-progress-fill"
              style={{ width: `${(widget.value * 100).toFixed(1)}%` }}
            />
          </div>
          <span className="composed-note">
            {widget.note ?? `${Math.round(widget.value * 100)}%`}
          </span>
        </>
      );
    case "timeline":
      return (
        <>
          <PanelTitle title={widget.title} />
          <ol className="composed-timeline">
            {widget.events.map((event, index) => (
              <li key={`${event.at}-${index}`}>
                <span className="composed-timeline-at">{event.at}</span>
                <span className="composed-timeline-label">{event.label}</span>
                {event.note !== null && <span className="composed-note">{event.note}</span>}
              </li>
            ))}
          </ol>
        </>
      );
  }
}

export function ComposedSurfaceView({ surface }: { surface: ComposedSurface }) {
  return (
    <section className="composed-surface" aria-label={surface.title}>
      <header className="composed-header">
        <h2>{surface.title}</h2>
        {surface.subtitle !== null && <p>{surface.subtitle}</p>}
      </header>
      <div className="composed-grid">
        {surface.widgets.map((widget, index) => (
          <article
            key={index}
            className="composed-panel"
            data-widget={widget.widget}
            style={{ gridColumn: `span ${spanColumns(widget.span)}` }}
          >
            <WidgetPanel widget={widget} />
          </article>
        ))}
      </div>
    </section>
  );
}
