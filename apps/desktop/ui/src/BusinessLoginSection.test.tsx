import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import BusinessLoginSection from "./BusinessLoginSection";

describe("BusinessLoginSection", () => {
  it("keeps enrollment local and states the absolute spending wall", () => {
    const html = renderToStaticMarkup(<BusinessLoginSection />);
    expect(html).toContain("Exact login domain");
    expect(html).toContain("Primary username");
    expect(html).toContain("Aliases, comma separated");
    expect(html).toContain('type="password"');
    expect(html).toContain("opaque reference, never the password");
    expect(html).toContain("Spending and moving money are disabled and cannot be approved");
  });
});
