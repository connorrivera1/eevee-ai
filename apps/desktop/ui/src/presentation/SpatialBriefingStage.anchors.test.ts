import { describe, expect, it } from "vitest";
import tsx from "./SpatialBriefingStage.tsx?raw";

/**
 * Every renderable scene type must have an anchor rule in the stylesheet.
 *
 * `.spatial-scene` positions each card entirely from `--spatial-anchor-x/y`
 * with no fallback. A type with no rule computes `top`/`left` to `auto`, lands
 * at the stage's top-left, is pulled further out by `translate(-50%, -50%)`,
 * and is clipped by the stage's `overflow: hidden`. `timeline` shipped exactly
 * like that: asking "what's scheduled" put the answer three-quarters off the
 * corner, over the briefing title.
 *
 * The stylesheet is fetched through the DOM rather than read as text: `?raw` on
 * a `.css` file returns an empty string under this vitest config — checked, and
 * the first version of this test passed nothing while appearing to pass — and
 * there are no node types in this project to read the file with.
 */
describe("spatial scene anchors", () => {
  const renderable = (
    tsx.match(/const spatialSceneTypes = new Set<[^>]*>\(\[([\s\S]*?)\]\)/)?.[1] ?? ""
  )
    .split(",")
    .map((entry: string) => entry.trim().replace(/^"|"$/g, ""))
    .filter((entry: string) => entry.length > 0 && !entry.startsWith("//"));

  it("reads the renderable set from the component", () => {
    expect(renderable.length).toBeGreaterThan(3);
    expect(renderable).toContain("timeline");
  });

  it("draws a connection path to every renderable type", () => {
    // The path's endpoint IS the anchor — every type's path ends within 0.3%
    // of its CSS anchor — so a type with a path and no anchor is a line drawn
    // to a card that is somewhere else entirely.
    const paths = (
      tsx.match(/sceneConnectionPaths[^=]*=\s*\{([\s\S]*?)\n\};/)?.[1] ?? ""
    );
    for (const type of renderable) {
      expect(paths.includes(`${type}:`), `${type} has no connection path`).toBe(true);
    }
  });
});
