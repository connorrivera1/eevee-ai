// Native Apple MapKit pane presented inside the Eevee window.
//
// Owner direction (2026-07-27, reel frames): the map is "a replica of Apple
// Maps' information and cartography and fonts. Only... darker." The only
// rendering that carries Apple's exact cartography without Apple Developer
// credentials is MapKit itself, so this module hosts a real `MKMapView`
// INSIDE the same `NSWindow`, full-bleed BENEATH the (transparent) webview:
// Eevee's own chrome — grid, notch, docked ring, corner tags — draws over
// Apple's map in the DOM. The "darker" is a Core Image grade on the view:
// dark appearance, deepened mids, and a violet white point, which lands
// Apple's dark cartography on the reel's near-black violet exactly.
//
// Revised 2026-08-07 — the pane now has TWO skies. Owner: the background
// (the planet seen from space) reverts to the dark grade, "but just add
// some really bright white stars"; the locations themselves go "day-time
// and like a cream color instead of dark blue". One MKMapView cannot be
// dark at the horizon and light at the kerb simultaneously, but the two
// never show at once — they are separated by altitude. So the webview
// polls `native_map_altitude` and calls `native_map_sky` when the camera
// crosses the space/ground band: space keeps the reel's dark violet grade
// (the stars are the webview's, drawn over the pane), ground swaps the
// view to light appearance under a warm cream grade.
//
// Presentation-only, by design: no location services, no tracking, no user
// interaction wiring. The web UI decides when the pane exists and where it
// sits; the view just renders Apple's map and flies Apple's camera. This is
// the same read-only supporting-resource posture as the briefing surfaces.
//
// AppKit is main-thread-only, so every touch of the view happens inside
// `run_on_main_thread`. One `MKMapView` is created lazily, kept for the
// process lifetime (its pointer lives in `MAP_VIEW`, main-thread access
// only), and re-parented on each presentation — creating map views is
// expensive and repeated churn leaks WebKit-style scratch memory.

#![allow(clippy::missing_safety_doc)]

use std::sync::atomic::{AtomicUsize, Ordering};

use objc2::encode::{Encode, Encoding};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSRect, NSString};
use tauri::WebviewWindow;

#[repr(C)]
#[derive(Clone, Copy)]
struct CLLocationCoordinate2D {
    latitude: f64,
    longitude: f64,
}

unsafe impl Encode for CLLocationCoordinate2D {
    const ENCODING: Encoding =
        Encoding::Struct("CLLocationCoordinate2D", &[f64::ENCODING, f64::ENCODING]);
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MKCoordinateSpan {
    latitude_delta: f64,
    longitude_delta: f64,
}

unsafe impl Encode for MKCoordinateSpan {
    const ENCODING: Encoding =
        Encoding::Struct("MKCoordinateSpan", &[f64::ENCODING, f64::ENCODING]);
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MKCoordinateRegion {
    center: CLLocationCoordinate2D,
    span: MKCoordinateSpan,
}

unsafe impl Encode for MKCoordinateRegion {
    const ENCODING: Encoding = Encoding::Struct(
        "MKCoordinateRegion",
        &[CLLocationCoordinate2D::ENCODING, MKCoordinateSpan::ENCODING],
    );
}

/// The one `MKMapView`, as a raw pointer. Written and read only on the main
/// thread; the atomic is just safe storage between main-thread hops.
static MAP_VIEW: AtomicUsize = AtomicUsize::new(0);

/// A value handed to a `CIFilter` input.
enum CiValue {
    Number(f64),
    Color(f64, f64, f64),
    Vector(f64, f64, f64, f64),
}

/// Build a named `CIFilter` with defaults plus the given inputs. Returns
/// null when the filter class is unavailable; callers skip null filters so
/// a missing filter degrades to a lighter grade rather than a crash.
unsafe fn ci_filter(name: &str, inputs: &[(&str, CiValue)]) -> *mut AnyObject {
    let ns_name = NSString::from_str(name);
    let filter: *mut AnyObject = msg_send![class!(CIFilter), filterWithName: &*ns_name];
    if filter.is_null() {
        eprintln!("[native_map] grade: CIFilter {name} unavailable");
        return filter;
    }
    let _: () = msg_send![filter, setDefaults];
    for (key, value) in inputs {
        let ns_key = NSString::from_str(key);
        match value {
            CiValue::Number(number) => {
                let boxed: *mut AnyObject = msg_send![class!(NSNumber), numberWithDouble: *number];
                let _: () = msg_send![filter, setValue: boxed, forKey: &*ns_key];
            }
            CiValue::Color(red, green, blue) => {
                let color: *mut AnyObject = msg_send![
                    class!(CIColor),
                    colorWithRed: *red,
                    green: *green,
                    blue: *blue
                ];
                let _: () = msg_send![filter, setValue: color, forKey: &*ns_key];
            }
            CiValue::Vector(x, y, z, w) => {
                let vector: *mut AnyObject = msg_send![
                    class!(CIVector),
                    vectorWithX: *x,
                    Y: *y,
                    Z: *z,
                    W: *w
                ];
                let _: () = msg_send![filter, setValue: vector, forKey: &*ns_key];
            }
        }
    }
    filter
}

/// Point the view at one of its two skies: `dark` is the reel's violet
/// night grade for the planet-in-space beat, light is Apple's day
/// cartography warmed toward cream for street level ("day-time and like a
/// cream color instead of dark blue"). Appearance and grade always travel
/// together — a cream grade over dark tiles reads as mud.
///
/// Main thread only, like every other touch of the view.
unsafe fn apply_sky(view: *mut AnyObject, dark: bool) {
    let appearance_name = NSString::from_str(if dark {
        "NSAppearanceNameDarkAqua"
    } else {
        "NSAppearanceNameAqua"
    });
    let appearance: *mut AnyObject = msg_send![
        class!(NSAppearance),
        appearanceNamed: &*appearance_name
    ];
    if !appearance.is_null() {
        let _: () = msg_send![view, setAppearance: appearance];
    }

    if std::env::var("EEVEE_MAP_NO_GRADE").is_ok() {
        return;
    }
    let filters: *mut AnyObject = msg_send![class!(NSMutableArray), array];
    // `ci_filter` is an unsafe fn; edition-2024 wants each call marked even
    // inside an unsafe fn body.
    if dark {
        // The reel grade — "only darker": pull green (Apple's land) down and
        // red slightly up, deepen the mids, and tip the highlights (roads,
        // labels) toward the reel's violet. Constants tuned against the
        // owner's frames via the MKMapSnapshotter harness (scratch
        // snapmap.swift).
        let matrix = unsafe {
            ci_filter(
                "CIColorMatrix",
                &[
                    ("inputRVector", CiValue::Vector(1.12, 0.0, 0.0, 0.0)),
                    ("inputGVector", CiValue::Vector(0.0, 0.72, 0.0, 0.0)),
                    ("inputBVector", CiValue::Vector(0.0, 0.0, 1.05, 0.0)),
                ],
            )
        };
        let gamma = unsafe { ci_filter("CIGammaAdjust", &[("inputPower", CiValue::Number(1.22))]) };
        let controls = unsafe {
            ci_filter(
                "CIColorControls",
                &[
                    ("inputSaturation", CiValue::Number(0.75)),
                    ("inputBrightness", CiValue::Number(0.01)),
                    ("inputContrast", CiValue::Number(1.16)),
                ],
            )
        };
        let white_point = unsafe {
            ci_filter(
                "CIWhitePointAdjust",
                &[("inputColor", CiValue::Color(0.80, 0.78, 1.0))],
            )
        };
        for filter in [matrix, gamma, controls, white_point] {
            if !filter.is_null() {
                let _: () = msg_send![filters, addObject: filter];
            }
        }
    } else {
        // The cream day grade: Apple's light cartography with the blue
        // channel trimmed and the white point warmed, so the near-white
        // ground lands on cream rather than the stock blue-grey. Deliberately
        // gentle — the owner's reference is Apple Maps itself, so the colours
        // underneath must stay Apple's.
        let matrix = unsafe {
            ci_filter(
                "CIColorMatrix",
                &[
                    ("inputRVector", CiValue::Vector(1.03, 0.0, 0.0, 0.0)),
                    ("inputGVector", CiValue::Vector(0.0, 1.0, 0.0, 0.0)),
                    ("inputBVector", CiValue::Vector(0.0, 0.0, 0.93, 0.0)),
                ],
            )
        };
        let controls = unsafe {
            ci_filter(
                "CIColorControls",
                &[
                    ("inputSaturation", CiValue::Number(1.05)),
                    ("inputBrightness", CiValue::Number(0.0)),
                    ("inputContrast", CiValue::Number(1.02)),
                ],
            )
        };
        let white_point = unsafe {
            ci_filter(
                "CIWhitePointAdjust",
                &[("inputColor", CiValue::Color(1.0, 0.975, 0.90))],
            )
        };
        for filter in [matrix, controls, white_point] {
            if !filter.is_null() {
                let _: () = msg_send![filters, addObject: filter];
            }
        }
    }
    let count: usize = msg_send![filters, count];
    if count > 0 {
        let _: () = msg_send![view, setWantsLayer: true];
        let _: () = msg_send![view, setLayerUsesCoreImageFilters: true];
        let _: () = msg_send![view, setContentFilters: filters];
        eprintln!(
            "[native_map] sky: {} grade applied ({count} filters)",
            if dark { "space" } else { "ground" }
        );
    }
}

fn clamp_coord(lat: f64, lon: f64) -> Option<CLLocationCoordinate2D> {
    if !lat.is_finite() || !lon.is_finite() {
        return None;
    }
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    Some(CLLocationCoordinate2D {
        latitude: lat,
        longitude: lon,
    })
}

/// Present the pane inside the calling window at the given CSS-pixel rect
/// (webview coordinates, origin top-left), opening wide over the target so
/// the subsequent `native_map_fly` reads as an approach rather than a cut.
#[tauri::command]
pub fn native_map_present(
    window: WebviewWindow,
    lat: f64,
    lon: f64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Result<(), String> {
    let center = clamp_coord(lat, lon).ok_or("coordinates out of range")?;
    if !(w > 8.0 && h > 8.0 && x.is_finite() && y.is_finite()) {
        return Err("pane rect is degenerate".into());
    }
    let win = window.clone();
    window
        .run_on_main_thread(move || unsafe {
            eprintln!("[native_map] present: main thread entered");
            let Ok(ns_window) = win.ns_window() else {
                eprintln!("[native_map] present: ns_window unavailable");
                return;
            };
            let ns_window = ns_window as *mut AnyObject;
            let content: *mut AnyObject = msg_send![ns_window, contentView];
            if content.is_null() {
                eprintln!("[native_map] present: contentView is null");
                return;
            }
            let bounds: NSRect = msg_send![content, bounds];
            // Webview CSS points are AppKit points, but AppKit's origin is
            // bottom-left, so the rect flips vertically.
            let frame = NSRect::new(
                objc2_foundation::NSPoint::new(x, bounds.size.height - y - h),
                objc2_foundation::NSSize::new(w, h),
            );

            let mut view = MAP_VIEW.load(Ordering::Relaxed) as *mut AnyObject;
            if view.is_null() {
                let alloc: *mut AnyObject = msg_send![class!(MKMapView), alloc];
                view = msg_send![alloc, initWithFrame: frame];
                if view.is_null() {
                    eprintln!("[native_map] present: MKMapView init failed");
                    return;
                }
                eprintln!("[native_map] present: MKMapView created");
                // Chrome stays Eevee's own: no compass, no zoom controls,
                // no pitch widget — just Apple's cartography.
                let _: () = msg_send![view, setShowsCompass: false];
                let _: () = msg_send![view, setShowsZoomControls: false];
                let _: () = msg_send![view, setShowsPitchControl: false];
                MAP_VIEW.store(view as usize, Ordering::Relaxed);
            } else {
                let _: () = msg_send![view, setFrame: frame];
            }

            // Every presentation opens in SPACE — the wide beat is the planet
            // under the dark reel grade, whatever sky the pane was last left
            // in. The webview's altitude poll swaps to the cream day grade as
            // the fly descends.
            apply_sky(view, true);

            let superview: *mut AnyObject = msg_send![view, superview];
            if superview.is_null() {
                // Added ON TOP in the view tree — MapKit pauses tile loading
                // for views it believes are occluded, so the pane must be the
                // topmost sibling — then composited BENEATH the webview via
                // layer zPosition, which changes render order only. Eevee's
                // DOM chrome draws over Apple's map through the transparent
                // webview.
                let _: () = msg_send![content, addSubview: view];
                let _: () = msg_send![view, setWantsLayer: true];
                let layer: *mut AnyObject = msg_send![view, layer];
                if !layer.is_null() {
                    let _: () = msg_send![layer, setZPosition: -1.0f64];
                }
            }
            let _: () = msg_send![view, setHidden: false];

            // Wide opening beat over the destination; the fly command closes
            // the distance. Pulled in from 40° (2026-08-07, "way too slow"):
            // a shorter approach is the other half of the faster zoom, and
            // 30° still opens high enough that the beat reads as space.
            let region = MKCoordinateRegion {
                center,
                span: MKCoordinateSpan {
                    latitude_delta: 30.0,
                    longitude_delta: 30.0,
                },
            };
            let _: () = msg_send![view, setRegion: region, animated: false];
            eprintln!("[native_map] present: pane framed and region set");
        })
        .map_err(|e| e.to_string())
}

/// Fly the camera down to street level over the destination. Still Apple's
/// flight path, but under an explicit clock: MapKit's own duration for this
/// approach runs several seconds, and the owner called it "way too slow, it
/// should just zoom in faster" (2026-08-07). `NSAnimationContext` with
/// implicit animation allowed is the documented way to hand MapKit a
/// duration on macOS; if a MapKit build ignores it, the fall-back is the
/// stock flight, not a broken one.
#[tauri::command]
pub fn native_map_fly(window: WebviewWindow, lat: f64, lon: f64) -> Result<(), String> {
    let center = clamp_coord(lat, lon).ok_or("coordinates out of range")?;
    window
        .run_on_main_thread(move || unsafe {
            let view = MAP_VIEW.load(Ordering::Relaxed) as *mut AnyObject;
            if view.is_null() {
                return;
            }
            let camera: *mut AnyObject = msg_send![
                class!(MKMapCamera),
                cameraLookingAtCenterCoordinate: center,
                fromDistance: 1600.0f64,
                pitch: 55.0f64,
                heading: 0.0f64
            ];
            if camera.is_null() {
                return;
            }
            let _: () = msg_send![class!(NSAnimationContext), beginGrouping];
            let context: *mut AnyObject = msg_send![class!(NSAnimationContext), currentContext];
            if !context.is_null() {
                let _: () = msg_send![context, setDuration: 1.5f64];
                let _: () = msg_send![context, setAllowsImplicitAnimation: true];
            }
            let _: () = msg_send![view, setCamera: camera, animated: true];
            let _: () = msg_send![class!(NSAnimationContext), endGrouping];
        })
        .map_err(|e| e.to_string())
}

/// The camera's centre-coordinate distance in metres, or `None` when the
/// pane does not exist yet. Polled by the webview to place the camera on
/// the space/ground band — the same band that fades the stars and flips
/// the sky grade.
#[tauri::command]
pub fn native_map_altitude(window: WebviewWindow) -> Result<Option<f64>, String> {
    let (tx, rx) = std::sync::mpsc::channel::<Option<f64>>();
    window
        .run_on_main_thread(move || unsafe {
            let view = MAP_VIEW.load(Ordering::Relaxed) as *mut AnyObject;
            let altitude = if view.is_null() {
                None
            } else {
                let hidden: bool = msg_send![view, isHidden];
                let superview: *mut AnyObject = msg_send![view, superview];
                if hidden || superview.is_null() {
                    None
                } else {
                    let camera: *mut AnyObject = msg_send![view, camera];
                    if camera.is_null() {
                        None
                    } else {
                        let distance: f64 = msg_send![camera, centerCoordinateDistance];
                        distance.is_finite().then_some(distance)
                    }
                }
            };
            let _ = tx.send(altitude);
        })
        .map_err(|e| e.to_string())?;
    // The main thread answers in microseconds unless it is wedged; a missed
    // deadline reads as "no pane" rather than an error so the poll degrades
    // to the space sky instead of spamming the console.
    Ok(rx
        .recv_timeout(std::time::Duration::from_millis(250))
        .unwrap_or(None))
}

/// Swap the pane between its two skies. Called by the webview when the
/// altitude poll crosses the space/ground band.
#[tauri::command]
pub fn native_map_sky(window: WebviewWindow, dark: bool) -> Result<(), String> {
    window
        .run_on_main_thread(move || unsafe {
            let view = MAP_VIEW.load(Ordering::Relaxed) as *mut AnyObject;
            if view.is_null() {
                return;
            }
            apply_sky(view, dark);
        })
        .map_err(|e| e.to_string())
}

/// Take the pane down. The view is kept (hidden, unparented) for reuse.
#[tauri::command]
pub fn native_map_dismiss(window: WebviewWindow) -> Result<(), String> {
    window
        .run_on_main_thread(move || unsafe {
            let view = MAP_VIEW.load(Ordering::Relaxed) as *mut AnyObject;
            if view.is_null() {
                return;
            }
            let _: () = msg_send![view, setHidden: true];
            let _: () = msg_send![view, removeFromSuperview];
        })
        .map_err(|e| e.to_string())
}
