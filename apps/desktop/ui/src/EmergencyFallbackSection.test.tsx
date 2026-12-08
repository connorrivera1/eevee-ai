import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import {
  EmergencyFallbackSection,
  type ManualEmergencyFallback,
} from "./EmergencyFallbackSection";


const fallback: ManualEmergencyFallback = {
  available: true,
  title: "Emergency fallback",
  primary_instruction:
    "Use a cellular phone to call local emergency services now. In the United States, dial 911.",
  location_note:
    "E.E.V.E. does not currently have a verified live location. Give the dispatcher your exact location.",
  user_initiated_call_required: true,
  automated_contact_performed: false,
};


describe("EmergencyFallbackSection", () => {
  it("shows a manual route without rendering any automatic dial link", () => {
    const markup = renderToStaticMarkup(
      <EmergencyFallbackSection initialFallback={fallback} />,
    );

    expect(markup).toContain("Use a cellular phone");
    expect(markup).toContain("No call or message has been placed");
    expect(markup).toContain('role="dialog"');
    expect(markup).not.toContain("tel:");
    expect(markup).not.toContain("href=");
  });

  it("keeps the fallback behind an explicit owner action", () => {
    const markup = renderToStaticMarkup(<EmergencyFallbackSection />);

    expect(markup).toContain("Open emergency instructions");
    expect(markup).not.toContain('role="dialog"');
  });
});
