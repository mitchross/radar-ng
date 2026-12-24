jest.mock("../../src/lib/storage", () => ({
  getString: jest.fn((_k: string, d: string) => d),
  setString: jest.fn(),
}));

import { shouldPrefetchStormRasters } from "../../src/hooks/useStormTilePrefetch";

describe("shouldPrefetchStormRasters", () => {
  it("skips raster prefetch while Fast Radar is active with packed metadata", () => {
    expect(
      shouldPrefetchStormRasters({
        fastRadar: true,
        frameState: "ready",
        hasPackedRadarOrNowcast: true,
      }),
    ).toBe(false);
    expect(
      shouldPrefetchStormRasters({
        fastRadar: true,
        frameState: "pending",
        hasPackedRadarOrNowcast: true,
      }),
    ).toBe(false);
  });

  it("waits for the manifest on cold boot when Fast Radar is on", () => {
    expect(
      shouldPrefetchStormRasters({
        fastRadar: true,
        frameState: "pending",
        hasPackedRadarOrNowcast: null,
      }),
    ).toBe(false);
  });

  it("prefetches raster tiles when Fast Radar is off", () => {
    expect(
      shouldPrefetchStormRasters({
        fastRadar: false,
        frameState: "ready",
        hasPackedRadarOrNowcast: true,
      }),
    ).toBe(true);
  });

  it("prefetches raster tiles when Fast Radar falls back at runtime", () => {
    expect(
      shouldPrefetchStormRasters({
        fastRadar: true,
        frameState: "fallback",
        hasPackedRadarOrNowcast: true,
      }),
    ).toBe(true);
    expect(
      shouldPrefetchStormRasters({
        fastRadar: true,
        frameState: "fallback",
        hasPackedRadarOrNowcast: null,
      }),
    ).toBe(true);
  });

  it("prefetches raster tiles when the manifest has no packed radar or nowcast", () => {
    expect(
      shouldPrefetchStormRasters({
        fastRadar: true,
        frameState: "pending",
        hasPackedRadarOrNowcast: false,
      }),
    ).toBe(true);
  });
});
