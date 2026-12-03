/**
 * Shared types and helpers for 1-year radar/satellite archive, pressure isobars, and
 * multi-altitude soundings. Shared between the web radar and the Expo app.
 */

export type ArchiveKind = "radar" | "satellite";

export interface ArchiveFrame {
  timestamp: string;
  path: string;
  max_zoom?: number;
}

export interface ArchiveTimesResponse {
  layer: string;
  date: string;
  max_days: number;
  tile_url_template: string;
  frames: ArchiveFrame[];
}

export interface AltitudeLevel {
  id: "surface" | "850hpa" | "700hpa" | "500hpa" | "300hpa" | string;
  label: string;
  altitude_ft: number;
  pressure_hpa: number;
  temp_f: number | null;
  wind_mph: number | null;
  wind_dir: number | null;
}

export interface AltitudeResponse {
  latitude: number;
  longitude: number;
  levels: AltitudeLevel[];
}

export const MAX_ARCHIVE_DAYS = 365;

/** Format a UTC date as `YYYY-MM-DD`. */
export function utcDateKey(ms: number): string {
  const d = new Date(ms);
  const y = d.getUTCFullYear();
  const m = String(d.getUTCMonth() + 1).padStart(2, "0");
  const day = String(d.getUTCDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

/** Valid inclusive UTC date bounds for the 1-year archive picker. */
export function archiveDateBounds(nowMs = Date.now()): { minDate: string; maxDate: string; defaultDate: string } {
  const dayMs = 86_400_000;
  return {
    minDate: utcDateKey(nowMs - MAX_ARCHIVE_DAYS * dayMs),
    maxDate: utcDateKey(nowMs),
    defaultDate: utcDateKey(nowMs - dayMs),
  };
}

/** Format altitude in feet (`0` → `"Surface"`, `5000` → `"5k ft"`). */
export function formatAltitudeFt(ft: number): string {
  if (ft <= 0) return "Surface";
  return `${Math.round(ft / 1000)}k ft`;
}
