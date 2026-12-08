import { describe, expect, it, vi } from "vitest";
import { isOpenableArticleUrl, openArticle } from "./openArticle";

describe("isOpenableArticleUrl", () => {
  it("accepts the article links the wire actually carries", () => {
    for (const url of [
      "https://www.cbsnews.com/news/texas-ten-commandments-lawsuit/",
      "http://feeds.npr.org/story/2026/08/08/senate-vote",
      "https://a57.foxnews.com/story?id=1&utm_source=feed",
      // Hyphens are in essentially every article slug ever published.
      "https://www.bbc.co.uk/news/articles/c-3-9-x-2",
    ]) {
      expect(isOpenableArticleUrl(url)).toBe(true);
    }
  });

  it("refuses anything that is not http(s), however it is spelled", () => {
    for (const url of [
      "javascript:alert(1)",
      "JavaScript:alert(1)",
      // WHATWG parsing strips tabs and newlines before resolving the scheme,
      // so this IS a javascript: URL no matter how it reads in a feed. This is
      // the case a `startsWith("https://")` check waves straight through.
      "java\nscript:alert(1)",
      "java\tscript:alert(1)",
      "file:///etc/passwd",
      "data:text/html,<script>alert(1)</script>",
      "vbscript:msgbox(1)",
      // Not a URL at all.
      "www.cbsnews.com/news/story",
      "",
      "   ",
    ]) {
      expect(isOpenableArticleUrl(url)).toBe(false);
    }
  });

  it("treats an absent link as absent rather than throwing", () => {
    expect(isOpenableArticleUrl(null)).toBe(false);
    expect(isOpenableArticleUrl(undefined)).toBe(false);
    expect(isOpenableArticleUrl(42 as unknown as string)).toBe(false);
  });
});

describe("openArticle", () => {
  it("opens a real article through the opener plugin", async () => {
    const invoke = vi.fn().mockResolvedValue(undefined);
    const url = "https://www.cbsnews.com/news/texas-ten-commandments-lawsuit/";

    await expect(openArticle(invoke, url)).resolves.toBe(true);
    expect(invoke).toHaveBeenCalledWith("plugin:opener|open_url", { url });
  });

  it("never reaches the opener for a link it refused", async () => {
    const invoke = vi.fn().mockResolvedValue(undefined);

    await expect(openArticle(invoke, "javascript:alert(1)")).resolves.toBe(false);
    await expect(openArticle(invoke, null)).resolves.toBe(false);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("reports a refused permission instead of throwing into the click handler", async () => {
    // What a missing `opener:allow-open-url` looks like from here. A rejected
    // promise inside an onClick is an unhandled rejection and a dead button;
    // `false` is something the panel can reason about.
    const invoke = vi.fn().mockRejectedValue(new Error("opener.open_url not allowed"));

    await expect(
      openArticle(invoke, "https://www.cbsnews.com/news/story/"),
    ).resolves.toBe(false);
  });
});
