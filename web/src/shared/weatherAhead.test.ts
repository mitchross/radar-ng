import { expect, it } from "vitest";
import type { FeatureCollection } from "geojson";
import { compareStormModels, stormOutlooks, weatherAhead, weekAhead } from "./weatherAhead";

const now = Date.parse("2026-12-23T22:00Z");
const hourly = {
  time: ["2026-12-23T18:00", "2026-12-23T19:00", "2026-12-23T20:00", "2026-12-23T21:00"],
  temperature_2m: [51, 43, 32, 28], weather_code: [95, 61, 71, 73],
  precipitation: [0.2, 0.1, 0.04, 0.1], snowfall: [0, 0, 0.4, 1.1], wind_speed_10m: [10, 10, 21, 24],
};
const forecast = { utc_offset_seconds: -18000, hourly_units: { snowfall: "inch" }, hourly };

it("shows a local storm, windy snow and a wet freeze in order", () => {
  const rows = weatherAhead(forecast, now);
  expect(rows.map(x => x.title)).toEqual(["Thunderstorms possible", "Wind and snow", "Refreeze possible"]);
  expect(rows[0].when).toBe("Wed 6pm");
  expect(rows[1].detail).toContain("1.5 in");
  expect(rows[1].sizeLabel).toBe("Small");
  expect(rows[1].peakDetail).toContain("1.1 in/h");
  expect(weatherAhead({ ...forecast, hourly_units: { snowfall: "cm" } }, now)[1].detail).not.toContain("1.5 in");
});

it("ignores past hours, missing values and times beyond fourteen days", () => {
  expect(weatherAhead(forecast, now + 86400000)).toEqual([]);
  expect(weatherAhead(forecast, now - 336 * 3600000)).toEqual([]);
  expect(weatherAhead({ hourly: { time: [hourly.time[0]], temperature_2m: [null], weather_code: [null], precipitation: [null] } }, now)).toEqual([]);
});

it("uses the highest local SPC risk, respects expiry and skips ordinary thunder", () => {
  const fc: FeatureCollection = { type: "FeatureCollection", features: ["TSTM", "MRGL", "SLGT"].map(label => ({
    type: "Feature", properties: { label, valid: "2026-12-23T12:00Z", expire: "2026-12-24T12:00Z" },
    geometry: { type: "Polygon", coordinates: [[[-86,42],[-85,42],[-85,44],[-86,44],[-86,42]]] },
  })) };
  expect(stormOutlooks([fc], -85.6, 43, now, -18000)[0].title).toContain("2/5");
  expect(stormOutlooks([fc], -83, 43, now)).toEqual([]);
  expect(stormOutlooks([fc], -85.6, 43, now + 86400000)).toEqual([]);
  expect(stormOutlooks([null, { ...fc, features: fc.features.slice(0, 1) }], -85.6, 43, now)).toEqual([]);
});

it("promotes a later snowstorm over routine events and labels long-range timing", () => {
  const late = weatherAhead({ ...forecast, hourly: { ...hourly, time: ["2026-12-28T18:00", "2026-12-28T19:00"],
    weather_code: [73, 75], snowfall: [2, 3] } }, now);
  const local = weatherAhead(forecast, now);
  const card = weekAhead([], [...local, ...late]);
  expect(card.highlighted).toBe(true);
  expect(card.rows[0].title).toBe("Heavy snow possible");
  expect(card.rows[0].when).toBe("Mon 12/28");
  expect(card.rows[0].sizeLabel).toBe("Moderate");
  expect(card.rows[0].detail).toContain("5.0 in");
  expect(card.rows[0].detail).toContain("Timing may shift");
  expect(card.rows.length).toBe(4);
});

it("surfaces next-week storms in days 8-14, bridges short snow gaps, and filters trace flurries", () => {
  const nextWeek = {
    utc_offset_seconds: -18000,
    hourly_units: { snowfall: "inch" },
    hourly: {
      time: [
        "2027-01-01T10:00",
        "2027-01-01T13:00", // 3h gap bridged into one storm
        "2027-01-03T12:00", // trace flurry skipped
      ],
      temperature_2m: [25, 24, 28],
      weather_code: [73, 75, 71],
      precipitation: [0.2, 0.3, 0.02],
      snowfall: [3.0, 4.0, 0.3],
      wind_speed_10m: [22, 26, 8],
    },
  };
  const rows = weatherAhead(nextWeek, now);
  expect(rows).toHaveLength(1);
  expect(rows[0].horizon).toBe("next_week");
  expect(rows[0].when).toBe("Next Fri 1/1");
  expect(rows[0].sizeLabel).toBe("Big storm");
  expect(rows[0].hypeNote).toContain("Early long-range signal");
  expect(weekAhead([], rows).heading).toBe("Storm watch · Next 14 days");
});

it("cross-checks ECMWF and GFS for anti-hype confidence", () => {
  const start = Date.parse("2026-12-31T15:00Z");
  const end = Date.parse("2026-12-31T18:00Z");
  const make = (id: string, label: string, snow: number) => ({
    id, label, available: true,
    forecast: {
      utc_offset_seconds: 0,
      hourly_units: { snowfall: "inch" },
      hourly: { time: ["2026-12-31T16:00", "2026-12-31T18:00"], snowfall: [snow / 2, snow / 2] },
    },
  });
  expect(compareStormModels({ models: [make("ecmwf_ifs025", "ECMWF", 4.8), make("gfs_seamless", "GFS", 5.2)] }, start, end, "snow")?.confidence).toBe("high");
  expect(compareStormModels({ models: [make("ecmwf_ifs025", "ECMWF", 3.1), make("gfs_seamless", "GFS", 5.6)] }, start, end, "snow")?.confidence).toBe("mixed");
  const split = compareStormModels({ models: [make("ecmwf_ifs025", "ECMWF", 1.1), make("gfs_seamless", "GFS", 8.2)] }, start, end, "snow");
  expect(split?.confidence).toBe("low");
  expect(split?.summary).toContain("Hype check:");
});

it("leaves out a model whose forecast ends before the storm does", () => {
  const start = Date.parse("2026-12-31T15:00Z");
  const end = Date.parse("2026-12-31T18:00Z");
  const time = ["2026-12-31T15:00", "2026-12-31T16:00", "2026-12-31T17:00", "2026-12-31T18:00"];
  const make = (label: string, times: string[], snowfall: (number | null)[]) => ({
    id: label, label, available: true,
    forecast: { utc_offset_seconds: 0, hourly_units: { snowfall: "inch" }, hourly: { time: times, snowfall } },
  });
  const full = [make("ECMWF", time, [1, 2, 2, 1]), make("GFS", time, [1, 2, 1, 1])];
  const nulls = make("HRRR", time, [1, null, null, null]);
  const short = make("ICON", time.slice(0, 1), [1]);
  const check = compareStormModels({ models: [...full, nulls, short] }, start, end, "snow");
  expect(check?.confidence).toBe("high");
  expect(check?.models.map((m) => m.label)).toEqual(["ECMWF", "GFS"]);
  expect(compareStormModels({ models: [full[0], nulls, short] }, start, end, "snow")).toBeNull();
});

it("keeps the highest SPC risk first without losing the strongest model event", () => {
  const low = { title: "Marginal", priority: 10, when: "Wed", detail: "" };
  const high = { ...low, title: "Enhanced", priority: 12 };
  const card = weekAhead([low, high], weatherAhead(forecast, now));
  expect(card.rows.map(s => s.title)).toEqual(["Enhanced", "Wind and snow", "Marginal", "Thunderstorms possible", "Refreeze possible"]);
});

it("does not elevate light snow or mistake mixed precipitation for heavy rain", () => {
  const light = { ...forecast, hourly_units: { snowfall: "inch", precipitation: "inch" },
    hourly: { ...hourly, time: ["2026-12-24T12:00"], precipitation: [0.6], weather_code: [71], snowfall: [0.2] } };
  expect(weekAhead([], weatherAhead(light, now)).highlighted).toBe(false);
  expect(weatherAhead(light, now - 96 * 3600000)).toEqual([]);
  const rain = { ...light, hourly: { ...light.hourly, weather_code: [65], snowfall: [0] } };
  expect(weatherAhead(rain, now)[0].title).toBe("Heavy rain possible");
});
