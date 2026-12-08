/// <reference types="vite/client" />

/*
 * Just enough of `node:fs` for the one test that reads a stylesheet off disk
 * (`JarvisHud.test.tsx`, the pointer-events regression).
 *
 * Declared here rather than by adding `@types/node`: the app is a webview and
 * has no business claiming Node's globals across its whole type surface for
 * one assertion. This narrows the borrowed API to the single function, and it
 * has to live in this ambient file — inside a module, `declare module` for a
 * package TypeScript cannot resolve is an augmentation, and TS refuses to
 * augment something that does not exist.
 */
declare module "node:fs" {
  export function readFileSync(path: URL | string, encoding: string): string;
}
