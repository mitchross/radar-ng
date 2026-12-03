import { describe, expect, it } from "vitest";
import { compassDirection, formatTideTime, normalizeTideCurve, seaStateLabel } from "./marine";

describe("marine helpers", () => {
  it("maps degrees to 16-point compass labels", () => {
    expect(compassDirection(0)).toBe("N");
    expect(compassDirection(285)).toBe("WNW");
    expect(compassDirection(null)).toBe("—");
  });

  it("classifies wave height into Douglas sea state labels", () => {
    expect(seaStateLabel(0.3)).toBe("Calm");
    expect(seaStateLabel(3.2)).toBe("Slight");
    expect(seaStateLabel(6.5)).toBe("Moderate");
    expect(seaStateLabel(15.0)).toBe("Very rough");
  });

  it("formats NOAA CO-OPS timestamps and normalizes tide curves", () => {
    expect(formatTideTime("2026-12-03 05:12")).toContain("5:12am");
    const pts = normalizeTideCurve([
      { time: "2026-12-03 00:00", height_ft: 1.0 },
      { time: "2026-12-03 01:00", height_ft: 3.0 },
      { time: "2026-12-03 02:00", height_ft: 5.0 },
    ]);
    expect(pts).toHaveLength(3);
    expect(pts[0].y).toBe(0);
    expect(pts[1].y).toBe(0.5);
    expect(pts[2].y).toBe(1);
  });
});
