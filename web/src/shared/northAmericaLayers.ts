/**
 * Continental North America layers (`radar-na` via ECCC GeoMet WMS, `precip-sat` via NASA GIBS IMERG)
 * and shared min-zoom / URL rules across web and mobile.
 */

export interface NorthAmericaLayerSpec {
  readonly id: "radar-na" | "precip-sat";
  readonly name: string;
  readonly shortName: string;
  readonly credit: string;
  readonly minZoom: number;
  readonly maxZoom: number;
  readonly summary: string;
}

export const RADAR_NA_LAYER: NorthAmericaLayerSpec = {
  id: "radar-na",
  name: "Canada Radar",
  shortName: "Canada Radar",
  credit: "ECCC GeoMet 1 km",
  minZoom: 2,
  maxZoom: 9,
  summary: "Reaches farther north than the main radar. Rain and snow share one color scale, and there is no forecast.",
};

export const PRECIP_SAT_LAYER: NorthAmericaLayerSpec = {
  id: "precip-sat",
  name: "Satellite Precip",
  shortName: "Sat Precip",
  credit: "NASA GIBS IMERG",
  minZoom: 2,
  maxZoom: 6,
  summary: "Global 30-min satellite rain & snow rate covering Canada, US, Mexico & Caribbean",
};

export const NORTH_AMERICA_LAYERS: readonly NorthAmericaLayerSpec[] = [
  RADAR_NA_LAYER,
  PRECIP_SAT_LAYER,
];

/** True when a layer uses palette-free `/tiles/{layer}/{path}/{z}/{x}/{y}.png` proxy routes. */
export function isNoPaletteProxyLayer(layer: string): boolean {
  return layer === RADAR_NA_LAYER.id || layer === PRECIP_SAT_LAYER.id;
}

const GFS_Z3_SOURCES = new Set([
  "radar-gfs",
  "temperature-gfs",
  "wind-gfs",
  "cloud-gfs",
]);

const CONUS_Z3_LAYERS = new Set([
  "snowfall-forecast",
  "ice-forecast",
  "snow-depth",
  "snowfall-24h",
  "temp-anomaly",
  "snow-chance-1",
  "snow-chance-4",
  "snow-chance-8",
]);

/** Minimum zoom level rendered cleanly by a given layer/source without hitting empty/404 zooms. */
export function layerMinZoom(layer: string, source?: string): number {
  if (layer === RADAR_NA_LAYER.id || source === RADAR_NA_LAYER.id || source === "eccc-radar") {
    return RADAR_NA_LAYER.minZoom;
  }
  if (layer === PRECIP_SAT_LAYER.id || source === PRECIP_SAT_LAYER.id || source === "nasa-imerg") {
    return PRECIP_SAT_LAYER.minZoom;
  }
  if (GFS_Z3_SOURCES.has(layer) || (source && GFS_Z3_SOURCES.has(source))) {
    return 3;
  }
  if (CONUS_Z3_LAYERS.has(layer)) {
    return 3;
  }
  return 4;
}

/**
 * Geographic bounds [west, south, east, north] matching the self-hosted North America + Caribbean
 * basemap extract (`-170,7,-50,72`). Clamping the map here prevents users from panning into empty
 * ocean/void tiles where no basemap or weather layers exist.
 */
export const COVERAGE_BOUNDS: readonly [number, number, number, number] = [-170, 7, -50, 72];

/** True when (lat, lon) lies inside the basemap/weather coverage box. */
export function isWithinCoverageBounds(
  lat: number,
  lon: number,
  bounds: readonly [number, number, number, number] = COVERAGE_BOUNDS,
): boolean {
  const [west, south, east, north] = bounds;
  return Number.isFinite(lat) && Number.isFinite(lon) && lon >= west && lon <= east && lat >= south && lat <= north;
}

/**
 * Strip a `#map=zoom/lat/lon[...]` hash parameter if its center is invalid or outside coverage,
 * preserving any other hash parameters so a stale out-of-bounds URL does not trap the user in a blank map.
 */
export function sanitizeMapHash(
  hash: string,
  bounds: readonly [number, number, number, number] = COVERAGE_BOUNDS,
): string {
  const raw = hash.startsWith("#") ? hash.slice(1) : hash;
  if (!raw) return hash;
  const parts = raw.split("&");
  let changed = false;
  const kept = parts.filter((part) => {
    const eq = part.indexOf("=");
    if (eq === -1 || part.slice(0, eq) !== "map") return true;
    const fields = part.slice(eq + 1).split("/");
    const zoom = Number(fields[0]);
    const lat = Number(fields[1]);
    const lon = Number(fields[2]);
    if (fields.length >= 3 && Number.isFinite(zoom) && isWithinCoverageBounds(lat, lon, bounds)) {
      return true;
    }
    changed = true;
    return false;
  });
  if (!changed) return hash;
  return kept.length > 0 ? `#${kept.join("&")}` : "";
}
