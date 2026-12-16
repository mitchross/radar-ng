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
  name: "North America Radar",
  shortName: "NA Radar",
  credit: "ECCC GeoMet 1 km",
  minZoom: 2,
  maxZoom: 9,
  summary: "Live 1 km Canadian & North American composite radar every 6 min",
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
