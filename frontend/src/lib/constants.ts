import type { LayerConfig } from "../types/weather";

export type MapStyleId = "light" | "dark" | "satellite";

// BUNDLED basemap (the default, "batteries included"). These relative style
// documents are served by your own tile-server image at /srv/basemap/styles/;
// resolveMapStyleUrl joins them to the active serverUrl. Forks and upstream
// users need set nothing to get a working map. The satellite document
// uses public-domain USGS imagery that the tile server itself fetches and serves.
export const MAP_STYLES_SELFHOSTED: Record<MapStyleId, string> = {
  light: "/basemap/styles/positron.json",
  dark: "/basemap/styles/dark-matter.json",
  satellite: "/basemap/styles/satellite.json",
};

// EXTERNAL basemap (opt-in). Point these at absolute MapLibre style URLs, e.g.
// a self-hosted VersaTiles instance, to render an external basemap instead of
// the bundled one. Set at BUILD time via EXPO_PUBLIC_* env (Expo inlines them
// into the bundle, the same mechanism telemetry.ts uses):
//
//   EXPO_PUBLIC_BASEMAP_LIGHT_STYLE_URL=https://maps.example.com/styles/light.json
//   EXPO_PUBLIC_BASEMAP_DARK_STYLE_URL=https://maps.example.com/styles/dark.json
//   EXPO_PUBLIC_BASEMAP_SATELLITE_STYLE_URL=...            # optional
//
// Any style left unset falls back to its bundled counterpart, so you can move
// just light+dark to an external provider and keep the bundled satellite.
// Unset ⇒ empty ⇒ bundled, so this is invisible to anyone who doesn't opt in.
export const MAP_STYLES_EXTERNAL: Partial<Record<MapStyleId, string | undefined>> = {
  light: process.env.EXPO_PUBLIC_BASEMAP_LIGHT_STYLE_URL,
  dark: process.env.EXPO_PUBLIC_BASEMAP_DARK_STYLE_URL,
  satellite: process.env.EXPO_PUBLIC_BASEMAP_SATELLITE_STYLE_URL,
};

// A configured external style only counts when it's an absolute URL; a stray
// empty/relative value falls through to the bundled path rather than breaking.
function externalStyleFor(
  mapStyle: MapStyleId,
  external: Partial<Record<MapStyleId, string | undefined>>,
): string | undefined {
  const v = external[mapStyle];
  return v && v.startsWith("http") ? v : undefined;
}

/**
 * True when `mapStyle` resolves to an external (absolute) MapLibre style URL
 * rather than the bundled tile-server style. `external` is injectable for
 * testing; production callers use the env-derived default.
 */
export function isExternalMapStyle(
  mapStyle: MapStyleId,
  external: Partial<Record<MapStyleId, string | undefined>> = MAP_STYLES_EXTERNAL,
): boolean {
  return externalStyleFor(mapStyle, external) !== undefined;
}

export function resolveMapStyleUrl(
  serverUrl: string,
  mapStyle: MapStyleId,
  external: Partial<Record<MapStyleId, string | undefined>> = MAP_STYLES_EXTERNAL,
): string {
  const ext = externalStyleFor(mapStyle, external);
  if (ext) return ext;
  const path = MAP_STYLES_SELFHOSTED[mapStyle];
  return path.startsWith("http") ? path : `${serverUrl}${path}`;
}

export const RADAR = {
  DEFAULT_OPACITY: 0.8,
} as const;

export const DEFAULTS = {
  LATITUDE: 42.9634,
  LONGITUDE: -85.6681,
  ZOOM: 7,
  PLAYBACK_FPS: 2,
  MANIFEST_REFETCH_MS: 30_000,
  FORECAST_REFETCH_MS: 15 * 60_000,
  ALERTS_REFETCH_MS: 60_000,
} as const;

export const SELF_HOSTED = {
  // The stack a fresh install points at. Forks set EXPO_PUBLIC_RADAR_DEFAULT_URL
  // (FORKING.md); the fallback must match identity.js (identity.test.js checks).
  DEFAULT_URL: (process.env.EXPO_PUBLIC_RADAR_DEFAULT_URL || "https://radar-ng-api.vanillax.me").replace(/\/+$/, ""),
  MANIFEST_PATH: "/api/manifest.json",
  TILE_PATTERN: "/tiles/{layer}/{palette}/{timestamp}/{z}/{x}/{y}.png",
  FORECAST_PATH: "/api/forecast",
  MARINE_PATH: "/api/marine",
  TIDES_PATH: "/api/tides",
  ARCHIVE_PATH: "/api/archive",
  ISOBARS_PATH: "/api/isobars",
  ALTITUDE_PATH: "/api/altitude",
  NOWCAST_PATH: "/api/nowcast",
  HEALTH_PATH: "/api/health",
  ALERTS_PATH: "/api/alerts",
  BASEMAP_TILE_PATTERN: "/basemap/tiles/{z}/{x}/{y}.mvt",
} as const;

// `radar-composite` / `radar-hrrr` are NOT in this list because the
// tile-server manifest doesn't currently expose them as standalone layers.
// Selecting them previously yielded silent blank overlays + 404s. They
// can come back once the cluster manifest publishes them; until then the
// `radar` layer's forecast mode already merges past + nowcast + HRRR into
// a single timeline.
// minZoom: 4 across the board because the cluster's tile pyramids start
// at z=4 (CONUS-only data; there's no meaningful sub-z=4 world tile).
// Setting this to 1 made MapLibre fire 404-bound /1/0/0.png and
// /2/.../.png requests through the public Cloudflare hop, each costing
// ~250 ms RTT and frequently triggering MapLibre's per-source timeout.
export const LAYERS: LayerConfig[] = [
  { id: "radar", label: "Radar", icon: "R", isFillLayer: true, defaultVisible: true, minZoom: 4, maxZoom: 12 },
  { id: "radar-na", label: "Canada Radar", icon: "R", isFillLayer: true, defaultVisible: false, minZoom: 2, maxZoom: 9 },
  { id: "precip-sat", label: "Sat Precip", icon: "P", isFillLayer: true, defaultVisible: false, minZoom: 2, maxZoom: 6 },
  { id: "wind", label: "Wind", icon: "W", isFillLayer: false, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  { id: "temperature", label: "Temp", icon: "T", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  { id: "feels-like", label: "Feels", icon: "F", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  { id: "dewpoint", label: "Dew Pt", icon: "D", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  { id: "precip-type", label: "Precip", icon: "P", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  { id: "precip-accum", label: "Rain 1h", icon: "A", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  // MRMS multi-sensor QPE: observed 24-hour total, one frame per hour (z4-z7).
  { id: "precip-24h", label: "Rain 24h", icon: "H", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 7 },
  { id: "cloud", label: "Clouds", icon: "C", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  { id: "uv", label: "UV", icon: "U", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  { id: "cape", label: "CAPE", icon: "S", isFillLayer: false, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  // NAQFC AQMv7 guidance (~5 km): current hour + 3-day forecast per cycle.
  { id: "air-quality", label: "Air Quality", icon: "Q", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  { id: "ozone", label: "Ozone", icon: "O", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  // MRMS severe layers (z4-z7): hail size, rotation tracks and echo tops, all raster only.
  { id: "hail-size", label: "Hail", icon: "L", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 7 },
  { id: "rotation-track", label: "Rotation", icon: "N", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 7 },
  { id: "echo-top", label: "Echo Top", icon: "E", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 7 },
  // Winter (z3-z6, raster only): NBM snow and ice totals out to 72 h, SNODAS depth, NOHRSC 24 h snowfall.
  { id: "snowfall-forecast", label: "Snow", icon: "W", isFillLayer: true, defaultVisible: false, minZoom: 3, maxZoom: 6 },
  { id: "ice-forecast", label: "Ice", icon: "I", isFillLayer: true, defaultVisible: false, minZoom: 3, maxZoom: 6 },
  { id: "snow-depth", label: "Depth", icon: "D", isFillLayer: true, defaultVisible: false, minZoom: 3, maxZoom: 6 },
  { id: "snowfall-24h", label: "24h Snow", icon: "F", isFillLayer: true, defaultVisible: false, minZoom: 3, maxZoom: 6 },
  // Our Nice Day score on the HRRR grid; on only where the server lists it in HRRR_ENABLED_LAYERS.
  { id: "nice-day", label: "Nice Day", icon: "N", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  // GFS daily high minus the 1991-2020 normal high, one frame a day; lower 48 only.
  { id: "temp-anomaly", label: "vs Normal", icon: "A", isFillLayer: true, defaultVisible: false, minZoom: 3, maxZoom: 6 },
  // Our stargazing score on the HRRR grid, night hours only; gated like Nice Day.
  { id: "stargazing", label: "Stars", icon: "S", isFillLayer: true, defaultVisible: false, minZoom: 4, maxZoom: 9 },
  // WPC chance of at least 1, 4 or 8 in of snow in 24 h: one picker row with a chip.
  { id: "snow-chance-1", label: "Snow 1in", icon: "C", isFillLayer: true, defaultVisible: false, minZoom: 3, maxZoom: 6 },
  { id: "snow-chance-4", label: "Snow 4in", icon: "C", isFillLayer: true, defaultVisible: false, minZoom: 3, maxZoom: 6 },
  { id: "snow-chance-8", label: "Snow 8in", icon: "C", isFillLayer: true, defaultVisible: false, minZoom: 3, maxZoom: 6 },
];

/**
 * Dynamic Type cap for text drawn over the map (timeline, legend, FABs,
 * markers). Larger sizes would cover the radar; sheets and screens scale fully.
 */
export const MAP_CHROME_MAX_FONT_SCALE = 1.3;
