//! Today's plan, parsed out of the vault into the shape the Today surface
//! renders and the approve flow stamps.
//!
//! The plan file is authored by Eevee's chief-of-staff agent at
//! `<vault>/plans/YYYY-MM-DD.md` in a constrained format (see the drafting
//! objective in `ensure_today_plan_drafting`): a `# Plan` title, one `>`
//! headline line, a `## Day` section of time blocks, and a `## Goals` section
//! of owner-tagged checklist lines in relevance order. This module is the one
//! reader of that format. It is deliberately forgiving line-by-line — a line
//! the parser does not recognise is skipped, never an error, because the file
//! is ALSO hers and his to edit by hand in Obsidian and a stray sentence must
//! not blank the board.
//!
//! Approval is a plan-level stamp: an HTML comment `<!-- approved:MS -->`
//! appended by the app when the owner presses approve. It is invisible in
//! Obsidian's preview, survives restarts because it lives in the file itself,
//! and travels with the plan if the vault syncs somewhere else.
//!
//! Everything here is pure: content in, JSON out. File IO stays in `lib.rs`
//! with the other commands, so tests never touch a real vault (the vault
//! module's own rule: structurally incapable of reading his notes).

/// A goal line's owner tag. `@both` renders on both sides of the board.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlanOwner {
    Eevee,
    Connor,
    Both,
}

impl PlanOwner {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Eevee => "eevee",
            Self::Connor => "connor",
            Self::Both => "shared",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlanItemStatus {
    Pending,
    Approved,
    InProgress,
    Done,
    Dropped,
}

impl PlanItemStatus {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::InProgress => "in_progress",
            Self::Done => "done",
            Self::Dropped => "dropped",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlanItem {
    pub id: String,
    pub title: String,
    pub why: Option<String>,
    pub owner: PlanOwner,
    pub status: PlanItemStatus,
    pub order: usize,
}

/// A `## Day` time block, which the calendar surface renders as one of her
/// proposed blocks — visibly distinct from a booked EventKit fact.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlanBlock {
    pub id: String,
    pub title: String,
    /// Minutes after local midnight of the plan's own date.
    pub starts_minutes: u32,
    /// Minutes after local midnight; the next block's start, else +60.
    pub ends_minutes: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ParsedPlan {
    pub headline: Option<String>,
    pub items: Vec<PlanItem>,
    pub blocks: Vec<PlanBlock>,
    pub approved_at_unix_ms: Option<i64>,
}

/// The stamp the approve command appends. Kept exact and single-line so a
/// re-parse finds precisely what was written and a hand-edit can remove it.
pub(crate) fn approval_stamp(at_unix_ms: i64) -> String {
    format!("\n<!-- approved:{at_unix_ms} -->\n")
}

fn slugify(text: &str) -> String {
    let mut slug = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if (ch == ' ' || ch == '-' || ch == '_') && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 48 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "item".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Split "Title — why" on the first em dash (or ` -- `), both sides trimmed.
fn split_title_why(text: &str) -> (String, Option<String>) {
    for separator in [" — ", " – ", " -- "] {
        if let Some(at) = text.find(separator) {
            let title = text[..at].trim().to_string();
            let why = text[at + separator.len()..].trim();
            if !title.is_empty() {
                return (title, (!why.is_empty()).then(|| why.to_string()));
            }
        }
    }
    (text.trim().to_string(), None)
}

fn parse_goal_line(line: &str, order: usize) -> Option<PlanItem> {
    let rest = line.trim().strip_prefix("- [")?;
    let (mark, rest) = rest.split_at(rest.char_indices().nth(1).map(|(at, _)| at)?);
    let rest = rest.strip_prefix("] ")?;
    let status = match mark {
        " " => PlanItemStatus::Pending,
        "x" | "X" => PlanItemStatus::Done,
        "~" => PlanItemStatus::InProgress,
        "-" => PlanItemStatus::Dropped,
        _ => return None,
    };
    let (owner, rest) = if let Some(rest) = rest.strip_prefix("@eevee ") {
        (PlanOwner::Eevee, rest)
    } else if let Some(rest) = rest.strip_prefix("@both ") {
        (PlanOwner::Both, rest)
    } else if let Some(rest) = rest.strip_prefix("@connor ") {
        (PlanOwner::Connor, rest)
    } else {
        // An untagged line is his, never hers: work she starts uninvited is
        // the failure mode this default exists to prevent.
        (PlanOwner::Connor, rest)
    };
    let (title, why) = split_title_why(rest);
    if title.is_empty() {
        return None;
    }
    Some(PlanItem {
        id: format!("{}-{order}", slugify(&title)),
        title,
        why,
        owner,
        status,
        order,
    })
}

fn parse_block_line(line: &str) -> Option<(u32, String)> {
    let rest = line.trim().strip_prefix("- ")?;
    let (clock, title) = rest.split_once(' ')?;
    let (hours, minutes) = clock.split_once(':')?;
    let hours: u32 = hours.parse().ok()?;
    let minutes: u32 = minutes.parse().ok()?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    let title = title.trim();
    if title.is_empty() {
        return None;
    }
    Some((hours * 60 + minutes, title.to_string()))
}

/// Parse a plan file's content. Never fails: unrecognised lines are skipped.
pub(crate) fn parse_plan(content: &str) -> ParsedPlan {
    #[derive(PartialEq)]
    enum Section {
        Preamble,
        Day,
        Goals,
        Other,
    }
    let mut section = Section::Preamble;
    let mut headline = None;
    let mut items = Vec::new();
    let mut raw_blocks: Vec<(u32, String)> = Vec::new();
    let mut approved_at_unix_ms = None;

    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("<!-- approved:") {
            if let Some(ms) = rest
                .strip_suffix("-->")
                .map(str::trim)
                .and_then(|ms| ms.parse::<i64>().ok())
            {
                approved_at_unix_ms = Some(ms);
            }
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix("## ") {
            section = match heading.trim().to_ascii_lowercase().as_str() {
                "day" => Section::Day,
                "goals" => Section::Goals,
                _ => Section::Other,
            };
            continue;
        }
        match section {
            Section::Preamble => {
                if headline.is_none()
                    && let Some(line) = trimmed.strip_prefix("> ")
                {
                    let line = line.trim();
                    if !line.is_empty() {
                        headline = Some(line.to_string());
                    }
                }
            }
            Section::Goals => {
                let order = items.len();
                if let Some(item) = parse_goal_line(trimmed, order) {
                    items.push(item);
                }
            }
            Section::Day => {
                if let Some(block) = parse_block_line(trimmed) {
                    raw_blocks.push(block);
                }
            }
            Section::Other => {}
        }
    }

    raw_blocks.sort_by_key(|(starts, _)| *starts);
    let ends: Vec<u32> = raw_blocks
        .iter()
        .enumerate()
        .map(|(index, (starts, _))| {
            raw_blocks
                .get(index + 1)
                .map(|(next, _)| *next)
                .filter(|next| next > starts)
                .unwrap_or_else(|| (starts + 60).min(24 * 60))
        })
        .collect();
    let blocks = raw_blocks
        .into_iter()
        .zip(ends)
        .enumerate()
        .map(
            |(index, ((starts_minutes, title), ends_minutes))| PlanBlock {
                id: format!("block-{}-{index}", slugify(&title)),
                title,
                starts_minutes,
                ends_minutes,
            },
        )
        .collect();

    ParsedPlan {
        headline,
        items,
        blocks,
        approved_at_unix_ms,
    }
}

/// Assemble the view the Today surface renders.
///
/// The one lift over the raw parse: once the plan is approved, her side's
/// still-pending marks read as `approved` — the file keeps `[ ]` (she flips
/// them to `[~]`/`[x]` as she works), while the board shows that the owner's
/// yes now covers them. His own items never lift; approval is not his to-do
/// list signing itself off.
pub(crate) fn plan_view(
    plan_date: &str,
    parsed: &ParsedPlan,
    drafting: bool,
    drafted_at_unix_ms: Option<i64>,
    source_path: &str,
) -> serde_json::Value {
    let approved = parsed.approved_at_unix_ms.is_some();
    let items: Vec<serde_json::Value> = parsed
        .items
        .iter()
        .map(|item| {
            let status = if approved
                && item.status == PlanItemStatus::Pending
                && item.owner != PlanOwner::Connor
            {
                PlanItemStatus::Approved
            } else {
                item.status
            };
            serde_json::json!({
                "id": item.id,
                "title": item.title,
                "why": item.why,
                "owner": item.owner.as_str(),
                "status": status.as_str(),
                "order": item.order,
            })
        })
        .collect();
    serde_json::json!({
        "plan_date": plan_date,
        "drafted_at_unix_ms": drafted_at_unix_ms,
        "drafting": drafting,
        "approved_at_unix_ms": parsed.approved_at_unix_ms,
        "headline": parsed.headline,
        "items": items,
        "source_path": source_path,
    })
}

/// Her `## Day` blocks as calendar-suggestion events for the plan's date.
///
/// `day_start_unix_ms` is the local midnight of the plan's own date, supplied
/// by the caller — this module holds no clock and no timezone opinion.
pub(crate) fn suggestion_events(
    parsed: &ParsedPlan,
    day_start_unix_ms: i64,
) -> Vec<serde_json::Value> {
    parsed
        .blocks
        .iter()
        .map(|block| {
            serde_json::json!({
                "id": format!("plan:{}", block.id),
                "title": block.title,
                "calendar": "Eevee's plan",
                "starts_at_unix_ms":
                    day_start_unix_ms + i64::from(block.starts_minutes) * 60_000,
                "ends_at_unix_ms":
                    day_start_unix_ms + i64::from(block.ends_minutes) * 60_000,
                "location": serde_json::Value::Null,
                "all_day": false,
                "source": "eevee_suggestion",
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "\
# Plan 2026-08-08
> A heavy build day; the afternoon is his.

## Day
- 09:00 Deep work: registry repair
- 13:30 Batched replies — carried follow-ups
- 15:00 Meridian listing pass

## Goals
- [ ] @eevee Verify the publish gate — rights review is the live gate
- [~] @both Review the Meridian listing draft
- [x] @connor Call the dentist
- [-] @eevee Re-run the quota sweep — superseded
- [ ] Book the ferry — untagged stays his
";

    #[test]
    fn parses_headline_goals_and_blocks() {
        let parsed = parse_plan(PLAN);
        assert_eq!(
            parsed.headline.as_deref(),
            Some("A heavy build day; the afternoon is his."),
        );
        assert_eq!(parsed.items.len(), 5);
        assert_eq!(parsed.items[0].owner, PlanOwner::Eevee);
        assert_eq!(parsed.items[0].status, PlanItemStatus::Pending);
        assert_eq!(
            parsed.items[0].why.as_deref(),
            Some("rights review is the live gate"),
        );
        assert_eq!(parsed.items[1].status, PlanItemStatus::InProgress);
        assert_eq!(parsed.items[2].status, PlanItemStatus::Done);
        assert_eq!(parsed.items[3].status, PlanItemStatus::Dropped);
        assert_eq!(parsed.blocks.len(), 3);
        assert_eq!(parsed.blocks[0].starts_minutes, 9 * 60);
        // A block runs to the next block's start…
        assert_eq!(parsed.blocks[0].ends_minutes, 13 * 60 + 30);
        // …and the last one gets the default hour.
        assert_eq!(parsed.blocks[2].ends_minutes, 16 * 60);
        assert_eq!(parsed.approved_at_unix_ms, None);
    }

    #[test]
    fn untagged_goal_defaults_to_him() {
        let parsed = parse_plan(PLAN);
        assert_eq!(parsed.items[4].owner, PlanOwner::Connor);
        assert_eq!(parsed.items[4].title, "Book the ferry");
    }

    #[test]
    fn approval_stamp_round_trips() {
        let stamped = format!("{PLAN}{}", approval_stamp(1_754_630_000_000));
        let parsed = parse_plan(&stamped);
        assert_eq!(parsed.approved_at_unix_ms, Some(1_754_630_000_000));
    }

    #[test]
    fn approval_lifts_her_pending_items_only() {
        let stamped = format!("{PLAN}{}", approval_stamp(1_754_630_000_000));
        let parsed = parse_plan(&stamped);
        let view = plan_view(
            "2026-08-08",
            &parsed,
            false,
            Some(1),
            "vault/plans/2026-08-08.md",
        );
        let items = view["items"].as_array().unwrap();
        // Hers, pending → approved.
        assert_eq!(items[0]["status"], "approved");
        // In progress stays in progress; done stays done; dropped stays dropped.
        assert_eq!(items[1]["status"], "in_progress");
        assert_eq!(items[2]["status"], "done");
        assert_eq!(items[3]["status"], "dropped");
        // His pending item does not lift.
        assert_eq!(items[4]["status"], "pending");
    }

    #[test]
    fn hand_edited_noise_is_skipped_not_fatal() {
        let noisy = "random preamble\n## Goals\nnot a list line\n- [ ] @eevee Real item\n- [?] broken mark\n";
        let parsed = parse_plan(noisy);
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.items[0].title, "Real item");
    }

    #[test]
    fn suggestion_events_are_positioned_from_midnight() {
        let parsed = parse_plan(PLAN);
        let midnight = 1_750_000_000_000_i64;
        let events = suggestion_events(&parsed, midnight);
        assert_eq!(events.len(), 3);
        assert_eq!(
            events[0]["starts_at_unix_ms"].as_i64().unwrap(),
            midnight + 9 * 60 * 60_000,
        );
        assert_eq!(events[0]["source"], "eevee_suggestion");
        assert!(events[0]["id"].as_str().unwrap().starts_with("plan:"));
    }
}
