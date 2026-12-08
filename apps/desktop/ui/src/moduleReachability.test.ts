/**
 * The census for the frontend, matching the one the Rust side already has.
 *
 * # Why this exists
 *
 * The dominant bug in this codebase is not a wrong algorithm. It is a module
 * that is complete, correct, tested, and that nothing imports. Seven instances
 * were found in a single day:
 *
 * - the greeting, unreachable
 * - the nudge engine, which never fired
 * - the agent event stream, with no producer
 * - crew listing, `#[cfg(test)]`
 * - conversation history, rendered only in `#[cfg(test)]`
 * - the language policy, whose constant was itself `#[cfg(test)]`
 * - `briefingChoreography`, whose own header named an executor
 *   (`useBriefingTour`) that was never written — so it planned tours nothing
 *   ever flew
 *
 * Every one of them passed its own tests the whole time. That is the point: a
 * unit test proves a module works, and says nothing at all about whether
 * anything calls it. The Rust side now has three audit tests that enforce this
 * as a class rather than chasing instances. This is the frontend's.
 *
 * # What counts as reachable
 *
 * A module is reachable when some non-test file imports it, transitively from
 * an entry point being the stricter question and deliberately not the one asked
 * here — a module imported only by another orphan is still a smell this catches
 * one link at a time, and the simpler rule has no false negatives that matter.
 *
 * A module whose only importer is its own test file is not reachable. It is
 * either work in progress that has not been wired yet, or something that was
 * wired once and got orphaned by a refactor. Both are worth a failing test,
 * because both look exactly like working software until the owner asks for the
 * feature and nothing happens.
 *
 * # When this fails
 *
 * Wire it, delete it, or — if it is genuinely a not-yet-connected piece being
 * landed deliberately — add it to `UNWIRED` with the reason and the plan. That
 * list is meant to stay short and to be read as a to-do, not a permission slip.
 */

import { describe, expect, it } from "vitest";

/**
 * Every source file under `src`, as text.
 *
 * `import.meta.glob` rather than `node:fs` on purpose: it needs no `@types/node`
 * and no new dependency, and it reads the tree the same way the bundler does —
 * so this census cannot drift from what actually ships.
 */
const MODULES = import.meta.glob("./**/*.{ts,tsx}", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

/**
 * Files that are reached by something other than an import.
 *
 * `main.tsx` is the entry point named in `index.html`; the rest are consumed by
 * tooling or by the type checker rather than by a statement anything greps for.
 */
const ENTRY_POINTS = new Set(["main", "vite-env.d"]);

/**
 * Fixture builders. Serving tests *is* their production use.
 *
 * Matched by name rather than listed, because the alternative is a list that
 * grows by one every time somebody writes a fixture and has to come back here.
 */
const isFixture = (name: string) => /(^|\/)[a-zA-Z]*[Ff]ixture$/.test(name);

/**
 * Modules that are deliberately not wired, with the decision that unwired them.
 *
 * Every entry cites an owner direction. This is the honest home for that fact:
 * before this list, the reasons lived in a handoff document, and the code
 * itself looked exactly like the seven bugs above — finished, passing, and
 * connected to nothing.
 *
 * An entry without a citation is indistinguishable from the bug this file
 * exists to catch, so do not add one.
 */
const UNWIRED: Record<string, string> = {
  // Owner direction, 2026-08-06, with IMG_1996/1984/1985/1988/1989/1997/
  // 1998/1999/2001/2040/2041/2042: the Reel surface is scene-exclusive and
  // must not carry a permanent floating panel wall or ambient narration feed.
  // The mini widget wall is now wired behind explicit owner demand. Ambient
  // narration remains absent from the resting shell.
  NarrationFeed:
    "Unwired by owner direction 2026-08-06; the Reel reference has no ambient narration overlay.",
  // H-D19, 2026-07-27: "Get rid of all the front stuff when viewing the cortex
  // — I just want to see the cortex and the stuff to the right." The floating
  // region chips and the whole broadcast chapter stage came out of the view,
  // and the `buildBroadcast` wiring came out of App with them. The models were
  // kept on purpose for the intel drawer.
  broadcastModel: "Unwired by owner direction H-D19; kept for the intel drawer.",
  regionChipLayout:
    "Unwired by owner direction H-D19; the floating chips were removed from the cortex view.",
  // H-D18, 2026-07-27: "I don't want to press H and be delivered to that
  // separate UI screen — I want it on a tab at the bottom with its own icon."
  // Paging between full surfaces was replaced by the dock acting as a tab bar,
  // so `hudDockModel` now owns the navigation this module was written for.
  hudScenes:
    "Superseded by hudDockModel per owner direction H-D18 (dock tab bar replaced scene paging).",
};

const isTest = (path: string) => /\.test\.(ts|tsx)$/.test(path);

/** Strip the leading `./`, the extension and any `/index`: one module, one name. */
function moduleName(path: string): string {
  return path
    .replace(/^\.\//, "")
    .replace(/\.(ts|tsx)$/, "")
    .replace(/\/index$/, "");
}

/** Resolve `./x` and `../x` against a directory, without `node:path`. */
function resolveFrom(directory: string, specifier: string): string {
  const segments = directory === "" ? [] : directory.split("/");
  for (const part of specifier.split("/")) {
    if (part === "." || part === "") continue;
    if (part === "..") segments.pop();
    else segments.push(part);
  }
  return segments.join("/");
}

/**
 * Every module named by a static or dynamic import in `text`.
 *
 * Relative specifiers only — a bare specifier is a package, not one of ours.
 */
function importsFrom(path: string, text: string): string[] {
  const directory = moduleName(path).split("/").slice(0, -1).join("/");
  return [...text.matchAll(/(?:from|import)\s*\(?\s*["']([^"']+)["']/g)]
    .map((match) => match[1])
    .filter((specifier) => specifier.startsWith("."))
    .map((specifier) =>
      resolveFrom(
        directory,
        specifier.replace(/\.(ts|tsx|js|jsx)$/, "").replace(/\/index$/, ""),
      ),
    );
}

describe("every module is reachable from something that is not its own test", () => {
  it("names any module nothing imports", () => {
    const files = Object.keys(MODULES).filter((path) => !isTest(path));

    // A census that reads nothing reports nothing wrong. Given the whole point
    // here is a guard that cannot pass vacuously, the guard needs its own.
    expect(
      files.length,
      "the module glob found almost nothing, so this census is not actually looking at the app",
    ).toBeGreaterThan(50);
    const imported = new Set<string>();
    for (const file of files) {
      for (const name of importsFrom(file, MODULES[file])) imported.add(name);
    }

    const orphans = files
      .map(moduleName)
      .filter((name) => !ENTRY_POINTS.has(name))
      .filter((name) => !isFixture(name))
      .filter((name) => !imported.has(name))
      .filter((name) => !(name in UNWIRED))
      .sort();

    expect(
      orphans,
      `These modules are imported by nothing but their own tests. That is the \n` +
        `shape of every "she can't do X" bug in this project: the code is \n` +
        `written, it passes, and it is not connected to anything.\n\n` +
        `Wire it, delete it, or add it to UNWIRED with the reason and the plan.`,
    ).toEqual([]);
  });
});
