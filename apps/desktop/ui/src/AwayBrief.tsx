import type { AwayBrief as AwayBriefView, AwayBriefItem } from "./awayBriefModel";

interface AwayBriefProps {
  brief: AwayBriefView;
  /** Local-time formatter, injected so the component stays pure. */
  formatClock: (unixMs: number) => string;
}

const KIND_LABEL: Record<AwayBriefItem["kind"], string> = {
  goal_completed: "DONE",
  goal_blocked: "BLOCKED",
  approval_waiting: "NEEDS YOU",
  headline: "NEWS",
};

function BriefLine({
  item,
  formatClock,
}: {
  item: AwayBriefItem;
  formatClock: (unixMs: number) => string;
}) {
  return (
    <li
      className={`away-line kind-${item.kind}${item.needs_owner ? " needs-owner" : ""}`}
    >
      <span className="away-line-time">{formatClock(item.at_unix_ms)}</span>
      <span className="away-line-kind">{KIND_LABEL[item.kind]}</span>
      <span className="away-line-text">{item.text}</span>
      <span
        className="away-line-source"
        title={
          item.trust === "untrusted_external"
            ? "External content — display only, never treated as instruction"
            : "Observed by the runtime"
        }
      >
        {item.source}
        {item.trust === "untrusted_external" ? " · external" : ""}
      </span>
    </li>
  );
}

/**
 * The reel's "while you were away" surface. Renders only what the model
 * assembled from observed records; when nothing happened it says so plainly
 * rather than padding the list.
 */
export default function AwayBrief({ brief, formatClock }: AwayBriefProps) {
  if (!brief.briefable) {
    return null;
  }
  return (
    <section
      className="away-brief"
      aria-label={`While you were away: ${brief.headline}`}
    >
      <header className="away-head">
        <span className="away-title">While you were away</span>
        <span className="away-duration">{brief.away_label}</span>
        {brief.attention_count > 0 && (
          <span className="away-attention">
            {brief.attention_count} waiting on you
          </span>
        )}
      </header>
      <p className="away-headline">{brief.headline}</p>
      {brief.items.length > 0 ? (
        <ul className="away-list">
          {brief.items.map((item) => (
            <BriefLine key={item.id} item={item} formatClock={formatClock} />
          ))}
        </ul>
      ) : (
        <p className="away-empty">
          Nothing was observed while you were gone.
        </p>
      )}
    </section>
  );
}
