import { expect, it } from "vitest";
import { recentRadar, forecastJumps, longZoomLabel, modelDetail } from "./forecastRange";

it("uses sequence positions and skips missing days without inventing frames", () => {
  const frames = [-2, -1, 0, 8, 18, 24, 72, 78].map(h => ({ time: h * 3600 }));
  expect(forecastJumps(frames, [0, 2, 3, 4, 5, 6, 7], 0)).toEqual([
    { pos: 1, label: "Now" }, { pos: 4, label: "+24h" },
    { pos: 5, label: "+72h" }, { pos: 6, label: "+78h" },
  ]);
  expect(longZoomLabel(frames, 0)).toBe("78h");
  expect(forecastJumps(frames, [0, 2, 3], 0)).toEqual([]);
  expect(forecastJumps(frames, [2, 5, 6], 0)).toHaveLength(3);
});

it("reports the grid and the jump between distant forecast frames", () => {
  expect(modelDetail("radar-gfs", 25, 18 * 3600, 8 * 3600)).toBe("GFS 25 km · 10h jump");
  expect(modelDetail("radar-hrrr", 3, 7200, 3600)).toBe("HRRR 3 km");
  expect(modelDetail("radar", undefined, 0)).toBe("");
});

it("keeps the latest observed sequence and excludes disconnected archive scans", () => {
  const scans = [-34 * 86400, -120, -3600, 60].map(time => ({ time }));
  expect(recentRadar(scans, 0)).toEqual([{ time: -3600 }, { time: -120 }]);
});
