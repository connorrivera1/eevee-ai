/**
 * Opening a news article in his own browser.
 *
 * Its own module, with its own tests, because this is the one place in the app
 * where a URL that came off an UNTRUSTED wire is handed to the operating
 * system. Everything else the ambient feed produces is text that gets drawn;
 * this gets executed by whatever `open` resolves to.
 *
 * The Rust parser already refuses any `<link>` that is not http(s)
 * (`ambient_hud.rs`, `article_url`), so this is the second of two checks. That
 * is deliberate rather than redundant: the two halves ship independently — an
 * older Rust binary under a newer webview is an ordinary state during a
 * rebuild — and the guard that matters is the one nearest the call.
 */

/**
 * Whether this is a link we will hand to the browser.
 *
 * Parsed with `URL` rather than matched with `startsWith`, because the attacks
 * on a prefix check are all about the string not meaning what it looks like:
 * WHATWG parsing strips tabs and newlines BEFORE resolving the scheme, so
 * `java{newline}script:alert(1)` is a `javascript:` URL however it reads in a
 * feed. Asking the same parser the browser uses, and then checking the
 * protocol it actually resolved to, is the only version of this check that
 * cannot be walked around with whitespace.
 *
 * Exported for the test, and to be readable on its own: a reader should not
 * have to reason about promises to see what is allowed through.
 */
export function isOpenableArticleUrl(url: string | null | undefined): url is string {
  if (typeof url !== "string") return false;
  try {
    const parsed = new URL(url.trim());
    return parsed.protocol === "https:" || parsed.protocol === "http:";
  } catch {
    // Not a URL at all. Nothing to open.
    return false;
  }
}

/**
 * Hand the article to the browser. Silent on refusal and on failure.
 *
 * Returns whether it opened, so a caller can decide what to do about a story
 * with no readable link — the panel uses it to not offer the click at all,
 * which is better than offering one that quietly does nothing.
 */
export async function openArticle(
  invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown>,
  url: string | null | undefined,
): Promise<boolean> {
  if (!isOpenableArticleUrl(url)) return false;
  try {
    // The opener plugin's own command. `opener:allow-open-url` is already in
    // `capabilities/default.json`; without that permission this rejects rather
    // than opening anything, which is the failure mode we want.
    await invoke("plugin:opener|open_url", { url: url.trim() });
    return true;
  } catch {
    return false;
  }
}
