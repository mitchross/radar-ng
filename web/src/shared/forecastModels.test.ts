import { describe, expect, it } from "vitest";
import {
  DEFAULT_FORECAST_MODEL,
  FORECAST_MODELS,
  MAX_DAILY_FORECAST_DAYS,
  compareHeader,
  forecastAgreement,
  forecastModelCaption,
  forecastModelSpec,
  parseForecastModel,
  type AgreementModel,
} from "./forecastModels";

const DAYS = ["2026-12-03", "2026-12-04", "2026-12-05", "2026-12-06"]; // Thu..Sun

const model = (highs: (number | null)[], rain: (number | null)[]): AgreementModel => ({
  forecast: { daily: { time: DAYS.slice(0, highs.length), temperature_2m_max: highs, precipitation_sum: rain } },
});

describe("forecastModels", () => {
  it("parses valid model ids and falls back to best_match", () => {
    expect(parseForecastModel("ecmwf_ifs025")).toBe("ecmwf_ifs025");
    expect(parseForecastModel("hrrr_conus")).toBe("hrrr_conus");
    expect(parseForecastModel("bogus")).toBe(DEFAULT_FORECAST_MODEL);
    expect(parseForecastModel(null)).toBe(DEFAULT_FORECAST_MODEL);
  });

  it("exposes 15-day display cap and model metadata", () => {
    expect(MAX_DAILY_FORECAST_DAYS).toBe(15);
    expect(FORECAST_MODELS.map((m) => m.id)).toContain("ecmwf_ifs025");
  });

  it("shows plain names first and keeps the technical name as small print", () => {
    expect(FORECAST_MODELS.map((m) => m.label)).toEqual(["Best pick", "European", "American", "German", "Storm detail", "North America"]);
    expect(FORECAST_MODELS.map((m) => m.technical)).toEqual(["Open-Meteo best match", "ECMWF", "GFS", "ICON", "HRRR", "NAM"]);
    for (const m of FORECAST_MODELS) expect(m.bestFor.length).toBeGreaterThan(0);
    expect(forecastModelCaption(forecastModelSpec("ecmwf_ifs025"))).toBe("Updates 4 times a day · medium detail (9 km) · up to 15 days · ECMWF");
    expect(forecastModelCaption(forecastModelSpec("hrrr_conus"))).toBe("Updates every hour · fine detail (3 km) · up to 2 days · HRRR");
    expect(forecastModelCaption(forecastModelSpec("gfs_seamless"))).toBe("Updates 4 times a day · coarse detail (22 km) · up to 15 days · GFS");
  });

  it("names compare columns plainly, keeping unknown server ids as sent", () => {
    expect(compareHeader("gfs_seamless", "GFS", 22)).toEqual({ name: "American", detail: "GFS · 22 km" });
    expect(compareHeader("new_model", "NEW", 5)).toEqual({ name: "NEW", detail: "5 km" });
  });
});

describe("forecastAgreement", () => {
  it("needs two models with data", () => {
    expect(forecastAgreement([])).toBeNull();
    expect(forecastAgreement([model([50], [0])])).toBeNull();
    expect(forecastAgreement([model([50], [0]), { forecast: null }])).toBeNull();
  });

  it("reports agreement over every compared day", () => {
    const r = forecastAgreement([model([50, 52, 48, 45], [0, 0.2, 0, 0]), model([53, 50, 49, 47], [0, 0.4, 0.05, 0])]);
    expect(r).toEqual({ agree: true, text: "Models agree on the next 4 days" });
  });

  it("flags a 5°F high-temperature spread as disagreement on that day", () => {
    const r = forecastAgreement([model([50, 52, 48], [0, 0, 0]), model([51, 52, 53], [0, 0, 0])]);
    expect(r).toEqual({ agree: false, text: "Models disagree on Saturday (temperature) — less certain" });
    // 4.9°F is still agreement.
    expect(forecastAgreement([model([50], [0]), model([54.9], [0])])?.agree).toBe(true);
  });

  it("flags one model wet while another is dry", () => {
    const r = forecastAgreement([model([50, 50], [0, 0.3]), model([50, 50], [0, 0]), model([50, 50], [0, 0.2])]);
    expect(r).toEqual({ agree: false, text: "Models disagree on tomorrow (rain or snow) — less certain" });
    // Light rain vs a trace is not a wet/dry split.
    expect(forecastAgreement([model([50], [0.05]), model([50], [0])])?.agree).toBe(true);
  });

  it("names both reasons and says today for the first day", () => {
    const r = forecastAgreement([model([40], [0.5]), model([47], [0])]);
    expect(r?.text).toBe("Models disagree on today (rain or snow, and temperature) — less certain");
  });

  it("skips missing values instead of treating them as dry or cold", () => {
    const r = forecastAgreement([model([50, null], [0, null]), model([51, 52], [0, 0.3]), model([50, 53], [0, 0.2])]);
    expect(r).toEqual({ agree: true, text: "Models agree on the next 2 days" });
  });

  it("keeps checking past a day with no comparable data", () => {
    const a = model([50, null, 50], [0, null, 0.3]);
    const b = model([50, null, 50], [0, null, 0]);
    expect(forecastAgreement([a, b])).toEqual({ agree: false, text: "Models disagree on Saturday (rain or snow) — less certain" });
  });

  it("does not claim agreement for a day where only one of highs or rain/snow compares", () => {
    const a = model([50, 50], [0, null]);
    const b = model([51, 51], [0, 0.3]);
    expect(forecastAgreement([a, b])).toEqual({ agree: true, text: "Models agree on 1 of the next 2 days" });
    expect(forecastAgreement([model([50], [null]), model([51], [0.3])])).toBeNull();
  });
});
