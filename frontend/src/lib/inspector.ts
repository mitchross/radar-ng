/**
 * Inspector/eyedropper client. Asks the self-hosted tile-server for the
 * interpolated layer value at a point.
 */
import type { LayerType } from "../types/weather";
import type { Readout } from "../../../web/src/shared/timings";
import { PRECISION, roundCoords } from "./coordinates";
import { recordSpanError, trace } from "./telemetry";
import { fetchRadarNowcast, fetchWithTimeout } from "./api";
import { aqiCategory, usAqiFromPm25 } from "./airQuality";
import { formatSevereReading } from "../../../web/src/shared/severe";
import { formatWinterReading } from "../../../web/src/shared/winterLayers";
import { NICE_DAY_LAYER, formatNiceDayReading } from "../../../web/src/shared/niceDayLayer";
import { TEMP_NORMAL_LAYER, formatAnomalyReading } from "../../../web/src/shared/tempNormal";
import { STARGAZING_LAYER, formatStargazingReading, skyQualityNote } from "../../../web/src/shared/stargazingLayer";
import { isNoPaletteProxyLayer } from "../../../web/src/shared/northAmericaLayers";
import { precipClassNote } from "../../../web/src/shared/precipType";

export interface InspectReading {
  ok: boolean;
  value: number | null;
  unit: string;
  source: "grid" | "unavailable";
  reason?: string;
  /** Observed radar: "Ice: freezing rain or sleet, …" where the server draws the ice class.
   *  Stargazing: ECCC seeing and transparency with their credit. */
  note?: string | null;
}

interface InspectOptions {
  serverUrl: string;
  layer: LayerType;
  timestamp: string;
  lat: number;
  lon: number;
  signal?: AbortSignal;
  readout?: Readout;
}

/** `layer` may also be the GFS grids behind long-range radar/model frames. */
export async function inspectPoint(
  opts: Omit<InspectOptions, "layer"> & {
    layer: LayerType | "radar-gfs" | "temperature-gfs" | "wind-gfs" | "cloud-gfs";
  },
): Promise<InspectReading> {
  if (isNoPaletteProxyLayer(opts.layer)) {
    return { ok: false, value: null, unit: "", source: "unavailable", reason: "raster_only" };
  }
  return trace(
    "api.inspectPoint",
    async (span, request) => {
      try {
        const { lat, lon } = roundCoords(opts.lat, opts.lon, PRECISION.POINT);
        const url = `${opts.serverUrl}/api/inspect/${opts.layer}/${encodeURIComponent(opts.timestamp)}/${lat}/${lon}`;
        const resp = await fetchWithTimeout(url, request, opts.signal);
        span.setAttribute("http.status_code", resp.status);
        if (resp.ok) {
          const json = await resp.json();
          if (json.ok && json.value != null) {
            span.setAttribute("inspector.value", json.value);
            const note = opts.layer === STARGAZING_LAYER.id ? skyQualityNote(json) : precipClassNote(json);
            return { ok: true, value: json.value, unit: json.unit ?? "", source: "grid", note };
          }
          return {
            ok: false,
            value: null,
            unit: json.unit ?? "",
            source: "unavailable",
            reason: json.reason ?? "no_value",
          };
        }
      } catch (err) {
        recordSpanError(span, err);
      }
      return { ok: false, value: null, unit: "", source: "unavailable", reason: "no_source" };
    },
    {
      "inspector.layer": opts.layer,
      "inspector.timestamp": opts.timestamp,
    },
    opts.readout,
  );
}

const RADAR_FAMILY = new Set<LayerType>(["radar", "radar-composite", "radar-hrrr"]);

/**
 * Where a frame's value lives. The radar timeline mixes observed MRMS,
 * nowcast and HRRR frames under one layer; each has its own grids.
 */
export function inspectSourceFor(
  layer: LayerType,
  frameSource: string | null | undefined,
): "nowcast" | "radar-gfs" | "temperature-gfs" | "wind-gfs" | "cloud-gfs" | LayerType {
  if (layer === "temperature" && frameSource === "temperature-gfs") return "temperature-gfs";
  if (layer === "wind" && frameSource === "wind-gfs") return "wind-gfs";
  if (layer === "cloud" && frameSource === "cloud-gfs") return "cloud-gfs";
  if (!RADAR_FAMILY.has(layer)) return layer;
  if (frameSource === "nowcast") return "nowcast";
  if (frameSource === "radar-hrrr") return "radar-hrrr";
  if (frameSource === "radar-gfs") return "radar-gfs";
  return layer;
}

/**
 * The value at a point for one timeline frame. Nowcast grids are stored per
 * run, so they're read from the point series /api/nowcast returns rather
 * than /api/inspect.
 */
export async function inspectFrame(
  opts: InspectOptions & { frameSource?: string | null },
): Promise<InspectReading> {
  const source = inspectSourceFor(opts.layer, opts.frameSource);
  if (source !== "nowcast") return inspectPoint({ ...opts, layer: source });
  try {
    const series = await fetchRadarNowcast(opts.serverUrl, opts.lat, opts.lon, opts.signal, opts.readout);
    const at = Date.parse(opts.timestamp);
    const point = series.points.find((p) => Date.parse(p.timestamp) === at);
    if (point && point.dbz != null) return { ok: true, value: point.dbz, unit: "dBZ", source: "grid" };
    return { ok: false, value: null, unit: "dBZ", source: "unavailable", reason: series.reason ?? "no_point" };
  } catch {
    return { ok: false, value: null, unit: "dBZ", source: "unavailable", reason: "no_source" };
  }
}

export function formatReading(layer: LayerType, r: InspectReading): string {
  if (!r.ok || r.value == null) return "\u2014";
  const v = r.value;

  if (layer === "radar" || layer === "radar-hrrr") {
    if (v < 5) return "Clear";
    return describeDBZ(Math.round(v));
  }
  if (layer === "temperature" || layer === "feels-like" || layer === "dewpoint") return `${Math.round(v)}${r.unit || "°F"}`;
  if (layer === "wind") return `${Math.round(v)} ${r.unit || "mph"}`;
  if (layer === "cape") return `${Math.round(v)} ${r.unit || "J/kg"}`;
  if (layer === "precip-type") return "Active";
  if (layer === "precip-accum" || layer === "precip-24h") return v < 0.01 ? "—" : `${v.toFixed(2)} in`;
  const severe = formatSevereReading(layer, v);
  if (severe) return severe;
  const winter = formatWinterReading(layer, v);
  if (winter) return winter;
  if (layer === NICE_DAY_LAYER.id) return formatNiceDayReading(v) ?? "\u2014";
  if (layer === TEMP_NORMAL_LAYER.id) return formatAnomalyReading(v) ?? "\u2014";
  if (layer === STARGAZING_LAYER.id) return formatStargazingReading(v) ?? "\u2014";
  if (layer === "cloud") return `${Math.round(v)}%`;
  if (layer === "uv") return `UV ${Math.round(v)} · ${describeUV(v)}`;
  if (layer === "air-quality") return `${Math.round(v)} µg/m³ · ${aqiCategory(usAqiFromPm25(v)).label}`;
  if (layer === "ozone") return `${Math.round(v)} ppb · ${describeOzone(v)}`;
  return `${v.toFixed(1)} ${r.unit}`.trim();
}

// WHO UV Index categories, on the rounded index as forecasts report it.
function describeUV(uv: number): string {
  const i = Math.round(uv);
  if (i <= 2) return "Low";
  if (i <= 5) return "Moderate";
  if (i <= 7) return "High";
  if (i <= 10) return "Very High";
  return "Extreme";
}

// 8-hour ozone breakpoints (ppb) → AQI category, applied to the hourly value.
function describeOzone(ppb: number): string {
  if (ppb <= 54) return "Good";
  if (ppb <= 70) return "Moderate";
  if (ppb <= 85) return "Sensitive";
  if (ppb <= 105) return "Unhealthy";
  if (ppb <= 200) return "Very Unhealthy";
  return "Hazardous";
}

function describeDBZ(dbz: number): string {
  if (dbz < 15) return "Drizzle";
  if (dbz < 25) return "Light";
  if (dbz < 35) return "Moderate";
  if (dbz < 45) return "Heavy";
  if (dbz < 55) return "Intense";
  return "Extreme";
}
