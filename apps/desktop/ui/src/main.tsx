import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

const runtimeLog = (message: string) => {
  void window.__TAURI__?.core.invoke("js_log", { message }).catch(() => undefined);
};

window.addEventListener("error", (event) => {
  runtimeLog(`window.error: ${event.message} @ ${event.filename}:${event.lineno}`);
});

window.addEventListener("unhandledrejection", (event) => {
  runtimeLog(`unhandled rejection: ${String(event.reason)}`);
});

/*
 * Which window is this?
 *
 * The drive overlays open their own windows with a `?surface=` marker, and the
 * two branches below must not share a single module import between them.
 *
 * That is not tidiness, it is the fix for a bug that cost the owner a hard
 * restart. `styles.css` paints `body` and `:root` with the app's own
 * background. It used to be imported at the top of this file, unconditionally,
 * so it loaded in the overlay window too and won the cascade against
 * `driveOverlay.css` simply by being imported later. The result was a
 * full-screen, always-on-top, OPAQUE sheet of paper-white over the whole
 * display, with no visible controls — while Eevee was driving and the owner had
 * no way to see or click anything.
 *
 * Static imports are hoisted and run whatever branch is taken, so the only way
 * to keep the app's stylesheet out of an overlay window is to load it
 * dynamically, inside the branch that wants it. Nothing about the main window
 * changes: it still gets the same modules, one tick later.
 */
const surface = new URLSearchParams(window.location.search).get("surface");

if (surface === "drive-hud" || surface === "drive-pill") {
  void import("./driveOverlay").then(({ DriveHud, DrivePill }) => {
    createRoot(document.getElementById("root")!).render(
      <StrictMode>{surface === "drive-hud" ? <DriveHud /> : <DrivePill />}</StrictMode>,
    );
  });
} else {
  void Promise.all([
    import("./styles.css"),
    import("./App"),
    import("./RootErrorBoundary"),
  ]).then(([, app, boundary]) => {
    mountMainWindow(app.default, boundary.default);
  });
}

function mountMainWindow(
  App: React.ComponentType,
  RootErrorBoundary: React.ComponentType<{ children: React.ReactNode }>,
) {
  /**
   * The webview heartbeat.
   *
   * On 2026-08-03 the window went white and stayed white for 47 minutes while
   * the app itself was perfectly healthy. The WebContent process had not died —
   * it HUNG. Its own 30-second memory timer stopped at 12:06:51 and never fired
   * again; the host went on dispatching JS into it until 12:53, and WebKit
   * logged "possibly stuck?" 333 times. The window had been fully occluded, so
   * WebKit's 240-second throttle had already called hideContentUntilPendingUpdate
   * — and the layer-tree commit that would have unhidden it never came.
   *
   * That failure is invisible to a termination handler, because nothing
   * terminated. Only silence detects a hang, so this is a liveness ping and the
   * Rust side reloads the webview when it stops arriving (see
   * `run_webview_watchdog_tick`).
   *
   * Deliberately setInterval rather than requestAnimationFrame: rAF is throttled
   * to nothing when the window is occluded, which is the exact condition being
   * watched for.
   */
  window.setInterval(() => {
    void window.__TAURI__?.core.invoke("webview_alive").catch(() => undefined);
  }, 10_000);

  /* The livery review harness — DEV only, and tree-shaken out of any build.
     It exists because the dense surfaces cannot be seen at all outside the
     Tauri shell; see `liveryPreview.ts`. */
  if (import.meta.env.DEV) {
    void import("./liveryPreview").then(({ installLiveryPreview }) => {
      installLiveryPreview();
    });
  }

  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <RootErrorBoundary>
        <App />
      </RootErrorBoundary>
    </StrictMode>,
  );
}
