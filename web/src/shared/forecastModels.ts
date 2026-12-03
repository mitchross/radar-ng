/**
 * Free, keyless weather forecast models served by `/api/forecast/{lat}/{lon}?model=...`
 * and `/api/forecast/{lat}/{lon}/compare`. Shared between the web radar and the Expo app.
 */

export type ForecastModelId =
  | "best_match"
  | "ecmwf_ifs025"
  | "gfs_seamless"
  | "icon_seamless"
  | "hrrr_conus"
  | "nam_conus";

export interface ForecastModelSpec {
  id: ForecastModelId;
  label: string;
  resolutionKm: number;
  updatesPerDay: number;
  maxDays: number;
}

export const DEFAULT_FORECAST_MODEL: ForecastModelId = "best_match";

/** Display cap for extended daily forecasts (Windy Premium parity: 15 days). */
export const MAX_DAILY_FORECAST_DAYS = 15;

export const FORECAST_MODELS: readonly ForecastModelSpec[] = [
  { id: "best_match", label: "Auto", resolutionKm: 3, updatesPerDay: 24, maxDays: 15 },
  { id: "ecmwf_ifs025", label: "ECMWF", resolutionKm: 9, updatesPerDay: 4, maxDays: 15 },
  { id: "gfs_seamless", label: "GFS", resolutionKm: 22, updatesPerDay: 4, maxDays: 15 },
  { id: "icon_seamless", label: "ICON", resolutionKm: 13, updatesPerDay: 4, maxDays: 7 },
  { id: "hrrr_conus", label: "HRRR", resolutionKm: 3, updatesPerDay: 24, maxDays: 2 },
  { id: "nam_conus", label: "NAM", resolutionKm: 3, updatesPerDay: 4, maxDays: 3 },
];

export function parseForecastModel(raw: string | null | undefined): ForecastModelId {
  const found = FORECAST_MODELS.find((m) => m.id === raw);
  return found ? found.id : DEFAULT_FORECAST_MODEL;
}

export function forecastModelSpec(id: ForecastModelId): ForecastModelSpec {
  return FORECAST_MODELS.find((m) => m.id === id) ?? FORECAST_MODELS[0];
}

export function forecastModelCaption(spec: ForecastModelSpec): string {
  const cadence = spec.updatesPerDay >= 24 ? "hourly updates" : `${spec.updatesPerDay}× daily`;
  return `${spec.resolutionKm} km · ${cadence} · up to ${spec.maxDays}d`;
}
