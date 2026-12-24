import { describe, expect, it } from "vitest";
import { alertBounds, alertEndSummary, alertSeverityTone, parseNwsDescription } from "./alertDetail";

describe("parseNwsDescription", () => {
  it("extracts standard NWS bullet sections and collapses hard wraps", () => {
    const raw = `
* WHAT...Heavy snow expected. Total snow accumulations between 6 and
  10 inches. Winds gusting as high as 35 mph.

* WHERE...Kent and Ottawa counties.

* WHEN...From 4 PM this afternoon to 10 AM EST Friday.

* IMPACTS...Travel could be very difficult. Patchy blowing snow could
  significantly reduce visibility.
`;
    const parsed = parseNwsDescription(raw);
    expect(parsed.plain).toEqual([]);
    expect(parsed.sections).toEqual([
      {
        label: "What",
        body: "Heavy snow expected. Total snow accumulations between 6 and 10 inches. Winds gusting as high as 35 mph.",
      },
      { label: "Where", body: "Kent and Ottawa counties." },
      { label: "When", body: "From 4 PM this afternoon to 10 AM EST Friday." },
      {
        label: "Impacts",
        body: "Travel could be very difficult. Patchy blowing snow could significantly reduce visibility.",
      },
    ]);
  });

  it("keeps leading text alongside sections and falls back to plain paragraphs", () => {
    const mixed = "Updated advisory text.\n\n* WHAT...Light snow.\n* WHEN...Tonight.";
    expect(parseNwsDescription(mixed)).toEqual({
      plain: ["Updated advisory text."],
      sections: [
        { label: "What", body: "Light snow." },
        { label: "When", body: "Tonight." },
      ],
    });
    expect(parseNwsDescription("First para\nline two.\n\nSecond para.")).toEqual({
      sections: [],
      plain: ["First para line two.", "Second para."],
    });
    expect(parseNwsDescription("")).toEqual({ sections: [], plain: [] });
    expect(parseNwsDescription(null)).toEqual({ sections: [], plain: [] });
  });
});

describe("alertBounds", () => {
  it("computes bounds for Polygon and MultiPolygon", () => {
    expect(
      alertBounds({
        type: "Polygon",
        coordinates: [
          [
            [-86.0, 42.8],
            [-85.4, 42.8],
            [-85.4, 43.2],
            [-86.0, 42.8],
          ],
        ],
      }),
    ).toEqual([-86.0, 42.8, -85.4, 43.2]);

    expect(
      alertBounds({
        type: "MultiPolygon",
        coordinates: [
          [[[-86.5, 42.5], [-86.0, 42.5], [-86.0, 42.9]]],
          [[[-85.5, 43.0], [-85.0, 43.0], [-85.0, 43.4]]],
        ],
      }),
    ).toEqual([-86.5, 42.5, -85.0, 43.4]);
  });

  it("returns null for missing or degenerate geometries", () => {
    expect(alertBounds(null)).toBeNull();
    expect(alertBounds({ type: "Point", coordinates: [-85.6, 42.9] })).toBeNull();
    expect(alertBounds({ type: "Polygon", coordinates: [[[-85.6, 42.9], [-85.5, 42.9]]] })).toBeNull();
  });
});

describe("alertSeverityTone and alertEndSummary", () => {
  it("normalizes severity strings", () => {
    expect(alertSeverityTone("Extreme")).toBe("extreme");
    expect(alertSeverityTone("Severe")).toBe("severe");
    expect(alertSeverityTone("Moderate")).toBe("moderate");
    expect(alertSeverityTone("Minor")).toBe("minor");
    expect(alertSeverityTone("SomethingElse")).toBe("unknown");
    expect(alertSeverityTone(null)).toBe("unknown");
  });

  it("distinguishes event end from bulletin expiry", () => {
    expect(alertEndSummary("2026-12-25T15:00:00Z", "2026-12-25T10:00:00Z", "en-US")).toMatch(/^Until /);
    expect(alertEndSummary(null, "2026-12-25T10:00:00Z", "en-US")).toMatch(/^Expires /);
    expect(alertEndSummary("bad", null, "en-US")).toBe("");
  });
});
