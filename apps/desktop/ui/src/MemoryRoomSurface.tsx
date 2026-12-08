import { useMemo, useState } from "react";
import {
  isProtectedMemory,
  memoryConfidenceLabel,
  memoryWireLabel,
  orderedOwnerMemories,
  visibleMemoryContent,
  visibleMemorySource,
  visibleMemorySubject,
} from "./memoryModel";
import type {
  MemoryCategory,
  MemoryRecordView,
  OwnerMemorySettings,
} from "./types";
import "./memoryRoom.css";

/**
 * The Memory room — the full-screen, browsable sibling of the compact
 * `MemorySection` drawer. The drawer GOVERNS (switches, corrections,
 * deletion); this room READS: what she has retained about the owner and the
 * work, grouped by category, every record carrying its provenance so a belief
 * can be audited back to where it came from. Nothing here mutates — the
 * standing facts in the rail are stated read-only, and changing them is done
 * by asking her.
 */
export interface MemoryRoomSurfaceProps {
  records: readonly MemoryRecordView[];
  settings: OwnerMemorySettings;
  entering: boolean;
  formatClock: (unixMs: number) => string;
  onExit: () => void;
}

/** Section order: the owner first, then how she runs, then what she thinks. */
const CATEGORY_ORDER: readonly MemoryCategory[] = [
  "user",
  "operational",
  "analytical",
  "interaction",
];

/*
 * The filter is a pure string function over the VISIBLE subject and content —
 * `visibleMemory*` rather than the raw fields on purpose, so a protected
 * record (secret / high_risk) cannot be located by typing fragments of the
 * text the room is refusing to display. Exported so the test can exercise it
 * directly: `renderToStaticMarkup` only ever shows the initial (empty-query)
 * state, and simulated typing is not a thing the house tests do.
 */
// The filter lives beside the room and the test needs it as a pure function:
// eslint-disable-next-line react-refresh/only-export-components
export function filterMemoryRoomRecords(
  records: readonly MemoryRecordView[],
  query: string,
): MemoryRecordView[] {
  const needle = query.trim().toLowerCase();
  if (needle === "") return [...records];
  return records.filter(
    (record) =>
      visibleMemorySubject(record).toLowerCase().includes(needle) ||
      visibleMemoryContent(record).toLowerCase().includes(needle),
  );
}

interface MemoryRoomGroup {
  category: MemoryCategory;
  records: MemoryRecordView[];
}

function groupByCategory(
  records: readonly MemoryRecordView[],
): MemoryRoomGroup[] {
  return CATEGORY_ORDER.map((category) => ({
    category,
    records: records.filter((record) => record.category === category),
  })).filter((group) => group.records.length > 0);
}

function RecordCard({
  record,
  formatClock,
}: {
  record: MemoryRecordView;
  formatClock: (unixMs: number) => string;
}) {
  const protectedMemory = isProtectedMemory(record);
  const provenance = [
    visibleMemorySource(record),
    memoryWireLabel(record.provenance.basis),
    record.provenance.actor_id,
    `observed ${formatClock(record.provenance.observed_at_unix_ms)}`,
    memoryConfidenceLabel(record.confidence),
    `rev ${record.revision}`,
  ];
  if (record.project != null) provenance.push(`project ${record.project}`);
  return (
    <li
      className={`memory-room-card${protectedMemory ? " is-protected" : ""}${
        record.pinned ? " is-pinned" : ""
      }`}
    >
      <div className="memory-room-card-top">
        <span className="memory-room-card-kind">
          {memoryWireLabel(record.kind)}
        </span>
        <span className="memory-room-card-state">
          {memoryWireLabel(record.lifecycle)}
        </span>
        {record.pinned && (
          <span className="memory-room-card-pin" aria-hidden="true">
            ◆
          </span>
        )}
        <span className="memory-room-card-clock">
          {formatClock(record.updated_at_unix_ms)}
        </span>
      </div>
      <p className="memory-room-card-subject">{visibleMemorySubject(record)}</p>
      <p className="memory-room-card-content">{visibleMemoryContent(record)}</p>
      <p className="memory-room-card-provenance">{provenance.join(" · ")}</p>
    </li>
  );
}

export default function MemoryRoomSurface({
  records,
  settings,
  entering,
  formatClock,
  onExit,
}: MemoryRoomSurfaceProps) {
  const [query, setQuery] = useState("");
  const activeQuery = query.trim();
  const groups = useMemo(
    () => groupByCategory(orderedOwnerMemories(filterMemoryRoomRecords(records, query))),
    [records, query],
  );
  const shown = groups.reduce((total, group) => total + group.records.length, 0);
  const held =
    records.length === 1 ? "1 record held" : `${records.length} records held`;
  // Runtime keys, not a hand-kept list: the rail states whatever fields the
  // settings snapshot actually carries, under their real names.
  const facts = (Object.keys(settings) as (keyof OwnerMemorySettings)[]).map(
    (key) => ({ key, value: settings[key] }),
  );

  return (
    <section
      className={`memory-room-surface${entering ? " is-entering" : ""}`}
      aria-label="Memory"
    >
      <div className="memory-room-frame">
        <header className="memory-room-header">
          <div className="memory-room-title">
            <h2>Memory</h2>
            <p className="memory-room-count">
              {held}
              {activeQuery !== "" ? ` · ${shown} shown` : ""}
            </p>
          </div>
          <label className="memory-room-filter">
            <span className="sr-only">Filter records</span>
            <span className="memory-room-filter-mark" aria-hidden="true">
              &gt;
            </span>
            <input
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder="filter records..."
              autoComplete="off"
              spellCheck="false"
            />
          </label>
        </header>

        <aside className="memory-room-rail" aria-label="Memory settings">
          <h3 className="memory-room-rail-heading">Standing facts</h3>
          <ul className="memory-room-facts">
            {facts.map(({ key, value }) => (
              <li key={key} className={value ? "is-on" : "is-off"}>
                <span className="memory-room-fact-label">
                  {memoryWireLabel(key)}
                </span>
                <span className="memory-room-fact-value">
                  {value ? "on" : "off"}
                </span>
              </li>
            ))}
          </ul>
          <p className="memory-room-rail-note">
            Read-only here. Changing these is done by asking her.
          </p>
        </aside>

        <div className="memory-room-records">
          {records.length === 0 ? (
            <p className="memory-room-empty">She holds no records yet.</p>
          ) : shown === 0 ? (
            <p className="memory-room-empty" role="status">
              No records match “{activeQuery}”.
            </p>
          ) : (
            groups.map((group) => (
              <section
                className="memory-room-group"
                key={group.category}
                aria-label={`${memoryWireLabel(group.category)} memory`}
              >
                <h3 className="memory-room-group-heading">
                  <span>{memoryWireLabel(group.category)}</span>
                  <span className="memory-room-group-count">
                    {group.records.length}
                  </span>
                </h3>
                <ul className="memory-room-cards">
                  {group.records.map((record) => (
                    <RecordCard
                      key={record.id}
                      record={record}
                      formatClock={formatClock}
                    />
                  ))}
                </ul>
              </section>
            ))
          )}
        </div>
      </div>

      {/* Bottom-left corner tags, the reel's tiny bracketed flags. */}
      <div className="memory-room-tags">
        <button type="button" className="memory-room-exit" onClick={onExit}>
          [ &gt; exit ]
        </button>
        <span>[ memory ]</span>
        <span>[ {records.length} held ]</span>
      </div>
    </section>
  );
}
