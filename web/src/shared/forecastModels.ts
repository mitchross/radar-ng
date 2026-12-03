/**
 * Free, keyless weather forecast models served by `/api/forecast/{lat}/{lon}?model=...`
 * and `/api/forecast/{lat}/{lon}/compare`. Shared between the web radar and the Expo app.
 * `label` is the plain name people see; `technical` is the model's own name, kept as small print.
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
  /** Plain name on the chip: "European". */
  label: string;
  /** The model's own name, shown as secondary detail: "ECMWF". */
  technical: string;
  /** One plain line on when to pick this model, shown under the chips. */
  bestFor: string;
  resolutionKm: number;
  updatesPerDay: number;
  maxDays: number;
}

export const DEFAULT_FORECAST_MODEL: ForecastModelId = "best_match";

/** Display cap for extended daily forecasts (Windy Premium parity: 15 days). */
export const MAX_DAILY_FORECAST_DAYS = 15;

export const FORECAST_MODELS: readonly ForecastModelSpec[] = [
  {
    id: "best_match",
    label: "Best pick",
    technical: "Open-Meteo best match",
    bestFor: "Mixes the sharpest models for your spot. Use this if unsure.",
    resolutionKm: 3,
    updatesPerDay: 24,
    maxDays: 15,
  },
  {
    id: "ecmwf_ifs025",
    label: "European",
    technical: "ECMWF",
    bestFor: "Best for planning 3–10 days out.",
    resolutionKm: 9,
    updatesPerDay: 4,
    maxDays: 15,
  },
  {
    id: "gfs_seamless",
    label: "American",
    technical: "GFS",
    bestFor: "Second opinion for the week ahead; long range is rough.",
    resolutionKm: 22,
    updatesPerDay: 4,
    maxDays: 15,
  },
  {
    id: "icon_seamless",
    label: "German",
    technical: "ICON",
    bestFor: "Strong in Europe; another second opinion elsewhere.",
    resolutionKm: 13,
    updatesPerDay: 4,
    maxDays: 7,
  },
  {
    id: "hrrr_conus",
    label: "Storm detail",
    technical: "HRRR",
    bestFor: "Best for storms and rain timing today and tomorrow (lower 48 US only).",
    resolutionKm: 3,
    updatesPerDay: 24,
    maxDays: 2,
  },
  {
    id: "nam_conus",
    label: "North America",
    technical: "NAM",
    bestFor: "Storm and snow detail for the next 2–3 days (lower 48 US only).",
    resolutionKm: 3,
    updatesPerDay: 4,
    maxDays: 3,
  },
];

/** Section title above the chips (was "FORECAST MODEL"). */
export const FORECAST_SOURCE_TITLE = "WHICH FORECAST";

/** The "Which one?" help next to Compare, one line per situation. */
export const MODEL_GUIDE_LINK = "Which one?";
export const MODEL_GUIDE: readonly string[] = [
  "Today or tonight → Storm detail (lower 48 US).",
  "This week → European.",
  "Unsure → Best pick.",
  "Forecasts look off → tap Compare: when the models agree, you can be more confident; when they disagree, the forecast is uncertain.",
];

export const COMPARE_TITLE = "COMPARE FORECASTS · HIGH / LOW";
export const COMPARE_LOADING = "Loading forecasts to compare…";
export const COMPARE_UNAVAILABLE = "Comparison unavailable right now.";

export function parseForecastModel(raw: string | null | undefined): ForecastModelId {
  const found = FORECAST_MODELS.find((m) => m.id === raw);
  return found ? found.id : DEFAULT_FORECAST_MODEL;
}

export function forecastModelSpec(id: ForecastModelId): ForecastModelSpec {
  return FORECAST_MODELS.find((m) => m.id === id) ?? FORECAST_MODELS[0];
}

/** Plain name and small print for a model id from the compare API; unknown ids keep the server label. */
export function compareHeader(id: string, serverLabel: string, resolutionKm: number): { name: string; detail: string } {
  const spec = FORECAST_MODELS.find((m) => m.id === id);
  return spec
    ? { name: spec.label, detail: `${spec.technical} · ${resolutionKm} km` }
    : { name: serverLabel, detail: `${resolutionKm} km` };
}

/** Plain words for grid spacing, with the number kept in brackets. */
export function detailWords(resolutionKm: number): string {
  const word = resolutionKm <= 5 ? "fine" : resolutionKm <= 15 ? "medium" : "coarse";
  return `${word} detail (${resolutionKm} km)`;
}

/** "Updates every hour · fine detail (3 km) · up to 2 days · HRRR". */
export function forecastModelCaption(spec: ForecastModelSpec): string {
  const cadence = spec.updatesPerDay >= 24 ? "Updates every hour" : `Updates ${spec.updatesPerDay} times a day`;
  const days = `up to ${spec.maxDays} day${spec.maxDays === 1 ? "" : "s"}`;
  return `${cadence} · ${detailWords(spec.resolutionKm)} · ${days} · ${spec.technical}`;
}

/** The parts of a compare-API model the agreement line reads (server units: °F and inches). */
export interface AgreementModel {
  forecast: {
    daily: {
      time: string[];
      temperature_2m_max: (number | null)[];
      precipitation_sum: (number | null)[];
    };
  } | null;
}

// A day is a disagreement when highs spread 5°F (~3°C) or more, or one model has 0.1″+ of rain/snow (liquid) while another is dry (<0.01″).
export const AGREE_HIGH_SPREAD_F = 5;
export const WET_IN = 0.1;
export const DRY_IN = 0.01;

const dayWord = (date: string, index: number): string =>
  index === 0
    ? "today"
    : index === 1
      ? "tomorrow"
      : new Date(`${date}T12:00:00Z`).toLocaleDateString("en-US", { weekday: "long", timeZone: "UTC" });

/**
 * One plain line above the compare table, from the forecasts already fetched: "Models agree on the
 * next 7 days" or "Models disagree on Saturday (rain) — less certain". `null` with under two models.
 */
export function forecastAgreement(models: readonly AgreementModel[], maxDays = 7): { agree: boolean; text: string } | null {
  const usable = models.filter((m) => m.forecast);
  if (usable.length < 2) return null;
  const days = usable[0].forecast!.daily.time.slice(0, maxDays);
  let checked = 0;
  for (let i = 0; i < days.length; i++) {
    const highs: number[] = [];
    const rain: number[] = [];
    for (const m of usable) {
      const d = m.forecast!.daily;
      const idx = d.time.indexOf(days[i]);
      if (idx < 0) continue;
      const hi = d.temperature_2m_max[idx];
      const p = d.precipitation_sum[idx];
      if (hi != null) highs.push(hi);
      if (p != null) rain.push(p);
    }
    const spread = highs.length >= 2 ? Math.max(...highs) - Math.min(...highs) : 0;
    const split = rain.length >= 2 && rain.some((p) => p >= WET_IN) && rain.some((p) => p < DRY_IN);
    if (spread >= AGREE_HIGH_SPREAD_F || split) {
      const what = split && spread >= AGREE_HIGH_SPREAD_F ? "rain or snow, and temperature" : split ? "rain or snow" : "temperature";
      return { agree: false, text: `Models disagree on ${dayWord(days[i], i)} (${what}) — less certain` };
    }
    // Agreement only counts for a day where both highs and rain/snow could be compared.
    if (highs.length >= 2 && rain.length >= 2) checked++;
  }
  if (checked === 0) return null;
  const span = checked === days.length ? `the next ${checked} day${checked === 1 ? "" : "s"}` : `${checked} of the next ${days.length} days`;
  return { agree: true, text: `Models agree on ${span}` };
}
