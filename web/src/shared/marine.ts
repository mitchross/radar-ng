/**
 * Shared types and formatting helpers for `/api/marine/{lat}/{lon}` and `/api/tides/{lat}/{lon}`.
 * Used by both the web radar and the Expo app.
 */

export interface MarineCurrent {
  wave_height?: number | null;
  wave_direction?: number | null;
  wave_period?: number | null;
  wind_wave_height?: number | null;
  swell_wave_height?: number | null;
  swell_wave_direction?: number | null;
  swell_wave_period?: number | null;
  sea_surface_temperature?: number | null;
}

export interface MarineResponse {
  available: boolean;
  latitude: number;
  longitude: number;
  marine: {
    current?: MarineCurrent;
    daily?: {
      time: string[];
      wave_height_max?: (number | null)[];
      wave_direction_dominant?: (number | null)[];
      wave_period_max?: (number | null)[];
      swell_wave_height_max?: (number | null)[];
    };
  } | null;
}

export interface TideStationInfo {
  id: string;
  name: string;
  state: string;
  lat: number;
  lon: number;
  distance_km: number;
}

export interface TidePoint {
  time: string;
  height_ft: number;
  type?: "H" | "L" | string;
}

export interface TideResponse {
  available: boolean;
  reason?: string;
  station: TideStationInfo | null;
  datum: string;
  units: string;
  hilo: TidePoint[];
  hourly: TidePoint[];
}

const COMPASS_16 = [
  "N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE",
  "S", "SSW", "SW", "WSW", "W", "WNW", "NW", "NNW",
] as const;

export function compassDirection(deg: number | null | undefined): string {
  if (deg == null || !Number.isFinite(deg)) return "—";
  const idx = Math.round((((deg % 360) + 360) % 360) / 22.5) % 16;
  return COMPASS_16[idx];
}

/** Plain-language sea state from significant wave height in feet (Douglas scale). */
export function seaStateLabel(ft: number | null | undefined): string {
  if (ft == null || !Number.isFinite(ft)) return "—";
  if (ft < 0.5) return "Calm";
  if (ft < 1.6) return "Smooth";
  if (ft < 4.1) return "Slight";
  if (ft < 8.2) return "Moderate";
  if (ft < 13.1) return "Rough";
  if (ft < 19.7) return "Very rough";
  return "High seas";
}

/** Format a NOAA CO-OPS local time (`"2026-12-03 05:12"`) as `"Thu 5:12am"`. */
export function formatTideTime(noaaTime: string): string {
  const iso = noaaTime.replace(" ", "T");
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return noaaTime;
  const day = d.toLocaleDateString([], { weekday: "short" });
  const h = d.getHours();
  const m = String(d.getMinutes()).padStart(2, "0");
  const suffix = h >= 12 ? "pm" : "am";
  const hr12 = h % 12 === 0 ? 12 : h % 12;
  return `${day} ${hr12}:${m}${suffix}`;
}

export interface NormalizedTidePoint {
  x: number;
  y: number;
  heightFt: number;
  time: string;
}

/** Normalize hourly tide heights to `[0, 1]` coordinates for SVG/native curve rendering. */
export function normalizeTideCurve(hourly: readonly TidePoint[], maxPoints = 48): NormalizedTidePoint[] {
  const slice = hourly.slice(0, maxPoints);
  if (slice.length < 2) return [];
  let min = Infinity;
  let max = -Infinity;
  for (const p of slice) {
    if (p.height_ft < min) min = p.height_ft;
    if (p.height_ft > max) max = p.height_ft;
  }
  const span = Math.max(0.1, max - min);
  return slice.map((p, i) => ({
    x: i / (slice.length - 1),
    y: (p.height_ft - min) / span,
    heightFt: p.height_ft,
    time: p.time,
  }));
}
