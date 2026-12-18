import { describe, expect, it } from "vitest";
import { COVERAGE_BOUNDS, isWithinCoverageBounds, sanitizeMapHash } from "./northAmericaLayers";

describe("North America map coverage bounds", () => {
  it("accepts coordinates inside North America and Caribbean and rejects ocean voids", () => {
    expect(COVERAGE_BOUNDS).toEqual([-170, 7, -50, 72]);
    expect(isWithinCoverageBounds(42.96, -85.66)).toBe(true);
    expect(isWithinCoverageBounds(18.47, -66.11)).toBe(true);
    expect(isWithinCoverageBounds(61.22, -149.9)).toBe(true);
    expect(isWithinCoverageBounds(-31.44, -89.86)).toBe(false);
    expect(isWithinCoverageBounds(48.85, 2.35)).toBe(false);
    expect(isWithinCoverageBounds(Number.NaN, -85.66)).toBe(false);
  });

  it("keeps in-bounds map hashes and strips stale out-of-bounds map hashes", () => {
    expect(sanitizeMapHash("")).toBe("");
    expect(sanitizeMapHash("#map=5.05/42.96/-85.66")).toBe("#map=5.05/42.96/-85.66");
    expect(sanitizeMapHash("#map=6.5/42.96/-85.66/15/30")).toBe("#map=6.5/42.96/-85.66/15/30");
    expect(sanitizeMapHash("#map=5.05/-31.44/-89.86")).toBe("");
    expect(sanitizeMapHash("#foo=1&map=5.05/-31.44/-89.86&bar=2")).toBe("#foo=1&bar=2");
    expect(sanitizeMapHash("#map=bad/NaN/coords")).toBe("");
    expect(sanitizeMapHash("#layer=wind")).toBe("#layer=wind");
  });
});
