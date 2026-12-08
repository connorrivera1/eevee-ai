import { useMemo, useState } from "react";
import CrewCore from "./CrewCore";
import {
  crewElapsedMs,
  crewFailureReason,
  crewHeadline,
  crewObjectiveLine,
  crewPlainReply,
  elapsedLabel,
  isRunning,
  orderCrewJobs,
  summarizeCrew,
  type CrewJob,
} from "./crewModel";
import {
  agentForJob,
  groupJobsByTeam,
  type TeamGroup,
} from "./crewTeams";

export interface CrewSectionProps {
  jobs: readonly CrewJob[];
  /** The HUD's wall clock, so a running job's elapsed figure ticks. */
  nowUnixMs: number;
  /** Local-time formatter, injected so the component stays pure. */
  formatClock: (unixMs: number) => string;
  /** Dismiss, when the surface is a panel he opened. */
  onClose?: () => void;
}

/**
 * THE COMPANY (owner, 2026-08-06 night, second sheet): eight named teams
 * around the plexus core, every agent a NAME on a team, and the work
 * reading as chat — Eevee messages a team in plain English, the agent
 * answers short and casual. Hover a team to lift it; click into it for
 * the full roster and the team's log.
 *
 * Honesty rules carried from the registry: the roster is seats, not
 * activity — quiet members read "standing by"; the log renders ONLY real
 * exchanges (`crewPlainReply` condenses each reply to two sentences).
 */
export default function CrewSection({
  jobs,
  nowUnixMs,
  formatClock,
  onClose,
}: CrewSectionProps) {
  const groups = useMemo(() => groupJobsByTeam(jobs), [jobs]);
  const counts = useMemo(() => summarizeCrew(jobs), [jobs]);
  const headline = crewHeadline(jobs);
  const [hovered, setHovered] = useState<string | null>(null);
  const [openTeamId, setOpenTeamId] = useState<string | null>(null);
  const [agentFilter, setAgentFilter] = useState<string | null>(null);

  // The open panel follows live data, not the click-time snapshot.
  const openGroup: TeamGroup | null =
    openTeamId === null
      ? null
      : (groups.find((group) => group.team.id === openTeamId) ?? null);

  // THE GLOBAL MAP is the landing view (owner: "this needs to be what I
  // see as soon as I open the crew tab"). Full density, bennett-style:
  // team ring at 20%, duty leaves at 27%, the ENTIRE roster as agent
  // nodes at 35%/43% in each team's sector, integrations as key nodes at
  // the sector edges. Every node is real: seats, duties and tools from
  // the registry; live status from the job stream.
  const nodes = useMemo(() => {
    const count = groups.length;
    return groups.map((group, index) => {
      const angle = (index / count) * Math.PI * 2 - Math.PI / 2;
      const at = (radius: number, theta: number) => ({
        x: 50 + Math.cos(theta) * radius,
        y: 50 + Math.sin(theta) * radius,
      });
      const team = at(20, angle);
      // Latest status per named agent, from real jobs only.
      const statusByName = new Map<string, string>();
      for (const job of orderCrewJobs(group.jobs)) {
        const { name } = agentForJob(job);
        if (!statusByName.has(name)) statusByName.set(name, job.status);
      }
      const duties = group.team.duties.map((duty, dutyIndex) => {
        const spreadCount = group.team.duties.length;
        const t = spreadCount === 1 ? 0 : dutyIndex / (spreadCount - 1) - 0.5;
        return { duty, ...at(30.5, angle + t * 0.46) };
      });
      const roster = group.team.roster.map((name, seat) => {
        const inner = seat % 2 === 0;
        const row = inner ? 35 : 43;
        const rowSeats = Math.ceil(group.team.roster.length / 2);
        const rowIndex = Math.floor(seat / 2);
        const t = rowSeats === 1 ? 0 : rowIndex / (rowSeats - 1) - 0.5;
        return {
          name,
          status: statusByName.get(name) ?? null,
          ...at(row, angle + t * 0.62),
        };
      });
      const integrations = group.team.integrations.map((integration, keyIndex) => {
        const spreadCount = group.team.integrations.length;
        const t = spreadCount === 1 ? 0 : keyIndex / (spreadCount - 1) - 0.5;
        return { integration, ...at(50, angle + t * 0.4) };
      });
      return { group, angle, team, duties, roster, integrations };
    });
  }, [groups]);

  // The team log: every exchange, oldest first, each line a named person
  // saying one short plain-English thing.
  const log = useMemo(() => {
    if (openGroup === null) return [];
    const ordered = [...openGroup.jobs].sort(
      (a, b) => a.started_at_unix_ms - b.started_at_unix_ms,
    );
    const lines: {
      key: string;
      who: string;
      isEevee: boolean;
      text: string;
      at: number;
    }[] = [];
    for (const job of ordered) {
      const { name } = agentForJob(job);
      if (agentFilter !== null && name !== agentFilter) continue;
      lines.push({
        key: `${job.id}-ask`,
        who: "Eevee",
        isEevee: true,
        text: `${name} — ${crewObjectiveLine(job, 200)}`,
        at: job.started_at_unix_ms,
      });
      const reply = crewPlainReply(job);
      const failure = crewFailureReason(job);
      if (isRunning(job)) {
        lines.push({
          key: `${job.id}-status`,
          who: name,
          isEevee: false,
          text: `On it — ${elapsedLabel(crewElapsedMs(job, nowUnixMs))} in.`,
          at: nowUnixMs,
        });
      } else if (reply !== null) {
        lines.push({
          key: `${job.id}-reply`,
          who: name,
          isEevee: false,
          text: reply,
          at: job.finished_at_unix_ms ?? job.started_at_unix_ms,
        });
      } else if (failure !== null) {
        lines.push({
          key: `${job.id}-failure`,
          who: name,
          isEevee: false,
          text: `Hit a wall: ${failure}`,
          at: job.finished_at_unix_ms ?? job.started_at_unix_ms,
        });
      } else {
        lines.push({
          key: `${job.id}-silent`,
          who: name,
          isEevee: false,
          text: "Wrapped up without a report.",
          at: job.finished_at_unix_ms ?? job.started_at_unix_ms,
        });
      }
    }
    return lines;
  }, [openGroup, agentFilter, nowUnixMs]);

  return (
    <section className="crew-map" aria-label={`Crew: ${headline}`}>
      <header className="crew-map-head">
        <span className="crew-map-title">THE COMPANY</span>
        <span className="crew-map-count">
          8 teams · {counts.total} jobs
          {counts.running > 0 ? ` · ${counts.running} live` : ""}
          {counts.unheard > 0 ? ` · ${counts.unheard} unheard` : ""}
        </span>
        {onClose && (
          <button
            type="button"
            className="crew-map-close"
            aria-label="Close the crew page"
            onClick={onClose}
          >
            [ close ]
          </button>
        )}
      </header>

      <div className="crew-map-field">
        <div className="crew-map-stage">
          {/* Wires: centre → teams (dashed), team → duties and keys
              (dotted), team → agents at a whisper so the sectors read as
              constellations rather than mud. */}
          <svg
            className="crew-map-wires"
            viewBox="0 0 100 100"
            preserveAspectRatio="none"
          >
            {nodes.map(({ group, team, duties, roster, integrations }) => (
              <g
                key={group.team.id}
                className={
                  hovered === null || hovered === group.team.id
                    ? "is-lit"
                    : "is-dim"
                }
                style={{ "--team": group.team.color } as React.CSSProperties}
              >
                <line x1="50" y1="50" x2={team.x} y2={team.y} />
                {duties.map(({ duty, x, y }) => (
                  <line key={duty} x1={team.x} y1={team.y} x2={x} y2={y} />
                ))}
                {integrations.map(({ integration, x, y }) => (
                  <line
                    key={integration.name}
                    x1={team.x}
                    y1={team.y}
                    x2={x}
                    y2={y}
                  />
                ))}
                {roster.map(({ name, x, y }) => (
                  <line
                    key={name}
                    className="is-agent-wire"
                    x1={team.x}
                    y1={team.y}
                    x2={x}
                    y2={y}
                  />
                ))}
              </g>
            ))}
          </svg>

          {/* Eevee — the plexus core at the centre of her company. */}
          <div className="crew-map-core" aria-label="Eevee">
            <CrewCore />
          </div>

          {nodes.map(({ group, team, duties, roster, integrations }) => {
            const teamClass =
              hovered === null || hovered === group.team.id
                ? "is-lit"
                : "is-dim";
            const live = group.activeNames.size;
            return (
              <div
                key={group.team.id}
                style={{ "--team": group.team.color } as React.CSSProperties}
              >
                <button
                  type="button"
                  className={`crew-map-dept ${teamClass}${live > 0 ? " is-live" : ""}`}
                  style={{ left: `${team.x}%`, top: `${team.y}%` }}
                  onMouseEnter={() => setHovered(group.team.id)}
                  onMouseLeave={() => setHovered(null)}
                  onFocus={() => setHovered(group.team.id)}
                  onBlur={() => setHovered(null)}
                  onClick={() => {
                    setOpenTeamId(group.team.id);
                    setAgentFilter(null);
                  }}
                  aria-label={`${group.team.name}: ${group.team.roster.length} agents, ${group.jobs.length} jobs${live > 0 ? `, ${live} working now` : ""}`}
                >
                  <span className="crew-map-dept-ring" aria-hidden="true">
                    <svg viewBox="0 0 24 24" aria-hidden="true">
                      <circle cx="9" cy="8" r="3" />
                      <path d="M3.5 20a5.5 5.5 0 0 1 11 0" />
                      <circle cx="17" cy="9" r="2.2" />
                    </svg>
                    {live > 0 && <i className="crew-map-dept-live">{live}</i>}
                  </span>
                  <span className="crew-map-dept-name">{group.team.name}</span>
                </button>

                {duties.map(({ duty, x, y }) => (
                  <span
                    key={duty}
                    className={`crew-map-duty ${teamClass}`}
                    style={{ left: `${x}%`, top: `${y}%` }}
                    title={`${group.team.name}: ${duty}`}
                  >
                    <svg viewBox="0 0 24 24" aria-hidden="true">
                      <path d="M6 3h9l4 4v14H6z" />
                      <path d="M9 11h7M9 15h5" />
                    </svg>
                    <em>{duty}</em>
                  </span>
                ))}

                {roster.map(({ name, status, x, y }) => (
                  <button
                    key={name}
                    type="button"
                    className={`crew-map-seat ${teamClass}${
                      status === "running" ? " is-working" : ""
                    }${status === "failed" ? " is-failed" : ""}`}
                    style={{ left: `${x}%`, top: `${y}%` }}
                    onMouseEnter={() => setHovered(group.team.id)}
                    onMouseLeave={() => setHovered(null)}
                    onClick={() => {
                      setOpenTeamId(group.team.id);
                      setAgentFilter(name);
                    }}
                    aria-label={`${name} (${group.team.name})${
                      status === "running" ? ", working now" : ""
                    }`}
                    title={`${name} — ${group.team.name}`}
                  >
                    <svg viewBox="0 0 24 24" aria-hidden="true">
                      <circle cx="12" cy="9" r="3.4" />
                      <path d="M5.5 20a6.5 6.5 0 0 1 13 0" />
                    </svg>
                  </button>
                ))}

                {integrations.map(({ integration, x, y }) => (
                  <span
                    key={integration.name}
                    className={`crew-map-key ${teamClass}${
                      integration.dormant === true ? " is-dormant" : ""
                    }`}
                    style={{ left: `${x}%`, top: `${y}%` }}
                    title={`${group.team.name}: ${integration.name}${
                      integration.dormant === true ? " (dormant — owner-gated)" : ""
                    }`}
                  >
                    <svg viewBox="0 0 24 24" aria-hidden="true">
                      <circle cx="8" cy="12" r="3.2" />
                      <path d="M11 12h9m-3 0v3m-3-3v2" />
                    </svg>
                  </span>
                ))}
              </div>
            );
          })}
        </div>
      </div>

      {openGroup !== null && (
        <aside
          className="crew-map-dialog"
          aria-label={`${openGroup.team.name} team`}
          style={{ "--team": openGroup.team.color } as React.CSSProperties}
        >
          <header className="crew-map-dialog-head">
            <span>
              {openGroup.team.name}
              {" // "}
              <em>
                {openGroup.team.roster.length} agents ·{" "}
                {openGroup.activeNames.size} working
              </em>
            </span>
            <button
              type="button"
              onClick={() => {
                setOpenTeamId(null);
                setAgentFilter(null);
              }}
              aria-label="Close the team panel"
            >
              ✕
            </button>
          </header>

          <p className="crew-map-charter">{openGroup.team.charter}</p>
          <p className="crew-map-capabilities">{openGroup.team.capabilities}</p>

          {/* The roster: every named seat, honest about who is doing what. */}
          <div className="crew-map-roster" role="list">
            {openGroup.team.roster.map((name) => {
              const working = openGroup.activeNames.has(name);
              const hasHistory = openGroup.jobs.some(
                (teamJob) => agentForJob(teamJob).name === name,
              );
              return (
                <button
                  key={name}
                  type="button"
                  role="listitem"
                  className={`crew-map-member${working ? " is-working" : ""}${
                    agentFilter === name ? " is-filtered" : ""
                  }`}
                  onClick={() =>
                    setAgentFilter(agentFilter === name ? null : name)
                  }
                  title={
                    working
                      ? `${name} is working right now`
                      : hasHistory
                        ? `${name} — see their exchanges`
                        : `${name} — standing by`
                  }
                >
                  <i aria-hidden="true" />
                  {name}
                </button>
              );
            })}
          </div>

          {/* The team log — real exchanges only, short and casual. */}
          <div className="crew-map-log" role="log" aria-label="Team log">
            {log.length === 0 ? (
              <p className="crew-map-log-empty">
                {agentFilter !== null
                  ? `${agentFilter} is standing by — no exchanges yet.`
                  : "No exchanges in this team yet. When Eevee messages them, the conversation lands here."}
              </p>
            ) : (
              log.map((line) => (
                <p
                  key={line.key}
                  className={line.isEevee ? "from-eevee" : "from-agent"}
                >
                  <b>{line.who}</b>
                  {line.text}
                  <time>{formatClock(line.at)}</time>
                </p>
              ))
            )}
          </div>
        </aside>
      )}
    </section>
  );
}

export type { CrewJob, CrewRoster } from "./crewModel";
