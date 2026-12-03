import { describe, expect, it } from "vitest";
import { archiveDateBounds, formatAltitudeFt, utcDateKey } from "./windyExtras";

describe("windyExtras", () => {
  it("computes 365-day UTC archive date bounds", () => {
    const now = Date.parse("2026-12-03T12:00:00Z");
    const bounds = archiveDateBounds(now);
    expect(bounds.maxDate).toBe("2026-12-03");
    expect(bounds.defaultDate).toBe("2026-12-02");
    expect(bounds.minDate).toBe("2025-12-03");
    expect(utcDateKey(now)).toBe("2026-12-03");
  });

  it("formats pressure-level altitudes cleanly", () => {
    expect(formatAltitudeFt(0)).toBe("Surface");
    expect(formatAltitudeFt(5000)).toBe("5k ft");
    expect(formatAltitudeFt(30000)).toBe("30k ft");
  });
});
