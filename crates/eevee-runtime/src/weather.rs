//! Turning a weather payload into something Eevee can say.
//!
//! The network edge is not here. This crate has no HTTP client and should not
//! grow one — fetching lives in `apps/desktop` beside `ambient_hud`, the same
//! split `mapSceneModel.ts` keeps from `useMapScene.ts`. What lives here is
//! every decision that can be made from the bytes once they arrive, so it can
//! be tested without a network and cannot drift per caller.
//!
//! # Why this exists
//!
//! The owner's voice corpus has Eevee saying "Fifty-one degrees out. Take the
//! grey jacket." and "Started at 1:20. Meant to hold until six." Neither was
//! true of the software — weather was reachable only through a general web
//! search, on a tool that had no executor. These are the two shapes those
//! lines need:
//!
//! * **what it is like out**, which is `apparent_temperature`, not
//!   `temperature_2m` — the felt temperature is the one that decides whether
//!   he wants a jacket, and on a windy day the two differ by enough to make
//!   the advice wrong; and
//! * **whether it will hold**, which is a scan forward through hourly
//!   precipitation probability rather than a single number.
//!
//! # Honesty
//!
//! Every field is optional on the wire and every one of them is treated that
//! way. A missing value produces `None` and the caller says it does not know,
//! because a fabricated temperature is worse than an admitted gap — he will
//! dress for it.

use serde_json::Value;

/// A WMO weather code rendered as words.
///
/// Open-Meteo reports conditions as an integer. Reading "code sixty-three" out
/// loud would be absurd, and picking a word per code is the kind of mapping
/// that silently rots when a provider adds a value — so an unknown code
/// returns `None` and the caller omits the description rather than guessing at
/// one. WMO 4677, grouped the way a person would speak them.
pub fn describe_weather_code(code: u8) -> Option<&'static str> {
    Some(match code {
        0 => "clear",
        1 => "mostly clear",
        2 => "partly cloudy",
        3 => "overcast",
        45 | 48 => "foggy",
        51 | 53 | 55 => "drizzling",
        56 | 57 => "freezing drizzle",
        61 => "light rain",
        63 => "rain",
        65 => "heavy rain",
        66 | 67 => "freezing rain",
        71 => "light snow",
        73 => "snow",
        75 => "heavy snow",
        77 => "snow grains",
        80 | 81 => "rain showers",
        82 => "violent rain showers",
        85 | 86 => "snow showers",
        95 => "thunderstorms",
        96 | 99 => "thunderstorms with hail",
        _ => return None,
    })
}

/// Conditions right now, as far as the payload actually says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurrentWeather {
    pub temperature: Option<f64>,
    /// What it feels like. This is the one that answers "do I need a coat".
    pub apparent_temperature: Option<f64>,
    pub wind_speed: Option<f64>,
    pub precipitation: Option<f64>,
    pub description: Option<&'static str>,
}

impl CurrentWeather {
    /// True when the payload carried nothing usable.
    ///
    /// Exists so a caller can say "I could not read the weather" instead of
    /// reading out a row of blanks.
    pub fn is_empty(&self) -> bool {
        self.temperature.is_none()
            && self.apparent_temperature.is_none()
            && self.description.is_none()
    }
}

fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key)?.as_f64()
}

pub fn parse_current(payload: &Value) -> CurrentWeather {
    let Some(current) = payload.get("current") else {
        return CurrentWeather::default();
    };
    CurrentWeather {
        temperature: number(current, "temperature_2m"),
        apparent_temperature: number(current, "apparent_temperature"),
        wind_speed: number(current, "wind_speed_10m"),
        precipitation: number(current, "precipitation"),
        description: number(current, "weather_code")
            .and_then(|code| u8::try_from(code as i64).ok())
            .and_then(describe_weather_code),
    }
}

/// What the next stretch of hours looks like.
#[derive(Clone, Debug, PartialEq)]
pub enum RainOutlook {
    /// No hourly data — say so rather than implying a dry forecast.
    Unknown,
    /// Nothing above the threshold within the window.
    Dry,
    /// Rain becomes likely `hours_ahead` from the first hour in the payload.
    Arriving { hours_ahead: usize, probability: u8 },
    /// It is already likely, and this is when it drops back below.
    Clearing { hours_ahead: usize },
    /// Likely for the whole window.
    Persistent { probability: u8 },
}

/// Probability at or above which "rain" is worth saying out loud.
///
/// Fifty rather than thirty: at thirty the honest sentence is "it might rain",
/// which is true of most afternoons and tells him nothing. The threshold is the
/// point where changing plans is reasonable, not the point where rain is
/// possible.
pub const RAIN_LIKELY_PERCENT: u8 = 50;

/// Read the hourly precipitation series into something sayable.
///
/// `window` bounds how far ahead to look. Beyond about half a day an hourly
/// probability is not information he can act on, and reporting it as though it
/// were invents precision the model does not have.
///
/// This scans from the **start of the series**, which is not the same as "from
/// now" — see [`hourly_offset_for_now`]. Prefer [`rain_forecast`], which
/// aligns first; this stays public because it is the primitive that alignment
/// is layered on, and its behaviour is the one the tests below pin.
pub fn rain_outlook(payload: &Value, window: usize) -> RainOutlook {
    rain_outlook_from(payload, 0, window)
}

/// [`rain_outlook`], starting `start` hours into the series.
pub fn rain_outlook_from(payload: &Value, start: usize, window: usize) -> RainOutlook {
    let series = payload
        .get("hourly")
        .and_then(|hourly| hourly.get("precipitation_probability"))
        .and_then(Value::as_array);
    let Some(series) = series else {
        return RainOutlook::Unknown;
    };
    let probabilities: Vec<u8> = series
        .iter()
        .skip(start)
        .take(window)
        .filter_map(|value| value.as_u64())
        .map(|value| value.min(100) as u8)
        .collect();
    if probabilities.is_empty() {
        return RainOutlook::Unknown;
    }
    let likely = |value: &u8| *value >= RAIN_LIKELY_PERCENT;

    if likely(&probabilities[0]) {
        return match probabilities.iter().position(|value| !likely(value)) {
            Some(hours_ahead) => RainOutlook::Clearing { hours_ahead },
            None => RainOutlook::Persistent {
                probability: probabilities.iter().copied().max().unwrap_or(0),
            },
        };
    }
    match probabilities.iter().position(likely) {
        Some(hours_ahead) => RainOutlook::Arriving {
            hours_ahead,
            probability: probabilities[hours_ahead],
        },
        None => RainOutlook::Dry,
    }
}

/// Where "now" sits in the hourly series.
///
/// # Why this is not zero
///
/// Open-Meteo's `hourly` array starts at **local midnight of the first
/// forecast day**, not at the current hour. Verified live: a request made at
/// 01:30 came back with `hourly.time[0] == "2026-07-28T00:00"`. Scanning that
/// series from index 0 therefore answers a question about the middle of last
/// night, and "meant to hold until six" computed from it would be off by
/// however long the owner has been awake.
///
/// Matching is on the `YYYY-MM-DDTHH` prefix of `current.time`, which is the
/// same local timezone the series is in because the request pins
/// `timezone=auto`. `None` when either field is missing or the current hour is
/// not in the series — the caller then says the window is relative to the
/// forecast start rather than silently pretending it is relative to now.
pub fn hourly_offset_for_now(payload: &Value) -> Option<usize> {
    let current = payload.get("current")?.get("time")?.as_str()?;
    // "2026-07-28T01:30" -> "2026-07-28T01". Hour resolution is the most the
    // series can answer; minutes would never match.
    let hour = current.get(..13)?;
    payload
        .get("hourly")?
        .get("time")?
        .as_array()?
        .iter()
        .position(|value| value.as_str().is_some_and(|time| time.starts_with(hour)))
}

/// A rain outlook that knows what time it is.
#[derive(Clone, Debug, PartialEq)]
pub struct RainForecast {
    pub outlook: RainOutlook,
    /// The provider's own local label for the hour the outlook changes at, e.g.
    /// `"2026-07-28T18:00"` — what makes "meant to hold until six" a fact
    /// rather than an arithmetic guess. `None` when the outlook names no
    /// change, or when the series carried no times.
    pub change_at_local: Option<String>,
    /// False when the current hour could not be located and the scan therefore
    /// began at the top of the series. The caller must not say "from now" on a
    /// forecast that is not anchored to now.
    pub aligned_to_now: bool,
}

/// Read the hourly series as of the current hour.
///
/// This is the function the executor calls. [`rain_outlook`] is the unaligned
/// primitive underneath it.
pub fn rain_forecast(payload: &Value, window: usize) -> RainForecast {
    let offset = hourly_offset_for_now(payload);
    let start = offset.unwrap_or(0);
    let outlook = rain_outlook_from(payload, start, window);
    let change_hour = match &outlook {
        RainOutlook::Arriving { hours_ahead, .. } | RainOutlook::Clearing { hours_ahead } => {
            Some(start + hours_ahead)
        }
        RainOutlook::Dry | RainOutlook::Persistent { .. } | RainOutlook::Unknown => None,
    };
    RainForecast {
        outlook,
        change_at_local: change_hour.and_then(|index| hourly_time_at(payload, index)),
        aligned_to_now: offset.is_some(),
    }
}

fn hourly_time_at(payload: &Value, index: usize) -> Option<String> {
    Some(
        payload
            .get("hourly")?
            .get("time")?
            .as_array()?
            .get(index)?
            .as_str()?
            .to_string(),
    )
}

/// One day of the daily block.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DayOutlook {
    pub date: String,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub description: Option<&'static str>,
    /// Highest hourly chance of precipitation across the day, as a percentage.
    pub precipitation_chance: Option<u8>,
}

/// Read the `daily` block, at most `max_days` of it.
///
/// A day with no date is skipped rather than given an index for a name: every
/// other field is decoration, but a forecast the owner cannot place on the
/// calendar is not a forecast.
pub fn parse_daily(payload: &Value, max_days: usize) -> Vec<DayOutlook> {
    let Some(daily) = payload.get("daily") else {
        return Vec::new();
    };
    let column = |key: &str| daily.get(key).and_then(Value::as_array);
    let Some(dates) = column("time") else {
        return Vec::new();
    };
    let (highs, lows, codes, chances) = (
        column("temperature_2m_max"),
        column("temperature_2m_min"),
        column("weather_code"),
        column("precipitation_probability_max"),
    );
    let at = |series: &Option<&Vec<Value>>, index: usize| -> Option<Value> {
        series.as_ref()?.get(index).cloned()
    };
    dates
        .iter()
        .take(max_days)
        .enumerate()
        .filter_map(|(index, date)| {
            Some(DayOutlook {
                date: date.as_str()?.to_string(),
                high: at(&highs, index).and_then(|value| value.as_f64()),
                low: at(&lows, index).and_then(|value| value.as_f64()),
                description: at(&codes, index)
                    .and_then(|value| value.as_u64())
                    .and_then(|code| u8::try_from(code).ok())
                    .and_then(describe_weather_code),
                precipitation_chance: at(&chances, index)
                    .and_then(|value| value.as_u64())
                    .map(|value| value.min(100) as u8),
            })
        })
        .collect()
}

/// How much the owner needs to put on, by how cold it actually feels.
///
/// # Where the line is between this and the model
///
/// The corpus line is "Fifty-one degrees out. Take the grey jacket." The
/// runtime cannot know he owns a grey jacket, and should not pretend to — so
/// what it owns is the *band*, which is a threshold decision that must not
/// drift between callers, and the model owns the sentence. That keeps the
/// runtime the source of truth without having it invent a wardrobe.
///
/// Bands are on Fahrenheit apparent temperature because that is the request's
/// `temperature_unit`, and on *apparent* rather than air temperature because
/// the whole reason the band exists is that 44°F in wind is a coat and 44°F in
/// sun is not.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LayerAdvice {
    /// Below freezing: exposed skin is the problem, not comfort.
    Freezing,
    /// Cold enough that a jacket alone is not enough.
    Coat,
    Jacket,
    /// A layer he will probably carry rather than wear.
    LightLayer,
    /// Nothing needed.
    None,
}

/// The band for a felt temperature, or `None` when nothing felt it.
///
/// Returns `None` rather than falling back to air temperature: a jacket call
/// made from the wrong number is exactly the failure this module exists to
/// prevent, and "I don't know what it feels like out" is a sayable answer.
pub fn layer_advice(current: &CurrentWeather) -> Option<LayerAdvice> {
    let felt = current.apparent_temperature?;
    Some(match felt {
        felt if felt < 32.0 => LayerAdvice::Freezing,
        felt if felt < 45.0 => LayerAdvice::Coat,
        felt if felt < 58.0 => LayerAdvice::Jacket,
        felt if felt < 68.0 => LayerAdvice::LightLayer,
        _ => LayerAdvice::None,
    })
}

impl LayerAdvice {
    /// A stable token for the wire. Words, not numbers, for the same reason
    /// weather codes are mapped: a consumer should never be reading a band
    /// index it has to keep in sync.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Freezing => "freezing",
            Self::Coat => "coat",
            Self::Jacket => "jacket",
            Self::LightLayer => "light_layer",
            Self::None => "none",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A real Open-Meteo response, recorded from the verified live request so
    /// the suite is deterministic while still being shaped like the provider
    /// rather than like the parser's expectations.
    const RALEIGH: &str = include_str!("../tests/fixtures/outside_world/open_meteo_raleigh.json");

    fn raleigh() -> Value {
        serde_json::from_str(RALEIGH).unwrap()
    }

    #[test]
    fn the_recorded_response_parses_into_current_conditions() {
        let current = parse_current(&raleigh());
        assert!(!current.is_empty());
        assert!(current.temperature.is_some());
        assert!(current.apparent_temperature.is_some());
        assert!(current.description.is_some());
    }

    /// The bug this alignment exists for, pinned against the real payload.
    #[test]
    fn the_hourly_series_starts_at_midnight_not_at_now() {
        let payload = raleigh();
        let first = payload["hourly"]["time"][0].as_str().unwrap();
        assert!(
            first.ends_with("T00:00"),
            "provider changed its series origin: {first}"
        );
        let offset = hourly_offset_for_now(&payload).expect("current hour is in the series");
        let current = payload["current"]["time"].as_str().unwrap();
        assert_eq!(
            payload["hourly"]["time"][offset].as_str().unwrap(),
            format!("{}:00", &current[..13]),
            "the located hour is not the current one"
        );
    }

    #[test]
    fn a_forecast_reports_whether_it_is_anchored_to_now() {
        let aligned = rain_forecast(&raleigh(), 12);
        assert!(aligned.aligned_to_now);

        // No `current.time` to match against: the scan still runs, but it must
        // admit it is measured from the top of the series rather than from now.
        let unanchored = json!({"hourly": {
            "time": ["2026-07-28T00:00", "2026-07-28T01:00", "2026-07-28T02:00"],
            "precipitation_probability": [0, 0, 90],
        }});
        let forecast = rain_forecast(&unanchored, 12);
        assert!(!forecast.aligned_to_now);
        assert_eq!(
            forecast.outlook,
            RainOutlook::Arriving {
                hours_ahead: 2,
                probability: 90
            }
        );
    }

    /// "Started at 1:20. Meant to hold until six." — the hour has to be a real
    /// clock time carried by the provider, not `now + hours_ahead` arithmetic.
    #[test]
    fn the_hour_rain_changes_at_is_the_providers_own_clock_label() {
        let payload = json!({
            "current": {"time": "2026-07-28T13:20"},
            "hourly": {
                "time": [
                    "2026-07-28T12:00", "2026-07-28T13:00", "2026-07-28T14:00",
                    "2026-07-28T15:00", "2026-07-28T16:00", "2026-07-28T17:00",
                    "2026-07-28T18:00", "2026-07-28T19:00",
                ],
                // Raining now, stopping at 18:00.
                "precipitation_probability": [70, 80, 80, 75, 70, 60, 20, 10],
            },
        });
        let forecast = rain_forecast(&payload, 12);
        assert!(forecast.aligned_to_now);
        // Five hours from 13:00, not six from midday — proof the scan started
        // at the current hour.
        assert_eq!(forecast.outlook, RainOutlook::Clearing { hours_ahead: 5 });
        assert_eq!(
            forecast.change_at_local.as_deref(),
            Some("2026-07-28T18:00")
        );
    }

    #[test]
    fn an_outlook_that_names_no_change_carries_no_hour() {
        let dry = json!({
            "current": {"time": "2026-07-28T01:30"},
            "hourly": {
                "time": ["2026-07-28T00:00", "2026-07-28T01:00", "2026-07-28T02:00"],
                "precipitation_probability": [0, 0, 10],
            },
        });
        let forecast = rain_forecast(&dry, 12);
        assert_eq!(forecast.outlook, RainOutlook::Dry);
        // Nothing changes, so there is no hour to name and none is invented.
        assert_eq!(forecast.change_at_local, None);
    }

    #[test]
    fn the_recorded_daily_block_reads_as_dated_days() {
        let days = parse_daily(&raleigh(), 3);
        assert!(!days.is_empty());
        for day in &days {
            // A day is placeable on a calendar or it is not reported at all.
            assert_eq!(day.date.len(), 10, "{day:?}");
            assert!(day.high.is_some() && day.low.is_some(), "{day:?}");
        }
    }

    #[test]
    fn a_daily_block_missing_columns_still_yields_dated_days() {
        // Every column except the date is optional, and an absent one must not
        // take the day down with it.
        let sparse = json!({"daily": {"time": ["2026-07-28"]}});
        let days = parse_daily(&sparse, 3);
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].date, "2026-07-28");
        assert_eq!(days[0].high, None);
        assert_eq!(days[0].description, None);
        assert!(parse_daily(&json!({}), 3).is_empty());
    }

    /// The jacket call is made from what it *feels* like, and is withheld
    /// entirely when nothing felt it.
    #[test]
    fn layers_are_banded_on_apparent_temperature_and_withheld_without_it() {
        let felt = |value: f64| {
            layer_advice(&CurrentWeather {
                apparent_temperature: Some(value),
                ..Default::default()
            })
        };
        assert_eq!(felt(20.0), Some(LayerAdvice::Freezing));
        assert_eq!(felt(40.0), Some(LayerAdvice::Coat));
        // The corpus line: fifty-one degrees is a jacket.
        assert_eq!(felt(51.0), Some(LayerAdvice::Jacket));
        assert_eq!(felt(62.0), Some(LayerAdvice::LightLayer));
        assert_eq!(felt(78.0), Some(LayerAdvice::None));

        // Air temperature alone must not produce a band — dressing him from
        // the wrong number is the failure this whole module exists to avoid.
        assert_eq!(
            layer_advice(&CurrentWeather {
                temperature: Some(51.0),
                apparent_temperature: None,
                ..Default::default()
            }),
            None
        );
    }

    #[test]
    fn known_codes_become_words_and_unknown_ones_become_nothing() {
        assert_eq!(describe_weather_code(0), Some("clear"));
        assert_eq!(describe_weather_code(63), Some("rain"));
        assert_eq!(describe_weather_code(95), Some("thunderstorms"));
        // A code this crate has never heard of is omitted, not guessed at.
        assert_eq!(describe_weather_code(200), None);
        assert_eq!(describe_weather_code(4), None);
    }

    #[test]
    fn current_conditions_prefer_what_it_feels_like() {
        let payload = json!({"current": {
            "temperature_2m": 44.0,
            "apparent_temperature": 37.2,
            "wind_speed_10m": 18.0,
            "precipitation": 0.0,
            "weather_code": 3
        }});
        let current = parse_current(&payload);
        // Seven degrees apart on a windy day: reporting the air temperature
        // would give him the wrong coat.
        assert_eq!(current.temperature, Some(44.0));
        assert_eq!(current.apparent_temperature, Some(37.2));
        assert_eq!(current.description, Some("overcast"));
        assert!(!current.is_empty());
    }

    #[test]
    fn a_payload_with_nothing_usable_reports_empty_rather_than_zero() {
        assert!(parse_current(&json!({})).is_empty());
        assert!(parse_current(&json!({"current": {}})).is_empty());
        // Absent is not the same as zero degrees.
        assert_eq!(parse_current(&json!({"current": {}})).temperature, None);
    }

    #[test]
    fn rain_arriving_is_reported_with_the_hour_it_starts() {
        let payload = json!({"hourly": {"precipitation_probability": [0, 5, 20, 70, 80]}});
        assert_eq!(
            rain_outlook(&payload, 12),
            RainOutlook::Arriving {
                hours_ahead: 3,
                probability: 70
            },
        );
    }

    #[test]
    fn rain_already_falling_reports_when_it_lets_up() {
        let payload = json!({"hourly": {"precipitation_probability": [80, 70, 60, 20, 10]}});
        assert_eq!(
            rain_outlook(&payload, 12),
            RainOutlook::Clearing { hours_ahead: 3 }
        );
    }

    #[test]
    fn a_wet_window_reports_persistent_rather_than_a_false_clearing() {
        let payload = json!({"hourly": {"precipitation_probability": [80, 90, 85]}});
        assert_eq!(
            rain_outlook(&payload, 12),
            RainOutlook::Persistent { probability: 90 }
        );
    }

    #[test]
    fn a_dry_window_is_dry_and_a_missing_series_is_unknown() {
        let payload = json!({"hourly": {"precipitation_probability": [0, 10, 20, 30]}});
        assert_eq!(rain_outlook(&payload, 12), RainOutlook::Dry);
        // The distinction that matters: "it will not rain" versus "I do not
        // know whether it will rain".
        assert_eq!(rain_outlook(&json!({}), 12), RainOutlook::Unknown);
        assert_eq!(
            rain_outlook(&json!({"hourly": {"precipitation_probability": []}}), 12),
            RainOutlook::Unknown,
        );
    }

    #[test]
    fn the_window_bounds_how_far_ahead_it_looks() {
        // Rain at hour 6 is invisible inside a four-hour window, and saying
        // "dry" there is correct — the question asked was about four hours.
        let payload = json!({"hourly": {"precipitation_probability": [0, 0, 0, 0, 0, 0, 90]}});
        assert_eq!(rain_outlook(&payload, 4), RainOutlook::Dry);
        assert_eq!(
            rain_outlook(&payload, 12),
            RainOutlook::Arriving {
                hours_ahead: 6,
                probability: 90
            },
        );
    }
}
