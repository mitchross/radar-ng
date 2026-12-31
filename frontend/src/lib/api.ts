import type { Readout, TimedFetch } from "../../../web/src/shared/timings";
import { SELF_HOSTED } from "./constants";
import { PRECISION, roundCoords } from "./coordinates";
import { trace } from "./telemetry";
import { timings } from "./timings";
import { parseSelfHostedManifest } from "./manifest";
import { DEFAULT_FORECAST_MODEL, type ForecastModelId } from "../../../web/src/shared/forecastModels";
import type { MarineResponse, TideResponse } from "../../../web/src/shared/marine";
import type {
  AltitudeResponse,
  ArchiveKind,
  ArchiveTimesResponse,
} from "../../../web/src/shared/windyExtras";
import type {
  OpenMeteoResponse,
  RadarNowcastResponse,
  NWSAlertCollection,
  SelfHostedManifest,
  StormPrefetchPlan,
} from "../types/weather";

export const FETCH_TIMEOUT_MS = 10_000;

/**
 * fetch() with a hard deadline, chained to an optional caller signal (react-query's).
 * Hermes has no AbortSignal.timeout/any (RN polyfills abort-controller@3), so wire it by hand.
 */
export async function fetchWithTimeout(
  url: string,
  init: RequestInit | TimedFetch = {},
  signal?: AbortSignal,
  timeoutMs = FETCH_TIMEOUT_MS,
): Promise<Response> {
  const ctrl = new AbortController();
  const onAbort = () => ctrl.abort();
  if (signal?.aborted) ctrl.abort();
  else signal?.addEventListener("abort", onAbort);
  const timer = setTimeout(onAbort, timeoutMs);
  try {
    if (typeof init === "function") return await init(url, { signal: ctrl.signal });
    return await timings.measure("other", request => request(url, { ...init, signal: ctrl.signal }));
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener("abort", onAbort);
  }
}

export interface ForecastComparisonModel {
  id: ForecastModelId;
  label: string;
  resolution_km: number;
  updates_per_day: number;
  max_days: number;
  available: boolean;
  forecast: OpenMeteoResponse | null;
}

export interface ForecastComparisonResponse {
  latitude: number;
  longitude: number;
  models: ForecastComparisonModel[];
}

/**
 * Forecast, always proxied through the tile-server → open-meteo container.
 * Rounds here rather than at the call sites so no caller can leak a full fix.
 */
export async function fetchForecast(
  serverUrl: string,
  lat: number,
  lon: number,
  signal?: AbortSignal,
  model: ForecastModelId = DEFAULT_FORECAST_MODEL,
): Promise<OpenMeteoResponse> {
  const { lat: rLat, lon: rLon } = roundCoords(lat, lon, PRECISION.WEATHER);
  const query = model && model !== DEFAULT_FORECAST_MODEL ? `?model=${encodeURIComponent(model)}` : "";
  return trace(
    "api.fetchForecast",
    async (span, request) => {
      const res = await fetchWithTimeout(`${serverUrl}${SELF_HOSTED.FORECAST_PATH}/${rLat}/${rLon}${query}`, request, signal);
      span.setAttribute("http.status_code", res.status);
      if (!res.ok) throw new Error(`Forecast error: ${res.status}`);
      return res.json();
    },
  );
}

/** Side-by-side comparison across ECMWF, GFS, ICON, and HRRR from `/api/forecast/{lat}/{lon}/compare`. */
export async function fetchForecastComparison(
  serverUrl: string,
  lat: number,
  lon: number,
  signal?: AbortSignal,
): Promise<ForecastComparisonResponse> {
  const { lat: rLat, lon: rLon } = roundCoords(lat, lon, PRECISION.WEATHER);
  return trace(
    "api.fetchForecastComparison",
    async (span, request) => {
      const res = await fetchWithTimeout(
        `${serverUrl}${SELF_HOSTED.FORECAST_PATH}/${rLat}/${rLon}/compare`,
        request,
        signal,
      );
      span.setAttribute("http.status_code", res.status);
      if (!res.ok) throw new Error(`Forecast comparison error: ${res.status}`);
      return res.json();
    },
  );
}

/** Marine wave/swell/SST forecast from `/api/marine/{lat}/{lon}`. */
export async function fetchMarine(
  serverUrl: string,
  lat: number,
  lon: number,
  signal?: AbortSignal,
): Promise<MarineResponse> {
  const { lat: rLat, lon: rLon } = roundCoords(lat, lon, PRECISION.WEATHER);
  return trace("api.fetchMarine", async (span, request) => {
    const res = await fetchWithTimeout(`${serverUrl}${SELF_HOSTED.MARINE_PATH}/${rLat}/${rLon}`, request, signal);
    span.setAttribute("http.status_code", res.status);
    if (!res.ok) throw new Error(`Marine error: ${res.status}`);
    return res.json();
  });
}

/** Coastal NOAA CO-OPS tide predictions from `/api/tides/{lat}/{lon}`. */
export async function fetchTides(
  serverUrl: string,
  lat: number,
  lon: number,
  signal?: AbortSignal,
): Promise<TideResponse> {
  const { lat: rLat, lon: rLon } = roundCoords(lat, lon, PRECISION.WEATHER);
  return trace("api.fetchTides", async (span, request) => {
    const res = await fetchWithTimeout(`${serverUrl}${SELF_HOSTED.TIDES_PATH}/${rLat}/${rLon}`, request, signal);
    span.setAttribute("http.status_code", res.status);
    if (!res.ok) throw new Error(`Tides error: ${res.status}`);
    return res.json();
  });
}

/** Multi-altitude wind and temperature profile from `/api/altitude/{lat}/{lon}`. */
export async function fetchAltitude(
  serverUrl: string,
  lat: number,
  lon: number,
  signal?: AbortSignal,
): Promise<AltitudeResponse> {
  const { lat: rLat, lon: rLon } = roundCoords(lat, lon, PRECISION.WEATHER);
  return trace("api.fetchAltitude", async (span, request) => {
    const res = await fetchWithTimeout(`${serverUrl}${SELF_HOSTED.ALTITUDE_PATH}/${rLat}/${rLon}`, request, signal);
    span.setAttribute("http.status_code", res.status);
    if (!res.ok) throw new Error(`Altitude error: ${res.status}`);
    return res.json();
  });
}

/** GeoJSON 4 hPa MSLP isobar contours from `/api/isobars`. */
export async function fetchIsobars(
  serverUrl: string,
  signal?: AbortSignal,
): Promise<GeoJSON.FeatureCollection> {
  return trace("api.fetchIsobars", async (span, request) => {
    const res = await fetchWithTimeout(`${serverUrl}${SELF_HOSTED.ISOBARS_PATH}`, request, signal);
    span.setAttribute("http.status_code", res.status);
    if (!res.ok) throw new Error(`Isobars error: ${res.status}`);
    return res.json();
  });
}

/** 1-year historical radar or satellite archive frame timestamps from `/api/archive/{kind}/times`. */
export async function fetchArchiveTimes(
  serverUrl: string,
  kind: ArchiveKind,
  date: string,
  signal?: AbortSignal,
): Promise<ArchiveTimesResponse> {
  return trace("api.fetchArchiveTimes", async (span, request) => {
    const res = await fetchWithTimeout(
      `${serverUrl}${SELF_HOSTED.ARCHIVE_PATH}/${kind}/times?date=${encodeURIComponent(date)}`,
      request,
      signal,
    );
    span.setAttribute("http.status_code", res.status);
    if (!res.ok) throw new Error(`Archive times error: ${res.status}`);
    return res.json();
  });
}

/** Location-sampled pySTEPS/MRMS motion nowcast from the self-hosted stack. */
export async function fetchRadarNowcast(
  serverUrl: string,
  lat: number,
  lon: number,
  signal?: AbortSignal,
  readout?: Readout,
): Promise<RadarNowcastResponse> {
  const { lat: rLat, lon: rLon } = roundCoords(lat, lon, PRECISION.WEATHER);
  return trace(
    "api.fetchRadarNowcast",
    async (span, request) => {
      const res = await fetchWithTimeout(`${serverUrl}${SELF_HOSTED.NOWCAST_PATH}/${rLat}/${rLon}`, request, signal);
      span.setAttribute("http.status_code", res.status);
      if (!res.ok) throw new Error(`Nowcast error: ${res.status}`);
      const body = (await res.json()) as RadarNowcastResponse;
      span.setAttribute("radar.nowcast.points", body.points.length);
      span.setAttribute("radar.nowcast.status", body.status);
      return body;
    },
    undefined, readout,
  );
}

/**
 * NWS active alerts, fetched by the self-hosted server (`/api/alerts`), which
 * proxies NWS's own point matching. Keeps 3 decimals: alert polygons are much
 * finer than a forecast cell.
 */
export async function fetchAlerts(
  serverUrl: string,
  lat: number,
  lon: number,
  signal?: AbortSignal,
): Promise<NWSAlertCollection> {
  const { lat: rLat, lon: rLon } = roundCoords(lat, lon, PRECISION.POINT);
  return trace(
    "api.fetchAlerts",
    async (span, request) => {
      const res = await fetchWithTimeout(
        `${serverUrl}${SELF_HOSTED.ALERTS_PATH}?lat=${rLat}&lon=${rLon}`,
        request,
        signal,
      );
      span.setAttribute("http.status_code", res.status);
      if (!res.ok) throw new Error(`Alerts error: ${res.status}`);
      return res.json();
    },
  );
}

export async function fetchSelfHostedManifest(
  serverUrl: string,
  signal?: AbortSignal,
): Promise<SelfHostedManifest> {
  return trace("api.fetchSelfHostedManifest", async (span, request) => {
    const res = await fetchWithTimeout(`${serverUrl}${SELF_HOSTED.MANIFEST_PATH}`, request, signal);
    span.setAttribute("http.status_code", res.status);
    if (!res.ok) throw new Error(`Tile server error: ${res.status}`);
    return parseSelfHostedManifest(await res.json());
  });
}

export async function fetchStormPrefetchPlan(
  serverUrl: string,
  lat: number,
  lon: number,
  palette: string,
  zoom = 6,
  signal?: AbortSignal,
): Promise<StormPrefetchPlan> {
  const { lat: rLat, lon: rLon } = roundCoords(lat, lon, PRECISION.WEATHER);
  const params = new URLSearchParams({
    lat: String(rLat),
    lon: String(rLon),
    zoom: String(zoom),
    palette,
  });
  return trace("api.fetchStormPrefetchPlan", async (span, request) => {
    const res = await fetchWithTimeout(`${serverUrl}/api/storm-prefetch?${params}`, request, signal);
    span.setAttribute("http.status_code", res.status);
    if (!res.ok) throw new Error(`Storm prefetch error: ${res.status}`);
    const plan = (await res.json()) as StormPrefetchPlan;
    span.setAttribute("radar.storm_prefetch.tiles", plan.tile_urls.length);
    return plan;
  });
}

export interface ServerStatus {
  status: "ok" | "degraded";
  mrms_age_s: number | null;
  mrms_max_age_s?: number;
  nowcast?: { status?: string; reason?: string };
  reasons?: string[];
  tiles_disk?: {
    total_bytes: number;
    used_bytes: number;
    percent: number;
  } | null;
  checked_at?: string;
}

export type HealthLevel = "ok" | "degraded" | "error";

/** /api/health answers 503 with a JSON body when data is merely stale. Only "no body" means down. */
export function healthLevelOf(status: ServerStatus | null | undefined): HealthLevel {
  if (!status) return "error";
  return status.status === "ok" ? "ok" : "degraded";
}

/** Full /api/health body regardless of HTTP status; null only when unreachable or not JSON. */
export async function fetchServerStatus(
  serverUrl: string,
  signal?: AbortSignal,
): Promise<ServerStatus | null> {
  return trace("api.fetchServerStatus", async (span, request) => {
    try {
      const res = await fetchWithTimeout(`${serverUrl}${SELF_HOSTED.HEALTH_PATH}`, request, signal, 5000);
      span.setAttribute("http.status_code", res.status);
      const body = (await res.json()) as Partial<ServerStatus> | null;
      return body && typeof body.status === "string" ? (body as ServerStatus) : null;
    } catch {
      span.setAttribute("radar.health.timeout", true);
      return null;
    }
  });
}


export interface Briefing {
  headline: string;
  body: string;
  hype_check?: string;
  model?: string;
}

/**
 * Optional LLM weather briefing. Never throws: a missing model, a slow model or
 * any error is simply "no briefing", so the card disappears instead of breaking.
 */
export async function fetchBriefing(
  serverUrl: string,
  lat: number,
  lon: number,
  place: string,
  signal?: AbortSignal,
): Promise<Briefing | null> {
  const { lat: rLat, lon: rLon } = roundCoords(lat, lon, PRECISION.WEATHER);
  const q = `lat=${rLat}&lon=${rLon}&place=${encodeURIComponent(place.slice(0, 60))}`;
  try {
    const body = await timings.measure("briefing", async (request) => {
      const res = await fetchWithTimeout(`${serverUrl}/api/briefing?${q}`, request, signal, 25_000);
      if (!res.ok) throw new Error(`briefing ${res.status}`);
      return (await res.json()) as { available?: boolean } & Partial<Briefing>;
    });
    return body.available && body.body
      ? {
          headline: body.headline ?? "",
          body: body.body,
          hype_check: body.hype_check || undefined,
          model: body.model,
        }
      : null;
  } catch {
    return null;
  }
}

/** Nationwide storm-based warning polygons (slim NWS properties). */
export async function fetchMapAlerts(serverUrl: string, signal?: AbortSignal): Promise<GeoJSON.FeatureCollection> {
  const res = await fetchWithTimeout(`${serverUrl}/api/alerts/map`, {}, signal);
  if (!res.ok) throw new Error(`map alerts ${res.status}`);
  return res.json();
}

/** SPC categorical convective outlook for `day` (1-3); SPC's own fill and stroke colors per area. */
export async function fetchOutlook(serverUrl: string, day: 1 | 2 | 3, signal?: AbortSignal): Promise<GeoJSON.FeatureCollection> {
  const res = await fetchWithTimeout(`${serverUrl}/api/outlooks?day=${day}`, {}, signal);
  if (!res.ok) throw new Error(`outlook ${res.status}`);
  return res.json();
}

/** Optional LLM "what / what to do" for an NWS alert; null on any failure, never throws. */
export async function explainAlert(
  serverUrl: string,
  id: string,
  signal?: AbortSignal,
): Promise<{ what: string; do: string; timing?: string; impact?: string } | null> {
  try {
    const body = await timings.measure("explain", async (request) => {
      const res = await fetchWithTimeout(`${serverUrl}/api/alerts/explain?id=${encodeURIComponent(id)}`, request, signal, 25_000);
      if (!res.ok) throw new Error(`explain ${res.status}`);
      return (await res.json()) as { available?: boolean; what?: string; do?: string; timing?: string; impact?: string };
    });
    return body.available && body.what
      ? {
          what: body.what,
          do: body.do ?? "",
          timing: body.timing || undefined,
          impact: body.impact || undefined,
        }
      : null;
  } catch {
    return null;
  }
}

/** SPC full-text watch and discussion polygons, fetched only through our API. */
export async function fetchSpc(serverUrl: string, kind: import("./spc").SpcKind, signal?: AbortSignal): Promise<GeoJSON.FeatureCollection> {
  const res = await fetchWithTimeout(`${serverUrl}/api/spc/${kind}`, {}, signal, 30_000);
  if (!res.ok) throw new Error(`SPC ${kind} ${res.status}`);
  return res.json();
}
