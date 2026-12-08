//! The network edge for weather and places — the half `eevee-runtime` refuses
//! to hold.
//!
//! `eevee_runtime::weather` and `eevee_runtime::places` own every decision
//! that can be made from the bytes once they arrive, and own no HTTP client.
//! This module is the other side of that split: it builds the requests, reads
//! the credential, tries the mirrors, and hands the payload straight to those
//! parsers. It contains no judgement about what a temperature means.
//!
//! # Why these lines needed building
//!
//! The owner's corpus has Eevee saying "Fifty-one degrees out. Take the grey
//! jacket.", "Started at 1:20. Meant to hold until six." and "Nothing's open in
//! delivery range past two, Sir." None of it was true of the software: weather
//! and restaurants were reachable only through a general web search, whose
//! answers are prose with no coordinates in them, so nothing could pin to the
//! map and nothing could be checked.
//!
//! # The rules that apply to everything here
//!
//! * **Fail closed, and say which failure it was.** A missing Places key is
//!   reported as a missing credential, never as an absence of restaurants. A
//!   search that ran and matched nothing is reported as exactly that. The two
//!   must never collapse into one sentence, because "nothing's open" is a
//!   claim about the world and "I couldn't look" is a claim about Eevee.
//! * **Everything returned is `untrusted_external`**, tagged on the wire the
//!   way `ambient_hud` tags news. A restaurant's name is third-party text that
//!   re-enters the model's context; it is data to display, never instruction.
//! * **No location is ever assumed, and none is ever invented.** A search
//!   centre is resolved from a place *name* — one named in the request, or the
//!   one the owner told Eevee he is in — and never from coordinates supplied
//!   by the model, which has no way to know them. A request with neither is
//!   refused. See `resolve_search_centre`, and auditor finding F4.
//! * **Nothing here speaks or raises a surface.** These tools answer a question
//!   that was asked, so the quiet-hours gate stays where it belongs — on the
//!   paths that interrupt — rather than being re-implemented per provider.

use eevee_actions::{ExecutionFailure, FailureCategory, ToolInvocation};
use eevee_runtime::places::{
    self, LocationBias, OpenState, PLACES_FIELD_MASK, Place, overpass_detail_query,
};
use eevee_runtime::weather::{self, RainOutlook};
use serde_json::{Value, json};
/// Only the recorded-payload providers hold one, and those exist only in test
/// builds — so in a shipping build there is no shared handle here at all.
#[cfg(test)]
use std::sync::Arc;
use std::time::Duration;

/// Matches `ambient_hud::TRUST_CLASSIFICATION`. Duplicated rather than shared
/// because these are two independent providers of external data that must each
/// declare their own trust level; a shared constant would let one module's
/// re-classification silently re-label the other's payloads.
const TRUST_CLASSIFICATION: &str = "untrusted_external";

const HTTP_TIMEOUT_SECONDS: u64 = 12;
/// Shorter than the rest: Overpass hangs for minutes when throttled, and the
/// detail layer is a bonus. The UI path bounds it at six seconds for the same
/// reason (`useMapScene.ts`), and a slow mirror must cost the owner a phone
/// number, never the whole answer.
const OVERPASS_TIMEOUT_SECONDS: u64 = 6;
const USER_AGENT: &str = "eevee-desktop";

const WEATHER_SOURCE: &str = "Open-Meteo";
const PLACES_SOURCE: &str = "Google Places";
const DETAIL_SOURCE: &str = "OpenStreetMap (Overpass)";

/// Where the owner's Places key already lives. Read, never written, and never
/// taken from a tool argument.
const PLACES_KEYCHAIN_SERVICE: &str = "EEVEE_GOOGLE_PLACES_API_KEY";

const DEFAULT_FORECAST_HOURS: usize = 12;
const DEFAULT_FORECAST_DAYS: usize = 3;
const DEFAULT_MAX_RESULTS: u8 = 8;
/// How far from the centre to look when the request does not say.
///
/// Five kilometres is "around here" in a city without being so wide that the
/// answer stops meaning anything — the model may still narrow or widen it,
/// because a radius is a preference and not a claim about where he is.
const DEFAULT_SEARCH_RADIUS_METRES: f64 = 5_000.0;

/// How far around a result to ask OpenStreetMap for detail. Small because the
/// query is anchored on a place Google already located, and a wide radius would
/// drag in neighbours that the name match then has to reject anyway.
const DETAIL_RADIUS_METRES: u32 = 150;

/// A provider that could not be reached, or answered unusably.
///
/// Mirrors `CurrentInformationTransportFailure`: a code the retry policy can
/// match on, a sentence the owner can hear, and whether trying again could
/// plausibly help.
#[derive(Clone, Debug)]
pub(crate) struct OutsideWorldTransportFailure {
    pub code: &'static str,
    pub message: String,
    pub retryable: bool,
}

impl OutsideWorldTransportFailure {
    fn new(code: &'static str, message: impl Into<String>, retryable: bool) -> Self {
        Self {
            code,
            message: message.into(),
            retryable,
        }
    }
}

type Fetched = Result<Value, OutsideWorldTransportFailure>;

/// How the forecast is obtained.
#[derive(Clone, Debug)]
pub(crate) enum WeatherProvider {
    OpenMeteo,
    /// A recorded payload or a recorded failure. Exists so the executor can be
    /// driven in tests, and so the cross-executor sweep can reach it, without
    /// a request leaving the machine.
    #[cfg(test)]
    Canned(Arc<Fetched>),
}

/// How places are searched.
#[derive(Clone, Debug)]
pub(crate) enum PlacesProvider {
    GooglePlaces,
    #[cfg(test)]
    Canned(Arc<Fetched>),
}

/// How the free detail layer is obtained.
///
/// There is no `Disabled` variant: switching the layer off is the caller's
/// `include_details: false` argument, and a second way to express the same
/// thing is a second thing that can disagree.
#[derive(Clone, Debug)]
pub(crate) enum DetailProvider {
    Overpass,
    #[cfg(test)]
    Canned(Arc<Fetched>),
}

/// What the goal path needs to reach the outside world and cannot reach itself.
#[derive(Clone, Debug)]
pub(crate) struct OutsideWorldExecutionContext {
    pub weather: WeatherProvider,
    pub places: PlacesProvider,
    pub detail: DetailProvider,
    /// Where the owner is, as he told Eevee. `None` until he has said.
    ///
    /// This is the whole fix for auditor finding F4. The search centre used to
    /// arrive as `latitude`/`longitude` in the model's own arguments — numbers
    /// it has no way to know and every incentive to produce, because the schema
    /// marked them required. A model that must supply coordinates will supply
    /// coordinates, and a confident recommendation for a restaurant four states
    /// away is worse than no recommendation at all.
    ///
    /// A place *name* is a thing he actually said. Turning it into a point is
    /// the geocoder's job, and the geocoder is not guessing.
    pub owner_location: Option<String>,
    pub geocode: GeocodeProvider,
}

/// How a place name becomes a point.
#[derive(Clone, Debug)]
pub(crate) enum GeocodeProvider {
    OpenMeteo,
    /// Refuses, for the cross-executor sweep — see `unreachable()`.
    ///
    /// Test-only, like the canned providers beside it: a shipping build has no
    /// reason to hold a geocoder that declines to geocode.
    #[cfg(test)]
    Unreachable,
    #[cfg(test)]
    Canned(Arc<Fetched>),
}

impl OutsideWorldExecutionContext {
    pub(crate) fn live(owner_location: Option<String>) -> Self {
        Self {
            weather: WeatherProvider::OpenMeteo,
            places: PlacesProvider::GooglePlaces,
            detail: DetailProvider::Overpass,
            owner_location,
            geocode: GeocodeProvider::OpenMeteo,
        }
    }

    #[cfg(test)]
    pub(crate) fn canned(weather: Fetched, places: Fetched, detail: Fetched) -> Self {
        Self {
            weather: WeatherProvider::Canned(Arc::new(weather)),
            places: PlacesProvider::Canned(Arc::new(places)),
            detail: DetailProvider::Canned(Arc::new(detail)),
            // A test that does not say where the owner is gets a search that
            // refuses, which is the production behaviour it should be pinning.
            owner_location: None,
            geocode: GeocodeProvider::Unreachable,
        }
    }

    /// A context that knows where the owner is and can resolve a name.
    #[cfg(test)]
    pub(crate) fn located(
        places: Fetched,
        detail: Fetched,
        owner_location: Option<&str>,
        geocode: Fetched,
    ) -> Self {
        Self {
            weather: WeatherProvider::Canned(Arc::new(Err(OutsideWorldTransportFailure::new(
                "unused", "unused", true,
            )))),
            places: PlacesProvider::Canned(Arc::new(places)),
            detail: DetailProvider::Canned(Arc::new(detail)),
            owner_location: owner_location.map(str::to_string),
            geocode: GeocodeProvider::Canned(Arc::new(geocode)),
        }
    }

    /// The stand-in the cross-executor sweep uses.
    ///
    /// Transport failures rather than canned answers, for the same reason the
    /// Hermes probe there reports blocked and the live-lookup probe reports
    /// unreachable: the sweep proves an executor ran, and a context that
    /// pretended a forecast had arrived would make it assert something untrue.
    #[cfg(test)]
    pub(crate) fn unreachable() -> Self {
        let failure = || {
            Err(OutsideWorldTransportFailure::new(
                "outside_world_unreachable",
                "The outside-world lookup could not reach its provider.",
                true,
            ))
        };
        let mut context = Self::canned(failure(), failure(), failure());
        context.geocode = GeocodeProvider::Unreachable;
        context
    }
}

fn failure(
    category: FailureCategory,
    code: impl Into<String>,
    message: impl Into<String>,
    retryable: bool,
) -> ExecutionFailure {
    ExecutionFailure {
        category,
        code: code.into(),
        message: message.into(),
        retryable,
    }
}

/// Which failure category a transport code belongs to.
///
/// A missing credential is `Authentication`, not `Network`: the difference
/// decides whether a retry is even sensible, and mislabelling it would have the
/// coordinator spend attempts re-reading an empty Keychain slot.
fn transport_failure(transport: OutsideWorldTransportFailure) -> ExecutionFailure {
    let category = match transport.code {
        "places_key_missing" => FailureCategory::Authentication,
        "weather_timed_out" | "places_timed_out" => FailureCategory::Timeout,
        _ => FailureCategory::Network,
    };
    failure(
        category,
        transport.code,
        transport.message,
        transport.retryable,
    )
}

fn http_client(timeout_seconds: u64) -> Result<reqwest::Client, OutsideWorldTransportFailure> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_seconds))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|_| {
            OutsideWorldTransportFailure::new(
                "outside_world_client_failed",
                "Eevee could not initialize its outside-world HTTP client.",
                false,
            )
        })
}

/// The failure codes one provider emits.
///
/// Carried as a struct rather than derived from the provider at the call site
/// so that every code a descriptor's `retryable_failure_codes` can match on is
/// written down in exactly one place, beside the provider it belongs to. The
/// retry policy and the executor agreeing is otherwise a coincidence.
#[derive(Clone, Copy)]
struct ProviderCodes {
    source: &'static str,
    unreachable: &'static str,
    timed_out: &'static str,
    http_error: &'static str,
}

const WEATHER_CODES: ProviderCodes = ProviderCodes {
    source: WEATHER_SOURCE,
    unreachable: "weather_unreachable",
    timed_out: "weather_timed_out",
    http_error: "weather_http_error",
};

const PLACES_CODES: ProviderCodes = ProviderCodes {
    source: PLACES_SOURCE,
    unreachable: "places_unreachable",
    timed_out: "places_timed_out",
    http_error: "places_http_error",
};

/// Detail failures never reach the owner — the caller swallows them and reports
/// "no detail source" — but they still get their own codes so a log can tell an
/// Overpass throttle apart from a Google outage.
const GEOCODE_SOURCE: &str = "Open-Meteo geocoding";

const GEOCODE_CODES: ProviderCodes = ProviderCodes {
    source: GEOCODE_SOURCE,
    unreachable: "geocode_unreachable",
    timed_out: "geocode_timed_out",
    http_error: "geocode_http_error",
};

const DETAIL_CODES: ProviderCodes = ProviderCodes {
    source: DETAIL_SOURCE,
    unreachable: "detail_unreachable",
    timed_out: "detail_timed_out",
    http_error: "detail_http_error",
};

/// Send a request and read the body as JSON.
///
/// The JSON parse is deliberately part of "did this work": several of these
/// providers answer HTTP 200 with a non-JSON error body when they are throttled
/// — verified live on Overpass, which returned an XML "server is probably too
/// busy" page under a 200. A status-code-only check would have treated that as
/// data and reported zero restaurants.
async fn send_for_json(request: reqwest::RequestBuilder, codes: ProviderCodes) -> Fetched {
    let source = codes.source;
    let response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            OutsideWorldTransportFailure::new(
                codes.timed_out,
                format!("{source} did not answer in time."),
                true,
            )
        } else {
            OutsideWorldTransportFailure::new(
                codes.unreachable,
                format!("Eevee could not reach {source}."),
                true,
            )
        }
    })?;
    let status = response.status();
    if !status.is_success() {
        return Err(OutsideWorldTransportFailure::new(
            codes.http_error,
            format!("{source} responded with HTTP status {}.", status.as_u16()),
            // A 5xx or a rate limit may pass; a 400 or a 403 will not, and
            // retrying it just spends another attempt reaching the same wall.
            status.is_server_error() || status.as_u16() == 429,
        ));
    }
    let body = response.text().await.map_err(|_| {
        OutsideWorldTransportFailure::new(
            codes.unreachable,
            format!("{source} returned an unreadable response."),
            true,
        )
    })?;
    serde_json::from_str(&body).map_err(|_| {
        OutsideWorldTransportFailure::new(
            codes.unreachable,
            format!("{source} returned a response that was not JSON."),
            true,
        )
    })
}

// ------------------------------------------------------------------ weather

/// Build the forecast URL.
///
/// Exactly the verified recipe: `timezone=auto` so the hourly series and
/// `current.time` are in one local frame — which is what makes
/// `weather::hourly_offset_for_now` able to align them — and Fahrenheit
/// because every threshold in `weather::layer_advice` is expressed in it.
fn forecast_url(latitude: f64, longitude: f64, days: usize) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast\
         ?latitude={latitude}&longitude={longitude}\
         &timezone=auto&temperature_unit=fahrenheit\
         &current=temperature_2m,apparent_temperature,precipitation,weather_code,wind_speed_10m\
         &hourly=temperature_2m,precipitation_probability\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max\
         &forecast_days={days}"
    )
}

async fn fetch_forecast(
    provider: &WeatherProvider,
    latitude: f64,
    longitude: f64,
    days: usize,
) -> Fetched {
    match provider {
        WeatherProvider::OpenMeteo => {
            let client = http_client(HTTP_TIMEOUT_SECONDS)?;
            send_for_json(
                client.get(forecast_url(latitude, longitude, days)),
                WEATHER_CODES,
            )
            .await
        }
        #[cfg(test)]
        WeatherProvider::Canned(outcome) => (**outcome).clone(),
    }
}

fn rain_json(forecast: &weather::RainForecast, window: usize) -> Value {
    let (state, hours_ahead, probability) = match &forecast.outlook {
        RainOutlook::Unknown => ("unknown", None, None),
        RainOutlook::Dry => ("dry", None, None),
        RainOutlook::Arriving {
            hours_ahead,
            probability,
        } => ("arriving", Some(*hours_ahead), Some(*probability)),
        RainOutlook::Clearing { hours_ahead } => ("clearing", Some(*hours_ahead), None),
        RainOutlook::Persistent { probability } => ("persistent", None, Some(*probability)),
    };
    json!({
        "outlook": state,
        "hours_ahead": hours_ahead,
        "probability_percent": probability,
        // The provider's own clock label for the hour it changes — what makes
        // "meant to hold until six" a quotation rather than a calculation.
        "change_at_local": forecast.change_at_local,
        // False means the scan started at the top of the series instead of at
        // the current hour, so the caller must not say "from now".
        "aligned_to_now": forecast.aligned_to_now,
        "window_hours": window,
    })
}

/// The registered executor for `eevee.weather.forecast`.
pub(crate) async fn execute_weather_forecast(
    invocation: &ToolInvocation,
    context: &OutsideWorldExecutionContext,
) -> Result<Value, ExecutionFailure> {
    let arguments = &invocation.action.arguments;
    // Same resolution as places, and for the same reason: "what's it like out"
    // is a question about where he is, and the model does not know where that
    // is. It used to be required to say anyway (auditor finding F4), which
    // makes a forecast for the wrong city indistinguishable from a right one —
    // and unlike a restaurant, he acts on this one by getting dressed.
    let centre = resolve_search_centre(arguments, context).await?;
    let (latitude, longitude) = (centre.latitude, centre.longitude);
    let hours = arguments
        .get("hours")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_FORECAST_HOURS, |value| value as usize);
    let days = arguments
        .get("days")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_FORECAST_DAYS, |value| value as usize);

    let payload = fetch_forecast(&context.weather, latitude, longitude, days)
        .await
        .map_err(transport_failure)?;

    let current = weather::parse_current(&payload);
    if current.is_empty() {
        // Reached the provider, got bytes, and there is no temperature in
        // them. Saying nothing is the only honest option — this is precisely
        // the case that must never become a number the owner dresses for.
        return Err(failure(
            FailureCategory::Verification,
            "weather_unreadable",
            format!("{WEATHER_SOURCE} answered but carried no readable conditions."),
            false,
        ));
    }
    let forecast = weather::rain_forecast(&payload, hours);
    let daily = weather::parse_daily(&payload, days);

    Ok(json!({
        "status": "observed",
        "observed": true,
        "trust": TRUST_CLASSIFICATION,
        "source": WEATHER_SOURCE,
        "latitude": latitude,
        "longitude": longitude,
        "current": {
            "temperature_f": current.temperature,
            // The one that decides whether he wants a jacket.
            "feels_like_f": current.apparent_temperature,
            "wind_speed_kmh": current.wind_speed,
            "precipitation_mm": current.precipitation,
            "conditions": current.description,
            // The band, not the garment: the runtime owns the threshold and
            // the model owns the sentence. Absent when nothing felt it.
            "layer_advice": weather::layer_advice(&current).map(weather::LayerAdvice::as_str),
        },
        "rain": rain_json(&forecast, hours),
        "daily": daily.iter().map(|day| json!({
            "date": day.date,
            "high_f": day.high,
            "low_f": day.low,
            "conditions": day.description,
            "precipitation_chance_percent": day.precipitation_chance,
        })).collect::<Vec<_>>(),
    }))
}

// ------------------------------------------------------------------- places

/// Read the Places key from the Keychain, then the environment.
///
/// Keychain first for the same reason `secret_from_environment_or_keychain`
/// does it: a Finder-launched app should trust its durable entry over anything
/// stale inherited through launchd. The account is the Unix user name because
/// that is the shape this credential was already provisioned in.
fn places_api_key() -> Option<String> {
    let account = std::env::var("USER").ok()?;
    crate::keychain_secret_in_service(PLACES_KEYCHAIN_SERVICE, &account).or_else(|| {
        std::env::var(PLACES_KEYCHAIN_SERVICE)
            .ok()
            .filter(|value| !value.trim().is_empty())
    })
}

/// Turn a place name into a point.
///
/// Open-Meteo's geocoder, the same one the map's destination lookup uses, so a
/// name resolves to the same coordinates whichever surface asked.
async fn fetch_geocode(provider: &GeocodeProvider, query: &str) -> Fetched {
    match provider {
        GeocodeProvider::OpenMeteo => {
            let client = http_client(HTTP_TIMEOUT_SECONDS)?;
            send_for_json(
                client.get(format!(
                    "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&format=json",
                    crate::ambient_hud::percent_encode_component(query)
                )),
                GEOCODE_CODES,
            )
            .await
        }
        #[cfg(test)]
        GeocodeProvider::Unreachable => Err(OutsideWorldTransportFailure::new(
            "geocode_unreachable",
            "The place lookup could not reach its provider.",
            true,
        )),
        #[cfg(test)]
        GeocodeProvider::Canned(outcome) => (**outcome).clone(),
    }
}

/// The first result's coordinates, or `None` when the name matched nothing.
fn first_geocoded_point(payload: &Value) -> Option<(f64, f64)> {
    let first = payload.get("results")?.as_array()?.first()?;
    Some((
        first.get("latitude")?.as_f64()?,
        first.get("longitude")?.as_f64()?,
    ))
}

/// Where to search, and how the answer should describe it.
struct SearchCentre {
    latitude: f64,
    longitude: f64,
    /// The name that produced this point, so the reply can say where it looked.
    ///
    /// Without this, "nothing's open near you" gives him no way to notice that
    /// "near you" meant the wrong city.
    resolved_from: String,
    /// True when the centre came from the owner's own stated location rather
    /// than from a place named in the request.
    owner_relative: bool,
}

/// Resolve the search centre from a name, never from raw coordinates.
///
/// Order matters and is the point: a place named in the request wins, because
/// "sushi in Tokyo" is a question about Tokyo. Otherwise it is a question about
/// where he is, which only he can have told Eevee. If neither is available the
/// search refuses — the alternative is Google IP-geolocating the request and
/// answering confidently about a city he is not in, which is the failure this
/// whole path exists to prevent.
async fn resolve_search_centre(
    arguments: &Value,
    context: &OutsideWorldExecutionContext,
) -> Result<SearchCentre, ExecutionFailure> {
    let named = arguments
        .get("near")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let (name, owner_relative) = match named {
        Some(name) => (name.to_string(), false),
        None => match context.owner_location.as_deref().map(str::trim) {
            Some(location) if !location.is_empty() => (location.to_string(), true),
            _ => {
                return Err(failure(
                    FailureCategory::Input,
                    "owner_location_unknown",
                    "Eevee does not know where you are. Tell her your city, or name the \
                     area to search in.",
                    false,
                ));
            }
        },
    };

    let payload = fetch_geocode(&context.geocode, &name)
        .await
        .map_err(|transport| {
            failure(
                FailureCategory::ToolUnavailable,
                transport.code,
                transport.message,
                transport.retryable,
            )
        })?;

    let (latitude, longitude) = first_geocoded_point(&payload).ok_or_else(|| {
        failure(
            FailureCategory::Input,
            "place_not_found",
            format!("Eevee could not find a place called {name}."),
            false,
        )
    })?;

    Ok(SearchCentre {
        latitude,
        longitude,
        resolved_from: name,
        owner_relative,
    })
}

async fn fetch_places(
    provider: &PlacesProvider,
    query: &str,
    max_results: u8,
    bias: LocationBias,
) -> Fetched {
    match provider {
        PlacesProvider::GooglePlaces => {
            let api_key = places_api_key().ok_or_else(|| {
                OutsideWorldTransportFailure::new(
                    "places_key_missing",
                    "Reviews and hours are unavailable: no Google Places key is configured in \
                     this Mac's Keychain.",
                    false,
                )
            })?;
            let client = http_client(HTTP_TIMEOUT_SECONDS)?;
            send_for_json(
                client
                    .post("https://places.googleapis.com/v1/places:searchText")
                    .header("X-Goog-Api-Key", api_key)
                    .header("X-Goog-FieldMask", PLACES_FIELD_MASK)
                    .json(&places::search_text_body(query, max_results, bias)),
                PLACES_CODES,
            )
            .await
        }
        #[cfg(test)]
        PlacesProvider::Canned(outcome) => (**outcome).clone(),
    }
}

/// Ask OpenStreetMap for the detail Google's field mask does not carry.
///
/// Mirrors are tried in turn, and a mirror counts as answering only if its body
/// parses as JSON — verified live, the primary returns a 200 with an XML error
/// page when throttled. Returns `None` when every mirror fails, which the
/// caller reports as "no detail source" rather than as "these places have no
/// hours".
async fn fetch_detail(provider: &DetailProvider, latitude: f64, longitude: f64) -> Option<Value> {
    match provider {
        DetailProvider::Overpass => {
            let client = http_client(OVERPASS_TIMEOUT_SECONDS).ok()?;
            let body = overpass_detail_query(latitude, longitude, DETAIL_RADIUS_METRES);
            for mirror in places::OVERPASS_MIRRORS {
                let outcome = send_for_json(
                    client
                        .post(mirror)
                        .header(reqwest::header::CONTENT_TYPE, "text/plain")
                        .body(body.clone()),
                    DETAIL_CODES,
                )
                .await;
                if let Ok(payload) = outcome {
                    return Some(payload);
                }
            }
            None
        }
        #[cfg(test)]
        DetailProvider::Canned(outcome) => (**outcome).clone().ok(),
    }
}

fn place_json(place: &Place) -> Value {
    json!({
        "name": place.name,
        "address": place.address,
        "rating": place.rating,
        // Never quoted without the count behind it: 5.0 from three people is
        // not better than 4.6 from twelve hundred.
        "rating_count": place.rating_count,
        "rating_phrase": place.rating_phrase(),
        "open_now": match place.open_now {
            OpenState::Open => Some(true),
            OpenState::Closed => Some(false),
            // Null, not false. "I don't know if it's open" is a fine thing to
            // say; "it's closed" when you don't know sends him elsewhere for
            // no reason.
            OpenState::Unknown => None,
        },
        "category": place.category,
        // Straight from the provider, so the map pins without re-geocoding a
        // name that already arrived with a position.
        "latitude": place.coordinates.map(|(latitude, _)| latitude),
        "longitude": place.coordinates.map(|(_, longitude)| longitude),
        "detail": place.detail.as_ref().map(|detail| json!({
            // The raw OSM expression, unparsed and attributed. See
            // `places::PlaceDetail::opening_hours` for why it is not decoded.
            "opening_hours_text": detail.opening_hours,
            "phone": detail.phone,
            "website": detail.website,
            "cuisine": detail.cuisine,
        })),
    })
}

/// The registered executor for `eevee.places.search`.
pub(crate) async fn execute_places_search(
    invocation: &ToolInvocation,
    context: &OutsideWorldExecutionContext,
) -> Result<Value, ExecutionFailure> {
    let arguments = &invocation.action.arguments;
    let query = arguments
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|query| !query.is_empty())
        .ok_or_else(|| {
            failure(
                FailureCategory::Input,
                "places_query_missing",
                "A search phrase is required.",
                false,
            )
        })?;
    // The centre is resolved from a name, never taken as coordinates from the
    // caller. See `resolve_search_centre` — this is auditor finding F4.
    let centre = resolve_search_centre(arguments, context).await?;
    let (latitude, longitude) = (centre.latitude, centre.longitude);
    // A radius is a preference rather than a fact about the world, so the model
    // may still express one; the default is a walk-or-short-drive.
    let radius = arguments
        .get("radius_metres")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_SEARCH_RADIUS_METRES);
    // The bias is constructed before anything is sent, and there is no code
    // path that sends without one — omitting it was verified to make Google
    // IP-geolocate the request and answer about a city the owner is not in.
    let bias = LocationBias::new(latitude, longitude, radius).map_err(|message| {
        failure(
            FailureCategory::Input,
            "places_location_bias_invalid",
            message,
            false,
        )
    })?;
    let max_results = arguments
        .get("max_results")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_MAX_RESULTS, |value| value.clamp(1, 20) as u8);
    let wants_open_now = arguments
        .get("open_now")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let wants_detail = arguments
        .get("include_details")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let payload = fetch_places(&context.places, query, max_results, bias)
        .await
        .map_err(transport_failure)?;

    let mut places = places::parse_search(&payload);
    let mut open_state_unknown = 0_usize;
    if wants_open_now {
        let (open, unknown) = places::open_now(&places);
        places = open;
        open_state_unknown = unknown;
    }

    // Detail is anchored on the first result, which is the one the owner is
    // most likely to be asking about, and covers its neighbours for free
    // because the query is a radius rather than a point lookup.
    let mut detail_source = Value::Null;
    let anchor = wants_detail
        .then(|| places.first().and_then(|place| place.coordinates))
        .flatten();
    if let Some((latitude, longitude)) = anchor
        && let Some(detail_payload) = fetch_detail(&context.detail, latitude, longitude).await
    {
        let venues = places::parse_overpass_venues(&detail_payload);
        let attached = places::attach_details(&mut places, &venues);
        detail_source = json!({
            "source": DETAIL_SOURCE,
            "places_with_detail": attached,
        });
    }

    Ok(json!({
        "status": "searched",
        // The search ran. An empty `places` beside this means nothing matched;
        // the absence of this flag would mean Eevee never looked, and the two
        // must never be said the same way.
        "searched": true,
        "trust": TRUST_CLASSIFICATION,
        "source": PLACES_SOURCE,
        "query": query,
        "search_area": {
            "latitude": bias.latitude(),
            "longitude": bias.longitude(),
            "radius_metres": bias.radius_metres(),
            // Where it looked, in the words that produced the point. Without
            // this, "nothing's open near you" gives him no way to notice that
            // "near you" resolved to somewhere he is not.
            "resolved_from": centre.resolved_from,
            "owner_relative": centre.owner_relative,
        },
        "places": places.iter().map(place_json).collect::<Vec<_>>(),
        "found_nothing": places.is_empty(),
        // How many were dropped because the provider would not say whether
        // they were open, so "nothing's open" can be qualified honestly.
        "open_state_unknown": open_state_unknown,
        "detail_source": detail_source,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{AttemptId, GoalId, IdempotencyBehavior, InvocationId, StepId, ToolAction};
    use eevee_runtime::ToolRegistry;

    const RALEIGH_WEATHER: &str = include_str!(
        "../../../crates/eevee-runtime/tests/fixtures/outside_world/open_meteo_raleigh.json"
    );
    const RAMEN: &str = include_str!(
        "../../../crates/eevee-runtime/tests/fixtures/outside_world/places_ramen_raleigh.json"
    );
    const OVERPASS: &str = include_str!(
        "../../../crates/eevee-runtime/tests/fixtures/outside_world/overpass_raleigh_city_market.json"
    );

    fn recorded(text: &str) -> Fetched {
        Ok(serde_json::from_str(text).unwrap())
    }

    fn unreachable() -> Fetched {
        Err(OutsideWorldTransportFailure::new(
            "places_unreachable",
            "unreachable",
            true,
        ))
    }

    /// Built from the real descriptor, so these tests also prove the arguments
    /// they pass are ones the registry's own input schema accepts.
    fn invocation(tool_id: &str, arguments: Value) -> ToolInvocation {
        let registry = ToolRegistry::eevee_defaults();
        let descriptor = registry.descriptor(tool_id).unwrap();
        let key = (descriptor.idempotency == IdempotencyBehavior::Keyed)
            .then(|| "test-idempotency-key".into());
        ToolInvocation {
            invocation_id: InvocationId::new("invocation-1").unwrap(),
            goal_id: GoalId::new("goal-1").unwrap(),
            step_id: StepId::new("step-1").unwrap(),
            attempt_id: AttemptId::new("attempt-1").unwrap(),
            action: ToolAction::from_descriptor(descriptor, arguments, key).unwrap(),
            context_fingerprint: "context-v1".into(),
            requested_at_unix_ms: 1,
        }
    }

    fn weather_context() -> OutsideWorldExecutionContext {
        located_weather(recorded(RALEIGH_WEATHER), Some("Raleigh, North Carolina"))
    }

    /// A forecast context with a stated owner location and a working geocoder.
    fn located_weather(
        payload: Fetched,
        owner_location: Option<&str>,
    ) -> OutsideWorldExecutionContext {
        let mut context = OutsideWorldExecutionContext::located(
            unreachable(),
            unreachable(),
            owner_location,
            recorded(RALEIGH),
        );
        context.weather = WeatherProvider::Canned(Arc::new(payload));
        context
    }

    /// Raleigh, because that is what the owner would have told her.
    const RALEIGH: &str =
        r#"{"results":[{"name":"Raleigh","latitude":35.7796,"longitude":-78.6382}]}"#;

    fn places_context() -> OutsideWorldExecutionContext {
        OutsideWorldExecutionContext::located(
            recorded(RAMEN),
            recorded(OVERPASS),
            Some("Raleigh, North Carolina"),
            recorded(RALEIGH),
        )
    }

    /// The same, for an owner who has never said where he is.
    fn placeless_context() -> OutsideWorldExecutionContext {
        OutsideWorldExecutionContext::located(
            recorded(RAMEN),
            recorded(OVERPASS),
            None,
            recorded(RALEIGH),
        )
    }

    // -------------------------------------------------------------- weather

    #[tokio::test]
    async fn a_recorded_forecast_answers_what_it_feels_like_and_which_layer() {
        let output = execute_weather_forecast(
            &invocation("eevee.weather.forecast", json!({})),
            &weather_context(),
        )
        .await
        .unwrap();

        assert_eq!(output["status"], "observed");
        assert_eq!(output["trust"], "untrusted_external");
        assert_eq!(output["source"], "Open-Meteo");
        assert!(output["current"]["feels_like_f"].is_number());
        assert!(output["current"]["conditions"].is_string());
        // The band is present and is one of the known tokens, never a number.
        let advice = output["current"]["layer_advice"].as_str().unwrap();
        assert!(
            ["freezing", "coat", "jacket", "light_layer", "none"].contains(&advice),
            "{advice}"
        );
        // Anchored to the current hour, not to the top of the series.
        assert_eq!(output["rain"]["aligned_to_now"], true);
        assert_eq!(output["rain"]["window_hours"], 12);
        assert!(output["daily"].as_array().is_some_and(|d| !d.is_empty()));
    }

    #[tokio::test]
    async fn a_forecast_without_coordinates_is_refused_rather_than_guessed() {
        // He has never said where he is, and the request does not name a place.
        // He acts on a forecast by getting dressed, so guessing is the one
        // thing that must not happen.
        let refusal = execute_weather_forecast(
            &invocation("eevee.weather.forecast", json!({"hours": 6})),
            &located_weather(recorded(RALEIGH_WEATHER), None),
        )
        .await
        .unwrap_err();
        assert_eq!(refusal.code, "owner_location_unknown");
        assert_eq!(refusal.category, FailureCategory::Input);
        assert!(!refusal.retryable);
    }

    #[tokio::test]
    async fn a_payload_with_no_readable_conditions_is_a_failure_not_a_temperature() {
        let context = located_weather(Ok(json!({"current": {}})), Some("Raleigh, North Carolina"));
        let refusal =
            execute_weather_forecast(&invocation("eevee.weather.forecast", json!({})), &context)
                .await
                .unwrap_err();
        assert_eq!(refusal.code, "weather_unreadable");
        // Not retryable: the same bytes will be just as empty next time.
        assert!(!refusal.retryable);
    }

    #[tokio::test]
    async fn an_unreachable_weather_provider_is_a_network_failure() {
        let context = located_weather(
            Err(OutsideWorldTransportFailure::new(
                "weather_unreachable",
                "no",
                true,
            )),
            Some("Raleigh, North Carolina"),
        );
        let refusal =
            execute_weather_forecast(&invocation("eevee.weather.forecast", json!({})), &context)
                .await
                .unwrap_err();
        assert_eq!(refusal.category, FailureCategory::Network);
        assert!(refusal.retryable);
    }

    // --------------------------------------------------------------- places

    #[tokio::test]
    async fn a_recorded_search_returns_pinnable_places_with_osm_detail() {
        let output = execute_places_search(
            &invocation(
                "eevee.places.search",
                json!({
                    "query": "ramen",
                    "radius_metres": 8000.0,
                }),
            ),
            &places_context(),
        )
        .await
        .unwrap();

        assert_eq!(output["status"], "searched");
        assert_eq!(output["searched"], true);
        assert_eq!(output["found_nothing"], false);
        assert_eq!(output["trust"], "untrusted_external");
        // The bias is echoed back, so a reader can see what was actually asked.
        assert_eq!(output["search_area"]["radius_metres"], 8000.0);

        let places = output["places"].as_array().unwrap();
        assert!(!places.is_empty());
        for place in places {
            // The owner's ask: every result pins without re-geocoding.
            assert!(place["latitude"].is_number(), "{place}");
            assert!(place["longitude"].is_number(), "{place}");
        }
    }

    #[tokio::test]
    async fn a_search_without_a_centre_cannot_run_at_all() {
        // Nobody has told her where he is, and the request does not name a
        // place. There is no third source, and inventing one is the bug.
        let refusal = execute_places_search(
            &invocation("eevee.places.search", json!({"query": "ramen"})),
            &placeless_context(),
        )
        .await
        .unwrap_err();

        // The drift this prevents: Google IP-geolocating an unbiased search
        // and answering about the wrong city, silently.
        assert_eq!(refusal.code, "owner_location_unknown");
        assert!(
            refusal.message.contains("does not know where you are"),
            "the refusal has to be actionable: {}",
            refusal.message
        );
    }

    #[tokio::test]
    async fn a_named_place_beats_where_he_happens_to_be() {
        // "Sushi in Tokyo" is a question about Tokyo, even from Raleigh.
        let output = execute_places_search(
            &invocation(
                "eevee.places.search",
                json!({"query": "sushi", "near": "Tokyo"}),
            ),
            &places_context(),
        )
        .await
        .unwrap();

        assert_eq!(output["search_area"]["resolved_from"], "Tokyo");
        assert_eq!(output["search_area"]["owner_relative"], false);
    }

    #[tokio::test]
    async fn a_search_with_no_named_place_uses_where_he_said_he_is() {
        let output = execute_places_search(
            &invocation("eevee.places.search", json!({"query": "ramen"})),
            &places_context(),
        )
        .await
        .unwrap();

        // Said out loud, so "nothing's open near you" can never quietly mean
        // the wrong city.
        assert_eq!(
            output["search_area"]["resolved_from"],
            "Raleigh, North Carolina"
        );
        assert_eq!(output["search_area"]["owner_relative"], true);
    }

    #[tokio::test]
    async fn a_name_that_matches_nowhere_is_refused_rather_than_guessed() {
        let context = OutsideWorldExecutionContext::located(
            recorded(RAMEN),
            recorded(OVERPASS),
            Some("Raleigh, North Carolina"),
            recorded(r#"{"results":[]}"#),
        );

        let refusal = execute_places_search(
            &invocation(
                "eevee.places.search",
                json!({"query": "ramen", "near": "Nowheresville"}),
            ),
            &context,
        )
        .await
        .unwrap_err();

        assert_eq!(refusal.code, "place_not_found");
    }

    #[tokio::test]
    async fn an_out_of_range_radius_is_rejected_before_anything_is_sent() {
        let refusal = execute_places_search(
            &invocation(
                "eevee.places.search",
                json!({
                    "query": "ramen",
                    "radius_metres": 0.0,
                }),
            ),
            &places_context(),
        )
        .await
        .unwrap_err();
        assert_eq!(refusal.code, "places_location_bias_invalid");
    }

    /// The distinction the whole module is built around.
    #[tokio::test]
    async fn a_missing_key_says_reviews_are_unavailable_not_that_nothing_is_open() {
        let context = OutsideWorldExecutionContext::located(
            Err(OutsideWorldTransportFailure::new(
                "places_key_missing",
                "Reviews and hours are unavailable: no Google Places key is configured in this \
                 Mac's Keychain.",
                false,
            )),
            unreachable(),
            Some("Raleigh, North Carolina"),
            recorded(RALEIGH),
        );
        let refusal = execute_places_search(
            &invocation(
                "eevee.places.search",
                json!({
                    "query": "ramen",
                    "radius_metres": 5000.0,
                }),
            ),
            &context,
        )
        .await
        .unwrap_err();
        assert_eq!(refusal.category, FailureCategory::Authentication);
        assert_eq!(refusal.code, "places_key_missing");
        // Retrying cannot conjure a credential.
        assert!(!refusal.retryable);
        assert!(refusal.message.contains("unavailable"));
        // And it must never be phrased as a fact about restaurants.
        assert!(!refusal.message.to_lowercase().contains("nothing's open"));
    }

    #[tokio::test]
    async fn a_search_that_matched_nothing_says_so_and_still_reports_it_searched() {
        let context = OutsideWorldExecutionContext::located(
            Ok(json!({"places": []})),
            unreachable(),
            Some("Raleigh, North Carolina"),
            recorded(RALEIGH),
        );
        let output = execute_places_search(
            &invocation(
                "eevee.places.search",
                json!({
                    "query": "ramen",
                    "radius_metres": 5000.0,
                }),
            ),
            &context,
        )
        .await
        .unwrap();
        // Both facts, separately: the search ran, and it matched nothing.
        assert_eq!(output["searched"], true);
        assert_eq!(output["found_nothing"], true);
        assert!(output["places"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn open_now_reports_how_many_it_could_not_judge() {
        let context = OutsideWorldExecutionContext::located(
            Ok(json!({"places": [
                {
                    "displayName": {"text": "Open Place"},
                    "location": {"latitude": 35.0, "longitude": -78.0},
                    "currentOpeningHours": {"openNow": true}
                },
                {
                    "displayName": {"text": "Unknown Place"},
                    "location": {"latitude": 35.001, "longitude": -78.001}
                }
            ]})),
            unreachable(),
            Some("Raleigh, North Carolina"),
            recorded(RALEIGH),
        );
        let output = execute_places_search(
            &invocation(
                "eevee.places.search",
                json!({
                    "query": "food",
                    "radius_metres": 5000.0,
                    "open_now": true,
                    "include_details": false,
                }),
            ),
            &context,
        )
        .await
        .unwrap();
        assert_eq!(output["places"].as_array().unwrap().len(), 1);
        // The one it could not judge is counted, not silently dropped — so
        // "nothing else is open" can be qualified.
        assert_eq!(output["open_state_unknown"], 1);
    }

    /// Every retryable code these executors can emit is one its descriptor
    /// declares.
    ///
    /// The coordinator only retries codes listed in `retryable_failure_codes`,
    /// so a transport failure marked retryable here but missing there is a
    /// lookup that gives up on a timeout it was supposed to survive. Asserted
    /// against the code table rather than a hand-written list, so adding a
    /// provider code without declaring it fails here.
    #[test]
    fn every_retryable_transport_code_is_declared_by_its_descriptor() {
        let registry = ToolRegistry::eevee_defaults();
        for (tool_id, codes) in [
            ("eevee.weather.forecast", WEATHER_CODES),
            ("eevee.places.search", PLACES_CODES),
        ] {
            let declared = &registry
                .descriptor(tool_id)
                .unwrap()
                .retry_policy
                .retryable_failure_codes;
            for code in [codes.unreachable, codes.timed_out, codes.http_error] {
                assert!(
                    declared.iter().any(|declared| declared == code),
                    "{tool_id} can emit retryable '{code}' its descriptor never declares"
                );
            }
        }
    }

    /// The refusals that must NOT be retried, for the opposite reason: they
    /// cost an attempt to reach the identical wall.
    #[test]
    fn refusals_a_retry_cannot_fix_are_not_declared_retryable() {
        let registry = ToolRegistry::eevee_defaults();
        let declared = |tool_id: &str| {
            registry
                .descriptor(tool_id)
                .unwrap()
                .retry_policy
                .retryable_failure_codes
                .clone()
        };
        for code in ["weather_unreadable", "weather_coordinates_missing"] {
            assert!(!declared("eevee.weather.forecast").iter().any(|d| d == code));
        }
        for code in [
            "places_key_missing",
            "places_location_bias_missing",
            "places_location_bias_invalid",
        ] {
            assert!(!declared("eevee.places.search").iter().any(|d| d == code));
        }
    }

    // ------------------------------------------------------- live probes
    //
    // Ignored by default so the suite stays deterministic and offline. They
    // exist because a recorded fixture proves the parser and proves nothing
    // about the request: a wrong field mask, a dropped header or a renamed
    // query parameter is invisible to every test above. Run by hand when
    // touching the request builders.

    #[tokio::test]
    #[ignore = "requires network"]
    async fn live_open_meteo_answers_the_request_this_module_builds() {
        let output = execute_weather_forecast(
            &invocation(
                "eevee.weather.forecast",
                json!({"latitude": 35.7796, "longitude": -78.6382}),
            ),
            &OutsideWorldExecutionContext::live(None),
        )
        .await
        .unwrap();
        assert_eq!(output["status"], "observed");
        assert!(output["current"]["feels_like_f"].is_number());
        assert_eq!(output["rain"]["aligned_to_now"], true);
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
    }

    #[tokio::test]
    #[ignore = "requires the owner's configured Google Places Keychain credential and network"]
    async fn live_google_places_answers_the_request_this_module_builds() {
        let output = execute_places_search(
            &invocation(
                "eevee.places.search",
                json!({
                    "query": "ramen",
                    "latitude": 35.7796,
                    "longitude": -78.6382,
                    "radius_metres": 8000.0,
                    "max_results": 5,
                }),
            ),
            &OutsideWorldExecutionContext::live(None),
        )
        .await
        .unwrap();
        assert_eq!(output["status"], "searched");
        assert!(!output["places"].as_array().unwrap().is_empty());
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
    }

    /// The merge, end to end against both live providers.
    ///
    /// Anchored on a venue OpenStreetMap is known to carry hours for, because
    /// OSM coverage is patchy and a query that happened to land on an unmapped
    /// strip mall would fail for a reason that has nothing to do with this
    /// code. Overpass throttling can still make this one fail; that is the
    /// layer being best-effort, not a regression.
    #[tokio::test]
    #[ignore = "requires the owner's configured Google Places Keychain credential and network"]
    async fn live_detail_merges_osm_hours_onto_a_google_result() {
        let output = execute_places_search(
            &invocation(
                "eevee.places.search",
                json!({
                    "query": "Big Eds City Market Restaurant",
                    "latitude": 35.7796,
                    "longitude": -78.6382,
                    "radius_metres": 8000.0,
                    "max_results": 3,
                }),
            ),
            &OutsideWorldExecutionContext::live(None),
        )
        .await
        .unwrap();
        println!("{}", serde_json::to_string_pretty(&output).unwrap());
        let detail = &output["places"][0]["detail"];
        assert!(
            detail["opening_hours_text"].is_string(),
            "OSM hours did not merge onto the Google result: {output}"
        );
    }

    #[tokio::test]
    async fn a_failed_detail_lookup_costs_hours_not_the_whole_answer() {
        let context = OutsideWorldExecutionContext::located(
            recorded(RAMEN),
            Err(OutsideWorldTransportFailure::new(
                "detail_unreachable",
                "throttled",
                true,
            )),
            Some("Raleigh, North Carolina"),
            recorded(RALEIGH),
        );
        let output = execute_places_search(
            &invocation(
                "eevee.places.search",
                json!({
                    "query": "ramen",
                    "latitude": 35.7796,
                    "longitude": -78.6382,
                    "radius_metres": 8000.0,
                }),
            ),
            &context,
        )
        .await
        .unwrap();
        // The search still answers.
        assert_eq!(output["searched"], true);
        assert!(!output["places"].as_array().unwrap().is_empty());
        // And says nothing about hours rather than implying there are none.
        assert!(output["detail_source"].is_null());
        for place in output["places"].as_array().unwrap() {
            assert!(place["detail"].is_null());
        }
    }
}
