import { describe, expect, it } from "vitest";
import { buildDayDetail, type DayDetailForecast } from "./dayDetail";

function make24h(date: string, overrides: Partial<Record<keyof DayDetailForecast["hourly"], (h: number) => number | null>> = {}) {
  const time: string[] = [];
  const temperature_2m: (number | null)[] = [];
  const apparent_temperature: (number | null)[] = [];
  const precipitation: (number | null)[] = [];
  const precipitation_probability: (number | null)[] = [];
  const snowfall: (number | null)[] = [];
  const weather_code: (number | null)[] = [];
  const wind_speed_10m: (number | null)[] = [];
  const wind_gusts_10m: (number | null)[] = [];
  const relative_humidity_2m: (number | null)[] = [];
  const cloud_cover: (number | null)[] = [];

  for (let h = 0; h < 24; h += 1) {
    time.push(`${date}T${String(h).padStart(2, "0")}:00`);
    temperature_2m.push(overrides.temperature_2m ? overrides.temperature_2m(h) : 32);
    apparent_temperature.push(overrides.apparent_temperature ? overrides.apparent_temperature(h) : 25);
    precipitation.push(overrides.precipitation ? overrides.precipitation(h) : 0);
    precipitation_probability.push(overrides.precipitation_probability ? overrides.precipitation_probability(h) : 10);
    snowfall.push(overrides.snowfall ? overrides.snowfall(h) : 0);
    weather_code.push(overrides.weather_code ? overrides.weather_code(h) : 3);
    wind_speed_10m.push(overrides.wind_speed_10m ? overrides.wind_speed_10m(h) : 10);
    wind_gusts_10m.push(overrides.wind_gusts_10m ? overrides.wind_gusts_10m(h) : 15);
    relative_humidity_2m.push(overrides.relative_humidity_2m ? overrides.relative_humidity_2m(h) : 70);
    cloud_cover.push(overrides.cloud_cover ? overrides.cloud_cover(h) : 80);
  }
  return {
    time,
    temperature_2m,
    apparent_temperature,
    precipitation,
    precipitation_probability,
    snowfall,
    weather_code,
    wind_speed_10m,
    wind_gusts_10m,
    relative_humidity_2m,
    cloud_cover,
  };
}

function makeForecast(hourlyUnits?: DayDetailForecast["hourly_units"]): DayDetailForecast {
  const d0 = make24h("2026-12-24", {
    snowfall: (h) => (h >= 19 && h <= 21 ? 0.6 : h === 18 ? 0.2 : 0),
    precipitation: (h) => (h >= 18 && h <= 21 ? 0.08 : 0),
    weather_code: (h) => (h >= 18 && h <= 21 ? 73 : 3),
    wind_speed_10m: () => 14,
    wind_gusts_10m: () => 24,
    apparent_temperature: (h) => 10 + h,
    precipitation_probability: (h) => (h === 20 ? 85 : 20),
  });
  const d1 = make24h("2026-12-25", {
    precipitation: (h) => (h >= 14 && h <= 16 ? 0.1 : 0),
    weather_code: (h) => (h >= 14 && h <= 16 ? 61 : 2),
    precipitation_probability: (h) => (h === 15 ? 70 : 10),
  });
  const d2 = make24h("2026-12-26", {
    wind_speed_10m: () => 22,
    wind_gusts_10m: () => 35,
  });
  const d3 = make24h("2026-12-27", {
    temperature_2m: () => 50,
    apparent_temperature: () => 48,
    wind_speed_10m: () => 7,
    wind_gusts_10m: () => 11,
  });

  const cat = <K extends keyof DayDetailForecast["hourly"]>(k: K) => [
    ...(d0[k] ?? []),
    ...(d1[k] ?? []),
    ...(d2[k] ?? []),
    ...(d3[k] ?? []),
  ];

  return {
    utc_offset_seconds: -18000,
    hourly_units: hourlyUnits,
    hourly: {
      time: cat("time") as string[],
      temperature_2m: cat("temperature_2m") as (number | null)[],
      apparent_temperature: cat("apparent_temperature") as (number | null)[],
      precipitation: cat("precipitation") as (number | null)[],
      precipitation_probability: cat("precipitation_probability") as (number | null)[],
      snowfall: cat("snowfall") as (number | null)[],
      weather_code: cat("weather_code") as (number | null)[],
      wind_speed_10m: cat("wind_speed_10m") as (number | null)[],
      wind_gusts_10m: cat("wind_gusts_10m") as (number | null)[],
      relative_humidity_2m: cat("relative_humidity_2m") as (number | null)[],
      cloud_cover: cat("cloud_cover") as (number | null)[],
    },
    daily: {
      time: ["2026-12-24", "2026-12-25", "2026-12-26", "2026-12-27"],
      temperature_2m_max: [44, 38, 32, 50],
      temperature_2m_min: [24, 22, 20, 40],
      weather_code: [73, 61, 3, 0],
      precipitation_sum: [0.32, 0.3, 0, 0],
      precipitation_probability_max: [null, null, 15, 0],
      uv_index_max: [1.55, 1.2, 2.1, 3.0],
      sunrise: ["2026-12-24T08:12", "2026-12-25T08:12", "2026-12-26T08:13", "2026-12-27T08:13"],
      sunset: ["2026-12-24T17:12", "2026-12-25T17:13", "2026-12-26T17:14", "2026-12-27T17:15"],
    },
  };
}

describe("buildDayDetail", () => {
  it("returns null for out-of-range day indices", () => {
    const fc = makeForecast({ snowfall: "inch", precipitation: "inch" });
    expect(buildDayDetail(fc, -1)).toBeNull();
    expect(buildDayDetail(fc, 99)).toBeNull();
  });

  it("summarizes a snow day with peak window, sun times, and isNight flags", () => {
    const fc = makeForecast({ snowfall: "inch", precipitation: "inch" });
    const d = buildDayDetail(fc, 0, { nowDateKey: "2026-12-24", nowHour: 12 })!;
    expect(d.fullDateLabel).toBe("Today · Thu, Dec 24");
    expect(d.conditionLabel).toBe("Snow's falling");
    expect(d.snowIn).toBeCloseTo(2.0, 2);
    expect(d.summary).toBe('2.0" snow · heaviest 7pm–10pm (0.6"/h)');
    expect(d.precipProbMax).toBe(85);
    expect(d.sunriseLabel).toBe("8:12 AM");
    expect(d.sunsetLabel).toBe("5:12 PM");
    expect(d.hours).toHaveLength(12); // trimmed 00:00–11:00 on Today
    expect(d.hours[0].hourLabel).toBe("12pm");
    expect(d.hours[0].isNight).toBe(false);
    expect(d.hours[6].hourLabel).toBe("6pm");
    expect(d.hours[6].isNight).toBe(true);
    expect(d.feelsLo).toBe(10); // full day min even when hours trimmed
    expect(d.feelsHi).toBe(33);
  });

  it("converts cm snowfall and mm precipitation to inches", () => {
    const fc = makeForecast({ snowfall: "cm", precipitation: "mm" });
    const d = buildDayDetail(fc, 0)!;
    expect(d.snowIn).toBeCloseTo(2.0 / 2.54, 3);
    expect(d.precipIn).toBeCloseTo(0.32 / 25.4, 4);
    expect(d.hours).toHaveLength(24);
  });

  it("summarizes rain day and falls back to hourly precip probability", () => {
    const fc = makeForecast({ snowfall: "inch", precipitation: "inch" });
    const d = buildDayDetail(fc, 1, { nowDateKey: "2026-12-24", nowHour: 12 })!;
    expect(d.fullDateLabel).toBe("Fri, Dec 25");
    expect(d.summary).toBe('0.30" precip · wettest 2pm–5pm');
    expect(d.precipProbMax).toBe(70);
    expect(d.hours).toHaveLength(24); // future days keep all 24 hours
  });

  it("distinguishes dry windy days from dry calm days and converts Celsius", () => {
    const fc = makeForecast({ snowfall: "inch", precipitation: "inch" });
    expect(buildDayDetail(fc, 2)!.summary).toBe("Dry · breezy with gusts to 35 mph");
    const calm = buildDayDetail(fc, 3, { celsius: true })!;
    expect(calm.summary).toBe("Dry · light winds");
    expect(calm.hours[0].temp).toBe(10);
    expect(calm.feelsLo).toBe(9);
    expect(calm.feelsHi).toBe(9);
  });
});
