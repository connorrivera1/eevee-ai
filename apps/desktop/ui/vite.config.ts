import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  /*
   * `css: true` is load-bearing for a TEST, not for the app.
   *
   * Vitest stubs CSS by default, and that stubbing swallows an explicit
   * `?raw` query too: `import ringCss from "./eeveeRing.css?raw"` resolves to
   * the EMPTY STRING rather than failing. `orbHasNoHue.test.ts` reads the
   * ring stylesheet that way to prove no semantic hue can reach the orb, and
   * against "" every one of its assertions passes vacuously — a guard that
   * silently guards nothing, which is worse than not having it.
   *
   * That test carries its own non-empty check so the failure is loud if this
   * is ever removed. Remove the check and this line together, or neither.
   */
  test: { css: true },
  clearScreen: false,
  server: {
    host: "127.0.0.1",
    port: 1420,
    strictPort: true,
  },
  build: {
    target: "safari15",
    sourcemap: true,
    chunkSizeWarningLimit: 600,
    rollupOptions: {
      output: {
        manualChunks: {
          three: ["three"],
        },
      },
    },
  },
});
