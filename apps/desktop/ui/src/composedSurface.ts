/**
 * The webview's half of a view Eevee composed herself.
 *
 * Mirrors `crates/eevee-runtime/src/composed_surface.rs`, which is where the
 * validation happens and where the reasoning about why this is data rather than
 * markup is written down. This file's job is narrow: read what arrived, refuse
 * what does not fit the shape, and hand the rest to the renderer.
 *
 * # Why it re-checks something Rust already validated
 *
 * Not distrust of the runtime — the payload has genuinely been validated once,
 * and this is not a second security boundary. It is that `parseComposedSurface`
 * is what turns `unknown` off the event bus into a typed value, and a cast would
 * be a lie the type system then propagates into every renderer branch. The
 * checks are the price of the types being true.
 */

/** How wide a widget sits, in a four-column grid. */
export type Span = "quarter" | "half" | "three_quarters" | "full";

/**
 * Whether a change is good news or bad.
 *
 * Not a direction — see `composed_surface.rs`. The colour communicates valence,
 * and the first render of this surface showed a 48ms latency DROP in fault red
 * because the field used to say "down".
 */
export type Trend = "positive" | "negative" | "neutral";

export type ChartKind = "line" | "bar" | "area";

export interface ListItem {
  text: string;
  note: string | null;
}

export interface TimelineEvent {
  at: string;
  label: string;
  note: string | null;
}

export interface Series {
  label: string;
  points: number[];
}

export type WidgetBody =
  | {
    widget: "stat";
    label: string;
    value: string;
    unit: string | null;
    delta: string | null;
    trend: Trend | null;
  }
  | { widget: "text"; title: string | null; body: string }
  | { widget: "list"; title: string | null; items: ListItem[]; ordered: boolean }
  | { widget: "table"; title: string | null; columns: string[]; rows: string[][] }
  | {
    widget: "chart";
    title: string | null;
    kind: ChartKind;
    labels: string[];
    series: Series[];
  }
  | { widget: "progress"; label: string; value: number; note: string | null }
  | { widget: "timeline"; title: string | null; events: TimelineEvent[] }
  | { widget: "key_value"; title: string | null; pairs: ListItem[] };

export type Widget = WidgetBody & { span: Span };

export interface ComposedSurface {
  title: string;
  subtitle: string | null;
  widgets: Widget[];
}

const SPANS: readonly Span[] = ["quarter", "half", "three_quarters", "full"];
const TRENDS: readonly Trend[] = ["positive", "negative", "neutral"];
const CHART_KINDS: readonly ChartKind[] = ["line", "bar", "area"];

function str(value: unknown): string | null {
  return typeof value === "string" && value.trim() !== "" ? value : null;
}

function listItems(value: unknown): ListItem[] | null {
  if (!Array.isArray(value)) return null;
  const items: ListItem[] = [];
  for (const entry of value) {
    if (typeof entry !== "object" || entry === null) return null;
    const text = str((entry as { text?: unknown }).text);
    if (text === null) return null;
    items.push({ text, note: str((entry as { note?: unknown }).note) });
  }
  return items;
}

/**
 * Read one widget, or null when it is not one we can draw.
 *
 * Returning null rather than throwing because a surface with one bad panel
 * should still show the other eleven — the alternative is that a single typo
 * costs him the whole view, which is a worse answer than a view with a gap.
 */
function parseWidget(value: unknown): Widget | null {
  if (typeof value !== "object" || value === null) return null;
  const record = value as Record<string, unknown>;
  const span = SPANS.includes(record.span as Span) ? (record.span as Span) : "half";
  const title = str(record.title);

  // `widget` or `type` — see `composed_surface.rs`. Rust accepts both and
  // re-serialises as `widget`, so this only matters for a payload that reached
  // the webview by another route; agreeing here costs nothing and a
  // disagreement would parse in Rust and vanish on screen.
  switch (record.widget ?? record.type) {
    case "stat": {
      const label = str(record.label);
      const statValue = str(record.value);
      if (label === null || statValue === null) return null;
      return {
        widget: "stat",
        span,
        label,
        value: statValue,
        unit: str(record.unit),
        delta: str(record.delta),
        trend: TRENDS.includes(record.trend as Trend) ? (record.trend as Trend) : null,
      };
    }
    case "text": {
      const body = str(record.body);
      return body === null ? null : { widget: "text", span, title, body };
    }
    case "list": {
      const items = listItems(record.items);
      return items === null || items.length === 0
        ? null
        : { widget: "list", span, title, items, ordered: record.ordered === true };
    }
    case "key_value": {
      const pairs = listItems(record.pairs);
      return pairs === null || pairs.length === 0
        ? null
        : { widget: "key_value", span, title, pairs };
    }
    case "table": {
      if (!Array.isArray(record.columns) || !Array.isArray(record.rows)) return null;
      const columns = record.columns.filter((column): column is string =>
        typeof column === "string"
      );
      if (columns.length === 0 || columns.length !== record.columns.length) return null;
      const rows: string[][] = [];
      for (const row of record.rows) {
        if (!Array.isArray(row) || row.length !== columns.length) return null;
        rows.push(row.map((cell) => (typeof cell === "string" ? cell : String(cell ?? ""))));
      }
      return { widget: "table", span, title, columns, rows };
    }
    case "chart": {
      if (!Array.isArray(record.series)) return null;
      const series: Series[] = [];
      // Both series shapes — see `composed_surface.rs`. Rust normalises to the
      // flat form before this ever runs; agreeing here keeps the two ends from
      // disagreeing about a payload that arrived by any other route.
      let derived: string[] = [];
      for (const entry of record.series) {
        if (typeof entry !== "object" || entry === null) return null;
        const row = entry as Record<string, unknown>;
        const label = str(row.label) ?? str(row.name);
        const raw = Array.isArray(row.points)
          ? row.points
          : Array.isArray(row.data)
            ? row.data
            : null;
        if (label === null || raw === null || raw.length === 0) return null;
        const points: number[] = [];
        const here: string[] = [];
        for (const point of raw) {
          if (typeof point === "number") {
            points.push(point);
            continue;
          }
          if (typeof point !== "object" || point === null) return null;
          const pair = point as Record<string, unknown>;
          const at = str(pair.label);
          if (at !== null) here.push(at);
          const value = typeof pair.value === "number" ? pair.value : pair.y;
          if (typeof value !== "number") return null;
          points.push(value);
        }
        // A non-finite point makes every scale computed from it NaN, and the
        // whole chart renders as an empty box. Refuse the panel instead.
        if (!points.every((point) => Number.isFinite(point))) return null;
        if (derived.length === 0 && here.length === points.length) derived = here;
        series.push({ label, points });
      }
      if (series.length === 0) return null;
      const labels = Array.isArray(record.labels)
        ? record.labels.filter((label): label is string => typeof label === "string")
        : derived;
      return {
        widget: "chart",
        span,
        title,
        kind: CHART_KINDS.includes(record.kind as ChartKind)
          ? (record.kind as ChartKind)
          : "line",
        labels,
        series,
      };
    }
    case "progress": {
      const label = str(record.label);
      const fraction = record.value;
      if (
        label === null
        || typeof fraction !== "number"
        || !Number.isFinite(fraction)
        || fraction < 0
        || fraction > 1
      ) {
        return null;
      }
      return { widget: "progress", span, label, value: fraction, note: str(record.note) };
    }
    case "timeline": {
      if (!Array.isArray(record.events)) return null;
      const events: TimelineEvent[] = [];
      for (const entry of record.events) {
        if (typeof entry !== "object" || entry === null) return null;
        const at = str((entry as { at?: unknown }).at);
        const label = str((entry as { label?: unknown }).label);
        if (at === null || label === null) return null;
        events.push({ at, label, note: str((entry as { note?: unknown }).note) });
      }
      return events.length === 0 ? null : { widget: "timeline", span, title, events };
    }
    default:
      return null;
  }
}

/** Read a whole composed surface, or null when there is nothing to draw. */
export function parseComposedSurface(value: unknown): ComposedSurface | null {
  if (typeof value !== "object" || value === null) return null;
  const record = value as Record<string, unknown>;
  const title = str(record.title);
  if (title === null || !Array.isArray(record.widgets)) return null;
  const widgets = record.widgets
    .map(parseWidget)
    .filter((widget): widget is Widget => widget !== null);
  // Every panel unreadable is a surface with nothing on it. Raising an empty
  // frame and reporting it shown is the lie the acknowledgement exists to stop.
  if (widgets.length === 0) return null;
  return { title, subtitle: str(record.subtitle), widgets };
}

/** Grid columns a span occupies, out of four. */
export function spanColumns(span: Span): number {
  switch (span) {
    case "quarter":
      return 1;
    case "half":
      return 2;
    case "three_quarters":
      return 3;
    case "full":
      return 4;
  }
}

/**
 * Points as an SVG polyline path, scaled into a unit box.
 *
 * Kept here rather than in the component so the arithmetic is testable without
 * rendering: the flat-series case below is the one that silently produced an
 * invisible chart, and it is much easier to pin as a number than as a pixel.
 */
export function chartGeometry(
  series: Series[],
  width: number,
  height: number,
): { label: string; points: string; bars: { x: number; y: number; w: number; h: number }[] }[] {
  const all = series.flatMap((entry) => entry.points);
  const low = Math.min(...all);
  const high = Math.max(...all);
  // A flat series has zero range, and dividing by it puts every point at NaN —
  // an empty chart presented as data. Give it a floor and draw the line through
  // the middle, which is what a flat series actually looks like.
  const range = high - low === 0 ? 1 : high - low;
  const base = high - low === 0 ? low - 0.5 : low;

  return series.map((entry) => {
    const step = entry.points.length > 1 ? width / (entry.points.length - 1) : 0;
    const y = (point: number) => height - ((point - base) / range) * height;
    const points = entry.points
      .map((point, index) => `${(index * step).toFixed(2)},${y(point).toFixed(2)}`)
      .join(" ");
    const barWidth = entry.points.length > 0 ? (width / entry.points.length) * 0.7 : 0;
    const bars = entry.points.map((point, index) => {
      const top = y(point);
      return {
        x: (width / entry.points.length) * index + barWidth * 0.2,
        y: top,
        w: barWidth,
        h: Math.max(1, height - top),
      };
    });
    return { label: entry.label, points, bars };
  });
}
