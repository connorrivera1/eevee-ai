//! Which model runs a given seat's work, and what happens when it cannot.
//!
//! # The gap this closes
//!
//! `eevee-runtime`'s roster decides *who* takes a job — the department first,
//! then the person. Nothing decided *which model* that person ran on. Every
//! dispatch reached for the same hardcoded string, written into six different
//! files: `claude-opus-5` in the agent roster and the vision bridge,
//! `claude-sonnet-5` in the analyst, the scout and the conversation gateway.
//! So an agent renaming a variable across twelve files and an agent rewriting
//! the profit engine cost exactly the same, and there was no place in the
//! codebase where a different answer could have been given.
//!
//! This module is that place. It is a lookup table and a fallback order, not a
//! model call: routing that needs a round trip to decide is routing that fails
//! when the thing it is routing around is what is down.
//!
//! # Why the tier follows the risk, not the department
//!
//! The obvious table is one model per team. It is wrong, and the roster is why.
//! Half the seats on the non-engineering teams own source files —
//! `rf/sourcing.py` sits under Publication, `analytics.rs` under Analytics —
//! so "Sales does not code" describes the team's charter rather than its work.
//! And within a single team the stakes are not uniform: on Customer Service,
//! June sweeping an inbox and Ray sending a reply to a paying merchant are the
//! same department and nowhere near the same risk.
//!
//! So the table keys on both, and [`Risk`] wins ties. A seat whose output
//! leaves the machine under the owner's name gets the flagship regardless of
//! which team it sits on, because the money saved on a cheaper model there is
//! not worth one bad email to a customer.
//!
//! # Which backend leads, and why it differs by team
//!
//! Two are already paid for: the Claude CLI rides the Max subscription and
//! Codex rides Pro. The Anthropic *API* path in `eevee-agents::claude` is the
//! metered one, and it is the reason a day of unprompted dispatch can end in a
//! 402 that takes every agent down at once. Spreading the fleet across two
//! subscriptions means one exhausted account degrades it instead of stopping
//! it.
//!
//! Most of the roster therefore leads with Codex. Meridian and Engineering do
//! not — see [`CLAUDE_FIRST_DEPARTMENTS`]. They write the Rust this app is
//! made of and the arithmetic Meridian bills on, and Claude is the only
//! backend with a track record there.
//!
//! The fallback is a real fallback and not a comment: see [`Route::chain`],
//! which always leaves the primary's rate window rather than reaching for
//! another model on the same exhausted account.

use serde::{Deserialize, Serialize};

/// Where a model call is executed.
///
/// The distinction that matters here is billing and rate-limit domain, not
/// vendor. Two backends on the same subscription fail together and so are
/// worthless as each other's fallback.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Backend {
    /// The `codex` CLI, authenticated against the owner's ChatGPT Pro plan.
    /// Free at the margin; limited by a five-hour rolling window that is
    /// shared with his own interactive Codex sessions.
    Codex,
    /// The `claude` CLI, riding the Max subscription. Free at the margin,
    /// limited by the weekly cap.
    ClaudeCli,
    /// The Anthropic HTTP API. Metered, and therefore last: this is the
    /// backend that returns 402 when the credits run out.
    ClaudeApi,
}

impl Backend {
    /// A stable name for logs and receipts.
    pub const fn as_str(self) -> &'static str {
        match self {
            Backend::Codex => "codex",
            Backend::ClaudeCli => "claude-cli",
            Backend::ClaudeApi => "claude-api",
        }
    }

    /// Whether exhausting this backend costs the owner money rather than
    /// patience. Callers surface this so a spend refusal is visible.
    pub const fn is_metered(self) -> bool {
        matches!(self, Backend::ClaudeApi)
    }
}

/// One concrete way to run a task: a backend and the model id it understands.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ModelChoice {
    pub backend: Backend,
    pub model: &'static str,
    /// Reasoning effort, for backends that take one. `None` leaves the
    /// backend's own default alone rather than asserting a value it may not
    /// support.
    pub effort: Option<Effort>,
}

impl ModelChoice {
    const fn new(backend: Backend, model: &'static str, effort: Option<Effort>) -> Self {
        Self {
            backend,
            model,
            effort,
        }
    }

    /// `codex:gpt-5.6-terra` — one token for a log line or a receipt.
    pub fn label(&self) -> String {
        format!("{}:{}", self.backend.as_str(), self.model)
    }
}

/// How hard the model should think before answering.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Effort {
    Low,
    Medium,
    High,
}

impl Effort {
    pub const fn as_str(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
        }
    }
}

// ── The models ───────────────────────────────────────────────────────
//
// Verified live against the CLI on 2026-08-08 rather than taken from a
// changelog: every id below answered a real `codex exec` on his Pro plan.
//
// GPT-5.4 and GPT-5.4-Mini are deliberately absent. They retire for
// ChatGPT-signed-in users on 2026-08-31, and a routing table is exactly the
// wrong place to leave a model that stops existing in three weeks.

/// Flagship. Judgement, code, and anything the owner or a customer reads.
const SOL: ModelChoice = ModelChoice::new(Backend::Codex, "gpt-5.6-sol", Some(Effort::High));
/// Lowest heavy-worker tier. Fetch a page, pull a number, hand it on.
const LUNA: ModelChoice = ModelChoice::new(Backend::Codex, "gpt-5.6-luna", Some(Effort::Low));
/// Deeper reasoning tier. The default for work that compares things and decides.
const TERRA: ModelChoice = ModelChoice::new(Backend::Codex, "gpt-5.6-terra", Some(Effort::Medium));

/// Logical heavy-worker tiers. These are capability levels, never people or
/// user-visible identities. Their ordering is the directive's ordering:
/// Luna is cheapest, Terra reasons deeper, and Sol is maximum rigor.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum LogicalWorkerTier {
    Luna,
    Terra,
    Sol,
}

impl LogicalWorkerTier {
    pub const fn choice(self) -> ModelChoice {
        match self {
            Self::Luna => LUNA,
            Self::Terra => TERRA,
            Self::Sol => SOL,
        }
    }

    pub const fn escalate(self) -> Self {
        match self {
            Self::Luna => Self::Terra,
            Self::Terra | Self::Sol => Self::Sol,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkerSelection {
    pub tier: LogicalWorkerTier,
    pub choice: ModelChoice,
    pub reason: String,
}

/// Deterministically chooses the lowest available tier that satisfies the
/// capability floor, then raises rigor for high consequence or a verified
/// insufficient attempt. Provider availability is runtime input, not guessed.
pub fn select_logical_worker(
    minimum: LogicalWorkerTier,
    preferred: LogicalWorkerTier,
    high_consequence: bool,
    prior_insufficient_attempts: u8,
    available: &[LogicalWorkerTier],
) -> Result<WorkerSelection, String> {
    if preferred < minimum {
        return Err("preferred worker tier cannot be lower than its minimum".into());
    }
    let mut required = preferred;
    if high_consequence {
        required = LogicalWorkerTier::Sol;
    } else {
        for _ in 0..prior_insufficient_attempts.min(2) {
            required = required.escalate();
        }
    }
    let tier = [
        LogicalWorkerTier::Luna,
        LogicalWorkerTier::Terra,
        LogicalWorkerTier::Sol,
    ]
    .into_iter()
    .find(|candidate| *candidate >= required && available.contains(candidate))
    .ok_or_else(|| format!("no available worker satisfies the required {required:?} tier"))?;
    Ok(WorkerSelection {
        tier,
        choice: tier.choice(),
        reason: if high_consequence {
            "high-consequence capability requires maximum rigor".into()
        } else if prior_insufficient_attempts > 0 {
            "a verified insufficient attempt raised the worker tier".into()
        } else {
            "selected the lowest available tier satisfying the capability contract".into()
        },
    })
}

/// The scarce tier. His decision of 2026-08-07, said twice: Fable 5 goes to
/// the ten heaviest seats on each of the two code departments — self-repair,
/// the agent runtime, the scheduler, the money arithmetic — and every Fable
/// dispatch is named to him out loud.
///
/// It is here rather than only in the wrapper script because the wrapper's
/// table is a *default*, applied when nothing routes. Once this crate started
/// handing a model down, that default stopped running, and these twenty seats
/// would have been silently demoted to Opus by a change that never mentioned
/// them. A second table that only wins when the first forgets is not a policy.
const CLAUDE_SCARCE: ModelChoice = ModelChoice::new(Backend::ClaudeCli, "claude-fable-5", None);

/// Subscription-backed Claude, for when Codex's window is spent.
const CLAUDE_DEEP: ModelChoice = ModelChoice::new(Backend::ClaudeCli, "claude-opus-5", None);
const CLAUDE_MID: ModelChoice = ModelChoice::new(Backend::ClaudeCli, "claude-sonnet-5", None);

/// Metered Claude, for when both subscriptions are spent. Last by design.
const CLAUDE_API_DEEP: ModelChoice = ModelChoice::new(Backend::ClaudeApi, "claude-opus-5", None);
const CLAUDE_API_MID: ModelChoice = ModelChoice::new(Backend::ClaudeApi, "claude-sonnet-5", None);

// ── Risk ─────────────────────────────────────────────────────────────

/// What it costs to be wrong in this seat. Overrides the department tier.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Risk {
    /// The output leaves the machine under the owner's name — a reply to a
    /// paying merchant, a published post, an ad that spends money — or it
    /// changes code that ships. Wrong here is expensive and often public.
    Outbound,
    /// Ordinary judgement. Wrong here is caught by the next person to look.
    Standard,
    /// A mechanical read with no judgement in it. Wrong here is caught by the
    /// next run of the same check.
    Routine,
}

/// The tier a department gets before risk is applied.
///
/// Note that this is deliberately *not* "coding teams versus the rest". The
/// roster's own descriptions put source-file owners on five of the eight
/// teams, so a charter-based split would have routed `rf/judge.py` to the
/// small model on the grounds that Publication is a content team.
const fn department_tier(department: &str) -> Risk {
    match department.as_bytes() {
        // Owns Meridian's money arithmetic and Eevee's own runtime. Every
        // seat here writes code the owner ships.
        b"meridian" | b"engineering" => Risk::Outbound,
        // Own real source files, but the blast radius is a render or a
        // scheduled post rather than a merchant's books.
        b"publication" | b"analytics" | b"ads" => Risk::Standard,
        // Read dashboards and mailboxes; the writing seats are lifted back up
        // by their own risk classification below.
        b"sales" | b"customer_service" => Risk::Routine,
        // Two seats watching whether anything is on fire. A missed outage is
        // expensive, so this is not Routine despite the tiny headcount.
        b"runtime" => Risk::Standard,
        _ => Risk::Standard,
    }
}

/// Seats whose work leaves the machine, wherever they sit.
///
/// Kept as ids rather than inferred from the description text, because
/// "sends", "replies" and "publishes" appear in the descriptions of seats that
/// only *read* those surfaces — Tessa reconciles deliveries she never makes.
/// A guessed classifier here fails toward spending more, quietly.
const OUTBOUND_SEATS: &[&str] = &[
    // Customer Service — mail to paying merchants, under his name.
    "ray", "gus", "mabel", // Publication — anything that actually posts.
    "carys", "priya", "anouk", "tobias", // Ads — anything that can spend money.
    "coco", "rex", "sterling", // Reporting the owner reads and acts on.
    "talia", "nia",
];

/// Seats that only count things.
const ROUTINE_SEATS: &[&str] = &["clara", "cole", "victor", "june", "malik", "petra"];

/// Departments that stay on Claude as their first choice.
///
/// The owner's call, and it is an evidence argument rather than a preference:
/// these two write the Rust this app is made of and the arithmetic Meridian
/// bills merchants on, and Claude is the only backend with a track record on
/// that code. Nothing is known about how Sol handles either. Moving the teams
/// with the most expensive failures onto an unmeasured model, on the same day
/// the routing layer itself is new, would be two experiments at once.
///
/// The rest of the roster moves to Codex, which is where the second
/// subscription earns its keep. Note the asymmetry this creates and it is
/// deliberate: an outbound seat on Ads still gets Sol, because Sol is that
/// team's flagship, while an outbound seat here gets Opus.
const CLAUDE_FIRST_DEPARTMENTS: &[&str] = &["meridian", "engineering"];

/// The twenty seats that get the scarce tier, copied from the wrapper table
/// he approved on 2026-08-07 rather than re-derived — the two lists
/// disagreeing is the failure mode, and `the_scarce_tier_matches_the_wrapper`
/// pins them together.
///
/// Chosen by the weight of what each seat owns, not alphabetically.
const SCARCE_SEATS: &[&str] = &[
    // Engineering: self-repair, the agent runtime, the scheduler, the bridge.
    "ada",
    "linus",
    "kernighan",
    "katherine",
    "dijkstra",
    "torvald",
    "barbara",
    "guido",
    "margo",
    "lovelace",
    // Meridian: the money arithmetic and the data that feeds it.
    "ava",
    "mila",
    "noah",
    "ezra",
    "ruth",
    "nora",
    "felix",
    "wren",
    "jasper",
    "hugo",
];

/// The route chosen for one seat, with the reason it was chosen.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Route {
    pub primary: ModelChoice,
    pub risk: Risk,
    /// Plain-English justification, for the receipt. The owner should be able
    /// to read why a job ran where it ran without opening this file.
    pub reason: String,
}

impl Route {
    /// Every backend to try, in order, best first.
    ///
    /// The chain always crosses a billing boundary: whatever the primary is,
    /// the list ends somewhere that does not share its rate window. A fallback
    /// that dies with the thing it replaces is decoration.
    ///
    /// Which way it crosses depends on where it started. A Codex-first seat
    /// falls back to the Claude subscription; a Claude-first seat falls back
    /// to Codex. Both end on the metered API, which is never reached until
    /// two subscriptions are spent.
    pub fn chain(&self) -> Vec<ModelChoice> {
        let (cli, api) = match self.risk {
            Risk::Outbound => (CLAUDE_DEEP, CLAUDE_API_DEEP),
            Risk::Standard | Risk::Routine => (CLAUDE_MID, CLAUDE_API_MID),
        };
        if self.primary.backend == Backend::ClaudeCli {
            // Already on the Claude subscription, so the next rung has to be
            // the other account rather than a second Claude model on the same
            // exhausted one.
            let codex = match self.risk {
                Risk::Outbound => SOL,
                Risk::Standard => TERRA,
                Risk::Routine => LUNA,
            };
            return vec![self.primary.clone(), codex, api];
        }
        vec![self.primary.clone(), cli, api]
    }
}

/// Fold a department name into the form the table is keyed on.
///
/// `ROSTER.json` does not store the ids `company.json` uses. It stores display
/// names: `Ads & Marketing`, `Customer Service`, `Meridian`. Matching those
/// raw against `b"ads"` fails silently and drops the seat onto the unknown
/// default — the routing looks like it ran and did nothing, which is the worst
/// shape a bug can take here. Checked against the real 144-persona roster on
/// this machine, not against the shape the table wished for.
fn normalize_department(raw: &str) -> String {
    let mut folded = String::with_capacity(raw.len());
    let mut pending_gap = false;
    for character in raw.chars() {
        if character.is_ascii_alphanumeric() {
            if pending_gap && !folded.is_empty() {
                folded.push('_');
            }
            pending_gap = false;
            folded.push(character.to_ascii_lowercase());
        } else {
            pending_gap = true;
        }
    }
    match folded.as_str() {
        // `Ads & Marketing` folds to this; the table calls it `ads`.
        "ads_marketing" => "ads".to_string(),
        _ => folded,
    }
}

/// The seat's own name, out of the id the roster stores.
///
/// Roster ids are department-prefixed — `customer-service-ray`, not `ray` —
/// so a bare-name lookup never matches. Every risk override in this file was
/// dead until this existed, and nothing would have said so: the seats would
/// simply have run at their department's default forever.
fn seat_name(seat_id: &str) -> String {
    seat_id
        .trim()
        .rsplit(['-', '/', '.'])
        .next()
        .unwrap_or(seat_id)
        .to_ascii_lowercase()
}

/// Decide which model runs a seat's work.
///
/// `department` and `seat_id` come from the roster exactly as it stores them —
/// display-cased departments and prefixed ids — and are folded here rather
/// than at each call site. An unknown department lands on the middle tier
/// rather than the cheapest one. Guessing cheap on an unrecognised input is
/// how a new team silently gets worse answers than the one it replaced.
pub fn route(department: &str, seat_id: &str) -> Route {
    let department = normalize_department(department);
    let seat = seat_name(seat_id);

    let base = department_tier(&department);

    let (risk, reason) = if OUTBOUND_SEATS.contains(&seat.as_str()) {
        (
            Risk::Outbound,
            format!(
                "{seat} sends work off the machine, so it runs the flagship regardless of team"
            ),
        )
    } else if ROUTINE_SEATS.contains(&seat.as_str()) {
        // A counter on an engineering team is still a counter, but a counter
        // is never lifted *above* its department — only lowered to match the
        // work. Outbound has already been handled above.
        (
            Risk::Routine,
            format!("{seat} reads a number and reports it, with no judgement to get wrong"),
        )
    } else {
        (
            base,
            format!("{department} work at the department's default tier"),
        )
    };

    let claude_first = CLAUDE_FIRST_DEPARTMENTS.contains(&department.as_str());
    let primary = if claude_first {
        if SCARCE_SEATS.contains(&seat.as_str()) {
            CLAUDE_SCARCE
        } else {
            match risk {
                Risk::Outbound | Risk::Standard => CLAUDE_DEEP,
                Risk::Routine => CLAUDE_MID,
            }
        }
    } else {
        match risk {
            Risk::Outbound => SOL,
            Risk::Standard => TERRA,
            Risk::Routine => LUNA,
        }
    };

    let reason = if claude_first {
        format!(
            "{reason}; {department} stays on Claude, which is the only backend measured on this code"
        )
    } else {
        reason
    };

    Route {
        primary,
        risk,
        reason,
    }
}

/// The model for Eevee's own spoken and written turns.
///
/// This is the lightweight hosted fallback for conversation when the local
/// provider is unavailable. Coding and other serious task execution use the
/// worker ladder; Core remains the authority for permissions, evidence, and
/// completion.
pub const CONVERSATION: ModelChoice = LUNA;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_tiers_follow_luna_terra_sol_depth_order() {
        assert_eq!(LogicalWorkerTier::Luna.choice().effort, Some(Effort::Low));
        assert_eq!(
            LogicalWorkerTier::Terra.choice().effort,
            Some(Effort::Medium)
        );
        assert_eq!(LogicalWorkerTier::Sol.choice().effort, Some(Effort::High));
        assert!(LogicalWorkerTier::Luna < LogicalWorkerTier::Terra);
        assert!(LogicalWorkerTier::Terra < LogicalWorkerTier::Sol);
    }

    #[test]
    fn capability_routing_uses_lowest_reliable_tier_and_bounded_escalation() {
        let available = [
            LogicalWorkerTier::Luna,
            LogicalWorkerTier::Terra,
            LogicalWorkerTier::Sol,
        ];
        assert_eq!(
            select_logical_worker(
                LogicalWorkerTier::Luna,
                LogicalWorkerTier::Luna,
                false,
                0,
                &available,
            )
            .unwrap()
            .tier,
            LogicalWorkerTier::Luna
        );
        assert_eq!(
            select_logical_worker(
                LogicalWorkerTier::Luna,
                LogicalWorkerTier::Luna,
                false,
                1,
                &available,
            )
            .unwrap()
            .tier,
            LogicalWorkerTier::Terra
        );
        assert_eq!(
            select_logical_worker(
                LogicalWorkerTier::Luna,
                LogicalWorkerTier::Luna,
                true,
                0,
                &available,
            )
            .unwrap()
            .tier,
            LogicalWorkerTier::Sol
        );
    }

    #[test]
    fn outbound_seats_get_the_flagship_even_on_a_routine_team() {
        // Ray sits on Customer Service, whose department tier is Routine.
        let ray = route("customer_service", "ray");
        assert_eq!(ray.risk, Risk::Outbound);
        assert_eq!(ray.primary, SOL);

        // His colleague who only reads the mailbox does not.
        let june = route("customer_service", "june");
        assert_eq!(june.risk, Risk::Routine);
        assert_eq!(june.primary, LUNA);
    }

    #[test]
    fn code_owning_teams_are_not_demoted_by_their_charter() {
        // Publication reads as a content team and is full of source owners,
        // so it gets the middle tier rather than the cheap one.
        assert_eq!(route("publication", "zoe").primary, TERRA);
    }

    /// The two teams that write the Rust and the money arithmetic stay on the
    /// backend with a track record on that code. Everyone else moves.
    #[test]
    fn the_code_teams_stay_on_claude_and_the_rest_move_to_codex() {
        // Both of these are on his named Fable list; the assertion is that
        // they stayed on the Claude subscription, not which tier of it.
        for seat in ["meridian-ava", "meridian-hugo", "engineering-linus"] {
            let backend = route("meridian", seat).primary.backend;
            assert_eq!(backend, Backend::ClaudeCli, "{seat}");
        }
        // And one he did not name still stays Claude.
        assert_eq!(
            route("engineering", "engineering-grace").primary,
            CLAUDE_DEEP
        );

        for (dept, seat) in [
            ("publication", "zoe"),
            ("analytics", "ivy"),
            ("ads", "duke"),
            ("sales", "clara"),
            ("customer_service", "ray"),
            ("runtime", "atlas"),
        ] {
            assert_eq!(
                route(dept, seat).primary.backend,
                Backend::Codex,
                "{dept}/{seat} should have moved to Codex"
            );
        }
    }

    /// A Claude-first seat cannot fall back onto another Claude subscription
    /// model: the whole point of the second rung is a different account.
    #[test]
    fn a_claude_first_seat_falls_back_onto_codex() {
        let chain = route("engineering", "engineering-grace").chain();
        assert_eq!(chain[0], CLAUDE_DEEP);
        assert_eq!(chain[1].backend, Backend::Codex);
        assert!(chain[2].backend.is_metered());
    }

    #[test]
    fn an_unknown_department_lands_mid_not_cheap() {
        let unknown = route("department-that-does-not-exist-yet", "nobody");
        assert_eq!(unknown.risk, Risk::Standard);
        assert_eq!(unknown.primary, TERRA);
    }

    #[test]
    fn matching_ignores_case_and_padding() {
        assert_eq!(route("  Customer_Service ", " RAY ").primary, SOL);
    }

    /// The strings the roster actually stores, not the ones this table wished
    /// for.
    ///
    /// `ROSTER.json` on his machine holds display names (`Ads & Marketing`,
    /// `Customer Service`) and department-prefixed ids (`customer-service-ray`).
    /// The first version of this file matched neither, so every risk override
    /// was dead and two whole departments fell to the unknown default — and
    /// nothing would have reported it, because dispatch still worked. Found by
    /// reading the installed roster after the app was already running.
    #[test]
    fn the_real_roster_strings_route_correctly() {
        // Display-cased, ampersanded, and spaced department names.
        assert_eq!(route("Ads & Marketing", "ads-duke").primary, TERRA);
        assert_eq!(
            route("Customer Service", "customer-service-june").primary,
            LUNA
        );
        // Ava is on his named Fable list; Grace is not.
        assert_eq!(route("Meridian", "meridian-ava").primary, CLAUDE_SCARCE);
        assert_eq!(
            route("Engineering", "engineering-grace").primary,
            CLAUDE_DEEP
        );

        // Prefixed ids must still hit the per-seat overrides.
        let ray = route("Customer Service", "customer-service-ray");
        assert_eq!(ray.risk, Risk::Outbound, "{}", ray.reason);
        assert_eq!(ray.primary, SOL);
        assert_eq!(route("Sales", "sales-clara").risk, Risk::Routine);
        assert_eq!(route("Publication", "publication-carys").primary, SOL);
    }

    /// His 2026-08-07 decision must survive a change that never mentioned it.
    ///
    /// Fable 5 was already in the wrapper script when this routing landed, and
    /// the wrapper's table only runs when nothing else hands a model down.
    /// Routing every Claude seat therefore silently switched it off. These
    /// twenty seats are the ones he named; demoting them to Opus without
    /// saying so is precisely the failure this test exists to prevent.
    #[test]
    fn the_scarce_tier_survives_routing() {
        for seat in ["engineering-ada", "engineering-lovelace", "meridian-ava"] {
            let route = route(
                if seat.starts_with("meridian") {
                    "Meridian"
                } else {
                    "Engineering"
                },
                seat,
            );
            assert_eq!(route.primary, CLAUDE_SCARCE, "{seat} lost the scarce tier");
        }
        // And a code-department seat he did *not* name stays on Opus, because
        // scarce means scarce.
        assert_eq!(
            route("Engineering", "engineering-grace").primary,
            CLAUDE_DEEP
        );
        assert_eq!(route("Meridian", "meridian-lena").primary, CLAUDE_DEEP);
    }

    /// The two tables must name the same twenty seats.
    ///
    /// One list in Rust and one in shell is already a duplication; the two
    /// disagreeing is the bug it invites, and the wrapper is the copy he
    /// reviewed.
    #[test]
    fn the_scarce_tier_matches_the_wrapper() {
        let wrapper = include_str!("../../../script/eevee-claude-agent");
        assert!(
            wrapper.contains("claude-fable-5"),
            "the wrapper no longer names the scarce tier at all"
        );
        for seat in SCARCE_SEATS {
            // Checked against the prefixed id rather than a bare suffix: the
            // wrapper's own prose mentions Fable before the table does, and a
            // looser match passed on a comment.
            assert!(
                wrapper.contains(&format!("engineering-{seat}"))
                    || wrapper.contains(&format!("meridian-{seat}")),
                "`{seat}` is scarce here but not in the wrapper table"
            );
        }
    }

    #[test]
    fn department_folding_handles_the_shapes_the_roster_uses() {
        assert_eq!(normalize_department("Ads & Marketing"), "ads");
        assert_eq!(normalize_department("Customer Service"), "customer_service");
        assert_eq!(normalize_department("Meridian"), "meridian");
        assert_eq!(seat_name("customer-service-ray"), "ray");
        assert_eq!(seat_name("ray"), "ray");
    }

    /// The whole point of the fallback is surviving one account running dry.
    #[test]
    fn every_chain_crosses_a_billing_boundary() {
        for (dept, seat) in [
            ("engineering", "linus"),
            ("sales", "clara"),
            ("customer_service", "ray"),
        ] {
            let chain = route(dept, seat).chain();
            let backends: Vec<_> = chain.iter().map(|c| c.backend).collect();
            assert!(
                backends.len() >= 2,
                "{dept}/{seat} has no fallback at all: {backends:?}"
            );
            assert!(
                backends.iter().any(|b| *b != backends[0]),
                "{dept}/{seat} falls back onto its own rate window: {backends:?}"
            );
        }
    }

    /// The metered backend must never be reached before a free one.
    #[test]
    fn the_paid_backend_is_always_last() {
        let chain = route("engineering", "grace").chain();
        let metered = chain.iter().position(|c| c.backend.is_metered());
        assert_eq!(
            metered,
            Some(chain.len() - 1),
            "a metered backend appeared before a subscription one: {chain:?}"
        );
    }

    /// Retired ids must not survive in the table. GPT-5.4 and 5.4-mini stop
    /// answering for ChatGPT-signed-in users on 2026-08-31.
    #[test]
    fn no_retiring_models_are_routed_to() {
        for choice in [SOL, TERRA, LUNA] {
            assert!(
                !choice.model.starts_with("gpt-5.4"),
                "{} retires 2026-08-31",
                choice.model
            );
        }
    }

    /// Her voice must not follow the deputies onto a reasoning model.
    #[test]
    fn conversation_is_not_the_deep_model() {
        assert_ne!(CONVERSATION.model, CLAUDE_DEEP.model);
        assert_ne!(CONVERSATION, SOL);
    }
}
