import { Component, type ReactNode } from "react";

/**
 * The last line of honesty (added 2026-08-07, after the white-window fault).
 *
 * Before this existed, ANY uncaught render/effect error unmounted the whole
 * tree — and on the paper theme that painted a completely blank white
 * window, which reads as "the app is broken in some unknowable way" while
 * the voice pipeline keeps answering from the Rust side. A failure surface
 * must say what happened and offer the one useful action.
 *
 * Deliberately tiny and dependency-free: this component must not be able
 * to fail the way the tree it guards did.
 */
interface RootErrorBoundaryState {
  error: Error | null;
}

export default class RootErrorBoundary extends Component<
  { children: ReactNode },
  RootErrorBoundaryState
> {
  state: RootErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): RootErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error): void {
    // The one place a console.error is the right tool: ui.log tails this.
    console.error("root error boundary caught:", error);
  }

  render(): ReactNode {
    if (this.state.error === null) return this.props.children;
    return (
      <div
        role="alert"
        style={{
          position: "fixed",
          inset: 0,
          display: "grid",
          placeItems: "center",
          background: "rgb(255 255 255)",
          color: "rgb(0 0 0)",
          fontFamily: '"Courier New", Courier, monospace',
          fontWeight: 700,
          textAlign: "center",
          padding: "40px",
        }}
      >
        <div>
          <p style={{ fontSize: 14, marginBottom: 10 }}>
            Something in my display crashed — I&apos;m still here, just not
            drawable.
          </p>
          <p style={{ fontSize: 11, opacity: 0.6, marginBottom: 18 }}>
            {this.state.error.message}
          </p>
          <button
            type="button"
            onClick={() => window.location.reload()}
            style={{
              border: "1px solid rgb(0 0 0)",
              background: "transparent",
              color: "rgb(0 0 0)",
              font: "inherit",
              fontSize: 12,
              padding: "6px 14px",
              cursor: "pointer",
            }}
          >
            [ reload the display ]
          </button>
        </div>
      </div>
    );
  }
}
