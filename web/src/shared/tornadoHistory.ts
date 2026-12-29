/**
 * Historical NOAA/NWS SPC tornado tracks (1950–2025) shared between web and app.
 * Colors follow the familiar F/EF-U through F/EF-5 scale.
 */

export const TORNADO_HISTORY_PATH = "/api/climate/tornado-tracks";

export const TORNADO_EF_STOPS = [
  { ef: -1, label: "F/EF-U", color: "#1f2937" },
  { ef: 0, label: "F/EF-0", color: "#2563eb" },
  { ef: 1, label: "F/EF-1", color: "#06b6d4" },
  { ef: 2, label: "F/EF-2", color: "#eab308" },
  { ef: 3, label: "F/EF-3", color: "#f97316" },
  { ef: 4, label: "F/EF-4", color: "#ef4444" },
  { ef: 5, label: "F/EF-5", color: "#a21caf" },
] as const;

export const TORNADO_FILTER_OPTIONS = [
  { value: -1, label: "All" },
  { value: 2, label: "EF2+" },
  { value: 3, label: "EF3+" },
  { value: 4, label: "EF4–5" },
] as const;

export interface TornadoTrackProps {
  d?: string;
  y?: number;
  ef?: number;
  st?: string;
  len?: number;
  wid?: number;
  inj?: number;
  fat?: number;
}

export interface TornadoHistoryResponse {
  type: "FeatureCollection";
  source?: string;
  total_matched?: number;
  truncated?: boolean;
  features: GeoJSON.Feature[];
}

export function tornadoEfColor(ef: number): string {
  const match = TORNADO_EF_STOPS.find((s) => s.ef === ef);
  return match ? match.color : TORNADO_EF_STOPS[0].color;
}

export function tornadoEfColorExpression(): unknown[] {
  return ["match", ["get", "ef"], ...TORNADO_EF_STOPS.flatMap((s) => [s.ef, s.color]), "#1f2937"];
}

export function tornadoLineWidthExpression(): unknown[] {
  return [
    "interpolate",
    ["linear"],
    ["zoom"],
    4,
    ["interpolate", ["linear"], ["coalesce", ["get", "ef"], 0], -1, 1.0, 2, 1.6, 5, 3.0],
    8,
    ["interpolate", ["linear"], ["coalesce", ["get", "ef"], 0], -1, 2.0, 2, 3.2, 5, 5.5],
    11,
    ["interpolate", ["linear"], ["coalesce", ["get", "ef"], 0], -1, 3.0, 2, 4.5, 5, 7.5],
  ];
}

export function tornadoCircleRadiusExpression(): unknown[] {
  return [
    "interpolate",
    ["linear"],
    ["zoom"],
    4,
    ["interpolate", ["linear"], ["coalesce", ["get", "ef"], 0], -1, 1.5, 2, 2.2, 5, 3.6],
    8,
    ["interpolate", ["linear"], ["coalesce", ["get", "ef"], 0], -1, 2.5, 2, 3.8, 5, 6.0],
  ];
}

export function formatTornadoRating(ef: number, year?: number): string {
  if (!Number.isFinite(ef) || ef < 0) return "F/EF-U";
  const rounded = Math.round(ef);
  return year != null && year < 2007 ? `F${rounded}` : `EF${rounded}`;
}

function quantizeFloor(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, Math.floor(v * 4) / 4));
}

function quantizeCeil(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, Math.ceil(v * 4) / 4));
}

/** Quantize bounds outward to 0.25° steps so small pans hit the server/browser cache. */
export function tornadoHistoryPath(bounds: [number, number, number, number], minEf: number): string {
  const [rawW, rawS, rawE, rawN] = bounds;
  const w = quantizeFloor(Math.min(rawW, rawE), -180, 180);
  const e = quantizeCeil(Math.max(rawW, rawE), -180, 180);
  const s = quantizeFloor(Math.min(rawS, rawN), -90, 90);
  const n = quantizeCeil(Math.max(rawS, rawN), -90, 90);
  const ef = Math.max(-1, Math.min(5, Math.round(minEf)));
  return `${TORNADO_HISTORY_PATH}?bbox=${w.toFixed(2)},${s.toFixed(2)},${e.toFixed(2)},${n.toFixed(2)}&min_ef=${ef}`;
}

export function formatTornadoDetail(p: TornadoTrackProps): {
  rating: string;
  color: string;
  title: string;
  dateLabel: string;
  stats: string[];
} {
  const ef = typeof p.ef === "number" ? p.ef : -1;
  const year = typeof p.y === "number" ? p.y : p.d ? Number(p.d.slice(0, 4)) : undefined;
  const rating = formatTornadoRating(ef, Number.isFinite(year) ? year : undefined);
  const color = tornadoEfColor(ef);
  const state = (p.st ?? "").trim();
  const title = state ? `${rating} tornado · ${state}` : `${rating} tornado`;
  let dateLabel = p.d ?? "Unknown date";
  if (p.d && /^\d{4}-\d{2}-\d{2}$/.test(p.d)) {
    const dt = new Date(`${p.d}T12:00:00Z`);
    if (!Number.isNaN(dt.getTime())) {
      dateLabel = dt.toLocaleDateString("en-US", { year: "numeric", month: "long", day: "numeric", timeZone: "UTC" });
    }
  }
  const stats: string[] = [];
  if (typeof p.len === "number" && p.len > 0) stats.push(`Path ${p.len.toFixed(p.len >= 10 ? 1 : 2)} mi`);
  if (typeof p.wid === "number" && p.wid > 0) stats.push(`Max width ${Math.round(p.wid).toLocaleString()} yd`);
  if (typeof p.inj === "number" && p.inj > 0) stats.push(`${Math.round(p.inj).toLocaleString()} injured`);
  if (typeof p.fat === "number" && p.fat > 0) stats.push(`${Math.round(p.fat).toLocaleString()} fatalities`);
  stats.push("NOAA/NWS SPC (1950–2025)");
  return { rating, color, title, dateLabel, stats };
}
