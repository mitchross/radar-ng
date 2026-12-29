import { describe, expect, it } from "vitest";
import {
  formatTornadoDetail,
  formatTornadoRating,
  tornadoEfColor,
  tornadoHistoryPath,
} from "./tornadoHistory";

describe("tornadoHistory", () => {
  it("labels pre-2007 tracks with F scale, 2007+ with EF, and negative as unknown", () => {
    expect(formatTornadoRating(4, 1974)).toBe("F4");
    expect(formatTornadoRating(5, 2006)).toBe("F5");
    expect(formatTornadoRating(5, 2007)).toBe("EF5");
    expect(formatTornadoRating(3, 2024)).toBe("EF3");
    expect(formatTornadoRating(-1, 2025)).toBe("F/EF-U");
  });

  it("maps EF ratings to colors with unknown fallback", () => {
    expect(tornadoEfColor(0)).toBe("#2563eb");
    expect(tornadoEfColor(5)).toBe("#a21caf");
    expect(tornadoEfColor(-9)).toBe("#1f2937");
  });

  it("quantizes and clamps bbox outward to 0.25 degree increments", () => {
    expect(tornadoHistoryPath([-86.12, 42.31, -85.11, 43.62], 2)).toBe(
      "/api/climate/tornado-tracks?bbox=-86.25,42.25,-85.00,43.75&min_ef=2",
    );
    expect(tornadoHistoryPath([-195, -95, 200, 95], 9)).toBe(
      "/api/climate/tornado-tracks?bbox=-180.00,-90.00,180.00,90.00&min_ef=5",
    );
  });

  it("formats detail text with length, width, casualties and source", () => {
    const d = formatTornadoDetail({ d: "2011-05-22", y: 2011, ef: 5, st: "MO", len: 21.62, wid: 1600, inj: 1150, fat: 158 });
    expect(d.rating).toBe("EF5");
    expect(d.title).toBe("EF5 tornado · MO");
    expect(d.dateLabel).toBe("May 22, 2011");
    expect(d.stats).toEqual([
      "Path 21.6 mi",
      "Max width 1,600 yd",
      "1,150 injured",
      "158 fatalities",
      "NOAA/NWS SPC (1950–2025)",
    ]);
  });
});
