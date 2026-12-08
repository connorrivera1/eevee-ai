//! A view Eevee composes herself, out of primitives, at the moment she needs it.
//!
//! # What this replaces
//!
//! Everything she could previously put on screen came from a closed list. Five
//! widget kinds in `hudWidgets.ts` (video, map, article, image, note), six
//! scenes in `presentationTypes.ts`, each with a hand-written React branch, and
//! a presentation vocabulary whose entire payload was an action name and at most
//! two free-text strings. She could not put a number on the screen. Not a table,
//! not a list, not a count — the channel had nowhere for one to go.
//!
//! The owner's word for what he wanted was that she should "create widgets for
//! me to see information on the app". That is not a request for a sixth scene
//! type; it is a request for the ability to *compose*, which is a different
//! thing and could not be granted by adding to any list.
//!
//! # The shape
//!
//! She sends a title and a sequence of [`Widget`]s. Each is a primitive with a
//! fixed field list — a stat, a table, a chart, a timeline — and she arranges
//! them freely: how many, in what order, at what width. The vocabulary is closed
//! and the *compositions* are not, which is the property that makes this
//! unbounded in the way that matters. Ten primitives at four widths in any order
//! is not a menu.
//!
//! # Why not HTML
//!
//! It was offered and it is the wrong tool here. Three reasons, in order of how
//! much they cost:
//!
//! 1. **Injection.** Untrusted text reaches her — headlines, page content, tool
//!    output — all tagged and all in the same context that would author the
//!    markup. `presentationTypes.ts` already refuses `html`, `css`, `style`,
//!    `className` and every `on*` field, and it is right to. A data spec has
//!    nowhere to put a script tag.
//! 2. **It would not match.** The HUD has a visual language — the amethyst
//!    accent, the panel treatment, the type scale — and freeform markup lands
//!    beside it rather than inside it. Primitives inherit it for free.
//! 3. **It is more work for her, every time.** Composing a stat row is one
//!    object; hand-writing the same thing in styled markup is thirty lines she
//!    has to get right while the owner waits.
//!
//! The exchange is that a layout nobody anticipated is unreachable. That is a
//! real cost and it is the right one to pay: the primitives cover what an
//! information display is made of, and the escape hatch — when she genuinely
//! needs something else — is that she can now build and run code.
//!
//! # Why validation is here and not in the UI
//!
//! Same reason `presentation_actions` validates: this is a boundary. A widget
//! that arrives malformed must be refused with a sentence she can say out loud,
//! not rendered as an empty panel and reported as shown.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Most widgets in one composed view.
///
/// Twelve is already more than fits comfortably on screen at a glance, which is
/// what this surface is for. A wall of forty panels is a worse answer than a
/// sentence, and the bound is here so that is a refusal she hears about rather
/// than something the layout silently truncates.
pub const MAX_WIDGETS: usize = 12;

/// Most rows in one table, and most points in one series.
pub const MAX_ROWS: usize = 50;

/// Most columns in one table.
///
/// Beyond this nothing is legible at the width a HUD panel actually gets.
pub const MAX_COLUMNS: usize = 8;

/// Longest any single label, value or cell may be.
pub const MAX_TEXT_CHARS: usize = 280;

/// Longest a `text` widget's body may be.
///
/// Wider than a label because this is the one primitive meant to hold prose,
/// and narrower than a document because prose is what the spoken answer is for.
pub const MAX_BODY_CHARS: usize = 2_000;

/// How wide a widget sits, in columns of a four-column grid.
///
/// Her call, not the layout's. A single decisive number wants the full width;
/// four related counts want a quarter each. Defaulting rather than requiring it
/// means the common case is one field shorter.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Span {
    Quarter,
    Half,
    ThreeQuarters,
    Full,
}

impl Span {
    fn parse(value: Option<&str>) -> Result<Self, ComposeError> {
        match value {
            None => Ok(Self::Half),
            Some("quarter") => Ok(Self::Quarter),
            Some("half") => Ok(Self::Half),
            Some("three_quarters") => Ok(Self::ThreeQuarters),
            Some("full") => Ok(Self::Full),
            Some(other) => Err(ComposeError::Malformed(format!(
                "'{other}' is not a span: use quarter, half, three_quarters or full"
            ))),
        }
    }
}

/// Whether a change is good news or bad, so the surface can colour it.
///
/// # Why this is not `up` / `down`
///
/// It was, and looking at the first render caught the bug: a stat reading
/// "P95 latency 312ms, −48ms, down" came out RED, because `down` mapped to
/// `--dn` — and `--dn` is `--fault-rgb`, the colour this design system uses for
/// something being wrong. Latency falling by 48ms is the best news on the
/// panel.
///
/// Direction and valence are different things, and the colour communicates
/// valence. Errors going up is red; latency going down is green; both are
/// "down" or "up" in some direction. Naming the variants after what the colour
/// actually means removes the ambiguity at the point where she chooses, rather
/// than asking every caller to remember which sense the field is in.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trend {
    /// This is good news.
    Positive,
    /// This is bad news.
    Negative,
    /// It moved and it does not matter, or it did not move.
    Neutral,
}

impl Trend {
    fn parse(value: Option<&str>) -> Result<Option<Self>, ComposeError> {
        match value {
            None => Ok(None),
            Some("positive") => Ok(Some(Self::Positive)),
            Some("negative") => Ok(Some(Self::Negative)),
            Some("neutral") => Ok(Some(Self::Neutral)),
            Some(other) => Err(ComposeError::Malformed(format!(
                "'{other}' is not a trend: use positive, negative or neutral — \
this is whether the change is good news, not which way the number moved"
            ))),
        }
    }
}

/// One row of a table, or one item in a list.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ListItem {
    pub text: String,
    /// A quieter second line — a timestamp, a source, a qualifier.
    pub note: Option<String>,
}

/// One point in time on a timeline.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TimelineEvent {
    /// When, in her words: "09:30", "Thursday", "in about an hour".
    ///
    /// Deliberately a string rather than a timestamp. Half the useful things she
    /// puts on a timeline are not instants — "some time this week", "after the
    /// deploy" — and forcing them into an epoch would either lose them or invite
    /// her to invent a precision she does not have.
    pub at: String,
    pub label: String,
    pub note: Option<String>,
}

/// One named series on a chart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub label: String,
    pub points: Vec<f64>,
}

/// What a chart is drawn as.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    Line,
    Bar,
    Area,
}

impl ChartKind {
    fn parse(value: Option<&str>) -> Result<Self, ComposeError> {
        match value {
            None | Some("line") => Ok(Self::Line),
            Some("bar") => Ok(Self::Bar),
            Some("area") => Ok(Self::Area),
            Some(other) => Err(ComposeError::Malformed(format!(
                "'{other}' is not a chart kind: use line, bar or area"
            ))),
        }
    }
}

/// One panel on a composed surface.
///
/// The primitives an information display is actually made of. Each carries only
/// what it needs, so a malformed one is a specific complaint rather than a
/// generic rejection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "widget", rename_all = "snake_case")]
pub enum WidgetBody {
    /// One number that matters, large.
    Stat {
        label: String,
        value: String,
        unit: Option<String>,
        /// The change beside it — "+12%", "3 fewer than yesterday".
        delta: Option<String>,
        trend: Option<Trend>,
    },
    /// Prose. The primitive for the thing that is genuinely a paragraph.
    Text { title: Option<String>, body: String },
    /// An ordered or unordered list of short lines.
    List {
        title: Option<String>,
        items: Vec<ListItem>,
        ordered: bool,
    },
    /// Rows and columns.
    Table {
        title: Option<String>,
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    /// A shape over time or across categories.
    Chart {
        title: Option<String>,
        kind: ChartKind,
        /// The x-axis labels, when the points are not simply a sequence.
        labels: Vec<String>,
        series: Vec<Series>,
    },
    /// How far along something is, from 0.0 to 1.0.
    Progress {
        label: String,
        value: f64,
        note: Option<String>,
    },
    /// What happened when, or what is about to.
    Timeline {
        title: Option<String>,
        events: Vec<TimelineEvent>,
    },
    /// Paired facts — the shape most "details about X" answers actually have.
    KeyValue {
        title: Option<String>,
        pairs: Vec<ListItem>,
    },
}

/// A widget and how wide it sits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub span: Span,
    #[serde(flatten)]
    pub body: WidgetBody,
}

/// A whole view, composed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComposedSurface {
    /// What the view is about, in her words. Shown as the surface's heading.
    pub title: String,
    /// A quieter line under it — where the numbers came from, when they are as
    /// of, what he should look at first.
    pub subtitle: Option<String>,
    pub widgets: Vec<Widget>,
}

/// Why a composition was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ComposeError {
    Malformed(String),
    TooLarge(String),
}

impl std::fmt::Display for ComposeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(detail) => write!(f, "malformed composition: {detail}"),
            Self::TooLarge(detail) => write!(f, "composition is too large: {detail}"),
        }
    }
}

impl std::error::Error for ComposeError {}

/// Trim, bound, and refuse what is empty after trimming.
fn text(value: &Value, field: &str, limit: usize) -> Result<String, ComposeError> {
    let raw = value
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| ComposeError::Malformed(format!("{field} is required and must be text")))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ComposeError::Malformed(format!("{field} was empty")));
    }
    if trimmed.chars().count() > limit {
        return Err(ComposeError::TooLarge(format!(
            "{field} is longer than {limit} characters"
        )));
    }
    Ok(trimmed.to_string())
}

/// The same, for a field that may simply be absent.
///
/// An empty string and a missing key mean the same thing here — "there is no
/// note on this one" — so both become `None` rather than one of them becoming a
/// blank line on screen.
fn optional_text(value: &Value, field: &str, limit: usize) -> Result<Option<String>, ComposeError> {
    match value.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if trimmed.chars().count() > limit {
                return Err(ComposeError::TooLarge(format!(
                    "{field} is longer than {limit} characters"
                )));
            }
            Ok(Some(trimmed.to_string()))
        }
        Some(_) => Err(ComposeError::Malformed(format!("{field} must be text"))),
    }
}

fn array<'a>(value: &'a Value, field: &str, limit: usize) -> Result<&'a Vec<Value>, ComposeError> {
    let items = value.get(field).and_then(Value::as_array).ok_or_else(|| {
        ComposeError::Malformed(format!("{field} is required and must be a list"))
    })?;
    if items.is_empty() {
        return Err(ComposeError::Malformed(format!("{field} was empty")));
    }
    if items.len() > limit {
        return Err(ComposeError::TooLarge(format!(
            "{field} has more than {limit} entries"
        )));
    }
    Ok(items)
}

fn list_items(value: &Value, field: &str) -> Result<Vec<ListItem>, ComposeError> {
    array(value, field, MAX_ROWS)?
        .iter()
        .map(|item| {
            Ok(ListItem {
                text: text(item, "text", MAX_TEXT_CHARS)?,
                note: optional_text(item, "note", MAX_TEXT_CHARS)?,
            })
        })
        .collect()
}

fn one_widget(value: &Value) -> Result<Widget, ComposeError> {
    // `widget` or `type`, because both are the obvious name.
    //
    // The spec said `widget` and the first live composition used `type` — and
    // it was otherwise flawless: four quarter-width stat tiles with the trends
    // correctly signed, a summarising subtitle, and a table. The whole surface
    // was refused over the name of one key.
    //
    // `type` is the near-universal convention for a discriminator and the one a
    // model reaches for by default. Insisting on `widget` buys nothing and
    // costs a rendered screen, which is the same brittleness the regex ladder
    // had: correct intent, rejected on spelling.
    let kind = value
        .get("widget")
        .or_else(|| value.get("type"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ComposeError::Malformed("each widget needs a `widget` (or `type`) kind".into())
        })?;
    let span = Span::parse(value.get("span").and_then(Value::as_str))?;
    let title = optional_text(value, "title", MAX_TEXT_CHARS)?;

    let body = match kind {
        "stat" => WidgetBody::Stat {
            label: text(value, "label", MAX_TEXT_CHARS)?,
            value: text(value, "value", MAX_TEXT_CHARS)?,
            unit: optional_text(value, "unit", MAX_TEXT_CHARS)?,
            delta: optional_text(value, "delta", MAX_TEXT_CHARS)?,
            trend: Trend::parse(value.get("trend").and_then(Value::as_str))?,
        },
        "text" => WidgetBody::Text {
            title,
            body: text(value, "body", MAX_BODY_CHARS)?,
        },
        "list" => WidgetBody::List {
            title,
            items: list_items(value, "items")?,
            ordered: value
                .get("ordered")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        },
        "table" => {
            let columns: Vec<String> = array(value, "columns", MAX_COLUMNS)?
                .iter()
                .enumerate()
                .map(|(index, column)| {
                    column
                        .as_str()
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .filter(|text| text.chars().count() <= MAX_TEXT_CHARS)
                        .map(str::to_string)
                        .ok_or_else(|| {
                            ComposeError::Malformed(format!("column {index} is not usable text"))
                        })
                })
                .collect::<Result<_, _>>()?;
            let rows: Vec<Vec<String>> = array(value, "rows", MAX_ROWS)?
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    let cells = row.as_array().ok_or_else(|| {
                        ComposeError::Malformed(format!("row {index} is not a list of cells"))
                    })?;
                    // A ragged table renders as a broken one. Refused here so
                    // she is told, rather than shown a grid with holes in it.
                    if cells.len() != columns.len() {
                        return Err(ComposeError::Malformed(format!(
                            "row {index} has {} cells but there are {} columns",
                            cells.len(),
                            columns.len()
                        )));
                    }
                    cells
                        .iter()
                        .map(|cell| match cell {
                            // Numbers and booleans are rendered rather than
                            // refused: a table of counts is the obvious use, and
                            // making her stringify every figure herself would be
                            // a papercut on the most common case.
                            Value::String(text) => Ok(text.trim().to_string()),
                            Value::Number(number) => Ok(number.to_string()),
                            Value::Bool(flag) => Ok(flag.to_string()),
                            Value::Null => Ok(String::new()),
                            _ => Err(ComposeError::Malformed(format!(
                                "row {index} has a cell that is not a value"
                            ))),
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<_, _>>()?;
            WidgetBody::Table {
                title,
                columns,
                rows,
            }
        }
        "chart" => {
            // Two shapes, because she reached for the better one.
            //
            // The spec said a series is `{label, points: [1, 2, 3]}` with the
            // x-axis labels in a separate `labels` array on the chart. Her first
            // real chart sent `{name, data: [{label: "Mon", value: 4}]}` — which
            // carries MORE information than the spec asked for, since each point
            // arrives already paired with the day it belongs to and the two can
            // no longer fall out of step.
            //
            // Accepting only the flat form would have thrown away a correct
            // two-series chart over a field name, for the second time in one
            // composition. So both are read, `name` is taken as a synonym for
            // `label`, and when the paired form supplies the labels they become
            // the axis unless she named one explicitly.
            let mut derived_labels: Vec<String> = Vec::new();
            let series: Vec<Series> = array(value, "series", MAX_COLUMNS)?
                .iter()
                .map(|entry| {
                    let label = match entry.get("label").or_else(|| entry.get("name")) {
                        Some(Value::String(name)) if !name.trim().is_empty() => {
                            name.trim().to_string()
                        }
                        _ => {
                            return Err(ComposeError::Malformed(
                                "each chart series needs a `label` (or `name`)".into(),
                            ));
                        }
                    };
                    let raw = entry
                        .get("points")
                        .or_else(|| entry.get("data"))
                        .and_then(Value::as_array)
                        .ok_or_else(|| {
                            ComposeError::Malformed(
                                "each chart series needs `points` (numbers) or `data` \
                                 (label/value pairs)"
                                    .into(),
                            )
                        })?;
                    if raw.is_empty() {
                        return Err(ComposeError::Malformed("a chart series was empty".into()));
                    }
                    if raw.len() > MAX_ROWS {
                        return Err(ComposeError::TooLarge(format!(
                            "a chart series has more than {MAX_ROWS} points"
                        )));
                    }
                    let mut points = Vec::with_capacity(raw.len());
                    let mut labels_here = Vec::with_capacity(raw.len());
                    for point in raw {
                        let number = match point {
                            Value::Number(_) => point.as_f64(),
                            Value::Object(_) => {
                                if let Some(Value::String(at)) = point.get("label") {
                                    labels_here.push(at.trim().to_string());
                                }
                                point
                                    .get("value")
                                    .or_else(|| point.get("y"))
                                    .and_then(Value::as_f64)
                            }
                            _ => None,
                        }
                        .ok_or_else(|| {
                            ComposeError::Malformed("every chart point must be a number".into())
                        })?;
                        if !number.is_finite() {
                            return Err(ComposeError::Malformed(
                                "chart points must be finite numbers".into(),
                            ));
                        }
                        points.push(number);
                    }
                    if derived_labels.is_empty() && labels_here.len() == points.len() {
                        derived_labels = labels_here;
                    }
                    Ok(Series { label, points })
                })
                .collect::<Result<_, _>>()?;
            let labels = match value.get("labels") {
                None | Some(Value::Null) => derived_labels,
                Some(_) => array(value, "labels", MAX_ROWS)?
                    .iter()
                    .map(|label| {
                        label
                            .as_str()
                            .map(|text| text.trim().to_string())
                            .ok_or_else(|| {
                                ComposeError::Malformed("every chart label must be text".into())
                            })
                    })
                    .collect::<Result<_, _>>()?,
            };
            WidgetBody::Chart {
                title,
                kind: ChartKind::parse(value.get("kind").and_then(Value::as_str))?,
                labels,
                series,
            }
        }
        "progress" => {
            let value_number = value.get("value").and_then(Value::as_f64).ok_or_else(|| {
                ComposeError::Malformed("progress needs a value between 0 and 1".into())
            })?;
            if !value_number.is_finite() || !(0.0..=1.0).contains(&value_number) {
                return Err(ComposeError::Malformed(
                    "progress value must be between 0 and 1".into(),
                ));
            }
            WidgetBody::Progress {
                label: text(value, "label", MAX_TEXT_CHARS)?,
                value: value_number,
                note: optional_text(value, "note", MAX_TEXT_CHARS)?,
            }
        }
        "timeline" => WidgetBody::Timeline {
            title,
            events: array(value, "events", MAX_ROWS)?
                .iter()
                .map(|event| {
                    Ok(TimelineEvent {
                        at: text(event, "at", MAX_TEXT_CHARS)?,
                        label: text(event, "label", MAX_TEXT_CHARS)?,
                        note: optional_text(event, "note", MAX_TEXT_CHARS)?,
                    })
                })
                .collect::<Result<_, _>>()?,
        },
        "key_value" => WidgetBody::KeyValue {
            title,
            pairs: list_items(value, "pairs")?,
        },
        other => {
            return Err(ComposeError::Malformed(format!(
                "'{other}' is not a widget kind"
            )));
        }
    };

    Ok(Widget { span, body })
}

/// Validate one composed surface, or say exactly what is wrong with it.
pub fn parse(value: &Value) -> Result<ComposedSurface, ComposeError> {
    let widgets = array(value, "widgets", MAX_WIDGETS)?
        .iter()
        .map(one_widget)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ComposedSurface {
        title: text(value, "title", MAX_TEXT_CHARS)?,
        subtitle: optional_text(value, "subtitle", MAX_TEXT_CHARS)?,
        widgets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn she_can_compose_a_view_nobody_wrote_a_component_for() {
        // The whole point, in one assertion. Nothing in the app anticipated a
        // surface that is a headline number, a breakdown table and a shape over
        // time — and it does not have to, because she assembled it.
        let surface = parse(&json!({
            "title": "Yesterday's deploys",
            "subtitle": "as of nine this morning",
            "widgets": [
                {"widget": "stat", "span": "full", "label": "Failed", "value": "3",
                 "delta": "+2", "trend": "negative"},
                {"widget": "table", "columns": ["Service", "Failures"],
                 "rows": [["api", 2], ["web", 1]]},
                {"widget": "chart", "kind": "bar", "series": [
                    {"label": "failures", "points": [1.0, 0.0, 2.0]}
                ]}
            ]
        }))
        .expect("a composition of three ordinary primitives");
        assert_eq!(surface.widgets.len(), 3);
        assert_eq!(surface.widgets[0].span, Span::Full);
        // Numbers survive into a table without her stringifying them first.
        let WidgetBody::Table { rows, .. } = &surface.widgets[1].body else {
            panic!("the second widget is a table");
        };
        assert_eq!(rows[0], vec!["api".to_string(), "2".to_string()]);
    }

    #[test]
    fn a_widget_may_name_its_kind_with_either_key() {
        // Her first real composition used `type`, and every other field was
        // right. Refusing the surface over the key's name would have thrown
        // away four correct stat tiles and a table.
        let surface = parse(&json!({
            "title": "Last week's deploys",
            "subtitle": "Mon-Wed · 13 deploys, 3 failed",
            "widgets": [
                {"type": "stat", "span": "quarter", "label": "Total deploys", "value": "13"},
                {"type": "stat", "span": "quarter", "label": "Failed", "value": "3",
                 "trend": "negative"},
                {"widget": "text", "body": "Both spellings in one surface."}
            ]
        }))
        .expect("either key names the kind");
        assert_eq!(surface.widgets.len(), 3);
        assert!(matches!(surface.widgets[0].body, WidgetBody::Stat { .. }));
        assert!(matches!(surface.widgets[2].body, WidgetBody::Text { .. }));
    }

    #[test]
    fn a_widget_defaults_to_half_width_so_the_common_case_is_shorter() {
        let surface = parse(&json!({
            "title": "One thing",
            "widgets": [{"widget": "text", "body": "It is fine."}]
        }))
        .unwrap();
        assert_eq!(surface.widgets[0].span, Span::Half);
    }

    #[test]
    fn a_ragged_table_is_refused_rather_than_rendered_with_holes() {
        let error = parse(&json!({
            "title": "Broken",
            "widgets": [{"widget": "table", "columns": ["a", "b"], "rows": [["only one"]]}]
        }))
        .expect_err("a row that does not fit its columns");
        assert!(matches!(error, ComposeError::Malformed(_)));
        assert!(error.to_string().contains("1 cells but there are 2"));
    }

    #[test]
    fn an_unknown_widget_kind_is_a_specific_complaint() {
        // She has to be able to say what went wrong, so the error names the
        // thing she asked for rather than rejecting the whole surface silently.
        let error = parse(&json!({
            "title": "Nope",
            "widgets": [{"widget": "sankey"}]
        }))
        .expect_err("sankey is not a primitive");
        assert!(error.to_string().contains("'sankey' is not a widget kind"));
    }

    #[test]
    fn progress_outside_zero_to_one_is_refused() {
        for bad in [-0.1, 1.5, f64::NAN, f64::INFINITY] {
            assert!(
                parse(&json!({
                    "title": "x",
                    "widgets": [{"widget": "progress", "label": "build", "value": bad}]
                }))
                .is_err(),
                "{bad} is not a fraction",
            );
        }
    }

    #[test]
    fn a_chart_point_that_is_not_a_number_is_refused() {
        // An axis computed from a point that will not scale renders an empty
        // panel, which would then be reported as shown. Refusing means she says
        // so instead.
        //
        // JSON cannot spell infinity, so the reachable case is a point that is
        // not a number at all; the `is_finite` guard in `parse` covers the rest
        // and is defence rather than something a caller can trip from here.
        let error = parse(&json!({
            "title": "x",
            "widgets": [{"widget": "chart", "series": [
                {"label": "s", "points": [1.0, "lots"]}
            ]}]
        }))
        .expect_err("a word is not plottable");
        assert!(error.to_string().contains("must be a number"));
    }

    #[test]
    fn an_empty_note_is_absent_rather_than_a_blank_line() {
        let surface = parse(&json!({
            "title": "x",
            "widgets": [{"widget": "list", "items": [{"text": "one", "note": "  "}]}]
        }))
        .unwrap();
        let WidgetBody::List { items, .. } = &surface.widgets[0].body else {
            panic!("a list");
        };
        assert_eq!(items[0].note, None);
    }

    #[test]
    fn the_size_bounds_are_refusals_and_not_silent_truncation() {
        // A surface that is quietly cut down reads as "here is everything",
        // which is the lie every bound in this module exists to avoid.
        let many: Vec<Value> = (0..MAX_WIDGETS + 1)
            .map(|index| json!({"widget": "text", "body": format!("line {index}")}))
            .collect();
        let error = parse(&json!({"title": "too much", "widgets": many}))
            .expect_err("more widgets than fit");
        assert!(matches!(error, ComposeError::TooLarge(_)));
    }

    #[test]
    fn a_composition_survives_the_round_trip_to_the_window() {
        // It crosses to the webview as JSON and is rendered there, so the
        // serialised form has to be readable on the other side. The tag names
        // are what `composedSurface.ts` switches on.
        let surface = parse(&json!({
            "title": "Round trip",
            "widgets": [{"widget": "stat", "label": "Open", "value": "4"}]
        }))
        .unwrap();
        let wire = serde_json::to_value(&surface).unwrap();
        assert_eq!(wire["widgets"][0]["widget"], "stat");
        assert_eq!(wire["widgets"][0]["span"], "half");
        assert_eq!(wire["widgets"][0]["value"], "4");
    }
}
