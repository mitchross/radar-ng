import { describe, expect, it } from "vitest";
import {
  DEFAULT_FORECAST_MODEL,
  FORECAST_MODELS,
  MAX_DAILY_FORECAST_DAYS,
  forecastModelCaption,
  forecastModelSpec,
  parseForecastModel,
} from "./forecastModels";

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
    expect(forecastModelCaption(forecastModelSpec("ecmwf_ifs025"))).toBe("9 km · 4× daily · up to 15d");
    expect(forecastModelCaption(forecastModelSpec("hrrr_conus"))).toBe("3 km · hourly updates · up to 2d");
  });
});
