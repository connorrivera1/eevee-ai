import type { CrewJob } from "./crewModel";

/*
 * THE COMPANY (owner, 2026-08-06 night): Eevee no longer "dispatches
 * deputies" — she messages TEAMS, in plain English, and every agent has a
 * name and a team. This file is the org chart: eight teams, their
 * charters, their named rosters, and the deterministic rules that place
 * real work onto real names.
 *
 * Two honesty rules govern everything here:
 *
 *   THE ROSTER IS A REGISTRY, NOT ACTIVITY. Named agents exist the way
 *   seats on a team exist. The UI may show a member as "standing by";
 *   it must never show them doing work no job record backs.
 *
 *   ASSIGNMENT IS DETERMINISTIC. A job maps to the same team and the
 *   same named agent on every render, derived from the job's own fields
 *   — so the org chart is a stable reading of real state, not a shuffle.
 */

export type CrewTeamId =
  | "meridian"
  | "publication"
  | "sales"
  | "engineering"
  | "analytics"
  | "ads"
  | "customer_service"
  | "runtime";

export interface CrewIntegration {
  name: string;
  /** Built but gated off until the owner acts (card, credentials, launch). */
  dormant?: boolean;
}

export interface CrewTeam {
  id: CrewTeamId;
  name: string;
  /** The team's identity colour (owner, 2026-08-07: every team its own,
      blue reserved for the obsidian vault at the centre). CSS color. */
  color: string;
  /** The charter, in the owner's own terms, one breath long. */
  charter: string;
  /** What this team may touch — shown in the team panel, kept honest. */
  capabilities: string;
  /** Named seats. Twenty per team; Runtime keeps two. */
  roster: string[];
  /** The real tools and surfaces wired (or dormant) for this team. */
  integrations: CrewIntegration[];
  /** Standing duties, from the charter — facts about the job, not activity. */
  duties: string[];
}

/*
 * 142 distinct human names, allocated deterministically. Names repeat
 * NOWHERE across teams, so "Priya says…" is unambiguous in any log.
 */
import COMPANY from "./company.json";

/*
 * The seats come from `company.json`, which is also what the Rust side turns
 * into `ROSTER.json` — the roster the specialist matcher routes against.
 *
 * They used to be two lists. This file held 142 people the owner could see on
 * the CREW tab, the matcher held 270 imported personas nobody had ever asked
 * for, and the two shared exactly zero names — so every attempt to task a
 * person he was looking at matched nothing and settled as a refusal. One file
 * now, read by both, because a roster the tab disagrees with is worse than no
 * roster at all.
 */
function seatsOf(teamId: string): string[] {
  const team = COMPANY.teams.find((candidate) => candidate.id === teamId);
  return team === undefined ? [] : team.seats.map((seat) => seat.name);
}

/** The role each seat actually owns, for the team panel. */
export function seatRole(teamId: string, name: string): string | undefined {
  const team = COMPANY.teams.find((candidate) => candidate.id === teamId);
  return team?.seats.find((seat) => seat.name === name)?.role;
}

export const CREW_TEAMS: readonly CrewTeam[] = [
  {
    id: "meridian",
    color: "#7C5CE0",
    name: "Meridian",
    charter: "Keep making the Meridian app better.",
    capabilities:
      "Full read/write on the Meridian repo; ships improvements through the normal review gates.",
    roster: seatsOf("meridian"),
    integrations: [{ name: "Meridian repo" }, { name: "Xcode builds" }],
    duties: ["Polish the app", "Ship improvements", "Guard release quality"],
  },
  {
    id: "publication",
    color: "#E0457B",
    name: "Publication",
    charter:
      "Keep the YouTube channel and TikTok uploading on a regular cadence.",
    capabilities:
      "RankForge pipeline, Buffer publishing, upload scheduling. Publishing holds still respect the human rights-review gate.",
    roster: seatsOf("publication"),
    integrations: [{ name: "RankForge" }, { name: "Buffer" }, { name: "YouTube" }, { name: "TikTok" }],
    duties: ["Queue the uploads", "Hold the cadence", "Clear rights holds"],
  },
  {
    id: "sales",
    color: "#D64545",
    name: "Sales",
    charter:
      "Track how Meridian is doing — sales, revenue, new downloads. (Standing by until the app ships.)",
    capabilities: "Browser access for store and revenue dashboards. Read-only.",
    roster: seatsOf("sales"),
    integrations: [{ name: "Browser", dormant: true }, { name: "App Store stats", dormant: true }],
    duties: ["Track revenue", "Track downloads", "Report the trend"],
  },
  {
    id: "engineering",
    color: "#8A5CF6",
    name: "Engineering",
    charter:
      "Build new Meridian features, debug Eevee in real time, build what she asks for. The team she goes to when anything needs building.",
    capabilities:
      "Full code read/write/create across the repos on the strongest available model (Opus-class). Destructive and spending actions still pass the constitutional approval gates.",
    roster: seatsOf("engineering"),
    integrations: [{ name: "All repos" }, { name: "Shell" }, { name: "Opus-class models" }],
    duties: ["Build Meridian features", "Debug Eevee live", "Build what she asks"],
  },
  {
    id: "analytics",
    color: "#2E9E63",
    name: "Analytics",
    charter:
      "Watch which videos underperform and which fly; sit as a jury on what content to prioritize next.",
    capabilities:
      "Browser access; YouTube and TikTok channel credentials from the Keychain — never stored in code or logs.",
    roster: seatsOf("analytics"),
    integrations: [{ name: "Browser" }, { name: "YouTube creds" }, { name: "TikTok creds" }],
    duties: ["Find underperformers", "Find what flies", "Jury the next bets"],
  },
  {
    id: "ads",
    color: "#E08A2E",
    name: "Ads & Marketing",
    charter:
      "Create the marketing, and when Meridian is live and the owner says go, run the ads.",
    capabilities:
      "Meta Ads pipeline built and DORMANT: every spend requires the owner's explicit ask, per campaign. No payment method is wired yet.",
    roster: seatsOf("ads"),
    integrations: [{ name: "Meta Ads", dormant: true }, { name: "Card", dormant: true }, { name: "Creative tools", dormant: true }],
    duties: ["Make the marketing", "Stage the campaigns", "Spend only on ask"],
  },
  {
    id: "customer_service",
    color: "#17A2B8",
    name: "Customer Service",
    charter:
      "Watch every Meridian email; draft replies for the owner's approval; raise real bugs to Engineering and close the loop with a plain-English fix note.",
    capabilities:
      "Mail read + draft always; SEND only after the owner approves each draft. May escalate to Engineering on its own authority.",
    roster: seatsOf("customer_service"),
    integrations: [{ name: "Meridian mail" }],
    duties: ["Watch the inbox", "Draft for approval", "Escalate real bugs"],
  },
  {
    id: "runtime",
    color: "#64748B",
    name: "Runtime",
    charter: "Two agents making sure everything is running as it should.",
    capabilities:
      "Health checks, schedulers, process watch. Reads everything, restarts only what the constitution already allows.",
    roster: seatsOf("runtime"),
    integrations: [{ name: "Schedulers" }, { name: "Health checks" }],
    duties: ["Keep it all running"],
  },
] as const;

export function crewTeam(id: CrewTeamId): CrewTeam {
  const team = CREW_TEAMS.find((candidate) => candidate.id === id);
  if (team === undefined) throw new Error(`unknown team: ${id}`);
  return team;
}

/*
 * Job → team. Deterministic, keyword-first, honest about its fallback:
 * historical jobs carry no team field, so the routing reads the job's own
 * words. Once the runtime records an explicit team on new jobs, that field
 * wins outright (checked first when present on the payload).
 */
export function teamForJob(job: CrewJob): CrewTeamId {
  const explicit = (job as { team?: string }).team;
  if (typeof explicit === "string") {
    const match = CREW_TEAMS.find((team) => team.id === explicit);
    if (match !== undefined) return match.id;
  }
  const text = `${job.specialist_name ?? ""} ${job.objective}`.toLowerCase();
  const has = (...words: string[]) => words.some((word) => text.includes(word));
  // Watch-shaped asks are Runtime's regardless of WHAT is being watched —
  // "keep an eye on the publish queue" is a watch, not a publication.
  if (has("keep an eye", "monitor", "health", "scheduler", "running as"))
    return "runtime";
  if (has("meridian app", "meridian repo", "meridian")) return "meridian";
  if (
    has(
      "publish", "upload", "buffer", "rankforge", "youtube short",
      "tiktok", "video queue", "post the", "schedule the",
    )
  )
    return "publication";
  if (has("revenue", "downloads", "sales", "app store stats")) return "sales";
  if (has("analytics", "underperform", "views", "retention", "performance report"))
    return "analytics";
  if (has("ad campaign", "meta ads", "marketing", "poster", "promo")) return "ads";
  if (has("email", "inbox", "reply to", "support", "customer")) return "customer_service";
  if (has("fix", "bug", "build", "feature", "code", "repo", "refactor", "debug"))
    return "engineering";
  // The historical shim deputies are repo workers; Engineering is their home.
  return "engineering";
}

/** Stable hash for name assignment. */
function fnv(text: string): number {
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index += 1) {
    hash ^= text.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193);
  }
  return hash >>> 0;
}

/**
 * The issue a job belongs to — retries and repair generations of one
 * problem share one identity, so ONE agent owns it across attempts
 * (owner, 2026-08-07: "one works on one issue while the others are free").
 * Keyed, in order: the durable repair record named in the objective, the
 * retry chain's root, then the job's own id.
 */
export function issueKeyForJob(job: CrewJob): string {
  const repair = job.objective.match(/repair-[0-9a-f]{8,}/i);
  if (repair !== null) return repair[0].toLowerCase();
  if (job.retry_of !== null) return job.retry_of;
  return job.id;
}

/**
 * Job → named agent within its team. Stable across renders, sessions AND
 * retries: the same issue is always the same person. When the runtime
 * starts writing an explicit `agent_name`, that wins.
 */
export function agentForJob(job: CrewJob): { team: CrewTeam; name: string } {
  const team = crewTeam(teamForJob(job));
  const explicit = (job as { agent_name?: string }).agent_name;
  if (typeof explicit === "string" && team.roster.includes(explicit)) {
    return { team, name: explicit };
  }
  const name = team.roster[fnv(issueKeyForJob(job)) % team.roster.length];
  return { team, name };
}

export interface TeamGroup {
  team: CrewTeam;
  jobs: CrewJob[];
  /** Roster members with live work right now, by name. */
  activeNames: Set<string>;
}

/** Every team, every time — an org chart does not hide quiet departments. */
export function groupJobsByTeam(jobs: readonly CrewJob[]): TeamGroup[] {
  const groups = new Map<CrewTeamId, TeamGroup>(
    CREW_TEAMS.map((team) => [
      team.id,
      { team, jobs: [], activeNames: new Set<string>() },
    ]),
  );
  for (const job of jobs) {
    const { team, name } = agentForJob(job);
    const group = groups.get(team.id);
    if (group === undefined) continue;
    group.jobs.push(job);
    if (job.status === "running") group.activeNames.add(name);
  }
  return [...groups.values()];
}
