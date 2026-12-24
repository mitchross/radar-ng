import type { Level2Frame } from "../../../web/src/shared/level2";

export interface RadarFrame {
  time: number; // Unix epoch seconds
  /** ISO timestamp string used as the tile-server path segment. */
  path: string;
  /** Valid time stays separate because immutable model paths include run_id. */
  timestamp: string;
  /**
   * Optional source layer. Only set on merged radar timelines so the
   * overlay knows which subtree to pull from (past=radar, nowcast=nowcast,
   * future=radar-hrrr, then radar-gfs to 72 h). Omitted on single-source timelines.
   */
  source?:
    | "radar"
    | "nowcast"
    | "radar-hrrr"
    | "radar-gfs"
    | "temperature-gfs"
    | "wind-gfs"
    | "cloud-gfs"
    | "radar-na"
    | "precip-sat"
    | "radar-composite"
    | "hail-size"
    | "rotation-track"
    | "echo-top"
    | "precip-24h";
  /** Replay only: no layer frame within the staleness cap, so draw nothing. */
  gap?: boolean;
  /** Close-up timeline only: the Level II sweep drawn over this MRMS frame. */
  level2?: Level2Frame;
  kind?: "observation" | "nowcast" | "model_guidance";
  issuedAt?: string;
  leadMinutes?: number;
  spatialResolutionKm?: number;
  minZoom?: number;
  maxZoom?: number;
}

// --- Open-Meteo API ---

/**
 * Open-Meteo returns `null` for any value a model doesn't provide (e.g. hours
 * past a model's horizon). Types say so, so the UI must render "—" instead of
 * inventing 0° or clear skies.
 */
type Maybe = number | null;

export interface OpenMeteoResponse {
  latitude: number;
  longitude: number;
  /** Seconds east of UTC at the location; every time string below is wall time in that zone with no offset. */
  utc_offset_seconds?: number;
  /** IANA zone at the location ("America/Detroit"); the server asks Open-Meteo for `timezone=auto`. */
  timezone?: string;
  current: {
    time: string;
    temperature_2m: Maybe;
    relative_humidity_2m: Maybe;
    apparent_temperature: Maybe;
    weather_code: Maybe;
    wind_speed_10m: Maybe;
    wind_direction_10m: Maybe;
    wind_gusts_10m: Maybe;
    dew_point_2m: Maybe;
    surface_pressure: Maybe;
  };
  /** Optional units block returned by Open-Meteo. */
  hourly_units?: {
    snowfall?: string;
    precipitation?: string;
  };
  hourly: {
    time: string[];
    temperature_2m: Maybe[];
    apparent_temperature?: Maybe[];
    precipitation_probability: Maybe[];
    precipitation: Maybe[];
    weather_code: Maybe[];
    wind_speed_10m: Maybe[];
    wind_gusts_10m?: Maybe[];
    snowfall?: Maybe[];
    relative_humidity_2m?: Maybe[];
    visibility?: Maybe[];
    cloud_cover?: Maybe[];
  };
  daily: {
    time: string[];
    temperature_2m_max: Maybe[];
    temperature_2m_min: Maybe[];
    weather_code: Maybe[];
    precipitation_sum: Maybe[];
    precipitation_probability_max: Maybe[];
    uv_index_max: Maybe[];
    sunrise: (string | null)[];
    sunset: (string | null)[];
  };
  minutely_15?: {
    time: string[];
    precipitation: Maybe[];
    precipitation_probability?: Maybe[];
  };
}

export type { RadarNowcastPoint, NowcastSkillHeadline, RadarNowcastResponse } from "../../../web/src/shared/nowcastTypes";

// --- NWS Alerts API ---

export interface NWSAlertCollection {
  type: "FeatureCollection";
  features: NWSAlert[];
}

export interface NWSAlert {
  id: string;
  type: "Feature";
  geometry: {
    type: "Polygon";
    coordinates: number[][][];
  } | null;
  properties: {
    id: string;
    event: string;
    headline: string | null;
    description: string;
    instruction: string | null;
    severity: "Extreme" | "Severe" | "Moderate" | "Minor" | "Unknown";
    urgency: "Immediate" | "Expected" | "Future" | "Past" | "Unknown";
    onset: string | null;
    effective: string;
    expires: string;
    ends: string | null;
    areaDesc: string;
    senderName: string | null;
    sent?: string;
    status?: string;
    messageType?: string;
    parameters?: Record<string, string[]>;
    references?: { identifier: string }[];
  };
}

// --- App State ---

export type TemperatureUnit = "fahrenheit" | "celsius";
export type WindUnit = "mph" | "kmh";
export type MapStyle = "light" | "dark" | "satellite";
export type Palette = "classic" | "vivid" | "muted";

// --- Self-Hosted Tile Server ---

export interface SelfHostedManifest {
  schema_version?: number;
  layers: Record<string, {
    timestamps: string[];
    frames?: {
      timestamp: string;
      path: string;
      source?: string;
      kind?: "observation" | "nowcast" | "model_guidance";
      issued_at?: string;
      lead_minutes?: number;
      spatial_resolution_km?: number;
      min_zoom?: number;
      max_zoom?: number;
      palettes?: string[];
    }[];
    latest?: string;
    title?: string;
    kind?: string;
    min_zoom?: number;
    max_zoom?: number;
    complete?: boolean;
    /** Packed data tiles (docs/reference/packed-tiles.md); read through lib/packed parsePackedMeta. */
    packed?: unknown;
    /** MRMS layers: frames are colored by precipitation type (rain, snow, mix). */
    precip_type?: boolean;
    /** The `/api/palettes` color key that colors this layer; older servers omit it. */
    palette_key?: string;
  }>;
  /** Unused by this app; still sent for builds that require it. */
  tile_url_template?: string;
  updated_at: string;
}

export interface StormPrefetchBBox {
  lead_minutes: 0 | 5 | 10;
  bbox: [number, number, number, number];
  layer: "radar" | "nowcast" | null;
  timestamp: string | null;
  zoom: number;
  style_url: string | null;
  tile_urls: string[];
}

export interface StormPrefetchPlan {
  plan_id: string | null;
  storm_cell_id: number | null;
  generated_at?: number;
  tracking_vector?: {
    east_kmh: number;
    north_kmh: number;
    speed_kmh: number;
    bearing_deg: number;
  };
  bboxes: StormPrefetchBBox[];
  tile_urls: string[];
}

// --- Layers ---

export type LayerType =
  | "radar"
  | "radar-na"
  | "precip-sat"
  | "radar-composite"
  | "radar-hrrr"
  | "temperature"
  | "feels-like"
  | "dewpoint"
  | "wind"
  | "cape"
  | "precip-type"
  | "precip-accum"
  | "precip-24h"
  | "cloud"
  | "uv"
  | "air-quality"
  | "ozone"
  | "hail-size"
  | "rotation-track"
  | "echo-top"
  | "snowfall-forecast"
  | "ice-forecast"
  | "snow-depth"
  | "snowfall-24h"
  | "nice-day"
  | "temp-anomaly"
  | "stargazing"
  | "snow-chance-1"
  | "snow-chance-4"
  | "snow-chance-8";

export interface LayerConfig {
  id: LayerType;
  label: string;
  icon: string;
  isFillLayer: boolean;
  defaultVisible: boolean;
  minZoom: number;
  maxZoom: number;
}
