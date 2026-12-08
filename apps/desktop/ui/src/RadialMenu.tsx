import {
  polarToCartesian,
  segmentPath,
  type RadialMenu as RadialMenuView,
  type RadialSegment,
} from "./radialMenuModel";

interface RadialMenuProps {
  menu: RadialMenuView;
  /** Currently highlighted segment (pointer or hand tracker). */
  focusedId?: string | null;
  onSelect?: (segment: RadialSegment) => void;
}

const SIZE = 260;
const CENTRE = SIZE / 2;
const INNER = 52;
const OUTER = 118;
const LABEL_RADIUS = (INNER + OUTER) / 2;

/**
 * The segmented command dial from the reel. Disabled segments are drawn, not
 * hidden: the owner should be able to see that a capability exists and why it
 * is currently out of reach. Selecting an approval-gated segment still routes
 * through the canonical approval flow — the dial marks it, it does not grant
 * it.
 */
export default function RadialMenu({
  menu,
  focusedId = null,
  onSelect,
}: RadialMenuProps) {
  if (menu.segments.length === 0) {
    return (
      <div className="radial-menu is-empty" role="status">
        <p className="radial-empty">{menu.empty_reason ?? "No tools available."}</p>
      </div>
    );
  }

  return (
    <div className="radial-menu" role="menu" aria-label="Command dial">
      <svg
        className="radial-svg"
        viewBox={`0 0 ${SIZE} ${SIZE}`}
        width={SIZE}
        height={SIZE}
      >
        {menu.segments.map((segment) => {
          const focused = focusedId === segment.id;
          const label = polarToCartesian(
            CENTRE,
            CENTRE,
            LABEL_RADIUS,
            segment.mid_deg,
          );
          const classes = [
            "radial-seg",
            segment.enabled ? "is-enabled" : "is-disabled",
            focused ? "is-focused" : "",
            segment.requires_approval ? "needs-approval" : "",
            segment.overflow ? "is-overflow" : "",
          ]
            .filter(Boolean)
            .join(" ");
          return (
            <g
              key={segment.id}
              className={classes}
              role="menuitem"
              aria-disabled={segment.enabled ? undefined : "true"}
              aria-label={
                segment.enabled
                  ? segment.requires_approval
                    ? `${segment.label} — needs your approval`
                    : segment.label
                  : `${segment.label} — unavailable: ${segment.disabled_reason ?? "no reason reported"}`
              }
              onClick={
                onSelect === undefined || !segment.enabled
                  ? undefined
                  : () => onSelect(segment)
              }
            >
              <path
                className="radial-seg-path"
                d={segmentPath(segment, CENTRE, CENTRE, INNER, OUTER)}
              />
              <text
                className="radial-seg-label"
                x={label.x}
                y={label.y}
                textAnchor="middle"
                dominantBaseline="middle"
              >
                {segment.label}
              </text>
              {segment.requires_approval && segment.enabled && (
                <circle
                  className="radial-seg-approval"
                  cx={label.x}
                  cy={label.y + 13}
                  r={2}
                />
              )}
            </g>
          );
        })}

      </svg>
      {/* The App-level persistent ring remains behind the dial. Mounting a
          second ring here would restart its arcs and duplicate Eevee. */}
      {menu.hidden_count > 0 && (
        <p className="radial-hidden-note">
          {menu.hidden_count} more tool{menu.hidden_count === 1 ? "" : "s"} not shown
        </p>
      )}
    </div>
  );
}
