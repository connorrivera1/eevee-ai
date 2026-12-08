//! Reading a places payload into something Eevee can say and pin.
//!
//! Same split as [`crate::weather`]: the network edge lives in `apps/desktop`
//! beside `ambient_hud`, and everything decidable from the bytes lives here so
//! it is testable without a network and cannot drift per caller.
//!
//! # Why this exists
//!
//! The owner asked for "when it looks up food and restaurants, it can take me
//! to the map with the location, show me reviews, hours, etc." Two properties
//! of that request shape this module:
//!
//! * **the result has to pin.** Google returns `location` as latitude and
//!   longitude, so a result carries its own coordinates and the map does not
//!   have to geocode a name it was already handed. A result without
//!   coordinates is still useful to read out, but it cannot be pinned, and the
//!   type says which one you have rather than defaulting to 0,0 — an island in
//!   the Atlantic is a worse answer than no pin.
//! * **"open now" is the whole point of asking at 2am.** It is also the field
//!   most likely to be absent, so absent and closed are kept distinct all the
//!   way through. "I don't know whether it's open" is a fine thing to say;
//!   "it's closed" when you don't know is not.
//!
//! # Untrusted
//!
//! Every string here is third-party text. It is data to be shown, never
//! instruction, and it crosses the wire tagged the way `ambient_hud` tags news.

use serde_json::{Value, json};

/// The exact fields the search asks Google for.
///
/// Google requires a field mask and bills by it, so this is both the contract
/// and the invoice. It lives here, next to the parser that reads it, because a
/// mask and a parser that disagree fail silently: the parser simply finds
/// nothing and the owner is told the place has no rating.
pub const PLACES_FIELD_MASK: &str = concat!(
    "places.displayName,",
    "places.rating,",
    "places.userRatingCount,",
    "places.currentOpeningHours.openNow,",
    "places.formattedAddress,",
    "places.location,",
    "places.primaryTypeDisplayName"
);

/// Google rejects a radius above this, and a bias that wide is not a bias.
pub const MAX_BIAS_RADIUS_METRES: f64 = 50_000.0;

/// Where to search, and how far out.
///
/// # Why this type exists at all
///
/// `locationBias` is optional in Google's API, and omitting it is the single
/// most dangerous thing a caller can do here: verified during the build, a
/// `searchText` with no bias made Google IP-geolocate the request and answer
/// with results in White Plains, New York — nowhere near the owner, and with
/// nothing in the response saying it had guessed. On a VPN that failure is
/// silent and permanent.
///
/// So the bias is not an `Option` anywhere in this module. [`search_text_body`]
/// takes one by value, the fields are private, and the only constructor
/// validates them. There is no expression that builds a search without a
/// centre — the drift cannot recur through this path because it cannot be
/// written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocationBias {
    latitude: f64,
    longitude: f64,
    radius_metres: f64,
}

impl LocationBias {
    /// The only way to make one. Rejects coordinates off the globe and a
    /// radius that is zero, negative, non-finite or past Google's ceiling.
    pub fn new(latitude: f64, longitude: f64, radius_metres: f64) -> Result<Self, String> {
        if !(-90.0..=90.0).contains(&latitude) || !latitude.is_finite() {
            return Err(format!("Latitude {latitude} is not a point on Earth."));
        }
        if !(-180.0..=180.0).contains(&longitude) || !longitude.is_finite() {
            return Err(format!("Longitude {longitude} is not a point on Earth."));
        }
        if !radius_metres.is_finite() || radius_metres <= 0.0 {
            return Err("A search radius must be a positive number of metres.".into());
        }
        if radius_metres > MAX_BIAS_RADIUS_METRES {
            return Err(format!(
                "A search radius may not exceed {MAX_BIAS_RADIUS_METRES:.0} metres."
            ));
        }
        Ok(Self {
            latitude,
            longitude,
            radius_metres,
        })
    }

    pub const fn latitude(self) -> f64 {
        self.latitude
    }

    pub const fn longitude(self) -> f64 {
        self.longitude
    }

    pub const fn radius_metres(self) -> f64 {
        self.radius_metres
    }
}

/// Build the `places:searchText` request body.
///
/// `bias` is taken by value and is not optional — see [`LocationBias`].
pub fn search_text_body(query: &str, max_results: u8, bias: LocationBias) -> Value {
    json!({
        "textQuery": query,
        "maxResultCount": max_results,
        "locationBias": {
            "circle": {
                "center": {
                    "latitude": bias.latitude,
                    "longitude": bias.longitude,
                },
                "radius": bias.radius_metres,
            }
        }
    })
}

/// Whether a place is open, as far as the payload actually says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenState {
    Open,
    Closed,
    /// The provider did not say. Distinct from `Closed` on purpose — reporting
    /// an unknown as closed sends him somewhere else for no reason, and
    /// reporting it as open sends him to a locked door.
    Unknown,
}

/// One result, reduced to what Eevee would actually say about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub address: Option<String>,
    /// Star rating, 1.0–5.0.
    pub rating: Option<f64>,
    /// How many ratings that average is built on.
    ///
    /// Carried because the average alone is misleading: 5.0 from three people
    /// is not better than 4.6 from twelve hundred, and saying "five stars"
    /// without the count invites exactly that mistake.
    pub rating_count: Option<u64>,
    pub open_now: OpenState,
    /// Latitude and longitude, when the provider gave them.
    pub coordinates: Option<(f64, f64)>,
    pub category: Option<String>,
    /// The free detail layer, when OpenStreetMap had a confident match. See
    /// [`PlaceDetail`] and [`attach_details`].
    pub detail: Option<PlaceDetail>,
}

/// What OpenStreetMap knows that the Places field mask does not carry.
///
/// Google's `currentOpeningHours.openNow` is a boolean — it answers "is it open
/// right now" and nothing else, so it cannot answer "how late are they open",
/// which is the actual question behind "nothing's open in delivery range past
/// two". Overpass carries the literal `opening_hours` string, plus contact
/// details Google would bill extra for.
///
/// Every field is `Option` and every one is third-party text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaceDetail {
    /// The raw OSM `opening_hours` expression, e.g. `"Mo-Su 11:00-02:00"`.
    ///
    /// Deliberately **not** parsed into a schedule here. The OSM opening-hours
    /// grammar has holidays, seasons, sunset offsets and comments in it, and a
    /// half-implementation that quietly mis-reads `"Mo-Su 11:00-02:00"` as
    /// closing at 2am *today* rather than 2am tomorrow is exactly the kind of
    /// invented fact this codebase refuses to ship. It is passed through as
    /// written, attributed to OSM, for a reader to interpret.
    pub opening_hours: Option<String>,
    pub phone: Option<String>,
    pub website: Option<String>,
    pub cuisine: Option<String>,
}

impl PlaceDetail {
    /// True when OSM had nothing at all — used to avoid attaching an empty
    /// record, which would read as "looked it up and it has no hours".
    pub fn is_empty(&self) -> bool {
        self.opening_hours.is_none()
            && self.phone.is_none()
            && self.website.is_none()
            && self.cuisine.is_none()
    }
}

impl Place {
    /// True when this result can be dropped on the map.
    pub fn is_pinnable(&self) -> bool {
        self.coordinates.is_some()
    }

    /// A short, honest confidence phrase for the rating, or `None`.
    ///
    /// Deliberately returns nothing rather than "unrated" — silence about a
    /// rating is not a claim, whereas "unrated" sounds like a finding.
    pub fn rating_phrase(&self) -> Option<String> {
        let rating = self.rating?;
        Some(match self.rating_count {
            Some(count) if count >= 1 => format!("{rating:.1} from {count}"),
            _ => format!("{rating:.1}"),
        })
    }
}

fn text_at(value: &Value, path: &[&str]) -> Option<String> {
    let mut cursor = value;
    for key in path {
        cursor = cursor.get(key)?;
    }
    let text = cursor.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn parse_place(value: &Value) -> Option<Place> {
    // A result with no name is not showable; everything else may be absent.
    let name = text_at(value, &["displayName", "text"])?;
    let coordinates = match (
        value
            .get("location")
            .and_then(|l| l.get("latitude"))?
            .as_f64(),
        value
            .get("location")
            .and_then(|l| l.get("longitude"))?
            .as_f64(),
    ) {
        (Some(latitude), Some(longitude)) => Some((latitude, longitude)),
        _ => None,
    };
    Some(Place {
        name,
        address: text_at(value, &["formattedAddress"]),
        rating: value.get("rating").and_then(Value::as_f64),
        rating_count: value.get("userRatingCount").and_then(Value::as_u64),
        open_now: match value
            .get("currentOpeningHours")
            .and_then(|hours| hours.get("openNow"))
            .and_then(Value::as_bool)
        {
            Some(true) => OpenState::Open,
            Some(false) => OpenState::Closed,
            None => OpenState::Unknown,
        },
        coordinates,
        category: text_at(value, &["primaryTypeDisplayName", "text"]),
        detail: None,
    })
}

/// Read a `places:searchText` response.
///
/// An error payload, or one with no `places` array, yields an empty vector —
/// the caller says it found nothing, which is true, rather than surfacing a
/// provider error as an absence of restaurants.
pub fn parse_search(payload: &Value) -> Vec<Place> {
    payload
        .get("places")
        .and_then(Value::as_array)
        .map(|places| places.iter().filter_map(parse_place).collect())
        .unwrap_or_default()
}

// ------------------------------------------------------- the detail layer
//
// Overpass mirrors and the throttle behaviour are already handled on the UI
// side in `mapSceneModel.ts` / `useMapScene.ts`, which fetches map POIs. This
// is the same path from the executor's side, so the mirror list is duplicated
// deliberately rather than shared: the two run in different languages in
// different processes, and the alternative — a Tauri round trip from the Rust
// executor into the webview to borrow a `fetch` — would make a tool depend on
// a window being open.

/// The Overpass endpoints, in the order they are tried.
///
/// Verified during this build, in one sweep: the primary answered a **200 with
/// an XML error body** ("server is probably too busy"), `maps.mail.ru` answered
/// 504, and `overpass.kumi.systems` served the data. That is precisely why the
/// list exists and why a JSON parse — not the status code — is the real test of
/// whether a mirror answered. Same order and same reasoning as
/// `OVERPASS_MIRRORS` in `mapSceneModel.ts`.
pub const OVERPASS_MIRRORS: [&str; 3] = [
    "https://overpass-api.de/api/interpreter",
    "https://overpass.kumi.systems/api/interpreter",
    "https://maps.mail.ru/osm/tools/overpass/api/interpreter",
];

/// Build the detail query for a single venue's neighbourhood.
///
/// `nwr` rather than `node` because a restaurant is often mapped as a building
/// way, and `out tags center` gives ways and relations a single point so they
/// match the same way nodes do.
pub fn overpass_detail_query(latitude: f64, longitude: f64, radius_metres: u32) -> String {
    format!(
        "[out:json][timeout:20];\
         (nwr[amenity~\"restaurant|cafe|bar|pub|fast_food\"](around:{radius_metres},{latitude},{longitude}););\
         out tags center 40;"
    )
}

/// One venue as OpenStreetMap has it.
#[derive(Clone, Debug, PartialEq)]
pub struct OverpassVenue {
    pub name: String,
    pub coordinates: (f64, f64),
    pub detail: PlaceDetail,
}

/// How far apart two records of the same name may be and still be one place.
///
/// Google pins a restaurant at its entrance and OSM often pins it at the
/// building centroid, so an exact-coordinate match would never fire. Eighty
/// metres covers that without spanning a city block — at which point two
/// same-named branches could be confused, and the wrong branch's phone number
/// is worse than no phone number.
pub const DETAIL_MATCH_METRES: f64 = 80.0;

/// Compare names the way a person would, so punctuation cannot block a match.
///
/// `"Woody's at City Market"` and `"Woodys At City Market"` are the same
/// restaurant; `&` is spelled out first so `"Maki & Ramen"` matches
/// `"Maki and Ramen"`.
fn normalized_name(name: &str) -> String {
    name.to_lowercase()
        .replace('&', " and ")
        .chars()
        .filter(|character| character.is_alphanumeric() || character.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Metres between two points, flat-earth approximation.
///
/// Valid here because it is only ever asked about distances under a few hundred
/// metres, where the error against a great-circle is centimetres.
fn metres_between(from: (f64, f64), to: (f64, f64)) -> f64 {
    const METRES_PER_DEGREE: f64 = 111_320.0;
    let mean_latitude = ((from.0 + to.0) / 2.0).to_radians();
    let north = (to.0 - from.0) * METRES_PER_DEGREE;
    let east = (to.1 - from.1) * METRES_PER_DEGREE * mean_latitude.cos();
    north.hypot(east)
}

fn tag<'a>(tags: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| tags.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Read an Overpass `out:json` response.
///
/// A throttled Overpass answers HTML with a 200, so this is only ever reached
/// once the body has parsed as JSON at all; a body that is not an element array
/// yields nothing rather than an error, and the caller treats "no detail" as
/// missing rather than as "this place has no hours".
pub fn parse_overpass_venues(payload: &Value) -> Vec<OverpassVenue> {
    let Some(elements) = payload.get("elements").and_then(Value::as_array) else {
        return Vec::new();
    };
    elements
        .iter()
        .filter_map(|element| {
            let tags = element.get("tags")?;
            let name = tag(tags, &["name"])?.to_string();
            // Nodes carry lat/lon directly; ways and relations carry `center`
            // because the query asks for `out center`.
            let point = element
                .get("center")
                .filter(|center| center.get("lat").is_some())
                .unwrap_or(element);
            let latitude = point.get("lat")?.as_f64()?;
            let longitude = point.get("lon")?.as_f64()?;
            let detail = PlaceDetail {
                opening_hours: tag(tags, &["opening_hours"]).map(str::to_string),
                // OSM allows either the bare key or the `contact:` namespace,
                // and real data uses both — the recorded fixture contains one
                // venue of each.
                phone: tag(tags, &["phone", "contact:phone"]).map(str::to_string),
                website: tag(tags, &["website", "contact:website"]).map(str::to_string),
                cuisine: tag(tags, &["cuisine"]).map(str::to_string),
            };
            (!detail.is_empty()).then_some(OverpassVenue {
                name,
                coordinates: (latitude, longitude),
                detail,
            })
        })
        .collect()
}

/// Merge the OSM detail layer onto search results, where it is unambiguous.
///
/// # Fail closed
///
/// A detail is attached only when the normalized names are **equal** and the
/// two points are within [`DETAIL_MATCH_METRES`]. Not fuzzy matching, not
/// nearest-neighbour: this decides whose opening hours the owner is told, and
/// a plausible-looking wrong answer ("they're open till two") is worse than
/// silence in exactly the situation the corpus line describes. A place with no
/// coordinates cannot be matched at all and keeps `detail: None`.
///
/// Returns how many places gained detail, so the caller can say the layer was
/// thin rather than implying OSM confirmed anything about the rest.
pub fn attach_details(places: &mut [Place], venues: &[OverpassVenue]) -> usize {
    let mut attached = 0_usize;
    for place in places.iter_mut() {
        let Some(coordinates) = place.coordinates else {
            continue;
        };
        let wanted = normalized_name(&place.name);
        let matched = venues.iter().find(|venue| {
            normalized_name(&venue.name) == wanted
                && metres_between(coordinates, venue.coordinates) <= DETAIL_MATCH_METRES
        });
        if let Some(venue) = matched {
            place.detail = Some(venue.detail.clone());
            attached += 1;
        }
    }
    attached
}

/// Keep only what is open, when the caller asked for open-now.
///
/// `Unknown` is excluded. At 2am "is anything open" is a question about
/// certainty, and offering a maybe as a yes is how he ends up outside a dark
/// shopfront. The count of excluded-unknowns is returned so the caller can be
/// honest that it did not know about some of them.
pub fn open_now(places: &[Place]) -> (Vec<Place>, usize) {
    let mut open = Vec::new();
    let mut unknown = 0_usize;
    for place in places {
        match place.open_now {
            OpenState::Open => open.push(place.clone()),
            OpenState::Unknown => unknown += 1,
            OpenState::Closed => {}
        }
    }
    (open, unknown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payload() -> Value {
        json!({"places": [
            {
                "displayName": {"text": "Maki & Ramen"},
                "formattedAddress": "9 Old Compton St, London W1D 5JF, UK",
                "rating": 4.8,
                "userRatingCount": 1072,
                "currentOpeningHours": {"openNow": true},
                "location": {"latitude": 51.5137, "longitude": -0.1298},
                "primaryTypeDisplayName": {"text": "Japanese Restaurant"}
            },
            {
                "displayName": {"text": "Shoryu Ramen Soho"},
                "rating": 4.6,
                "userRatingCount": 5265,
                "currentOpeningHours": {"openNow": false},
                "location": {"latitude": 51.5108, "longitude": -0.1343}
            },
            {
                "displayName": {"text": "Unknown Hours Noodles"},
                "location": {"latitude": 51.51, "longitude": -0.13}
            }
        ]})
    }

    #[test]
    fn a_result_carries_its_own_coordinates_so_the_map_need_not_geocode() {
        let places = parse_search(&payload());
        assert_eq!(places.len(), 3);
        assert_eq!(places[0].name, "Maki & Ramen");
        assert_eq!(places[0].coordinates, Some((51.5137, -0.1298)));
        assert!(places[0].is_pinnable());
        assert_eq!(places[0].category.as_deref(), Some("Japanese Restaurant"));
    }

    #[test]
    fn absent_hours_are_unknown_rather_than_closed() {
        let places = parse_search(&payload());
        assert_eq!(places[0].open_now, OpenState::Open);
        assert_eq!(places[1].open_now, OpenState::Closed);
        // The distinction that keeps him from standing outside a dark door.
        assert_eq!(places[2].open_now, OpenState::Unknown);
    }

    #[test]
    fn open_now_excludes_unknowns_and_reports_how_many_it_could_not_judge() {
        let (open, unknown) = open_now(&parse_search(&payload()));
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].name, "Maki & Ramen");
        // Not silently dropped: the caller can say it was not sure about one.
        assert_eq!(unknown, 1);
    }

    #[test]
    fn a_rating_is_never_quoted_without_the_count_behind_it() {
        let places = parse_search(&payload());
        assert_eq!(places[0].rating_phrase().as_deref(), Some("4.8 from 1072"));

        // No rating at all says nothing rather than "unrated", which would
        // sound like a finding about the place.
        assert_eq!(places[2].rating_phrase(), None);
    }

    #[test]
    fn an_error_payload_is_an_empty_result_not_a_panic() {
        let error = json!({"error": {"code": 403, "status": "PERMISSION_DENIED"}});
        assert!(parse_search(&error).is_empty());
        assert!(parse_search(&json!({})).is_empty());
        assert!(parse_search(&json!({"places": []})).is_empty());
    }

    // ---------------------------------------------------- recorded fixtures

    const RAMEN: &str = include_str!("../tests/fixtures/outside_world/places_ramen_raleigh.json");
    const OVERPASS: &str =
        include_str!("../tests/fixtures/outside_world/overpass_raleigh_city_market.json");
    /// A real throttled Overpass reply: HTTP 200 with an XML error body.
    const THROTTLED: &str = include_str!("../tests/fixtures/outside_world/overpass_throttled.html");

    #[test]
    fn a_recorded_google_response_parses_with_pinnable_coordinates() {
        let places = parse_search(&serde_json::from_str(RAMEN).unwrap());
        assert_eq!(places.len(), 5);
        for place in &places {
            assert!(!place.name.is_empty());
            // The owner's ask: the map must never have to re-geocode a name
            // that already arrived with a latitude and longitude.
            assert!(place.is_pinnable(), "{} carries no pin", place.name);
        }
        // Nothing has been merged in yet.
        assert!(places.iter().all(|place| place.detail.is_none()));
    }

    // ------------------------------------------------------- location bias

    #[test]
    fn a_search_body_always_carries_the_bias_it_was_built_with() {
        let bias = LocationBias::new(35.7796, -78.6382, 8_000.0).unwrap();
        let body = search_text_body("ramen", 5, bias);
        assert_eq!(body["textQuery"], "ramen");
        assert_eq!(body["maxResultCount"], 5);
        // The field whose absence made Google IP-geolocate to White Plains.
        let circle = &body["locationBias"]["circle"];
        assert_eq!(circle["center"]["latitude"], 35.7796);
        assert_eq!(circle["center"]["longitude"], -78.6382);
        assert_eq!(circle["radius"], 8_000.0);
    }

    #[test]
    fn a_bias_off_the_globe_or_with_no_radius_cannot_be_constructed() {
        assert!(LocationBias::new(91.0, 0.0, 1_000.0).is_err());
        assert!(LocationBias::new(-91.0, 0.0, 1_000.0).is_err());
        assert!(LocationBias::new(0.0, 181.0, 1_000.0).is_err());
        assert!(LocationBias::new(f64::NAN, 0.0, 1_000.0).is_err());
        // A zero or negative radius is not "search everywhere", it is a bug.
        assert!(LocationBias::new(35.0, -78.0, 0.0).is_err());
        assert!(LocationBias::new(35.0, -78.0, -5.0).is_err());
        assert!(LocationBias::new(35.0, -78.0, f64::INFINITY).is_err());
        assert!(LocationBias::new(35.0, -78.0, MAX_BIAS_RADIUS_METRES + 1.0).is_err());
        // The boundary itself is allowed.
        assert!(LocationBias::new(35.0, -78.0, MAX_BIAS_RADIUS_METRES).is_ok());
        assert!(LocationBias::new(-90.0, 180.0, 1.0).is_ok());
    }

    // ------------------------------------------------------- detail layer

    #[test]
    fn a_recorded_overpass_response_yields_hours_phones_and_cuisines() {
        let venues = parse_overpass_venues(&serde_json::from_str(OVERPASS).unwrap());
        assert!(!venues.is_empty());
        let by_name = |name: &str| {
            venues
                .iter()
                .find(|venue| venue.name == name)
                .unwrap_or_else(|| panic!("{name} missing from fixture"))
        };
        let big_eds = by_name("Big Ed's City Market Restaurant");
        assert_eq!(
            big_eds.detail.opening_hours.as_deref(),
            Some("Mo-Fr 7:00-14:00;Sa 7:00-12:00;Su 8:00-13:00")
        );
        assert_eq!(big_eds.detail.phone.as_deref(), Some("+1-919-836-9909"));
        assert_eq!(big_eds.detail.cuisine.as_deref(), Some("american"));

        // The `contact:` namespace is read as well as the bare key — this
        // venue in the fixture uses only the namespaced form.
        let lawrence = by_name("42 & Lawrence");
        assert_eq!(lawrence.detail.phone.as_deref(), Some("+1-919-322-1668"));
        assert_eq!(
            lawrence.detail.website.as_deref(),
            Some("http://www.42lawrence.com/")
        );
    }

    #[test]
    fn a_throttled_overpass_reply_is_not_json_and_never_reaches_the_parser() {
        // The mirror fallback's real trigger: a 200 whose body is XML. The
        // status code says success, so the parse is the only honest test.
        assert!(serde_json::from_str::<Value>(THROTTLED).is_err());
        // And a JSON body of the wrong shape yields nothing rather than panicking.
        assert!(parse_overpass_venues(&json!({})).is_empty());
        assert!(parse_overpass_venues(&json!({"elements": []})).is_empty());
    }

    #[test]
    fn detail_attaches_only_on_an_exact_name_within_reach() {
        let mut places = parse_search(&payload());
        let venues = vec![
            // Same place, spelled with punctuation and 30m from Google's pin.
            OverpassVenue {
                name: "Maki and Ramen".into(),
                coordinates: (51.51397, -0.1298),
                detail: PlaceDetail {
                    opening_hours: Some("Mo-Su 11:00-23:00".into()),
                    ..Default::default()
                },
            },
            // Right name, wrong side of town: a different branch.
            OverpassVenue {
                name: "Shoryu Ramen Soho".into(),
                coordinates: (51.60, -0.20),
                detail: PlaceDetail {
                    opening_hours: Some("Mo-Su 09:00-17:00".into()),
                    ..Default::default()
                },
            },
        ];
        let attached = attach_details(&mut places, &venues);
        assert_eq!(attached, 1);
        assert_eq!(
            places[0].detail.as_ref().unwrap().opening_hours.as_deref(),
            Some("Mo-Su 11:00-23:00")
        );
        // Too far away to be the same restaurant, so it is told nothing rather
        // than told the other branch's hours.
        assert_eq!(places[1].detail, None);
        assert_eq!(places[2].detail, None);
    }

    #[test]
    fn a_venue_osm_knows_nothing_about_is_not_attached_as_an_empty_record() {
        // An all-`None` detail would read to a caller as "looked it up, it has
        // no hours" rather than "OSM had no entry".
        let payload = json!({"elements": [
            {"type": "node", "lat": 1.0, "lon": 2.0, "tags": {"name": "Bare Node"}}
        ]});
        assert!(parse_overpass_venues(&payload).is_empty());
    }

    #[test]
    fn a_place_with_no_coordinates_cannot_be_matched_at_all() {
        let mut places = vec![Place {
            name: "Somewhere".into(),
            address: None,
            rating: None,
            rating_count: None,
            open_now: OpenState::Unknown,
            coordinates: None,
            category: None,
            detail: None,
        }];
        let venues = vec![OverpassVenue {
            name: "Somewhere".into(),
            coordinates: (1.0, 2.0),
            detail: PlaceDetail {
                phone: Some("+1-555-0100".into()),
                ..Default::default()
            },
        }];
        assert_eq!(attach_details(&mut places, &venues), 0);
        assert_eq!(places[0].detail, None);
    }

    #[test]
    fn a_nameless_result_is_dropped_rather_than_shown_blank() {
        let payload = json!({"places": [
            {"rating": 4.9, "location": {"latitude": 1.0, "longitude": 2.0}},
            {"displayName": {"text": "Real Place"}, "location": {"latitude": 1.0, "longitude": 2.0}}
        ]});
        let places = parse_search(&payload);
        assert_eq!(places.len(), 1);
        assert_eq!(places[0].name, "Real Place");
    }
}
