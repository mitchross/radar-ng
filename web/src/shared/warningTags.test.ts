import { describe, expect, it } from "vitest";
import { WARNING_TAGS, showMapWarning, isLiveWarning, warningTag, warningTagExpression } from "./warningTags";

it("keeps US and unknown polygons and opts into Canadian polygons", () => {
  expect(showMapWarning("eccc:CA-W-101")).toBe(false);
  expect(showMapWarning("eccc:CA-W-101", true)).toBe(true);
  expect(showMapWarning("urn:oid:nws")).toBe(true);
  expect(showMapWarning(undefined)).toBe(true);
});

describe("warningTag", () => {
  it("tags the headline warning types", () => {
    expect(warningTag("Tornado Warning")).toBe("TOR");
    expect(warningTag("Severe Thunderstorm Warning")).toBe("SVR");
    expect(warningTag("Flash Flood Warning")).toBe("FFW");
  });

  it("gives no tag to other types and missing events", () => {
    for (const e of ["Flood Advisory", "Special Weather Statement", "Tornado Watch", "", null, undefined]) {
      expect(warningTag(e)).toBe("");
    }
  });

  it("keeps tags short and unique", () => {
    const tags = WARNING_TAGS.map(([, t]) => t);
    expect(new Set(tags).size).toBe(tags.length);
    for (const t of tags) expect(t).toMatch(/^[A-Z]{3}$/);
  });

  it("builds a match expression covering every tagged event with an empty fallback", () => {
    const expr = warningTagExpression();
    expect(expr.slice(0, 2)).toEqual(["match", ["get", "event"]]);
    expect(expr.slice(2, -1)).toEqual(WARNING_TAGS.flat());
    expect(expr[expr.length - 1]).toBe("");
  });
});

describe("isLiveWarning", () => {
  const now = Date.parse("2026-12-16T12:00:00Z");
  it("drops a warning once ends, else expires, has passed", () => {
    expect(isLiveWarning({ ends: "2026-12-16T12:05:00Z" }, now)).toBe(true);
    expect(isLiveWarning({ ends: "2026-12-16T11:59:00Z", expires: "2026-12-16T13:00:00Z" }, now)).toBe(false);
    expect(isLiveWarning({ ends: null, expires: "2026-12-16T11:00:00Z" }, now)).toBe(false);
    expect(isLiveWarning({}, now)).toBe(true);
    expect(isLiveWarning(null, now)).toBe(true);
  });
});
