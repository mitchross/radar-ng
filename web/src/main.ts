import "./crashReporting";
import { compareStormModels, weekAhead, weatherAhead, stormOutlooks, type Signal, type StormModelComparisonInput } from "./shared/weatherAhead";
import { buildDayDetail } from "./shared/dayDetail";
import { alertBounds, alertEndSummary, alertSeverityTone, parseNwsDescription } from "./shared/alertDetail";
import { loadOutlooks, pointOutlookHtml } from "./outlookReadout";
import * as maplibregl from "maplibre-gl";
import type { Map as MLMap, StyleSpecification } from "maplibre-gl";
// MapLibre picks its worker file by name at runtime, which a bundler can't
// follow; importing it explicitly bundles the worker (and its shared chunk).
import workerUrl from "maplibre-gl/dist/maplibre-gl-worker.mjs?worker&url";
import "maplibre-gl/dist/maplibre-gl.css";
import "./style.css";
import { timedFetch, timings } from "./timings";
import { ANALYTICS_AVAILABLE, analyticsEnabled, initAnalytics, setAnalyticsEnabled, startReplay, track } from "./analytics";
import { buildFrames, forecastJumps, lessCertain, modelDetail, forecastLine, forecastTitle, hourFrames, isForecastSource, longZoomLabel, nowIndex, offsetLabel, playbackSequence, refreshKeepTime, sameFrames, type Frame, type Manifest, type Zoom } from "./frames";
import { escapeHtml } from "./html";
import { createMapOrFallback } from "./mapInit";
import { bannerHtml, fetchReplayCatalogue, fetchReplayManifest, fetchReplayWarnings, pickerHtml } from "./replay";
import type { ReplayCase } from "./shared/replayApi";
import type { ReplayWarningHistory } from "./shared/replayWarnings";
import {
  fullCaseSequence, isReplaySource, lookaheadPositions, LIVE_SOURCE, REPLAY_LAYERS, REPLAY_PALETTE, replayFrameNote, replayClockLabel, replayFrames,
  replayTileUrl, replayTimeLabel, replayWarningCollection, replayWarningCopy, replayWarningKey, sourceKey, SourceGuard, type ReplayManifest, type SourceContext,
} from "./shared/replaySource";
import { compass, describeFeature, incomingStorm, OVERLAYS, Overlays, WARNING_COLORS, type OverlayId } from "./overlays";
import { LEGEND_TICKS, PALETTES, RADAR_LEGEND_TOP, radarLegendGradient, typeRamps, type PaletteId } from "./palettes";
import { parsePackedMeta } from "./shared/packed";
import { fetchServerPalettes, layerLegend, uvCategory } from "./layerLegends";
import type { ServerPalettes } from "./shared/serverPalettes";
import {
  aqiLabel,
  conditionOf,
  describeDbz,
  fetchAlerts,
  fetchForecast,
  fetchForecastComparison,
  fetchMarine,
  fetchTides,
  fetchAltitude,
  fetchIsobars,
  fetchArchiveTimes,
  explainAlert,
  fetchBriefing,
  fetchManifest,
  json as weatherJson,
  forecastHourLabel,
  iconSvg,
  readPoint,
  reversePlace,
  searchPlaces,
  usAqiFromPm25,
  type Alert,
  type Forecast,
  type ForecastComparison,
  type Place,
} from "./weather";
import {
  DEFAULT_FORECAST_MODEL,
  COMPARE_LOADING,
  COMPARE_TITLE,
  COMPARE_UNAVAILABLE,
  FORECAST_MODELS,
  FORECAST_SOURCE_TITLE,
  MAX_DAILY_FORECAST_DAYS,
  MODEL_GUIDE,
  MODEL_GUIDE_LINK,
  compareHeader,
  forecastAgreement,
  forecastModelCaption,
  forecastModelSpec,
  parseForecastModel,
  type ForecastModelId,
} from "./shared/forecastModels";
import { FRAME_SOURCE_SUFFIX, FRAME_SOURCE_TITLE } from "./shared/frameWords";
import {
  compassDirection,
  formatTideTime,
  normalizeTideCurve,
  seaStateLabel,
  type MarineResponse,
  type TideResponse,
} from "./shared/marine";
import {
  archiveDateBounds,
  formatAltitudeFt,
  type AltitudeResponse,
  type ArchiveFrame,
  type ArchiveKind,
} from "./shared/windyExtras";
import { WindLayer } from "./wind";
import { SatelliteLayer } from "./satellite";
import { forecastTimeMs, isNightAt } from "./shared/forecastTime";
import { wallClock } from "./shared/forecastTime";
import { niceDayCardHtml } from "./niceDayCard";
import { formatSnowBarReadout, snowSpotCardHtml, snowSpotSkeletonHtml } from "./snowSpotCard";
import { ByteCappedCache, parseSnowSpot, snowCardShows, snowLikely, snowSpotPath, snowSpotView, type SnowBar, type SnowSpot } from "./shared/snowSpot";
import { whiteChristmasCardHtml } from "./whiteChristmasCard";
import type { FeatureCollection } from "geojson";
import { inWhiteChristmasSeason, parseNearestStation, WHITE_CHRISTMAS_STATIONS_PATH, whiteChristmasPath, type WhiteChristmasStation } from "./shared/whiteChristmas";
import { TORNADO_EF_STOPS, TORNADO_FILTER_OPTIONS, tornadoHistoryPath, type TornadoHistoryResponse } from "./shared/tornadoHistory";
import { ARCHIVE_HINT, SATELLITE_HINT, satelliteFrames } from "./shared/satellite";
import { PackedRadarLayer, type PackedFrameRef } from "./packed/layer";
import { interpolateNowcast, nextHourHeadline, nowcastVerdict } from "./nowcast";
import { CONDITION_HEADLINES, conditionGradient, getCumulusCondition } from "./shared/conditions";
import { describeNowcastSkill } from "./shared/nowcastSkill";
import { SEVERE_CREDIT, SEVERE_LAYERS, formatSevereReading, severeLayer } from "./shared/severe";
import { WINTER_EMPTY_HINT, WINTER_LAYERS, formatWinterReading, winterAsOf, winterLayer, winterPickerRows, winterRowChips, winterSheetHint } from "./shared/winterLayers";
import { NICE_DAY_LAYER, formatNiceDayReading, niceDayLegend } from "./shared/niceDayLayer";
import {
  COVERAGE_BOUNDS,
  PRECIP_SAT_LAYER,
  RADAR_NA_LAYER,
  isNoPaletteProxyLayer,
  isWithinCoverageBounds,
  layerMinZoom,
  sanitizeMapHash,
} from "./shared/northAmericaLayers";
import { TEMP_NORMAL_LAYER, formatAnomalyReading, inLower48, normalsLine, normalsPath, parseNormals, tempAnomalyLegend, type DayNormals } from "./shared/tempNormal";
import { STARGAZING_LAYER, formatStargazingReading, stargazingLegend } from "./shared/stargazingLayer";
import { RAIN_ALERT_LEAD_OPTIONS, RAIN_START_IN_HR, SNOW_START_IN_HR, winterStart } from "./shared/rainAlerts";
import type { RadarNowcastResponse } from "./shared/nowcastTypes";
import { BrowserRainAlerts } from "./rainAlerts";
import { BrowserStormNotice } from "./stormNotice";
import { BrowserAlertNotifications } from "./alertNotifications";
import { ALERT_PREFERENCES, parseAlertPreference, parseAlertBounds, type AlertBounds } from "./shared/alertLevels";
import { approachCopy, STORM_NOTICE_HINT } from "./shared/stormCone";
import { startPeriodic } from "./refresh";
import { observedFrameTime, radarNoticeCopy, radarStatus } from "./radarStatus";
import { Level2Layer } from "./level2";
import { closeUpAxisLabels, closeUpFrames, closeUpHeader } from "./shared/level2";
import { bootLocationStep, cardAfterGeoError, LOCATION_CARD_COPY, locateClickStep, queryLocationPermission, type LocationCardKind } from "./location";

const rainAlerts = new BrowserRainAlerts();
const stormNotice = new BrowserStormNotice();
const nwsNotifications = new BrowserAlertNotifications(rainAlerts, openNotificationRadar);

function openNotificationRadar(bounds: AlertBounds | null): void {
  toggleSheet(false);
  if (map && bounds) map.fitBounds([[bounds[0], bounds[1]], [bounds[2], bounds[3]]], { padding: 60, maxZoom: 11 });
}

if ("serviceWorker" in navigator) navigator.serviceWorker.addEventListener("message", (event) => {
  if (event.data?.kind === "nws-alert") openNotificationRadar(parseAlertBounds(event.data.bounds));
});
/** iOS Safari exposes Notification only to pages installed on the Home Screen. */
const IOS_BROWSER = /iPhone|iPad|iPod/.test(navigator.userAgent) && !matchMedia("(display-mode: standalone)").matches;

maplibregl.setWorkerUrl(workerUrl);
// Default is 16. Tiles share one HTTP/3 connection, and each costs a ~140 ms tunnel round trip.
maplibregl.setMaxParallelImageRequests(48);
let serverPalettes: ServerPalettes | null = null;
const serverPalettesReady = fetchServerPalettes();
void serverPalettesReady.then((p) => {
  serverPalettes = p;
  renderLegend();
});
void initAnalytics();
window.addEventListener("pagehide", timings.flush);
window.addEventListener("rng:analytics-changed", () => {
  if (!analyticsEnabled()) timings.clear();
});
if (globalThis.PerformanceObserver?.supportedEntryTypes?.includes("paint")) {
  const paints = new PerformanceObserver(entries => {
    const fcp = entries.getEntriesByName("first-contentful-paint")[0];
    if (fcp) {
      timings.record("paint", fcp.startTime);
      paints.disconnect();
    }
  });
  paints.observe({ type: "paint", buffered: true });
}

// ---------- configuration ----------

/** `inSheet` layers are picked in the layers sheet, not the top row. */
const LAYERS: { id: string; name: string; needs: string; inSheet?: boolean }[] = [
  { id: "radar", name: "Radar", needs: "radar" },
  { id: RADAR_NA_LAYER.id, name: RADAR_NA_LAYER.name, needs: RADAR_NA_LAYER.id, inSheet: true },
  { id: PRECIP_SAT_LAYER.id, name: PRECIP_SAT_LAYER.name, needs: PRECIP_SAT_LAYER.id },
  { id: "temperature", name: "Temperature", needs: "temperature" },
  { id: "feels-like", name: "Feels like", needs: "feels-like" },
  { id: "dewpoint", name: "Dew point", needs: "dewpoint" },
  { id: "wind", name: "Wind", needs: "wind" },
  { id: "precip-accum", name: "Rain total", needs: "precip-accum" },
  { id: "precip-24h", name: "Past 24 hr precip", needs: "precip-24h" },
  { id: "cloud", name: "Clouds", needs: "cloud" },
  { id: NICE_DAY_LAYER.id, name: NICE_DAY_LAYER.name, needs: NICE_DAY_LAYER.id },
  { id: TEMP_NORMAL_LAYER.id, name: TEMP_NORMAL_LAYER.name, needs: TEMP_NORMAL_LAYER.id },
  { id: STARGAZING_LAYER.id, name: STARGAZING_LAYER.name, needs: STARGAZING_LAYER.id },
  { id: "uv", name: "UV index", needs: "uv" },
  { id: "air-quality", name: "Air quality", needs: "air-quality" },
  { id: "ozone", name: "Ozone", needs: "ozone" },
];

const MAP_STYLES = {
  light: { name: "Light", url: "/basemap/styles/positron.json" },
  dark: { name: "Dark", url: "/basemap/styles/dark-matter.json" },
  satellite: { name: "Satellite", url: "/basemap/styles/satellite.json" },
} as const;
type MapStyleId = keyof typeof MAP_STYLES;

const PRODUCTS = {
  radar: { name: "Base", hint: "Lowest scan — what's reaching the ground" },
  "radar-composite": { name: "Composite", hint: "Strongest echo in the column — storm tops and hail cores" },
} as const;
type ProductId = keyof typeof PRODUCTS;

const LEGENDS: Record<string, { title: string; stops: [string, string][] }> = {
  "air-quality": { title: "Air quality (PM2.5)", stops: [["Good", "#00c800"], ["Moderate", "#f5d500"], ["Sensitive", "#ff7e00"], ["Unhealthy", "#ff3c00"], ["V. unh.", "#8f3f97"], ["Hazard", "#7e0023"]] },
  ozone: { title: "Ozone", stops: [["Good", "#00c800"], ["Moderate", "#f5d500"], ["Sensitive", "#ff7e00"], ["Unhealthy", "#ff3c00"], ["V. unh.", "#8f3f97"], ["Hazard", "#7e0023"]] },
};

const SPEEDS = [0.5, 1, 2, 4];
const DEFAULT_PLACE: Place = { name: "Grand Rapids", admin1: "Michigan", latitude: 42.9634, longitude: -85.6681 };
const BASE_TICK_MS = 450;
const LOOP_DWELL_MS = 1400;
const FADE_MS = 220;
const PREFETCH_AHEAD = 6;
const MAX_CACHED_FRAMES = 28;
const MANIFEST_POLL_MS = 60_000;
// Forecast matches the API's max-age; NWS alerts change faster.
const FORECAST_REFRESH_MS = 15 * 60_000;
const ALERTS_REFRESH_MS = 5 * 60_000;

// ---------- state ----------

const stored = <T,>(key: string, fallback: T): T => {
  try {
    const v = localStorage.getItem(key);
    return v ? (JSON.parse(v) as T) : fallback;
  } catch {
    return fallback;
  }
};
const store = (key: string, value: unknown) => {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* private mode */
  }
};

const state = {
  place: stored<Place>("rng.place", DEFAULT_PLACE),
  mapStyle: stored<MapStyleId>("rng.mapStyle", "light"),
  layer: stored<string>("rng.layer", "radar"),
  palette: stored<PaletteId>("rng.palette", "classic"),
  /** Flat band colours instead of smooth ramps on the packed (GPU) radar; off by default. */
  steppedBands: stored<boolean>("rng.steppedBands", false),
  product: stored<ProductId>("rng.product", "radar"),
  opacity: stored<number>("rng.opacity", 0.8),
  speed: stored<number>("rng.speed", 1),
  overlays: new Set<OverlayId>(stored<OverlayId[]>("rng.overlays", ["warnings", "storms", "tropical"])),
  wind: stored<boolean>("rng.wind", false),
  satellite: stored<boolean>("rng.satellite", false),
  ai: stored<boolean>("rng.ai", true),
  /** Optional forecast extras (Nice Day/Bonfire, Coming Up, White Christmas, Sky Tonight); off by default. */
  showWeatherExtras: stored<boolean>("rng.showWeatherExtras", false),
  viewMode: stored<"simple" | "advanced">("rng.viewMode", "simple") === "advanced" ? "advanced" as const : "simple" as const,
  alerts: [] as Alert[],
  alertsExpanded: false,
  expandedDayIdx: null as number | null,
  snowBars: [] as SnowBar[],
  forecastModel: parseForecastModel(stored<string>("rng.forecastModel", DEFAULT_FORECAST_MODEL)),
  compareModelsOpen: false,
  modelGuideOpen: false,
  forecastComparison: null as ForecastComparison | null,
  globe3d: stored<boolean>("rng.globe3d", false),
  isobars: stored<boolean>("rng.isobars", false),
  tornadoHistory: stored<boolean>("rng.tornadoHistory", false),
  tornadoMinEf: (() => {
    const v = Number(stored<number>("rng.tornadoMinEf", -1));
    return Number.isInteger(v) && v >= -1 && v <= 5 ? v : -1;
  })(),
  altitudeIndex: 0,
  altitudeData: null as AltitudeResponse | null,
  archiveKind: "radar" as ArchiveKind,
  archiveDate: archiveDateBounds().defaultDate,
  archiveFrames: [] as ArchiveFrame[],
  archiveTemplate: "",
  archiveIndex: 0,
  archiveActive: false,
  zoom: "1h" as Zoom,
  manifest: null as Manifest | null,
  /** Explicit data source: the live feeds, or one pinned replay case revision. */
  source: LIVE_SOURCE as SourceContext,
  replay: null as { case: ReplayCase; manifest: ReplayManifest | null; warnings: ReplayWarningHistory | null; error: string | null } | null,
  /** True until the first manifest poll settles. */
  manifestLoading: true,
  manifestFailed: false,
  frames: [] as Frame[],
  seq: [] as number[],
  pos: 0,
  playing: false,
  timer: 0 as number | undefined,
  forecast: null as Forecast | null,
};
if (!PALETTES[state.palette]) state.palette = "classic";

const nowSec = () => Math.floor(Date.now() / 1000);
/** Switching source aborts every in-flight request of the old source. */
const sourceGuard = new SourceGuard();
const replaying = () => isReplaySource(state.source);
const activeManifest = (): Manifest | null => (replaying() ? ((state.replay?.manifest as Manifest | null) ?? null) : state.manifest);
const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

// ---------- map ----------

async function loadStyle(id: MapStyleId): Promise<StyleSpecification> {
  return timings.measure("style", request => readStyle(id, request));
}

async function readStyle(id: MapStyleId, request: import("./shared/timings").TimedFetch): Promise<StyleSpecification> {
  const res = await request(MAP_STYLES[id].url);
  if (!res.ok) throw new Error(`${MAP_STYLES[id].url}: ${res.status}`);
  const style = (await res.json()) as StyleSpecification & { glyphs?: string; sprite?: string };
  // The bundled styles use server-relative paths; MapLibre needs absolute URLs.
  const abs = (u: string) => (u.startsWith("http") ? u : `${location.origin}${u}`);
  for (const src of Object.values(style.sources) as { tiles?: string[]; url?: string }[]) {
    if (src.tiles) src.tiles = src.tiles.map(abs);
    if (src.url) src.url = abs(src.url);
  }
  // Overlay labels need glyphs; the satellite style ships without any.
  style.glyphs = abs(typeof style.glyphs === "string" ? style.glyphs : "/basemap/fonts/{fontstack}/{range}.pbf");
  if (typeof style.sprite === "string") style.sprite = abs(style.sprite);
  return style;
}

const sanitizedHash = sanitizeMapHash(location.hash);
if (sanitizedHash !== location.hash) {
  history.replaceState(null, "", sanitizedHash || `${location.pathname}${location.search}`);
}

const map: MLMap | null = createMapOrFallback(
  () =>
    new maplibregl.Map({
      container: "map",
      style: { version: 8, sources: {}, layers: [] },
      center: [state.place.longitude, state.place.latitude],
      zoom: 6.5,
      minZoom: 4,
      maxZoom: 11,
      maxBounds: isWithinCoverageBounds(state.place.latitude, state.place.longitude)
        ? [[COVERAGE_BOUNDS[0], COVERAGE_BOUNDS[1]], [COVERAGE_BOUNDS[2], COVERAGE_BOUNDS[3]]]
        : undefined,
      attributionControl: false,
      hash: "map",
    }),
  $("map"),
);
if (!map) document.body.classList.add("no-webgl");
const PHONE = matchMedia("(max-width: 820px)");
const mapCredits = map ? new maplibregl.AttributionControl({ compact: true }) : null;
const mapZoom = map ? new maplibregl.NavigationControl({ showCompass: false }) : null;

const overlays = map ? new Overlays(map, state.overlays) : null;
overlays?.setCanadianWarnings(stored("rng.canadianWarnings", false));
const wind = map ? new WindLayer(map) : null;
/** Packed data tiles (docs/reference/packed-tiles.md); `?raster=1` turns them off. */
const packed = !map || new URLSearchParams(location.search).get("raster") === "1" ? null : new PackedRadarLayer(state.palette, state.opacity, !state.steppedBands);

/** GOES imagery goes under the lowest radar layer (raster frame or packed), else under the labels. */
const satellite = map
  ? new SatelliteLayer(map, state.satellite, () => map.getStyle().layers?.find((l) => l.id.startsWith("wx-") || l.id === packed?.id)?.id ?? radarBeforeId())
  : null;

/** Level II close-up: only while Observed radar is the live layer; everything else is MRMS as before. */
const level2 = map
  ? new Level2Layer(map, {
      palette: () => state.palette,
      active: () => state.layer === "radar" && !replaying(),
      opacity: () => state.opacity,
      beforeId: () => radarBeforeId(),
      changed: () => {
        const was = closeUpOn;
        rebuildFrames(was && level2?.snapshot().view ? currentFrame()?.time : undefined);
        renderLevel2();
      },
    })
  : null;
let closeUpOn = false;

/** True between a style's "style.load" and the next setStyle; overlays can be added only then. */
let styleReady = false;

/** Frames added as raster layers, keyed by tile path; most recently used last. */
const cached = new Map<string, string>();
let shownKey: string | null = null;

function frameKey(f: Frame) {
  return `${sourceKey(state.source)}|${f.source}|${replaying() ? REPLAY_PALETTE : state.palette}|${f.path}`;
}

/** Radar sits under the basemap labels and every vector overlay. */
function radarBeforeId(): string | undefined {
  return map?.getStyle().layers?.find((l) => l.type === "symbol" || l.id.startsWith("ov-"))?.id;
}

/** The packed slot reference for a frame, or null when the frame uses raster tiles. */
function packedRef(f: Frame): PackedFrameRef | null {
  return !replaying() && packed?.covers(f.source, f.timestamp) ? { layer: f.source, timestamp: f.timestamp } : null;
}

function ensurePackedLayer() {
  if (map && !state.globe3d && packed && !packed.failed && !map.getLayer(packed.id)) map.addLayer(packed, radarBeforeId());
}

/** Hands the manifest and the playback order to the packed layer. */
function syncPacked() {
  if (!packed) return;
  // The packed shader only projects Mercator. Let MapLibre draw raster tiles on the globe.
  packed.setManifest(state.globe3d || replaying() ? null : state.manifest);
  packed.setSequence(state.seq.flatMap((i) => packedRef(state.frames[i]) ?? []));
}

function ensureFrame(f: Frame): string {
  const key = frameKey(f);
  const existing = cached.get(key);
  if (existing) {
    cached.delete(key);
    cached.set(key, existing);
    return existing;
  }
  if (!map) return "";
  const id = `wx-${Math.random().toString(36).slice(2, 10)}`;
  const path = f.path.split("/").map(encodeURIComponent).join("/");
  const template = state.replay?.manifest?.tile_url_template;
  const tiles =
    replaying() && template
      ? replayTileUrl(`${location.origin}${template}`, f.source, REPLAY_PALETTE, f.path)
      : isNoPaletteProxyLayer(f.source)
        ? `${location.origin}/tiles/${f.source}/${path}/{z}/{x}/{y}.png`
        : `${location.origin}/tiles/${f.source}/${state.palette}/${path}/{z}/{x}/{y}.png`;
  map.addSource(id, {
    type: "raster",
    tiles: [tiles],
    tileSize: 256,
    minzoom: f.minZoom ?? layerMinZoom(state.layer, f.source),
    maxzoom: f.maxZoom,
  });
  map.addLayer(
    {
      id,
      type: "raster",
      source: id,
      // Opacity 0 still loads tiles: frames ahead of playback prefetch this way.
      paint: {
        "raster-opacity": 0,
        "raster-opacity-transition": { duration: FADE_MS, delay: 0 },
        "raster-fade-duration": 0,
        "raster-resampling": "linear",
      },
    },
    radarBeforeId(),
  );
  cached.set(key, id);
  return id;
}

function evict(keep: Set<string>) {
  if (!map) return;
  for (const [key, id] of cached) {
    if (cached.size <= MAX_CACHED_FRAMES) break;
    if (keep.has(key)) continue;
    map.removeLayer(id);
    map.removeSource(id);
    cached.delete(key);
  }
}

function clearFrames() {
  level2?.clear();
  if (map) {
    for (const id of cached.values()) {
      if (map.getLayer(id)) map.removeLayer(id);
      if (map.getSource(id)) map.removeSource(id);
    }
  }
  cached.clear();
  shownKey = null;
}

function currentFrame(): Frame | undefined {
  return state.frames[state.seq[state.pos]];
}

function showCurrentFrame() {
  renderTimeline();
  syncReplayWarnings();
  if (!map || !styleReady || state.seq.length === 0) return;
  const frame = currentFrame();
  if (!frame) return;
  timings.mark("source");
  overlays?.setFrameTime(frame.time);
  ensurePackedLayer();
  const keep = new Set<string>();
  for (const at of lookaheadPositions(state.pos, state.seq.length, PREFETCH_AHEAD)) {
    const f = state.frames[state.seq[at]];
    if (f && !f.gap && !packedRef(f)) {
      ensureFrame(f);
      keep.add(frameKey(f));
    }
  }
  const ref = packedRef(frame);
  packed?.setFrame(ref);
  const key = ref || frame.gap ? null : frameKey(frame);
  if (key) map.setPaintProperty(cached.get(key)!, "raster-opacity", state.opacity);
  if (shownKey && shownKey !== key) {
    const prev = cached.get(shownKey);
    if (prev && map.getLayer(prev)) map.setPaintProperty(prev, "raster-opacity", 0);
  }
  shownKey = key;
  evict(keep);
  level2?.sync();
  level2?.show(currentFrame()?.level2 ?? null);
  renderLevel2();
  syncSatellite();
  if (wind?.enabled && !replaying()) void syncWind();
}

/** The satellite frame for the playhead, with the next PREFETCH_AHEAD timeline frames preloading. */
function syncSatellite() {
  const frame = currentFrame();
  if (!styleReady || !frame || !satellite?.enabled || replaying()) return;
  const ahead = Array.from({ length: PREFETCH_AHEAD }, (_, k) => state.frames[state.seq[(state.pos + k + 1) % state.seq.length]]?.time ?? frame.time);
  satellite.show(frame.time, ahead);
}

function nextFrameReady(): boolean {
  if (!map) return true;
  const f = state.frames[state.seq[(state.pos + 1) % state.seq.length]];
  if (f?.gap) return true;
  if (f && !replaying() && satellite && !satellite.isReady(f.time)) return false;
  const ref = f && packedRef(f);
  if (ref) return packed!.isFrameReady(ref);
  const id = f && cached.get(frameKey(f));
  return !id || map.isSourceLoaded(id);
}

let styleSeq = 0;

async function applyMapStyle(id: MapStyleId) {
  const seq = ++styleSeq;
  state.mapStyle = id;
  store("rng.mapStyle", id);
  document.documentElement.dataset.map = id;
  if (!map) {
    renderChips();
    return;
  }
  let style: StyleSpecification;
  try {
    style = await loadStyle(id);
  } catch (err) {
    if (seq !== styleSeq) return;
    console.error(err);
    toast("Couldn't load the map style");
    return;
  }
  if (seq !== styleSeq) return;
  clearFrames();
  satellite?.clear();
  styleReady = false;
  // The persistent "style.load" handler re-adds the frames on the new style.
  map.setStyle(style);
  renderChips();
}

let placeMarker: maplibregl.Marker | null = null;
function addPlaceMarker() {
  placeMarker?.remove();
  if (!map) return;
  const el = document.createElement("div");
  el.className = "place-dot";
  placeMarker = new maplibregl.Marker({ element: el }).setLngLat([state.place.longitude, state.place.latitude]).addTo(map);
}

// ---------- frames & playback ----------

/** The case layer on screen: composite is the radar layer's second product. */
const replayLayer = () => (state.layer === "radar" && state.product === "radar-composite" ? "radar-composite" : state.layer);

/** Live frames: the normal MRMS timeline, or the last six Level II sweeps over their MRMS frames. */
function liveTimeline(manifest: Manifest, now: number): { frames: Frame[]; seq: number[]; closeUp: boolean } {
  const base = buildFrames(manifest, state.layer, now, state.product);
  const view = state.layer === "radar" ? (level2?.snapshot().view ?? null) : null;
  if (view) {
    const observed = base.filter((f) => !isForecastSource(f.source) && f.time <= now);
    const frames = closeUpFrames(view, observed).map((c): Frame =>
      c.gap
        ? { time: c.time, timestamp: c.level2.timestamp, path: "", source: "radar", maxZoom: 7, gap: true, level2: c.level2 }
        : { ...observed[c.mrmsIndex], time: c.time, level2: c.level2 },
    );
    return { frames, seq: frames.map((_, i) => i), closeUp: true };
  }
  return { frames: base, seq: playbackSequence(base, state.zoom, now), closeUp: false };
}

function rebuildFrames(keepTime?: number) {
  const inReplay = replaying();
  if (inReplay ? !state.replay?.manifest : !state.manifest) return;
  const now = nowSec();
  if (inReplay) {
    state.frames = replayFrames(state.replay!.manifest!, replayLayer());
    state.seq = fullCaseSequence(state.frames.length);
    closeUpOn = false;
  } else {
    const t = liveTimeline(state.manifest!, now);
    state.frames = t.frames;
    state.seq = t.seq;
    closeUpOn = t.closeUp;
  }
  document.body.classList.toggle("closeup", closeUpOn);
  const newest = closeUpOn ? state.frames[state.frames.length - 1]?.time : state.frames[nowIndex(state.frames, now)]?.time;
  const target = keepTime ?? (inReplay ? state.frames[0]?.time : newest);
  let best = 0;
  state.seq.forEach((idx, p) => {
    if (Math.abs(state.frames[idx].time - (target ?? now)) < Math.abs(state.frames[state.seq[best]].time - (target ?? now))) best = p;
  });
  state.pos = best;
  syncPacked();
  const slider = $<HTMLInputElement>("slider");
  slider.max = String(Math.max(0, state.seq.length - 1));
  $<HTMLButtonElement>("play").disabled = state.seq.length < 2;
  $("zoom").hidden = hourFrames(state.frames, now).length < 2;
  renderLegend();
  renderAxis();
  showCurrentFrame();
}

function setBounded<K, V>(map: Map<K, V>, key: K, val: V, max = 64) {
  if (!map.has(key) && map.size >= max) {
    const oldest = map.keys().next().value;
    if (oldest !== undefined) map.delete(oldest);
  }
  map.set(key, val);
}

function scheduleTick(delay: number, waited = 0) {
  window.clearTimeout(state.timer);
  if (!state.playing || document.visibilityState === "hidden") return;
  state.timer = window.setTimeout(() => {
    if (!state.playing || document.visibilityState === "hidden") return;
    // Hold on a frame whose tiles are still loading (up to ~1.5 s) instead of flashing an empty map.
    if (!nextFrameReady() && waited < 1500) return scheduleTick(100, waited + 100);
    state.pos = (state.pos + 1) % state.seq.length;
    showCurrentFrame();
    const atEnd = state.pos === state.seq.length - 1;
    scheduleTick(atEnd ? LOOP_DWELL_MS : BASE_TICK_MS / state.speed);
  }, delay);
}

document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "hidden") {
    window.clearTimeout(state.timer);
  } else if (state.playing) {
    scheduleTick(BASE_TICK_MS / state.speed);
  }
});

function setPlaying(on: boolean) {
  state.playing = on && state.seq.length > 1;
  window.clearTimeout(state.timer);
  if (state.playing) scheduleTick(BASE_TICK_MS / state.speed);
  $("play").setAttribute("aria-label", state.playing ? "Pause radar animation" : "Play radar animation");
  $("play-icon").innerHTML = state.playing
    ? '<path d="M7 5h4v14H7zM13 5h4v14h-4z" fill="currentColor"/>'
    : '<path d="M8 5v14l11-7z" fill="currentColor"/>';
}

async function refreshManifest() {
  if (replaying()) return;
  const ticket = sourceGuard.ticket();
  try {
    const keepTime = refreshKeepTime(currentFrame(), latestObserved(), state.playing);
    const hadManifest = state.manifest !== null;
    const chipsBefore = availabilityKey();
    const fresh = await fetchManifest(ticket.signal);
    if (!ticket.current()) return;
    state.manifest = fresh;
    state.manifestFailed = false;
    satellite?.setFrames(satelliteFrames(state.manifest));
    // renderChips also rebuilds the open settings sheet, so skip it unless availability changed.
    if (!hadManifest || availabilityKey() !== chipsBefore) renderChips();
    if (!LAYERS.some((l) => l.id === state.layer && layerAvailable(l.needs)) && !((severeLayer(state.layer) || winterLayer(state.layer)) && layerAvailable(state.layer))) state.layer = "radar";
    const now = nowSec();
    const { frames, seq } = liveTimeline(state.manifest, now);
    if (hadManifest && sameFrames(state.frames, frames) && seq.length === state.seq.length && seq.every((v, i) => v === state.seq[i])) {
      // Packed bucket versions change while the frame list stays the same.
      syncPacked();
      syncSatellite();
      renderAxis();
    } else rebuildFrames(keepTime);
  } catch (err) {
    if (!ticket.current()) return;
    state.manifestFailed = true;
    console.error(err);
  } finally {
    state.manifestLoading = false;
    renderRadarStatus();
  }
}

let noticeKey = "";

/** The freshness chip and, when the chip alone can't explain it, the notice with Retry. */
function renderRadarStatus() {
  if (replaying()) {
    $("live").hidden = true;
    $("radar-notice").hidden = true;
    return;
  }
  const status = radarStatus({
    frameTimeSeconds: observedFrameTime(state.manifest, nowSec()),
    refreshFailed: state.manifestFailed,
    loading: state.manifestLoading,
  });
  const chip = $("live");
  chip.hidden = false;
  chip.dataset.tone = status.tone;
  chip.textContent = status.label;
  chip.setAttribute("aria-label", status.accessibilityLabel);
  const notice = $("radar-notice");
  // The boot error card already explains a dead API.
  const copy = $("boot-error").hidden ? radarNoticeCopy(status, state.frames.length > 0) : null;
  notice.hidden = !copy;
  const key = copy ? `${copy.title}|${copy.retry}` : "";
  if (!copy || key === noticeKey) return;
  noticeKey = key;
  notice.setAttribute("role", copy.retry ? "alert" : "status");
  notice.innerHTML =
    `<span class="${copy.retry ? "mark" : "spinner"}" aria-hidden="true"></span>` +
    `<div><b>${escapeHtml(copy.title)}</b><p>${escapeHtml(copy.message)}</p></div>` +
    (copy.retry ? `<button id="radar-retry" class="retry" aria-label="Retry loading radar">Retry</button>` : "");
}

/** The layers and products the chips and sheet offer. */
function availabilityKey(): string {
  return [...LAYERS.map((l) => l.needs), ...SEVERE_LAYERS.map((l) => l.id), ...WINTER_LAYERS.map((l) => l.id), "radar-composite", "satellite"].filter(layerAvailable).join();
}

function layerAvailable(key: string) {
  if (replaying() && !(REPLAY_LAYERS as readonly string[]).includes(key)) return false;
  const layer = activeManifest()?.layers[key];
  return Boolean(layer && ((layer.frames?.length ?? 0) > 0 || (layer.timestamps?.length ?? 0) > 0));
}

// ---------- wind ----------

/** The HRRR wind hour for the shown frame; the API falls back to its newest grid. */
function windTimestamp(): string | null {
  const frames = state.manifest?.layers.wind?.frames ?? [];
  const at = (currentFrame()?.time ?? nowSec()) * 1000;
  let best: string | null = null;
  let gap = Infinity;
  for (const f of frames) {
    const g = Math.abs(Date.parse(f.timestamp) - at);
    if (g < gap) [best, gap] = [f.timestamp, g];
  }
  return best;
}

async function syncWind() {
  if (!wind) return;
  const ok = await wind.load(windTimestamp());
  if (!ok && wind.enabled) {
    wind.setEnabled(false);
    state.wind = false;
    renderSheet();
    toast("Wind flow needs the wind forecast, and the server isn't loading it yet");
  }
}

// ---------- rendering: timeline, legend, chips, sheet ----------

const timeFormat = () => new Intl.DateTimeFormat(undefined, { weekday: PHONE.matches ? "short" : "long", hour: "numeric", minute: "2-digit" });
let TIME_FMT = timeFormat();
const SOURCE_SUFFIX = FRAME_SOURCE_SUFFIX;
const SOURCE_TITLE = FRAME_SOURCE_TITLE;

function latestObserved(): Frame | undefined {
  for (let i = state.frames.length - 1; i >= 0; i--) {
    const f = state.frames[i];
    if (!isForecastSource(f.source) && f.time <= nowSec()) return f;
  }
  return undefined;
}

function renderTimeline() {
  const frame = currentFrame();
  $("live").classList.toggle("forecast-frame", !!frame && frame.time > nowSec());
  const slider = $<HTMLInputElement>("slider");
  slider.value = String(state.pos);
  if (replaying()) return renderReplayTimeline(frame, slider);
  if (!frame) {
    $("frame-title").textContent = "No frames yet";
    return;
  }
  if (closeUpOn && frame.level2) {
    const h = closeUpHeader(frame);
    $("frame-title").textContent = h.title;
    $("frame-time").textContent = h.note ? `${h.dateLabel} · ${h.note}` : h.dateLabel;
    slider.setAttribute("aria-valuetext", h.note ? `${h.dateLabel}, ${h.note}` : h.dateLabel);
    return;
  }
  const label = offsetLabel(frame.time, nowSec());
  const mode = label === "Now" ? "Now" : `${frame.time > nowSec() ? "Forecast" : "Past"} ${label}`;
  const detail = modelDetail(frame.source, frame.spatialResolutionKm, frame.time, state.frames[state.seq[state.pos - 1]]?.time);
  const source = detail || forecastLine(frame.source, frame.time, nowSec()) || "";
  const layerName = LAYERS.find((l) => l.id === state.layer)?.name ?? severeLayer(state.layer)?.name ?? winterLayer(state.layer)?.name ?? "Radar";
  const guidance = detail && lessCertain(frame.source, frame.time, nowSec()) ? " · less certain" : "";
  $("frame-title").textContent = `${layerName} · ${mode}${guidance}`;
  $("frame-time").textContent = `${TIME_FMT.format(new Date(frame.time * 1000))}${source ? ` · ${source}` : SOURCE_SUFFIX[frame.source] ?? ""}`;
  slider.setAttribute("aria-valuetext", `${mode}${guidance}, ${TIME_FMT.format(new Date(frame.time * 1000))} ${source}`);
}

function renderAxis() {
  if (replaying()) return renderReplayAxis();
  const n = state.seq.length;
  const now = nowSec();
  if (closeUpOn) {
    $("track-segments").innerHTML = n ? `<span class="past" style="left:0;width:100%"></span>` : "";
    $("axis").innerHTML = closeUpAxisLabels(state.seq.map((i) => state.frames[i].time)).map((l) => `<span>${escapeHtml(l)}</span>`).join("");
    return;
  }
  const last = Math.max(1, n - 1);
  const pct = (p: number) => `${(p / last) * 100}%`;
  const lastAtOrBefore = (sec: number) => {
    let p = -1;
    while (p + 1 < n && state.frames[state.seq[p + 1]].time <= sec) p++;
    return p;
  };
  const nowP = Math.max(0, lastAtOrBefore(now));
  const ncP = Math.max(nowP, lastAtOrBefore(now + 3600));
  const gfsAt = state.seq.findIndex((i) => state.frames[i].source === "radar-gfs");
  const longP = gfsAt < 0 ? last : Math.max(ncP, gfsAt - 1);
  $("track-segments").innerHTML = n
    ? `<span class="past" style="left:0;width:${pct(nowP)}"></span>` +
      `<span class="nowcast" style="left:${pct(nowP)};width:calc(${pct(ncP)} - ${pct(nowP)})"></span>` +
      `<span class="model" style="left:${pct(ncP)};width:calc(${pct(longP)} - ${pct(ncP)})"></span>` +
      (gfsAt < 0 ? "" : `<span class="model long" style="left:${pct(longP)};right:0"></span>`) +
      `<span class="now-marker" style="left:${pct(nowP)}"></span>`
    : "";
  const long = document.querySelector<HTMLButtonElement>('#zoom button[data-zoom="48h"]');
  if (long) long.textContent = longZoomLabel(state.frames, now);
  const jumps = state.layer === "radar" && state.zoom === "48h" ? forecastJumps(state.frames, state.seq, now) : [];
  if (jumps.length) {
    $("axis").innerHTML = jumps.map(({ pos, label }) =>
      `<button data-pos="${pos}" aria-label="Jump to ${label}">${label}</button>`).join("");
    return;
  }
  $("axis").innerHTML = n
    ? [0, 0.25, 0.5, 0.75, 1]
        .map((f) => {
          const l = offsetLabel(state.frames[state.seq[Math.round(f * (n - 1))]].time, now);
          return `<span class="${l === "Now" ? "now-label" : ""}">${l}</span>`;
        })
        .join("")
    : "";
}

/** The one-line hint and source credit under a severe layer's legend; empty for other layers. */
function severeNote(layer: string): string {
  const info = severeLayer(layer);
  if (info) return `<div class="legend-note">${escapeHtml(info.hint)} · ${SEVERE_CREDIT}</div>`;
  const winter = winterLayer(layer);
  if (!winter) return "";
  const asOf = winterAsOf(layer, currentFrame()?.timestamp);
  return `<div class="legend-note">${asOf ? `${asOf} · ` : ""}${escapeHtml(winter.hint)} · ${winter.credit}</div>`;
}

/**
 * True when the active layer is drawn with smooth ramps: the setting is on and the packed GPU layer
 * draws it. Server PNG rasters (replay, `?raster=1`, Level II, layers without packed tiles) are stepped.
 */
function smoothLegend(): boolean {
  if (state.globe3d || state.steppedBands || !packed || packed.failed || replaying()) return false;
  if (state.layer === "radar" && closeUpOn) return false;
  const layer = state.layer === "radar" ? (state.product === "radar-composite" ? "radar-composite" : "radar") : state.layer;
  return Boolean(parsePackedMeta(activeManifest()?.layers[layer]?.packed));
}

let tornadoAbort: AbortController | null = null;
let tornadoLastUrl = "";
let tornadoMeta: { totalMatched: number; shown: number; truncated: boolean } | null = null;

function tornadoLegendHtml(): string {
  if (!state.tornadoHistory || replaying()) return "";
  return (
    `<div class="tornado-legend" aria-label="Historical tornado rating scale">` +
    `<div class="legend-title">Tornado tracks (1950–2025)</div>` +
    `<div class="tornado-legend-grid">${TORNADO_EF_STOPS.map(
      (s) => `<span class="tornado-legend-item"><i style="background:${s.color}"></i>${s.label}</span>`,
    ).join("")}</div>` +
    `<div class="legend-note">NOAA/NWS SPC${tornadoMeta ? ` · ${tornadoMeta.shown.toLocaleString()}${tornadoMeta.truncated ? ` of ${tornadoMeta.totalMatched.toLocaleString()} (strongest shown)` : ""} in view` : ""}</div>` +
    `</div>`
  );
}

async function syncTornadoHistory(force = false) {
  if (!map || !overlays || !state.tornadoHistory || replaying()) {
    tornadoAbort?.abort();
    tornadoAbort = null;
    tornadoLastUrl = "";
    tornadoMeta = null;
    overlays?.setTornadoHistory(null);
    renderLegend();
    return;
  }
  const b = map.getBounds();
  const url = tornadoHistoryPath([b.getWest(), b.getSouth(), b.getEast(), b.getNorth()], state.tornadoMinEf);
  if (!force && url === tornadoLastUrl && overlays.tornadoHistoryOn) return;
  tornadoAbort?.abort();
  tornadoAbort = new AbortController();
  const signal = tornadoAbort.signal;
  tornadoLastUrl = url;
  try {
    const res = await timedFetch(url, { signal });
    if (!res.ok || signal.aborted) return;
    const fc = (await res.json()) as TornadoHistoryResponse;
    if (signal.aborted || !state.tornadoHistory || replaying()) return;
    tornadoMeta = {
      totalMatched: Number(fc.total_matched ?? fc.features.length),
      shown: fc.features.length,
      truncated: Boolean(fc.truncated),
    };
    overlays.setTornadoHistory(fc as unknown as FeatureCollection);
    renderLegend();
    if (!$("sheet").hidden) renderSheet();
  } catch (err) {
    if ((err as Error).name !== "AbortError") {
      tornadoLastUrl = "";
      toast("Couldn't load historical tornado tracks");
    }
  }
}

function renderLegend() {
  const el = $("legend");
  const smooth = smoothLegend();
  renderBaseLegend(el, smooth);
  const extra = tornadoLegendHtml();
  if (extra) {
    if (el.hidden) {
      el.hidden = false;
      el.innerHTML = extra;
    } else {
      el.innerHTML += extra;
    }
  }
}

function renderBaseLegend(el: HTMLElement, smooth: boolean) {
  if (state.layer === "radar") {
    const bands = PALETTES[replaying() ? REPLAY_PALETTE : state.palette].bands;
    const pos = (dbz: number) => `${((dbz - bands[0].min) / (RADAR_LEGEND_TOP - bands[0].min)) * 100}%`;
    el.hidden = false;
    el.innerHTML =
      `<div class="legend-title"><span>Precipitation</span><span class="legend-tag">${PALETTES[state.palette].name}</span></div>` +
      `<div class="legend-bar" style="background:${radarLegendGradient(bands, smooth)}"></div>` +
      `<div class="legend-ticks">${LEGEND_TICKS.map(([dbz, name]) => `<span style="left:${pos(dbz)}">${name}</span>`).join("")}</div>`;
    if (closeUpOn) el.innerHTML += `<div class="legend-note">Close-up from one radar (Level II): what the beam sees high above the ground, not rain at the surface. Same colours as the national radar.</div>`;
    // Observed radar is colored by precipitation type when the server says so.
    if (!replaying() && state.manifest?.layers.radar?.precip_type === true) {
      el.innerHTML +=
        `<div class="legend-types">` +
        typeRamps(state.palette, smooth)
          .map((r) => `<div class="legend-type"><span>${r.label}</span><div class="legend-type-bar" style="background:${r.gradient}"></div></div>`)
          .join("") +
        `</div>`;
    }
    return;
  }
  if (state.layer === RADAR_NA_LAYER.id) {
    el.hidden = false;
    el.innerHTML =
      `<div class="legend-title">${RADAR_NA_LAYER.name} (mm/hr)</div>` +
      `<div class="legend-bar" style="background:linear-gradient(90deg,#3bc77a,#ff9f2e,#ff4040,#d02058,#b24bff)"></div>` +
      `<div class="legend-labels"><span>Light</span><span>Severe</span></div>` +
      `<div class="legend-note">${RADAR_NA_LAYER.credit} · 6-min composite</div>`;
    return;
  }
  if (state.layer === PRECIP_SAT_LAYER.id) {
    el.hidden = false;
    el.innerHTML =
      `<div class="legend-title">Satellite Precipitation (mm/hr)</div>` +
      `<div class="legend-bar" style="background:linear-gradient(90deg,#4fc3f7,#29b6f6,#fdd835,#fb8c00,#e53935,#8e24aa)"></div>` +
      `<div class="legend-labels"><span>0.1</span><span>25+</span></div>` +
      `<div class="legend-note">${PRECIP_SAT_LAYER.credit} · 30-min global rate</div>`;
    return;
  }
  if (state.layer === STARGAZING_LAYER.id) {
    const ranges = (serverPalettes?.[state.palette] ?? serverPalettes?.classic)?.[STARGAZING_LAYER.paletteKey]?.ranges;
    const stops = stargazingLegend(ranges).reverse();
    el.hidden = false;
    el.innerHTML =
      `<div class="legend-title">${STARGAZING_LAYER.name}</div>` +
      `<div class="legend-bar" style="background:linear-gradient(90deg,${stops.map((s, i) => `${s.color} ${i * 25}% ${(i + 1) * 25}%`).join(",")})"></div>` +
      `<div class="legend-labels">${stops.map((s) => `<span>${s.word}</span>`).join("")}</div>` +
      `<div class="legend-note">Night hours only. ${STARGAZING_LAYER.credit} ${STARGAZING_LAYER.seeingCredit}</div>`;
    return;
  }
  if (state.layer === NICE_DAY_LAYER.id) {
    const ranges = (serverPalettes?.[state.palette] ?? serverPalettes?.classic)?.[NICE_DAY_LAYER.paletteKey]?.ranges;
    const stops = niceDayLegend(ranges).reverse();
    el.hidden = false;
    el.innerHTML =
      `<div class="legend-title">${NICE_DAY_LAYER.name}</div>` +
      `<div class="legend-bar" style="background:linear-gradient(90deg,${stops.map((s, i) => `${s.color} ${i * 20}% ${(i + 1) * 20}%`).join(",")})"></div>` +
      `<div class="legend-labels">${stops.map((s) => `<span>${s.word}</span>`).join("")}</div>` +
      `<div class="legend-note">${NICE_DAY_LAYER.credit}</div>`;
    return;
  }
  if (state.layer === TEMP_NORMAL_LAYER.id) {
    const ranges = (serverPalettes?.[state.palette] ?? serverPalettes?.classic)?.[TEMP_NORMAL_LAYER.paletteKey]?.ranges;
    const stops = tempAnomalyLegend(ranges);
    el.hidden = false;
    el.innerHTML =
      `<div class="legend-title">${TEMP_NORMAL_LAYER.name} (\u00B0F)</div>` +
      `<div class="legend-bar" style="background:linear-gradient(90deg,${stops.map((s, i) => `${s.color} ${i * 20}% ${(i + 1) * 20}%`).join(",")})"></div>` +
      `<div class="legend-labels">${stops.map((s) => `<span>${s.label}</span>`).join("")}</div>` +
      `<div class="legend-note">Daily high above or below normal \u00B7 ${TEMP_NORMAL_LAYER.credit}</div>`;
    return;
  }
  const table = layerLegend(serverPalettes, replaying() ? REPLAY_PALETTE : state.palette, state.layer, activeManifest()?.layers[state.layer]?.palette_key, smooth);
  if (table) {
    el.hidden = false;
    el.innerHTML =
      `<div class="legend-title">${table.title}</div>` +
      `<div class="legend-bar" style="background:${table.gradient}"></div>` +
      `<div class="legend-labels">${table.labels.map((l) => `<span>${l}</span>`).join("")}</div>` +
      severeNote(state.layer);
    return;
  }
  const spec = LEGENDS[state.layer];
  if (!spec) {
    el.hidden = true;
    return;
  }
  el.hidden = false;
  el.innerHTML =
    `<div class="legend-title">${spec.title}</div>` +
    `<div class="legend-bar" style="background:linear-gradient(90deg,${spec.stops.map((s) => s[1]).join(",")})"></div>` +
    `<div class="legend-labels">${[spec.stops[0], spec.stops[spec.stops.length - 1]].map((s) => `<span>${s[0]}</span>`).join("")}</div>`;
}

function renderChips() {
  $("layers").innerHTML = LAYERS.filter((l) => !l.inSheet && layerAvailable(l.needs))
    .map((l) => `<button role="radio" data-layer="${l.id}" aria-checked="${l.id === state.layer}">${l.name}</button>`)
    .join("");
  $("styles").innerHTML = (Object.keys(MAP_STYLES) as MapStyleId[])
    .map((id) => `<button role="radio" data-style="${id}" aria-checked="${id === state.mapStyle}">${MAP_STYLES[id].name}</button>`)
    .join("");
  document.querySelectorAll<HTMLButtonElement>("#zoom button").forEach((b) => b.setAttribute("aria-checked", String(b.dataset.zoom === state.zoom)));
  $("speed").textContent = `${state.speed}×`;
  renderSheet();
}

function renderSheet() {
  if (replaying()) return renderReplaySheet();
  const seg = (group: string, items: [string, string, string?][], current: string) =>
    `<div class="segmented wide" role="radiogroup" data-group="${group}">${items
      .map(([id, name, hint]) => `<button role="radio" data-value="${id}" aria-checked="${id === current}"${hint ? ` title="${hint}"` : ""}>${name}</button>`)
      .join("")}</div>`;
  const composite = layerAvailable("radar-composite");
  const severe = SEVERE_LAYERS.filter((l) => layerAvailable(l.id));
  const severeHint = severeLayer(state.layer)?.hint ?? "Hail, storm rotation and storm height";
  const winterAll = WINTER_LAYERS.filter((l) => layerAvailable(l.id));
  const winter = winterPickerRows(winterAll, state.layer);
  const winterChips = winterRowChips(winterAll, state.layer);
  const toggles = [
    ...OVERLAYS.map((o) => ({ id: o.id, name: o.name, hint: o.hint, on: state.overlays.has(o.id) })),
    { id: "canadianWarnings", name: "Canadian alerts", hint: "Include Environment Canada polygons when Warnings is on", on: stored("rng.canadianWarnings", false) },
    ...(layerAvailable("satellite") ? [{ id: "satellite", name: "Satellite clouds", hint: SATELLITE_HINT, on: state.satellite }] : []),
    { id: "wind", name: "Wind flow", hint: "Moving wind near the ground, from the forecast (HRRR)", on: state.wind },
    { id: "ai", name: "AI narration", hint: "Local-LLM summaries; hides itself if the model is down", on: state.ai },
  ];
  // While the snow card shows, the Winter group opens first.
  const winterSection = `<div class="sheet-section"><div class="section-label">WINTER</div>
      ${winter.length ? seg("winter", winter.map((l) => [l.id, l.name, l.hint]), state.layer) : ""}
      ${winterChips.length > 1 ? seg("winter", winterChips.map((l) => [l.id, l.chip ?? l.name, l.hint]), state.layer) : ""}
      <p class="hint">${winter.length ? escapeHtml(winterSheetHint(state.layer)) : WINTER_EMPTY_HINT}</p>
    </div>`;
  $("sheet-body").innerHTML = `
    ${snowCardVisible ? winterSection : ""}
    <div class="sheet-section"><div class="section-label">RADAR</div>
      ${layerAvailable(RADAR_NA_LAYER.id) ? `${seg("coverage", [["radar", "Main Radar"], [RADAR_NA_LAYER.id, RADAR_NA_LAYER.name]], state.layer)}
      <p class="hint">${RADAR_NA_LAYER.name}: ${RADAR_NA_LAYER.summary}</p>` : ""}
      ${composite ? seg("product", (Object.keys(PRODUCTS) as ProductId[]).map((id) => [id, PRODUCTS[id].name, PRODUCTS[id].hint]), state.product) : ""}
      <p class="hint">${PRODUCTS[state.product].hint}</p>
      ${seg("palette", (Object.keys(PALETTES) as PaletteId[]).map((id) => [id, PALETTES[id].name, id === "muted" ? "Colorblind-safe (viridis)" : undefined]), state.palette)}
      <p class="hint">Muted is the colorblind-safe palette (viridis). Warning outlines are also labelled TOR, SVR or FFW.</p>
      <label class="toggle"><span><b>Stepped bands</b><small>One flat colour per band instead of smooth gradients</small></span><input id="stepped-bands" type="checkbox" ${state.steppedBands ? "checked" : ""} /><i></i></label>
      <label class="range-row"><span>Opacity</span><input id="opacity" type="range" min="0.3" max="1" step="0.05" value="${state.opacity}" aria-label="Radar opacity" /></label>
    </div>
    ${snowCardVisible ? "" : winterSection}
    ${severe.length ? `<div class="sheet-section"><div class="section-label">SEVERE</div>
      ${seg("severe", severe.map((l) => [l.id, l.name, l.hint]), state.layer)}
      <p class="hint">${escapeHtml(severeHint)} · ${SEVERE_CREDIT}</p>
    </div>` : ""}
    <div class="sheet-section"><div class="section-label">1-YEAR ARCHIVE</div>
      ${seg("archive-kind", [["radar", "Radar"], ["satellite", "Satellite"]], state.archiveKind)}
      <div class="archive-row">
        <input id="archive-date" type="date" min="${archiveDateBounds().minDate}" max="${archiveDateBounds().maxDate}" value="${escapeHtml(state.archiveDate)}" aria-label="Archive date (UTC)" />
        <button id="archive-load" type="button" class="archive-btn">Load</button>
        ${state.archiveActive ? `<button id="archive-exit" type="button" class="archive-btn archive-live">Live</button>` : ""}
      </div>
      ${state.archiveActive && state.archiveFrames.length > 0 ? `<div class="archive-scrub">
        <div class="archive-time">${escapeHtml(state.archiveFrames[state.archiveIndex]?.timestamp ?? "")}</div>
        <input id="archive-slider" type="range" min="0" max="${state.archiveFrames.length - 1}" value="${state.archiveIndex}" step="1" aria-label="Archive frame" />
      </div>` : `<p class="hint">${ARCHIVE_HINT}</p>`}
    </div>
    <div class="sheet-section"><div class="section-label">OVERLAYS</div>
      ${toggles.map((t) => `<label class="toggle"><span><b>${t.name}</b><small>${t.hint}</small></span><input type="checkbox" data-overlay="${t.id}" ${t.on ? "checked" : ""} /><i></i></label>`).join("")}
    </div>
    <div class="sheet-section"><div class="section-label">HISTORICAL TORNADOES</div>
      <label class="toggle"><span><b>Historical tornado tracks</b><small>1950–2025 NOAA SPC paths by F/EF rating</small></span><input id="tornado-history-toggle" type="checkbox" ${state.tornadoHistory ? "checked" : ""} /><i></i></label>
      ${state.tornadoHistory ? `${seg("tornado-ef", TORNADO_FILTER_OPTIONS.map((o) => [String(o.value), o.label]), String(state.tornadoMinEf))}
      <p class="hint">${tornadoMeta ? `${tornadoMeta.shown.toLocaleString()}${tornadoMeta.truncated ? ` of ${tornadoMeta.totalMatched.toLocaleString()} (strongest/newest shown — zoom in for all)` : ""} tracks in view · ` : ""}Click any track for date, path length and rating.</p>` : ""}
    </div>
    <div class="sheet-section"><div class="section-label">FORECAST</div>
      <label class="toggle"><span><b>Weather extras</b><small>Nice Day &amp; Bonfire, holiday countdown, White Christmas, and Sky Tonight cards</small></span><input id="show-weather-extras" type="checkbox" ${state.showWeatherExtras ? "checked" : ""} /><i></i></label>
    </div>
    <div class="sheet-section"><div class="section-label">NWS ALERTS</div>
      <label class="range-row"><span>NWS alert interruptions</span><select id="nws-alert-level" aria-label="NWS alert interruptions">${ALERT_PREFERENCES.map(p => `<option value="${p.value}" ${p.value === nwsNotifications.preference ? "selected" : ""}>${p.label}</option>`).join("")}</select></label>
      <button id="test-nws-alert" type="button">Send test alert</button>
      <p class="hint">Chime: watches/advisories · Warning: warnings · Critical: tornadoes, emergencies, destructive thunderstorms. Browser/system sound settings apply. Keep this page open; this is not a replacement for official warnings.</p>
    </div>
    <div class="sheet-section"><div class="section-label">RAIN ALERTS</div>
      <label class="toggle"><span><b>Rain starting soon</b><small>Local notifications from your radar forecast</small></span><input id="rain-alerts" type="checkbox" ${rainAlerts.enabled ? "checked" : ""} ${rainAlerts.supported ? "" : "disabled"} /><i></i></label>
      <label class="range-row"><span>Notify me before rain</span><select id="rain-alert-lead" aria-label="Rain alert lead time">${RAIN_ALERT_LEAD_OPTIONS.map((lead) => `<option value="${lead}" ${lead === rainAlerts.leadMinutes ? "selected" : ""}>${lead} min</option>`).join("")}</select></label>
      <p class="hint" role="status">${escapeHtml(rainAlerts.supported ? rainAlerts.message : IOS_BROWSER ? "On iPhone, add this page to your Home Screen (Share → Add to Home Screen) to get rain alerts." : "Notifications are unavailable in this browser. Use the app for rain alerts.")}</p>
    </div>
    <div class="sheet-section"><div class="section-label">STORM NOTICE</div>
      <label class="toggle"><span><b>Strong storm heading my way</b><small>${STORM_NOTICE_HINT}</small></span><input id="storm-notice" type="checkbox" ${stormNotice.enabled ? "checked" : ""} /><i></i></label>
    </div>
    ${ANALYTICS_AVAILABLE || import.meta.env.PROD ? `<div class="sheet-section"><div class="section-label">PRIVACY</div>
      <label class="toggle"><span><b>Usage analytics</b><small>Performance timings, usage events and optional session replay. Off sends nothing.</small></span><input type="checkbox" id="analytics" ${analyticsEnabled() ? "checked" : ""} /><i></i></label>
    </div>` : ""}
    <div class="sheet-section"><div class="section-label">KEYBOARD</div>
      <p class="hint"><kbd>Space</kbd> play · <kbd>←</kbd><kbd>→</kbd> step · <kbd>W</kbd> warnings · <kbd>S</kbd> storms · <kbd>L</kbd> lightning · <kbd>H</kbd> hurricanes</p>
    </div>`;
}

// ---------- forecast panel ----------

const deg = (v: number | null | undefined) => (v == null ? "—" : `${Math.round(v)}°`);

function hourIndex(times: string[], utcOffsetSeconds?: number): number {
  const cutoff = Date.now() - 30 * 60_000;
  const i = times.findIndex((t) => forecastTimeMs(t, utcOffsetSeconds) >= cutoff);
  return Math.max(0, i);
}

/** Countdown card, lazy-loaded so astronomy-engine stays out of the first bundle. */
let countdownModule: typeof import("./countdownCard") | undefined;
const countdownFor = (fc: Forecast, lat: number, lon: number) =>
  countdownModule?.countdownCardHtml(wallClock(Date.now(), fc.utc_offset_seconds).dateKey, { lat, lon, timeZone: fc.timezone, utcOffsetSeconds: fc.utc_offset_seconds }) ?? "";

function altitudeCardHtml(alt: AltitudeResponse | null): string {
  if (!alt || !alt.levels?.length) return "";
  const idx = Math.min(state.altitudeIndex, alt.levels.length - 1);
  const cur = alt.levels[idx];
  return `<div class="section-label">ALTITUDE · ${escapeHtml(cur.label)} (${formatAltitudeFt(cur.altitude_ft)})</div>
    <div class="model-bar" role="radiogroup" aria-label="Altitude level">
      ${alt.levels.map((lv, i) => `<button type="button" class="model-pill${i === idx ? " active" : ""}" data-altitude-idx="${i}" aria-pressed="${i === idx}">${escapeHtml(lv.label)}</button>`).join("")}
    </div>
    <div class="tiles" style="margin-top:8px">
      <div class="tile"><b>TEMP</b><div class="v">${deg(cur.temp_f)}</div><div class="c">${cur.pressure_hpa} hPa</div></div>
      <div class="tile"><b>WIND</b><div class="v">${cur.wind_mph == null ? "—" : Math.round(cur.wind_mph)}<small>mph</small></div><div class="c">${compassDirection(cur.wind_dir)} · ${formatAltitudeFt(cur.altitude_ft)}</div></div>
    </div>`;
}

async function renderAltitude(lat: number, lon: number) {
  const alt = await fetchAltitude(lat, lon);
  if (lat !== state.place.latitude || lon !== state.place.longitude) return;
  state.altitudeData = alt;
  const el = document.getElementById("altitude-card");
  if (!el) return;
  const html = altitudeCardHtml(alt);
  el.innerHTML = html;
  el.hidden = !html;
}

const ISOBARS_SOURCE = "isobars-src";
const ISOBARS_LINE_LAYER = "isobars-line";
const ISOBARS_LABEL_LAYER = "isobars-label";
const ARCHIVE_SOURCE = "archive-overlay-src";
const ARCHIVE_LAYER = "archive-overlay-layer";
const WORLD_LAND_SOURCE = "world-land-src";
const WORLD_OCEAN_LAYER = "world-ocean-bg";
const WORLD_LAND_LAYER = "world-land-fill";
const WORLD_COAST_LAYER = "world-land-coast";

function syncWorldFallbackLayers() {
  if (!map || !styleReady) return;
  for (const id of [WORLD_COAST_LAYER, WORLD_LAND_LAYER, WORLD_OCEAN_LAYER]) {
    if (map.getLayer(id)) map.removeLayer(id);
  }
  if (map.getSource(WORLD_LAND_SOURCE)) map.removeSource(WORLD_LAND_SOURCE);
  if (!state.globe3d) return;
  const dark = state.mapStyle !== "light";
  const firstLayerId = map.getStyle()?.layers?.[0]?.id;
  map.addSource(WORLD_LAND_SOURCE, {
    type: "geojson",
    data: "/world-land.geojson",
  });
  map.addLayer(
    {
      id: WORLD_OCEAN_LAYER,
      type: "background",
      paint: { "background-color": dark ? "#162638" : "#b8d8eb" },
    },
    firstLayerId,
  );
  map.addLayer(
    {
      id: WORLD_LAND_LAYER,
      type: "fill",
      source: WORLD_LAND_SOURCE,
      paint: { "fill-color": dark ? "#22303c" : "#ebe7dd" },
    },
    firstLayerId,
  );
  map.addLayer(
    {
      id: WORLD_COAST_LAYER,
      type: "line",
      source: WORLD_LAND_SOURCE,
      paint: { "line-color": dark ? "#35485a" : "#c9c3b6", "line-width": 0.8 },
    },
    firstLayerId,
  );
}

function applyGlobeProjection() {
  const btn = document.getElementById("globe-toggle");
  if (btn) {
    btn.classList.toggle("active", state.globe3d);
    btn.setAttribute("aria-pressed", String(state.globe3d));
  }
  if (!map || !styleReady) return;
  try {
    map.setMinZoom(state.globe3d ? 1.5 : 4);
    map.setProjection({ type: state.globe3d ? "globe" : "mercator" });
    if (state.globe3d) {
      map.setSky({
        "sky-color": "#0b1220",
        "horizon-color": "#1e3a5f",
        "atmosphere-blend": 0.65,
      });
    }
  } catch {
    // Older/custom styles without globe/sky support fall back cleanly.
  }
  syncWorldFallbackLayers();
}

let isobarsDataCache: FeatureCollection | null = null;
async function syncIsobarsLayer() {
  const btn = document.getElementById("isobars-toggle");
  if (btn) {
    btn.classList.toggle("active", state.isobars);
    btn.setAttribute("aria-pressed", String(state.isobars));
  }
  if (!map || !styleReady) return;
  if (!state.isobars) {
    if (map.getLayer(ISOBARS_LABEL_LAYER)) map.removeLayer(ISOBARS_LABEL_LAYER);
    if (map.getLayer(ISOBARS_LINE_LAYER)) map.removeLayer(ISOBARS_LINE_LAYER);
    if (map.getSource(ISOBARS_SOURCE)) map.removeSource(ISOBARS_SOURCE);
    return;
  }
  const data = isobarsDataCache ?? (await fetchIsobars());
  if (!data || !state.isobars || !styleReady) return;
  isobarsDataCache = data;
  if (!map.getSource(ISOBARS_SOURCE)) {
    map.addSource(ISOBARS_SOURCE, { type: "geojson", data });
  } else {
    (map.getSource(ISOBARS_SOURCE) as maplibregl.GeoJSONSource).setData(data);
  }
  if (!map.getLayer(ISOBARS_LINE_LAYER)) {
    map.addLayer({
      id: ISOBARS_LINE_LAYER,
      type: "line",
      source: ISOBARS_SOURCE,
      filter: ["==", ["get", "kind"], "isobar"],
      paint: { "line-color": "rgba(255,255,255,0.75)", "line-width": 1.4 },
    });
  }
  if (!map.getLayer(ISOBARS_LABEL_LAYER)) {
    map.addLayer({
      id: ISOBARS_LABEL_LAYER,
      type: "symbol",
      source: ISOBARS_SOURCE,
      filter: ["==", ["get", "kind"], "center"],
      layout: {
        "text-field": ["concat", ["get", "label"], "\n", ["to-string", ["get", "pressure_hpa"]]],
        "text-size": 14,
        "text-allow-overlap": true,
      },
      paint: {
        "text-color": ["case", ["==", ["get", "label"], "H"], "#3b82f6", "#ef4444"],
        "text-halo-color": "#ffffff",
        "text-halo-width": 2,
      },
    });
  }
}

function clearArchiveOverlay() {
  if (!map || !styleReady) return;
  if (map.getLayer(ARCHIVE_LAYER)) map.removeLayer(ARCHIVE_LAYER);
  if (map.getSource(ARCHIVE_SOURCE)) map.removeSource(ARCHIVE_SOURCE);
}

function syncArchiveOverlay() {
  clearArchiveOverlay();
  if (!map || !styleReady || !state.archiveActive || state.archiveFrames.length === 0) return;
  const frame = state.archiveFrames[state.archiveIndex];
  if (!frame || !state.archiveTemplate) return;
  const tileUrl = state.archiveTemplate.replace("{path}", encodeURIComponent(frame.path));
  map.addSource(ARCHIVE_SOURCE, {
    type: "raster",
    tiles: [tileUrl],
    tileSize: 256,
    maxzoom: frame.max_zoom ?? 7,
  });
  map.addLayer({
    id: ARCHIVE_LAYER,
    type: "raster",
    source: ARCHIVE_SOURCE,
    paint: { "raster-opacity": state.opacity },
  });
}

async function loadArchiveDay() {
  try {
    const res = await fetchArchiveTimes(state.archiveKind, state.archiveDate);
    state.archiveFrames = res.frames;
    state.archiveTemplate = res.tile_url_template;
    state.archiveIndex = Math.max(0, res.frames.length - 1);
    state.archiveActive = res.frames.length > 0;
    renderSheet();
    syncArchiveOverlay();
    if (!state.archiveActive) toast("No archive frames found for that date.");
  } catch {
    toast("Couldn't load archive frames for that date.");
  }
}

function marineTidesCardHtml(marine: MarineResponse | null, tides: TideResponse | null): string {
  const hasWaves = Boolean(marine?.available && marine.marine?.current);
  const hasTides = Boolean(tides?.available && tides.station);
  if (!hasWaves && !hasTides) return "";
  const mc = marine?.marine?.current;
  const waveBlock = hasWaves && mc
    ? `<div class="tiles" style="margin-bottom:${hasTides ? "12px" : "0"}">
        <div class="tile"><b>WAVES</b><div class="v">${mc.wave_height == null ? "—" : mc.wave_height.toFixed(1)}<small>ft</small></div><div class="c">${seaStateLabel(mc.wave_height)} · ${compassDirection(mc.wave_direction)}</div></div>
        <div class="tile"><b>PERIOD</b><div class="v">${mc.wave_period == null ? "—" : Math.round(mc.wave_period)}<small>s</small></div><div class="c">${mc.swell_wave_height == null ? "" : `Swell ${mc.swell_wave_height.toFixed(1)} ft`}</div></div>
        <div class="tile"><b>SEA TEMP</b><div class="v">${mc.sea_surface_temperature == null ? "—" : Math.round(mc.sea_surface_temperature)}<small>°F</small></div><div class="c">${mc.swell_wave_period == null ? "" : `Swell ${Math.round(mc.swell_wave_period)}s ${compassDirection(mc.swell_wave_direction)}`}</div></div>
        <div class="tile"><b>WIND WAVE</b><div class="v">${mc.wind_wave_height == null ? "—" : mc.wind_wave_height.toFixed(1)}<small>ft</small></div></div>
      </div>`
    : "";
  let tideBlock = "";
  if (hasTides && tides?.station) {
    const pts = normalizeTideCurve(tides.hourly, 48);
    const svgCurve = pts.length >= 2
      ? (() => {
          const w = 260;
          const h = 64;
          const poly = pts.map((p) => `${(p.x * w).toFixed(1)},${(h - 6 - p.y * (h - 14)).toFixed(1)}`).join(" ");
          const area = `0,${h} ${poly} ${w},${h}`;
          return `<svg class="tide-svg" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none" aria-label="48-hour tide curve">
            <polygon points="${area}" fill="rgba(77,127,184,0.18)"/>
            <polyline points="${poly}" fill="none" stroke="#4d7fb8" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
          </svg>`;
        })()
      : "";
    const hiloRows = tides.hilo.slice(0, 6).map((p) =>
      `<div class="tide-row"><b>${p.type === "H" ? "High" : "Low"}</b><span>${escapeHtml(formatTideTime(p.time))}</span><span class="tide-ft">${p.height_ft.toFixed(1)} ft</span></div>`,
    ).join("");
    tideBlock = `<div class="tide-card">
      <div class="tide-station">${escapeHtml(tides.station.name)}${tides.station.state ? `, ${escapeHtml(tides.station.state)}` : ""} · ${Math.round(tides.station.distance_km)} km</div>
      ${svgCurve}
      <div class="tide-list">${hiloRows}</div>
    </div>`;
  }
  return `<div class="section-label">WAVES &amp; TIDES</div>${waveBlock}${tideBlock}`;
}

async function renderMarineTides(lat: number, lon: number) {
  const [marine, tides] = await Promise.all([fetchMarine(lat, lon), fetchTides(lat, lon)]);
  if (lat !== state.place.latitude || lon !== state.place.longitude) return;
  const el = document.getElementById("marine-tides");
  if (!el) return;
  const html = marineTidesCardHtml(marine, tides);
  el.innerHTML = html;
  el.hidden = !html;
}

function comparisonCardHtml(comp: ForecastComparison | null): string {
  if (!comp) return `<div class="compare-card muted">${COMPARE_LOADING}</div>`;
  const models = comp.models.filter((m) => m.available && m.forecast);
  if (models.length === 0) return `<div class="compare-card muted">${COMPARE_UNAVAILABLE}</div>`;
  const agreement = forecastAgreement(models);
  const days = models[0].forecast!.daily.time.slice(0, 7);
  const fmtDay = (d: string, i: number) =>
    i === 0 ? "Today" : new Date(`${d}T00:00:00`).toLocaleDateString([], { weekday: "short", day: "numeric" });
  return `<div class="compare-card">
    <div class="compare-head">
      <span>${COMPARE_TITLE}</span>
    </div>
    ${agreement ? `<div class="compare-agree${agreement.agree ? "" : " disagree"}">${escapeHtml(agreement.text)}</div>` : ""}
    <div class="compare-scroll">
      <table class="compare-table">
        <thead>
          <tr>
            <th>Day</th>
            ${models.map((m) => { const h = compareHeader(m.id, m.label, m.resolution_km); return `<th>${escapeHtml(h.name)}<small>${escapeHtml(h.detail)}</small></th>`; }).join("")}
          </tr>
        </thead>
        <tbody>
          ${days.map((d, i) => `<tr>
            <td><b>${fmtDay(d, i)}</b></td>
            ${models.map((m) => {
              const f = m.forecast!.daily;
              const idx = f.time.indexOf(d);
              if (idx < 0) return `<td class="muted">—</td>`;
              const hi = f.temperature_2m_max[idx];
              const lo = f.temperature_2m_min[idx];
              const rain = f.precipitation_sum[idx] ?? 0;
              return `<td><span>${deg(hi)}</span><span class="muted">/${deg(lo)}</span>${rain >= 0.05 ? `<small class="compare-rain">${rain.toFixed(1)}″</small>` : ""}</td>`;
            }).join("")}
          </tr>`).join("")}
        </tbody>
      </table>
    </div>
  </div>`;
}

/** `refresh` re-renders in place: it keeps the scroll position, the briefing, and the old data if the fetch fails. */
async function renderForecast(refresh = false) {
  const body = $("panel-body");
  const { latitude: lat, longitude: lon } = state.place;
  const activeModel = state.forecastModel;
  const aqPromise = airQualityNow(lat, lon);
  let fc: Forecast;
  try {
    fc = await fetchForecast(lat, lon, activeModel);
  } catch {
    void aqPromise.catch(() => {});
    if (refresh || lat !== state.place.latitude || lon !== state.place.longitude || activeModel !== state.forecastModel) return;
    body.innerHTML = `<p class="muted">Can't reach the forecast API.</p><button id="forecast-retry" class="retry">Retry</button>`;
    void renderAlerts();
    return;
  }
  const aq = await aqPromise;
  // A place or model chosen while this was in flight owns the panel now.
  if (lat !== state.place.latitude || lon !== state.place.longitude || activeModel !== state.forecastModel) return;
  state.forecast = fc;
  const c = fc.current;
  $("panel-temp").textContent = c.temperature_2m == null ? "" : deg(c.temperature_2m);
  const cond = conditionOf(c.weather_code);
  const sky = getCumulusCondition(c.weather_code, isNightAt(Date.now(), fc.daily, fc.utc_offset_seconds));
  const start = hourIndex(fc.hourly.time, fc.utc_offset_seconds);
  const hours = Array.from({ length: 24 }, (_, k) => start + k).filter((i) => i < fc.hourly.time.length);
  const rain = hours.map((i) => fc.hourly.precipitation[i] ?? 0);
  const rainTotal = rain.reduce((a, b) => a + b, 0);
  const peak = Math.max(0.05, ...rain);
  const days = fc.daily.time.slice(0, MAX_DAILY_FORECAST_DAYS);
  const countdownHtml = state.showWeatherExtras ? countdownFor(fc, lat, lon) : "";
  const wxmasHtml = state.showWeatherExtras ? whiteChristmasFor(fc, lat, lon) : "";
  const skyHtml = state.showWeatherExtras ? skyTonightFor(fc, lat, lon) : "";
  const snowHtml = snowSpotFor(fc, lat, lon);
  const normalsHtml = normalsFor(fc, lat, lon);
  const fmtHour = (t: string, i: number) => (i === 0 ? "Now" : forecastHourLabel(t, fc.utc_offset_seconds));
  const activeSpec = forecastModelSpec(activeModel);
  const inHg = c.surface_pressure == null ? null : (c.surface_pressure / 33.8639).toFixed(2);
  const aqi = aq.pm25 == null ? null : usAqiFromPm25(aq.pm25);

  const scrollTop = body.scrollTop;
  const hourlyLeft = body.querySelector(".hourly")?.scrollLeft ?? 0;
  const briefing = document.getElementById("briefing");
  const isAdv = state.viewMode === "advanced";
  body.innerHTML = `
    <div class="panel-head-row">
      <h1 class="place">${escapeHtml(state.place.name)}${state.place.admin1 ? `<span class="muted" style="font-size:15px;font-family:var(--ui)"> · ${escapeHtml(state.place.admin1)}</span>` : ""}</h1>
      <div class="view-mode" role="radiogroup" aria-label="Forecast detail">
        <button type="button" data-view-mode="simple" class="${isAdv ? "" : "active"}" aria-pressed="${!isAdv}">Simple</button>
        <button type="button" data-view-mode="advanced" class="${isAdv ? "active" : ""}" aria-pressed="${isAdv}">Adv</button>
      </div>
    </div>
    <div id="alerts" class="section" hidden></div>
    <div id="weather-ahead" class="ahead" hidden></div>
    <div class="now">
      <div>
        <div class="now-cond">${CONDITION_HEADLINES[sky]}</div>
        <div class="now-temp">${deg(c.temperature_2m)}</div>
      </div>
      ${iconSvg(cond, 84)}
    </div>
    <div class="now-meta">Feels ${deg(c.apparent_temperature)} · H ${deg(fc.daily.temperature_2m_max[0])} L ${deg(fc.daily.temperature_2m_min[0])}</div>
    <div id="normals-line" class="now-meta"${normalsHtml ? "" : " hidden"}>${normalsHtml}</div>
    <div id="briefing" class="briefing" hidden></div>
    <div id="threat" class="threat" hidden></div>
    <div id="snow-spot" class="section snow-spot"${snowHtml ? "" : " hidden"}>${snowHtml}</div>
    <div id="nexthour" class="section" hidden></div>
    ${isAdv ? `<div class="section">
      <div class="section-label" style="display:flex;justify-content:space-between;align-items:center">
        <span>${FORECAST_SOURCE_TITLE}</span>
        <span class="model-actions"><button id="model-guide-btn" class="model-guide-btn" type="button" aria-expanded="${state.modelGuideOpen}">${MODEL_GUIDE_LINK}</button>
        <button id="compare-models-btn" class="model-compare-btn${state.compareModelsOpen ? " active" : ""}" type="button">${state.compareModelsOpen ? "Hide compare" : "Compare"}</button></span>
      </div>
      <ul id="model-guide" class="model-guide"${state.modelGuideOpen ? "" : " hidden"}>${MODEL_GUIDE.map((line) => `<li>${escapeHtml(line)}</li>`).join("")}</ul>
      <div class="model-bar" role="radiogroup" aria-label="Which forecast">
        ${FORECAST_MODELS.map((m) => `<button type="button" class="model-pill${m.id === activeModel ? " active" : ""}" data-forecast-model="${m.id}" aria-pressed="${m.id === activeModel}" title="${escapeHtml(m.technical)}">${escapeHtml(m.label)}</button>`).join("")}
      </div>
      <div class="model-best">${escapeHtml(activeSpec.bestFor)}</div>
      <div class="model-meta">${escapeHtml(forecastModelCaption(activeSpec))}</div>
      <div id="model-comparison"${state.compareModelsOpen ? "" : " hidden"}>${state.compareModelsOpen ? comparisonCardHtml(state.forecastComparison) : ""}</div>
    </div>` : ""}
    <div class="section">
      <div class="section-label">HOURLY</div>
      <div class="hourly">${hours.map((i, k) => `<div class="hour ${k === 0 ? "now-hour" : ""}"><b>${fmtHour(fc.hourly.time[i], k)}</b>${iconSvg(conditionOf(fc.hourly.weather_code[i]), 22)}<div class="t">${deg(fc.hourly.temperature_2m[i])}</div></div>`).join("")}</div>
    </div>
    ${state.showWeatherExtras ? niceDayCardHtml(fc.hourly, start, wallClock(Date.now(), fc.utc_offset_seconds).dateKey) : ""}
    ${isAdv ? `<div class="section">
      <div class="section-label" style="display:flex;justify-content:space-between"><span>RAIN · NEXT 24H</span><span>${rainTotal.toFixed(2)}″</span></div>
      <div class="rainbars">${rain.map((v) => `<i class="${v ? "" : "dry"}" style="height:${v ? Math.max(8, (v / peak) * 100) : 6}%"></i>`).join("")}</div>
    </div>` : ""}
    <div class="section">
      <div class="section-label">${days.length}-DAY</div>
      <div id="daily-list">${dailyRowsHtml(fc, isAdv)}</div>
    </div>
    <div id="countdown" class="section countdown"${countdownHtml ? "" : " hidden"}>${countdownHtml}</div>
    <div id="white-christmas" class="section white-christmas"${wxmasHtml ? "" : " hidden"}>${wxmasHtml}</div>
    <div id="sky-tonight" class="section sky-tonight"${skyHtml ? "" : " hidden"}>${skyHtml}</div>
    ${isAdv ? `<div id="marine-tides" class="section" hidden></div>
    <div id="altitude-card" class="section" hidden></div>
    <div class="section">
      <div class="section-label">CONDITIONS</div>
      <div class="tiles">
        <div class="tile"><b>WIND</b><div class="v">${c.wind_speed_10m == null ? "—" : Math.round(c.wind_speed_10m)}<small>mph</small></div><div class="c">${c.wind_gusts_10m == null ? "" : `Gusts ${Math.round(c.wind_gusts_10m)}`}</div></div>
        <div class="tile"><b>HUMIDITY</b><div class="v">${c.relative_humidity_2m == null ? "—" : Math.round(c.relative_humidity_2m)}<small>%</small></div><div class="c">Dew point ${deg(c.dew_point_2m)}</div></div>
        <div class="tile"><b>PRESSURE</b><div class="v">${inHg ?? "—"}<small>inHg</small></div></div>
        <div class="tile"><b>RAIN TODAY</b><div class="v">${(fc.daily.precipitation_sum[0] ?? 0).toFixed(2)}<small>in</small></div><div class="c">Tomorrow ${(fc.daily.precipitation_sum[1] ?? 0).toFixed(2)}″</div></div>
        ${aqi == null ? "" : `<div class="tile" style="grid-column:1/-1"><b>AIR QUALITY</b><div class="v">${aqi}<small>AQI</small></div><div class="c">${aqiLabel(aqi)} · PM2.5 ${Math.round(aq.pm25!)} µg/m³${aq.ozone == null ? "" : ` · Ozone ${Math.round(aq.ozone)} ppb`}</div></div>`}
      </div>
    </div>` : ""}`;
  body.scrollTop = scrollTop;
  // CSS picks the light or dark stops from the basemap, like the other tokens.
  const gradient = (dark: boolean) => `linear-gradient(180deg, ${conditionGradient(sky, dark).join(", ")})`;
  $("panel").style.setProperty("--cond-light", gradient(false));
  $("panel").style.setProperty("--cond-dark", gradient(true));
  body.querySelector(".hourly")!.scrollLeft = hourlyLeft;
  renderThreat();
  void renderAlerts();
  const ahead = $("weather-ahead");
  const hourly = weatherAhead(fc, Date.now());
  const horizonTitle = (h?: Signal["horizon"]) =>
    h === "next_week" ? "Next week · Early watch" : h === "week" ? "Later this week" : "Next 72 hours";
  let lastAheadRows: Signal[] = [];
  const applyAheadModels = (comp: ForecastComparison | null) => {
    if (!comp || !ahead.isConnected) return;
    const compInput = comp as unknown as StormModelComparisonInput;
    ahead.querySelectorAll<HTMLElement>("[data-ahead-idx]").forEach((slot) => {
      const s = lastAheadRows[Number(slot.dataset.aheadIdx)];
      if (!s || s.startMs == null || s.endMs == null) return;
      const check = compareStormModels(compInput, s.startMs, s.endMs, s.kind);
      if (!check) return;
      slot.hidden = false;
      slot.className = `ahead-models ahead-models--${check.confidence}`;
      slot.textContent = check.summary;
    });
  };
  const showAhead = (risk: Signal[]) => {
    if (!ahead.isConnected) return;
    const { rows, heading, highlighted } = weekAhead(risk, hourly);
    lastAheadRows = rows;
    ahead.classList.toggle("ahead-highlight", highlighted);
    ahead.hidden = !rows.length;
    const rowHtml = (s: Signal, idx: number) => {
      const sizePill = s.sizeLabel && s.size
        ? `<span class="ahead-size ahead-size--${s.size}">${escapeHtml(s.sizeLabel)}</span>`
        : "";
      const peak = s.peakDetail ? `<span class="ahead-peak">${escapeHtml(s.peakDetail)}</span>` : "";
      const hype = s.hypeNote ? `<span class="ahead-hype">${escapeHtml(s.hypeNote)}</span>` : "";
      const needsModel = s.startMs != null && s.endMs != null && (s.kind === "snow" || s.kind === "rain" || s.kind === "ice") && (s.priority ?? 0) >= 1;
      const modelSlot = needsModel ? `<div class="ahead-models" data-ahead-idx="${idx}" hidden></div>` : "";
      return `<div class="ahead-row"><div class="ahead-row-top"><small>${escapeHtml(s.when)}</small>${sizePill}</div><strong>${escapeHtml(s.title)}</strong><span>${escapeHtml(s.detail)}</span>${peak}${hype}${modelSlot}</div>`;
    };
    const renderList = (items: { s: Signal; idx: number }[]) => {
      let prevH: Signal["horizon"] | undefined;
      return items.map(({ s, idx }) => {
        const hdr = s.horizon && s.horizon !== prevH && items.length > 1
          ? `<div class="ahead-horizon">${horizonTitle(s.horizon)}</div>`
          : "";
        prevH = s.horizon;
        return `${hdr}${rowHtml(s, idx)}`;
      }).join("");
    };
    const indexed = rows.map((s, idx) => ({ s, idx }));
    const top = indexed.slice(0, 3);
    const rest = indexed.slice(3);
    ahead.innerHTML = `<div class="ahead-head">${escapeHtml(heading)}</div>${renderList(top)}` +
      (rest.length ? `<details><summary>${rest.length} more forecast events</summary>${renderList(rest)}</details>` : "");

    const hasStormToCheck = rows.some((s) => s.startMs != null && s.endMs != null && (s.kind === "snow" || s.kind === "rain" || s.kind === "ice") && (s.priority ?? 0) >= 1);
    if (hasStormToCheck) {
      if (state.forecastComparison && Math.abs(state.forecastComparison.latitude - lat) < 0.15 && Math.abs(state.forecastComparison.longitude - lon) < 0.15) {
        applyAheadModels(state.forecastComparison);
      } else {
        void fetchForecastComparison(lat, lon)
          .then((comp) => {
            if (lat !== state.place.latitude || lon !== state.place.longitude) return;
            state.forecastComparison = comp;
            applyAheadModels(comp);
          })
          .catch(() => {});
      }
    }
  };
  showAhead([]);
  void loadOutlooks().then(data => showAhead(stormOutlooks(data, lon, lat, Date.now(), fc.utc_offset_seconds)));

  if (refresh && briefing && !briefing.hidden) {
    $("briefing").hidden = false;
    $("briefing").innerHTML = briefing.innerHTML;
  } else void renderBriefing();
  void renderNextHour();
  if (state.showWeatherExtras) {
    if (!countdownHtml) void renderCountdown(fc, lat, lon);
    void renderWhiteChristmas(fc, lat, lon);
    void renderSkyTonight(fc, lat, lon);
  }
  void renderSnowSpot(fc, lat, lon);
  void renderNormals(fc, lat, lon);
  if (isAdv) {
    void renderMarineTides(lat, lon);
    void renderAltitude(lat, lon);
  }
}

/** Normal high and low per point and local date; they never change, so they are kept for the session. */
const normalsCache = new Map<string, DayNormals | null>();
function normalsKey(fc: Forecast, lat: number, lon: number): string | null {
  const date = fc.daily.time[0];
  return date && inLower48(lat, lon) ? normalsPath(lat, lon, date) : null;
}
function normalsFor(fc: Forecast, lat: number, lon: number): string {
  const key = normalsKey(fc, lat, lon);
  const n = key ? normalsCache.get(key) : undefined;
  return escapeHtml(normalsLine(fc.daily.temperature_2m_max[0], n ?? null) ?? "");
}

async function renderNormals(fc: Forecast, lat: number, lon: number) {
  const key = normalsKey(fc, lat, lon);
  if (!key || normalsCache.has(key)) return;
  // 503 (not built yet) and errors are not cached; 404 (no normal here) is.
  try {
    const res = await timedFetch(key);
    if (res.ok) setBounded(normalsCache, key, parseNormals(await res.json()));
    else if (res.status === 404) setBounded(normalsCache, key, null);
  } catch {
    return;
  }
  const el = document.getElementById("normals-line");
  if (!el || state.forecast !== fc) return;
  el.textContent = normalsLine(fc.daily.temperature_2m_max[0], normalsCache.get(key) ?? null) ?? "";
  el.hidden = !el.textContent;
}

/** Snow answers per 0.1° cell, kept 15 min like the server and capped by size. */
const snowSpots = new ByteCappedCache<SnowSpot | null>(256 * 1024, 15 * 60_000);
let snowCardVisible = false;
const setSnowCardVisible = (on: boolean) => {
  if (on === snowCardVisible) return;
  snowCardVisible = on;
  renderSheet();
};
const canOpenSnowMap = () => Boolean(map && (state.manifest?.layers["snowfall-forecast"] || state.manifest?.layers["snow-depth"]));
/** Card from a cached answer, a fixed-height skeleton while a snowy forecast loads, else nothing. */
function snowSpotFor(fc: Forecast, lat: number, lon: number): string {
  const spot = snowSpots.get(snowSpotPath(lat, lon));
  const clock = { timeZone: fc.timezone, utcOffsetSeconds: fc.utc_offset_seconds };
  if (spot !== undefined) {
    if (!spot || !snowCardShows(spot, Date.now())) {
      state.snowBars = [];
      return "";
    }
    state.snowBars = snowSpotView(spot, Date.now(), clock).bars;
    return snowSpotCardHtml(spot, Date.now(), clock, { advanced: state.viewMode === "advanced", canOpenSnowMap: canOpenSnowMap() });
  }
  return snowLikely(fc.hourly, Date.now(), fc.utc_offset_seconds) ? snowSpotSkeletonHtml() : "";
}

async function renderSnowSpot(fc: Forecast, lat: number, lon: number) {
  const path = snowSpotPath(lat, lon);
  let spot = snowSpots.get(path);
  if (spot === undefined) {
    // A failed call is not cached: the next forecast refresh tries again.
    try {
      const { value, size } = await timings.measure("snow", async request => {
        const res = await request(path);
        if (!res.ok) throw new Error(`snow spot ${res.status}`);
        const text = await res.text();
        return { value: text ? parseSnowSpot(JSON.parse(text)) : null, size: text.length };
      });
      spot = value;
      snowSpots.set(path, spot, Math.max(64, size));
    } catch {
      spot = null;
    }
  }
  const el = document.getElementById("snow-spot");
  if (!el || state.forecast !== fc) return;
  const shows = snowCardShows(spot, Date.now());
  setSnowCardVisible(shows);
  const clock = { timeZone: fc.timezone, utcOffsetSeconds: fc.utc_offset_seconds };
  state.snowBars = spot && shows ? snowSpotView(spot, Date.now(), clock).bars : [];
  el.innerHTML = spot && shows
    ? snowSpotCardHtml(spot, Date.now(), clock, { advanced: state.viewMode === "advanced", canOpenSnowMap: canOpenSnowMap() })
    : "";
  el.hidden = !el.innerHTML;
}

/** Nearest White Christmas station per rounded point; the table never changes, so it is kept for the session. */
const wxmasNearest = new Map<string, WhiteChristmasStation | null>();
const whiteChristmasFor = (fc: Forecast, lat: number, lon: number) =>
  whiteChristmasCardHtml(wallClock(Date.now(), fc.utc_offset_seconds).dateKey, wxmasNearest.get(whiteChristmasPath(lat, lon)) ?? null, Boolean(overlays?.whiteChristmasOn));

async function renderWhiteChristmas(fc: Forecast, lat: number, lon: number) {
  const path = whiteChristmasPath(lat, lon);
  if (!inWhiteChristmasSeason(wallClock(Date.now(), fc.utc_offset_seconds).dateKey) || wxmasNearest.has(path)) return;
  try {
    const res = await timedFetch(path);
    if (!res.ok) return;
    setBounded(wxmasNearest, path, parseNearestStation(await res.json()));
  } catch {
    return;
  }
  const el = document.getElementById("white-christmas");
  if (!el || state.forecast !== fc) return;
  el.innerHTML = whiteChristmasFor(fc, lat, lon);
  el.hidden = !el.innerHTML;
}

/** The card's link: fetch every station once and toggle the dots. No interpolation, just the stations. */
let wxmasStations: FeatureCollection | null = null;
async function toggleWhiteChristmasDots() {
  if (!map || !overlays) return;
  if (overlays.whiteChristmasOn) overlays.setWhiteChristmas(null);
  else {
    try {
      if (!wxmasStations) {
        const res = await timedFetch(WHITE_CHRISTMAS_STATIONS_PATH);
        if (!res.ok) throw new Error(String(res.status));
        wxmasStations = (await res.json()) as FeatureCollection;
      }
    } catch {
      toast("Can't load the White Christmas stations");
      return;
    }
    overlays.setWhiteChristmas(wxmasStations);
    map.easeTo({ center: [state.place.longitude, state.place.latitude], zoom: Math.min(Math.max(map.getZoom(), 5), 7), duration: 700 });
  }
  const fc = state.forecast;
  const el = document.getElementById("white-christmas");
  if (fc && el) el.innerHTML = whiteChristmasFor(fc, state.place.latitude, state.place.longitude);
}

async function renderCountdown(fc: Forecast, lat: number, lon: number) {
  try {
    countdownModule ??= await import("./countdownCard");
  } catch {
    return;
  }
  const el = document.getElementById("countdown");
  if (!el || state.forecast !== fc) return;
  el.innerHTML = countdownFor(fc, lat, lon);
  el.hidden = !el.innerHTML;
}

/** Sky card, lazy-loaded like the countdown. Passes are fetched once per rounded point and hour. */
let skyModule: typeof import("./skyTonightCard") | undefined;
let skyShared: typeof import("./shared/skyTonight") | undefined;
const skyReports = new Map<string, import("./shared/skyTonight").IssReport | null>();
let skyExpanded = false;
const skyKey = (lat: number, lon: number) => `${skyShared?.skyTonightPath(lat, lon)}@${Math.floor(Date.now() / 3_600_000)}`;
const skyTonightFor = (fc: Forecast, lat: number, lon: number) =>
  skyModule?.skyTonightCardHtml({
    nowMs: Date.now(),
    dateKey: wallClock(Date.now(), fc.utc_offset_seconds).dateKey,
    lat,
    lon,
    report: skyReports.get(skyKey(lat, lon)) ?? null,
    hourly: fc.hourly,
    clock: { timeZone: fc.timezone, utcOffsetSeconds: fc.utc_offset_seconds },
    expanded: skyExpanded,
  }) ?? "";

async function renderSkyTonight(fc: Forecast, lat: number, lon: number) {
  try {
    skyModule ??= await import("./skyTonightCard");
    skyShared ??= await import("./shared/skyTonight");
  } catch {
    return;
  }
  const key = skyKey(lat, lon);
  if (!skyReports.has(key)) {
    try {
      const res = await timedFetch(skyShared.skyTonightPath(lat, lon));
      setBounded(skyReports, key, res.ok ? skyShared.parseSkyTonight(await res.json()) : null);
    } catch {
      setBounded(skyReports, key, null);
    }
  }
  const el = document.getElementById("sky-tonight");
  if (!el || state.forecast !== fc) return;
  el.innerHTML = skyTonightFor(fc, lat, lon);
  el.hidden = !el.innerHTML;
}

function dayDetailHtml(fc: Forecast, dayIdx: number, isAdv: boolean): string {
  const nowClock = wallClock(Date.now(), fc.utc_offset_seconds);
  const d = buildDayDetail(fc, dayIdx, { nowDateKey: nowClock.dateKey, nowHour: nowClock.hour });
  if (!d) return "";
  const precipStat =
    d.snowIn >= 0.05
      ? `<div class="day-stat"><b>Snow</b><span>${d.snowIn.toFixed(1)}″${d.precipProbMax != null ? ` · ${d.precipProbMax}%` : ""}</span></div>`
      : d.precipIn >= 0.01
        ? `<div class="day-stat"><b>Precip</b><span>${d.precipIn.toFixed(2)}″${d.precipProbMax != null ? ` · ${d.precipProbMax}%` : ""}</span></div>`
        : `<div class="day-stat"><b>Precip</b><span>None${d.precipProbMax != null ? ` · ${d.precipProbMax}%` : ""}</span></div>`;
  const windText =
    d.windMaxMph == null
      ? "—"
      : `${d.windMaxMph} mph${d.gustMaxMph != null && d.gustMaxMph > d.windMaxMph + 3 ? ` · gusts ${d.gustMaxMph}` : ""}`;
  const feelsText =
    d.feelsLo == null || d.feelsHi == null ? "—" : `${deg(d.feelsLo)}–${deg(d.feelsHi)}`;
  const sunText = d.sunriseLabel && d.sunsetLabel ? `${d.sunriseLabel} – ${d.sunsetLabel}` : "—";
  const advStats = isAdv
    ? `${d.humidityAvg == null ? "" : `<div class="day-stat"><b>Humidity</b><span>${d.humidityAvg}%</span></div>`}
       ${d.cloudAvg == null ? "" : `<div class="day-stat"><b>Clouds</b><span>${d.cloudAvg}%</span></div>`}
       ${d.uvMax == null ? "" : `<div class="day-stat"><b>UV max</b><span>${d.uvMax}</span></div>`}`
    : "";
  const hoursHtml = d.hours.length
    ? `<div class="day-detail-hours">${d.hours
        .map((h) => {
          const amt =
            h.snowIn >= 0.05
              ? `<span class="day-hour-amt">${h.snowIn.toFixed(1)}″</span>`
              : h.precipIn >= 0.02
                ? `<span class="day-hour-amt">${h.precipIn.toFixed(2)}″</span>`
                : "";
          return `<div class="day-hour"><b>${escapeHtml(h.hourLabel)}</b>${iconSvg(conditionOf(h.weatherCode), 18)}<span class="t">${deg(h.temp)}</span>${amt}</div>`;
        })
        .join("")}</div>`
    : "";
  return `<div class="day-detail">
    <div class="day-detail-head"><b>${escapeHtml(d.conditionLabel)}</b> · ${escapeHtml(d.summary)}</div>
    <div class="day-detail-stats">
      ${precipStat}
      <div class="day-stat"><b>Wind</b><span>${escapeHtml(windText)}</span></div>
      <div class="day-stat"><b>Feels</b><span>${feelsText}</span></div>
      <div class="day-stat"><b>Sun</b><span>${escapeHtml(sunText)}</span></div>
      ${advStats}
    </div>
    ${hoursHtml}
  </div>`;
}

function dailyRowsHtml(fc: Forecast, isAdv: boolean): string {
  const days = fc.daily.time.slice(0, MAX_DAILY_FORECAST_DAYS);
  const lows = fc.daily.temperature_2m_min.slice(0, days.length).filter((v): v is number => v != null);
  const highs = fc.daily.temperature_2m_max.slice(0, days.length).filter((v): v is number => v != null);
  const wLo = Math.min(...lows);
  const wHi = Math.max(...highs);
  const span = Math.max(1, wHi - wLo);
  const dayName = (d: string, i: number) =>
    i === 0
      ? "Today"
      : new Date(`${d}T00:00:00`).toLocaleDateString([], days.length > 7 ? { weekday: "short", day: "numeric" } : { weekday: "short" });
  return days
    .map((d, i) => {
      const lo = fc.daily.temperature_2m_min[i];
      const hi = fc.daily.temperature_2m_max[i];
      const left = lo == null ? 0 : ((lo - wLo) / span) * 100;
      const width = lo == null || hi == null ? 0 : ((hi - lo) / span) * 100;
      const expanded = state.expandedDayIdx === i;
      return `<div class="day-item${expanded ? " expanded" : ""}"><button type="button" class="day" data-day-idx="${i}" aria-expanded="${expanded}"><b>${dayName(d, i)}</b>${iconSvg(conditionOf(fc.daily.weather_code[i]), 22)}<span class="lo">${deg(lo)}</span><div class="bar"><span style="left:${left}%;width:${width}%"></span></div><span class="hi">${deg(hi)}</span><span class="day-chev" aria-hidden="true">›</span></button>${expanded ? dayDetailHtml(fc, i, isAdv) : ""}</div>`;
    })
    .join("");
}

function drawDailyList() {
  const el = document.getElementById("daily-list");
  if (!el || !state.forecast) return;
  el.innerHTML = dailyRowsHtml(state.forecast, state.viewMode === "advanced");
}

function drawAlertsList() {
  const el = document.getElementById("alerts");
  if (!el || !document.body.contains(el)) return;
  const alerts = state.alerts;
  el.hidden = alerts.length === 0;
  if (!alerts.length) {
    el.innerHTML = "";
    return;
  }
  const shown = state.alertsExpanded ? alerts : alerts.slice(0, 3);
  const items = shown.map((a, i) => {
    const tone = alertSeverityTone(a.severity);
    const until = alertEndSummary(a.ends, a.expires) || a.severity;
    return `<button type="button" class="alert alert--${tone}" data-alert-idx="${i}"><span class="alert-main"><strong>${escapeHtml(a.event)}</strong><span>${escapeHtml(until)}</span></span><span class="alert-chev" aria-hidden="true">›</span></button>`;
  }).join("");
  const more = alerts.length > 3
    ? `<button type="button" class="alerts-more" id="alerts-toggle-more">${state.alertsExpanded ? "Show fewer alerts" : `Show all ${alerts.length} alerts`}</button>`
    : "";
  el.innerHTML = items + more;
}

let alertSheetSeq = 0;
function closeAlertSheet() {
  $("alert-sheet").hidden = true;
}

function fmtAlertTime(raw: string | null | undefined): string {
  if (!raw) return "—";
  const ms = Date.parse(raw);
  if (!Number.isFinite(ms)) return "—";
  return new Date(ms).toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
}

function openAlertSheet(alert: Alert) {
  const seq = ++alertSheetSeq;
  toggleSheet(false);
  toggleReplaySheet(false);
  if (PHONE.matches) setPanelCollapsed(true);
  const sheet = $("alert-sheet");
  sheet.hidden = false;
  $("alert-sheet-title").textContent = alert.event || "Weather alert";
  const tone = alertSeverityTone(alert.severity);
  const bounds = alertBounds(alert.feature?.geometry);
  const endLabel = alert.ends ? "UNTIL" : "EXPIRES";
  const endVal = fmtAlertTime(alert.ends ?? alert.expires);
  const parsed = parseNwsDescription(alert.description);
  const descHtml = parsed.sections.length
    ? `${parsed.plain.map((p) => `<div class="nws-sec"><p>${escapeHtml(p)}</p></div>`).join("")}${parsed.sections.map((s) => `<div class="nws-sec"><b>${escapeHtml(s.label)}</b><p>${escapeHtml(s.body)}</p></div>`).join("")}`
    : parsed.plain.length
      ? parsed.plain.map((p) => `<div class="nws-sec"><p>${escapeHtml(p)}</p></div>`).join("")
      : alert.headline
        ? `<div class="nws-sec"><p>${escapeHtml(alert.headline)}</p></div>`
        : "";
  const instructionHtml = alert.instruction
    ? `<div class="nws-sec nws-sec--action"><b>What to do</b><p>${escapeHtml(alert.instruction.replace(/\s+/g, " ").trim())}</p></div>`
    : "";
  const mapBtn = map && bounds
    ? `<button type="button" class="alert-map-btn" id="alert-show-map">Show on map →</button>`
    : "";
  const alertId = alert.id ?? alert.feature?.properties?.id ?? alert.feature?.id ?? "";
  const explainSlot = state.ai && alertId
    ? `<div class="alert-explain" id="alert-explain-slot"><span class="muted">✦ Summarizing in plain English…</span></div>`
    : "";

  $("alert-sheet-body").innerHTML = `
    <div class="alert-sheet-pills">
      <span class="alert-pill alert-pill--${tone}">${escapeHtml(alert.severity || "Unknown")}</span>
      ${alert.urgency ? `<span class="alert-urgency">${escapeHtml(alert.urgency)}</span>` : ""}
    </div>
    ${alert.areaDesc ? `<p class="alert-sheet-area">${escapeHtml(alert.areaDesc)}</p>` : ""}
    <div class="alert-time-grid">
      <div><b>ONSET</b><span>${escapeHtml(fmtAlertTime(alert.onset))}</span></div>
      <div><b>EFFECTIVE</b><span>${escapeHtml(fmtAlertTime(alert.effective))}</span></div>
      <div><b>${endLabel}</b><span>${escapeHtml(endVal)}</span></div>
    </div>
    ${mapBtn}
    ${explainSlot}
    ${descHtml}
    ${instructionHtml}
    <div class="alert-issuer">${alert.senderName ? `Issued by ${escapeHtml(alert.senderName)} · ` : ""}NWS CAP</div>`;

  if (map && bounds) {
    document.getElementById("alert-show-map")?.addEventListener("click", () => {
      if (!state.overlays.has("warnings")) setOverlay("warnings", true);
      // On phones the sheet covers the area it zooms to.
      if (PHONE.matches) closeAlertSheet();
      map.fitBounds([[bounds[0], bounds[1]], [bounds[2], bounds[3]]], { padding: 60, maxZoom: 10 });
    });
  }
  if (state.ai && alertId) {
    void explainAlert(alertId).then((x) => {
      if (seq !== alertSheetSeq) return;
      const slot = document.getElementById("alert-explain-slot");
      if (!slot) return;
      if (!x) {
        slot.remove();
        return;
      }
      const chips = [x.timing ? `When: ${x.timing}` : "", x.impact ? `Impact: ${x.impact}` : ""].filter(Boolean);
      slot.innerHTML = `<b>✦ In plain English</b>${chips.length ? `<div class="alert-explain-chips">${chips.map((c) => `<span>${escapeHtml(c)}</span>`).join("")}</div>` : ""}<p>${escapeHtml(x.what)}</p>${x.do ? `<p><strong>Do:</strong> ${escapeHtml(x.do)}</p>` : ""}`;
    });
  }
}

$("alert-sheet-close").addEventListener("click", closeAlertSheet);

/** NWS alerts for the place, polled on their own cadence; a failed poll keeps the last result. */
let placeAlertCount = 0;
async function renderAlerts() {
  const { latitude, longitude } = state.place;
  const alerts = await fetchAlerts(latitude, longitude).catch(() => null);
  if (!alerts || latitude !== state.place.latitude || longitude !== state.place.longitude) return;
  state.alerts = alerts;
  void nwsNotifications.check(alerts.flatMap(a => a.feature ? [a.feature] : []));
  placeAlertCount = alerts.length;
  labelPanelToggle();
  drawAlertsList();
}

/** Minute-by-minute rain for the next hour from the radar nowcast (hidden when unavailable). */
async function renderNextHour() {
  const el = document.getElementById("nexthour");
  if (!el && !rainAlerts.enabled) return;
  const { latitude, longitude } = state.place;
  let nowcast: RadarNowcastResponse | null = null;
  try {
    nowcast = await weatherJson<RadarNowcastResponse>(
      `/api/nowcast/${latitude.toFixed(2)}/${longitude.toFixed(2)}`, AbortSignal.timeout(10_000),
    );
  } catch {
    /* no radar nowcast: leave the section hidden */
  }
  // A previous location or panel render must not replace a newer plan.
  if (latitude !== state.place.latitude || longitude !== state.place.longitude || (el && !document.body.contains(el))) return;
  rainAlerts.sync(nowcast, state.place.name);
  const points = nowcast?.points ?? [];
  if (!el) return;
  el.hidden = true;
  if (!points.length || !document.body.contains(el)) return;
  const skill = describeNowcastSkill(nowcast?.skill);
  const minutes = interpolateNowcast(points);
  // Snow, mix or ice starting this hour beats the rain headline.
  const winter = winterStart(nowcast);
  const headline = winter?.words ?? nextHourHeadline(minutes);
  const peak = Math.max(0.1, ...minutes);
  // Same call to action as the app's rain banner: rain within the hour and alerts not on yet.
  const offerAlerts = !rainAlerts.enabled && rainAlerts.supported && minutes.some((v) => v > (winter ? SNOW_START_IN_HR : RAIN_START_IN_HR));
  el.hidden = false;
  el.innerHTML =
    `<div class="section-label">NEXT HOUR</div>` +
    (headline ? `<p class="nexthour-headline">${escapeHtml(headline)}</p>` : "") +
    `<p class="nexthour-verdict">${escapeHtml(nowcastVerdict(minutes))}</p>` +
    (offerAlerts ? `<button id="notify-me" class="notify">Notify me before rain</button>` : "") +
    (skill ? `<p class="hint">${escapeHtml(skill.sentence)}${skill.beatsPersistence === false ? " · no better than a still radar" : ""}</p>` : "") +
    `<div class="minutebars">${minutes.map((v) => `<i class="${v > 0.01 ? "" : "dry"}" style="height:${v > 0.01 ? Math.max(8, (v / peak) * 100) : 6}%"></i>`).join("")}</div>` +
    `<div class="minute-axis"><span>Now</span><span>15m</span><span>30m</span><span>45m</span><span>60m</span></div>`;
}

let briefingAbort: AbortController | null = null;

/** Optional LLM narration: the card stays hidden unless a briefing actually arrives. */
async function renderBriefing() {
  briefingAbort?.abort();
  const el = document.getElementById("briefing");
  if (!el) return;
  if (!state.ai) {
    el.hidden = true;
    return;
  }
  briefingAbort = new AbortController();
  const b = await fetchBriefing(state.place, briefingAbort.signal);
  if (!b || !document.body.contains(el)) return;
  el.hidden = false;
  const hypeHtml = b.hype_check ? `<div class="briefing-hype">${escapeHtml(b.hype_check)}</div>` : "";
  el.innerHTML = `<div class="briefing-head"><span class="spark">✦</span><strong>${escapeHtml(b.headline || "Right now")}</strong></div><p>${escapeHtml(b.body)}</p>${hypeHtml}<small>AI summary · ${escapeHtml(b.model ?? "local model")}</small>`;
}

/** "Storm arriving in ~20 min" when a tracked cell's path crosses the chosen place. */
function renderThreat() {
  const el = document.getElementById("threat");
  if (!el) return;
  if (!overlays) {
    el.hidden = true;
    return;
  }
  const place: [number, number] = [state.place.longitude, state.place.latitude];
  const approaches = stormNotice.check(overlays.cells, place);
  const t = incomingStorm(overlays.cells, place);
  if (!t) {
    el.hidden = true;
    return;
  }
  const what = t.peakDbz >= 60 ? "Hail-producing storm" : t.peakDbz >= 50 ? "Heavy storm" : "Rain";
  const when = t.minutes === 0 ? "over you now" : `arriving in ~${t.minutes} min`;
  el.hidden = false;
  el.className = `threat ${t.peakDbz >= 55 ? "severe" : ""}`;
  const near = approaches[0];
  const notice = near ? `<span class="threat-notice"><b>${escapeHtml(approachCopy(near).title)}.</b> ${escapeHtml(approachCopy(near).body)}</span>` : "";
  el.innerHTML = `<strong>${what} ${when}</strong><span>${Math.round(t.peakDbz)} dBZ · moving ${compass(t.bearing)} at ${Math.round(t.speedMph)} mph</span>${notice}`;
}

async function airQualityNow(lat: number, lon: number): Promise<{ pm25: number | null; ozone: number | null }> {
  const nearest = (key: string) => {
    const frames = state.manifest?.layers[key]?.frames ?? [];
    let best: { ts: string; gap: number } | null = null;
    for (const f of frames) {
      const gap = Math.abs(Date.parse(f.timestamp) - Date.now());
      if (!best || gap < best.gap) best = { ts: f.timestamp, gap };
    }
    return best && best.gap <= 90 * 60_000 ? best.ts : null;
  };
  const read = async (key: string) => {
    const ts = nearest(key);
    return ts ? readPoint(key, key, ts, lat, lon).catch(() => null) : null;
  };
  const [pm25, ozone] = await Promise.all([read("air-quality"), read("ozone")]);
  return { pm25, ozone };
}

function toast(message: string) {
  const el = $("toast");
  el.textContent = message;
  el.hidden = false;
  window.setTimeout(() => (el.hidden = true), 3500);
}

// ---------- place ----------

let locateSeq = 0;

function setPlace(place: Place, fly = true) {
  locateSeq++;
  state.place = place;
  state.alerts = [];
  state.alertsExpanded = false;
  state.expandedDayIdx = null;
  state.snowBars = [];
  closeAlertSheet();
  state.forecastComparison = null;
  store("rng.place", place);
  // The closed panel must never show the last city's weather.
  $("panel-temp").textContent = "";
  placeAlertCount = 0;
  labelPanelToggle();
  renderLocationCard(null);
  addPlaceMarker();
  if (fly && map) map.flyTo({ center: [place.longitude, place.latitude], zoom: Math.max(map.getZoom(), 6.5), duration: 900 });
  void renderForecast();
}

// ---------- events ----------

let searchAbort: AbortController | null = null;
let results: Place[] = [];
let activeResult = -1;

/** A status row instead of results: "Searching…", "No places found", or a retry hint. */
let searchStatus: string | null = null;

function renderResults() {
  const list = $("search-results");
  list.hidden = results.length === 0 && !searchStatus;
  if (searchStatus && results.length === 0) {
    list.innerHTML = `<li class="status" aria-disabled="true">${escapeHtml(searchStatus)}</li>`;
    return;
  }
  list.innerHTML = results
    .map((p, i) => `<li role="option" data-i="${i}" aria-selected="${i === activeResult}">${escapeHtml(p.name)}<small>${escapeHtml(p.admin1 ?? "")}</small></li>`)
    .join("");
}

$("search-input").addEventListener("input", (e) => {
  const q = (e.target as HTMLInputElement).value.trim();
  searchAbort?.abort();
  if (q.length < 2) {
    results = [];
    searchStatus = null;
    renderResults();
    return;
  }
  searchAbort = new AbortController();
  const signal = searchAbort.signal;
  window.setTimeout(async () => {
    if (signal.aborted) return;
    results = [];
    searchStatus = "Searching…";
    renderResults();
    try {
      results = await searchPlaces(q, signal);
      activeResult = results.length ? 0 : -1;
      searchStatus = results.length ? null : "No places found";
    } catch {
      if (signal.aborted) return;
      // The geocoder can take several seconds on a cold query; a retry is usually instant.
      searchStatus = "Search is slow right now — press Enter to try again";
    }
    renderResults();
  }, 200);
});

$("search-input").addEventListener("keydown", (e) => {
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    activeResult = Math.max(0, Math.min(results.length - 1, activeResult + (e.key === "ArrowDown" ? 1 : -1)));
    renderResults();
  } else if (e.key === "Escape") {
    results = [];
    renderResults();
  }
});

$("search").addEventListener("submit", (e) => {
  e.preventDefault();
  if (results[activeResult]) choose(results[activeResult]);
  // No results yet (slow or failed search): Enter searches again.
  else $("search-input").dispatchEvent(new Event("input"));
});

$("search-results").addEventListener("click", (e) => {
  const li = (e.target as HTMLElement).closest("li[data-i]");
  if (li instanceof HTMLElement) choose(results[Number(li.dataset.i)]);
});

function choose(p: Place) {
  // The region is enough to see where people look; the place name stays out of analytics.
  track("place_chosen", { region: p.admin1 });
  results = [];
  searchStatus = null;
  renderResults();
  $<HTMLInputElement>("search-input").value = "";
  setPlace(p);
}

$("panel-body").addEventListener("click", (e) => {
  const t = e.target as HTMLElement;
  const viewBtn = t.closest<HTMLElement>("[data-view-mode]");
  if (viewBtn) {
    const next = viewBtn.dataset.viewMode === "advanced" ? "advanced" : "simple";
    if (next !== state.viewMode) {
      state.viewMode = next;
      store("rng.viewMode", next);
      void renderForecast(true);
    }
    return;
  }
  const alertBtn = t.closest<HTMLElement>("[data-alert-idx]");
  if (alertBtn) {
    const alert = state.alerts[Number(alertBtn.dataset.alertIdx)];
    if (alert) openAlertSheet(alert);
    return;
  }
  if (t.closest("#alerts-toggle-more")) {
    state.alertsExpanded = !state.alertsExpanded;
    drawAlertsList();
    return;
  }
  if (t.closest("[data-open-snow-map]")) {
    const target = state.manifest?.layers["snowfall-forecast"] ? "snowfall-forecast" : "snow-depth";
    showLayer(target);
    if (PHONE.matches) setPanelCollapsed(true);
    return;
  }
  const snowBarEl = t.closest<HTMLElement>("[data-snow-bar]");
  if (snowBarEl) {
    const bar = state.snowBars[Number(snowBarEl.dataset.snowBar)];
    const readout = document.querySelector<HTMLElement>("[data-snow-readout]");
    if (bar && readout) readout.textContent = formatSnowBarReadout(bar);
    return;
  }
  const dayBtn = t.closest<HTMLElement>("[data-day-idx]");
  if (dayBtn) {
    const idx = Number(dayBtn.dataset.dayIdx);
    state.expandedDayIdx = state.expandedDayIdx === idx ? null : idx;
    drawDailyList();
    return;
  }
  const modelBtn = t.closest<HTMLElement>("[data-forecast-model]");
  if (modelBtn) {
    const next = parseForecastModel(modelBtn.dataset.forecastModel) as ForecastModelId;
    if (next !== state.forecastModel) {
      state.forecastModel = next;
      state.expandedDayIdx = null;
      store("rng.forecastModel", next);
      void renderForecast(true);
    }
    return;
  }
  const altBtn = t.closest<HTMLElement>("[data-altitude-idx]");
  if (altBtn && state.altitudeData) {
    const idx = Number(altBtn.dataset.altitudeIdx);
    if (Number.isInteger(idx) && idx >= 0 && idx < state.altitudeData.levels.length) {
      state.altitudeIndex = idx;
      const el = document.getElementById("altitude-card");
      if (el) el.innerHTML = altitudeCardHtml(state.altitudeData);
    }
    return;
  }
  if (t.closest("#model-guide-btn")) {
    state.modelGuideOpen = !state.modelGuideOpen;
    const guide = document.getElementById("model-guide");
    if (guide) guide.hidden = !state.modelGuideOpen;
    document.getElementById("model-guide-btn")?.setAttribute("aria-expanded", String(state.modelGuideOpen));
    return;
  }
  if (t.closest("#compare-models-btn")) {
    state.compareModelsOpen = !state.compareModelsOpen;
    const el = document.getElementById("model-comparison");
    const btn = document.getElementById("compare-models-btn");
    if (btn) {
      btn.textContent = state.compareModelsOpen ? "Hide compare" : "Compare";
      btn.classList.toggle("active", state.compareModelsOpen);
    }
    if (el) {
      el.hidden = !state.compareModelsOpen;
      if (state.compareModelsOpen) {
        el.innerHTML = comparisonCardHtml(state.forecastComparison);
        const { latitude: lat, longitude: lon } = state.place;
        void fetchForecastComparison(lat, lon)
          .then((comp) => {
            if (lat !== state.place.latitude || lon !== state.place.longitude) return;
            state.forecastComparison = comp;
            const target = document.getElementById("model-comparison");
            if (target && state.compareModelsOpen) target.innerHTML = comparisonCardHtml(comp);
          })
          .catch(() => {
            const target = document.getElementById("model-comparison");
            if (target && state.compareModelsOpen) target.innerHTML = `<div class="compare-card muted">${COMPARE_UNAVAILABLE}</div>`;
          });
      }
    }
    return;
  }
  if (t.closest("#forecast-retry")) void renderForecast();
  else if (t.closest("#notify-me")) void enableRainAlerts();
  else if (t.closest("#wxmas-map")) void toggleWhiteChristmasDots();
  else if (t.closest("#sky-star-map")) showLayer(STARGAZING_LAYER.id);
  else if (t.closest("#sky-tonight-open") && state.forecast) {
    skyExpanded = true;
    void renderSkyTonight(state.forecast, state.place.latitude, state.place.longitude);
  }
});

const updateSnowBarReadout = (e: Event) => {
  const barEl = (e.target as HTMLElement).closest?.<HTMLElement>("[data-snow-bar]");
  if (!barEl) return;
  const bar = state.snowBars[Number(barEl.dataset.snowBar)];
  const readout = document.querySelector<HTMLElement>("[data-snow-readout]");
  if (bar && readout) readout.textContent = formatSnowBarReadout(bar);
};
$("panel-body").addEventListener("pointerover", updateSnowBarReadout);
$("panel-body").addEventListener("focusin", updateSnowBarReadout);

/** The sheet toggle and the next-hour button share one path, so the hint and card stay in step. */
async function enableRainAlerts() {
  await rainAlerts.setEnabled(true);
  if (!rainAlerts.enabled) toast(rainAlerts.message);
  renderSheet();
  void renderNextHour();
}

/** The closed panel hides the alert cards, so its button carries the count. */
function labelPanelToggle() {
  const collapsed = $("panel").classList.contains("collapsed");
  const button = $("panel-toggle");
  const alerts = placeAlertCount ? `, ${placeAlertCount} weather alert${placeAlertCount === 1 ? "" : "s"}` : "";
  button.classList.toggle("has-alerts", placeAlertCount > 0);
  button.setAttribute("aria-expanded", String(!collapsed));
  button.setAttribute("aria-label", (collapsed ? "Expand forecast" : "Collapse forecast") + alerts);
}

function setPanelCollapsed(collapsed: boolean) {
  $("panel").classList.toggle("collapsed", collapsed);
  labelPanelToggle();
}

$("panel-toggle").addEventListener("click", () => setPanelCollapsed(!$("panel").classList.contains("collapsed")));

/** Phones keep the map clear: only layers and locate float, the other controls live in the sheet. */
function placeControls() {
  const phone = PHONE.matches;
  const move = (slot: Element, ...ids: string[]) => slot.append(...ids.map((id) => $(id)));
  const row = document.querySelector(".control-row")!;
  $("sheet-quick").hidden = !phone;
  if (phone) {
    move($("slot-layers"), "layers");
    move($("slot-styles"), "styles");
    move($("slot-tools"), "globe-toggle", "isobars-toggle", "storms", "speed");
  } else {
    row.before($("layers"));
    move(row, "styles", "globe-toggle", "isobars-toggle", "locate", "sheet-toggle");
    $("zoom").before($("storms"), $("speed"));
  }
  if (map && mapCredits && mapZoom) {
    for (const control of [mapCredits, mapZoom]) if (map.hasControl(control)) map.removeControl(control);
    map.addControl(mapCredits, phone ? "bottom-left" : "bottom-right");
    map.addControl(mapZoom, "bottom-right");
  }
  setPanelCollapsed(phone && Boolean(map));
}
PHONE.addEventListener("change", () => {
  placeControls();
  TIME_FMT = timeFormat();
  showCurrentFrame();
});
placeControls();

// The timeline grows with notices and Level II details; the phone layout stacks on its real height.
new ResizeObserver(([entry]) => {
  document.documentElement.style.setProperty("--dock-h", `${Math.ceil(entry.borderBoxSize[0].blockSize)}px`);
}).observe(document.querySelector(".timeline")!);

$("layers").addEventListener("click", (e) => {
  const b = (e.target as HTMLElement).closest<HTMLButtonElement>("button[data-layer]");
  if (!b || b.dataset.layer === state.layer) return;
  state.layer = b.dataset.layer!;
  if (!replaying()) store("rng.layer", state.layer);
  track("layer_changed", { layer: state.layer });
  clearFrames();
  renderChips();
  rebuildFrames();
  if (PHONE.matches) toggleSheet(false);
});

/** Switch the map to a layer from outside the layer row (the sky card's star map link). */
function showLayer(id: string) {
  if (replaying() || state.layer === id || !layerAvailable(id)) return;
  state.layer = id;
  store("rng.layer", state.layer);
  track("layer_changed", { layer: state.layer });
  clearFrames();
  renderChips();
  rebuildFrames();
}

$("styles").addEventListener("click", (e) => {
  const b = (e.target as HTMLElement).closest<HTMLButtonElement>("button[data-style]");
  if (b && b.dataset.style !== state.mapStyle) {
    track("map_style_changed", { style: b.dataset.style });
    void applyMapStyle(b.dataset.style as MapStyleId);
  }
});

$("globe-toggle").addEventListener("click", () => {
  state.globe3d = !state.globe3d;
  store("rng.globe3d", state.globe3d);
  applyGlobeProjection();
  syncPacked();
  renderLegend();
  showCurrentFrame();
});

$("isobars-toggle").addEventListener("click", () => {
  state.isobars = !state.isobars;
  store("rng.isobars", state.isobars);
  void syncIsobarsLayer();
});

$("zoom").addEventListener("click", (e) => {
  const b = (e.target as HTMLElement).closest<HTMLButtonElement>("button[data-zoom]");
  if (!b || b.dataset.zoom === state.zoom) return;
  state.zoom = b.dataset.zoom as Zoom;
  track("timeline_range_changed", { range: state.zoom });
  renderChips();
  rebuildFrames(currentFrame()?.time);
});

$("speed").addEventListener("click", () => {
  state.speed = SPEEDS[(SPEEDS.indexOf(state.speed) + 1) % SPEEDS.length] ?? 1;
  store("rng.speed", state.speed);
  $("speed").textContent = `${state.speed}×`;
  if (state.playing) scheduleTick(BASE_TICK_MS / state.speed);
});

$("play").addEventListener("click", () => {
  setPlaying(!state.playing);
  track(state.playing ? "playback_started" : "playback_paused", { range: state.zoom, layer: state.layer });
});

$("axis").addEventListener("click", (event) => {
  const button = (event.target as Element).closest<HTMLButtonElement>("button[data-pos]");
  if (!button) return;
  setPlaying(false);
  state.pos = Number(button.dataset.pos);
  showCurrentFrame();
});

$("slider").addEventListener("input", (e) => {
  setPlaying(false);
  state.pos = Number((e.target as HTMLInputElement).value);
  showCurrentFrame();
});

function toggleSheet(open?: boolean) {
  const sheet = $("sheet");
  const show = open ?? sheet.hidden;
  const hadFocus = sheet.contains(document.activeElement);
  sheet.hidden = !show;
  $("sheet-toggle").setAttribute("aria-expanded", String(show));
  if (show) {
    toggleReplaySheet(false);
    closeAlertSheet();
  } else if (hadFocus) $("sheet-toggle").focus();
}
$("sheet-toggle").addEventListener("click", () => toggleSheet());
$("sheet-close").addEventListener("click", () => toggleSheet(false));

$("sheet-body").addEventListener("click", (e) => {
  const target = e.target as HTMLElement;
  if (target.closest("#archive-load")) {
    const input = document.getElementById("archive-date") as HTMLInputElement | null;
    if (input?.value) state.archiveDate = input.value;
    void loadArchiveDay();
    return;
  }
  if (target.closest("#archive-exit")) {
    state.archiveActive = false;
    state.archiveFrames = [];
    clearArchiveOverlay();
    renderSheet();
    return;
  }
  const b = target.closest<HTMLButtonElement>("[data-group] button[data-value]");
  if (!b) return;
  const group = b.closest<HTMLElement>("[data-group]")!.dataset.group;
  const value = b.dataset.value!;
  if (group === "archive-kind") {
    state.archiveKind = value as ArchiveKind;
    renderSheet();
    return;
  }
  if (group === "tornado-ef") {
    const nextEf = Math.max(-1, Math.min(5, Math.round(Number(value))));
    if (nextEf !== state.tornadoMinEf) {
      state.tornadoMinEf = nextEf;
      store("rng.tornadoMinEf", nextEf);
      void syncTornadoHistory(true);
    }
    renderSheet();
    return;
  }
  if (group === "product" && value !== state.product) {
    state.product = value as ProductId;
    if (!replaying()) store("rng.product", value);
    track("radar_product_changed", { product: value });
    rebuildFrames(currentFrame()?.time);
  } else if ((group === "severe" || group === "winter" || group === "coverage") && value !== state.layer) {
    state.layer = value;
    if (!replaying()) store("rng.layer", state.layer);
    track("layer_changed", { layer: state.layer });
    clearFrames();
    renderChips();
    rebuildFrames();
    return;
  } else if (group === "palette" && value !== state.palette) {
    state.palette = value as PaletteId;
    store("rng.palette", value);
    packed?.setPalette(state.palette);
    track("palette_changed", { palette: value });
    clearFrames();
    rebuildFrames(currentFrame()?.time);
  }
  renderSheet();
});

$("sheet-body").addEventListener("input", (e) => {
  const el = e.target as HTMLInputElement;
  if (el.id === "archive-date" && el.value) {
    state.archiveDate = el.value;
  } else if (el.id === "archive-slider") {
    state.archiveIndex = Number(el.value);
    const label = document.querySelector(".archive-time");
    if (label) label.textContent = state.archiveFrames[state.archiveIndex]?.timestamp ?? "";
    syncArchiveOverlay();
  }
});

$("sheet-body").addEventListener("input", (e) => {
  const el = e.target as HTMLInputElement;
  if (el.id !== "opacity") return;
  state.opacity = Number(el.value);
  packed?.setOpacity(state.opacity);
  const id = shownKey && cached.get(shownKey);
  if (id && map) map.setPaintProperty(id, "raster-opacity", state.opacity);
  if (level2) level2.repaint();
});

function setOverlay(id: OverlayId | "wind" | "ai" | "satellite", on: boolean) {
  track("overlay_toggled", { overlay: id, on });
  if (id === "satellite") {
    state.satellite = on;
    store("rng.satellite", on);
    satellite?.setEnabled(on);
    syncSatellite();
  } else if (id === "ai") {
    state.ai = on;
    store("rng.ai", on);
    void renderBriefing();
  } else if (id === "wind") {
    state.wind = on;
    store("rng.wind", on);
    wind?.setEnabled(on);
    if (on) void syncWind();
  } else {
    overlays?.setEnabled(id, on);
    store("rng.overlays", [...state.overlays]);
  }
  renderSheet();
}

$("sheet-body").addEventListener("change", (e) => {
  const el = e.target as HTMLInputElement;
  if (el.id === "nws-alert-level") {
    void nwsNotifications.setPreference(parseAlertPreference(el.value)).then(granted => {
      if (!granted) toast("Notifications are blocked or unavailable. Check browser permissions.");
    });
  } else if (el.id === "rain-alerts") {
    el.disabled = true;
    if (el.checked) void enableRainAlerts();
    else void rainAlerts.setEnabled(false).then(() => {
      renderSheet();
      void renderNextHour();
    });
  } else if (el.id === "stepped-bands") {
    // A table and a uniform swap on the GPU layer; tiles stay as they are.
    state.steppedBands = el.checked;
    store("rng.steppedBands", el.checked);
    packed?.setSmooth(!el.checked);
    track("stepped_bands_toggled", { on: el.checked });
    renderLegend();
  } else if (el.id === "show-weather-extras") {
    state.showWeatherExtras = el.checked;
    store("rng.showWeatherExtras", el.checked);
    if (!el.checked && overlays?.whiteChristmasOn) overlays.setWhiteChristmas(null);
    void renderForecast(true);
  } else if (el.id === "storm-notice") {
    void stormNotice.setEnabled(el.checked).then(renderThreat);
  } else if (el.id === "rain-alert-lead") {
    rainAlerts.setLead(el.value);
    void renderNextHour();
  } else if (el.id === "analytics") {
    void setAnalyticsEnabled(el.checked);
    if (!el.checked) timings.clear();
  } else if (el.id === "tornado-history-toggle") {
    state.tornadoHistory = el.checked;
    store("rng.tornadoHistory", el.checked);
    void syncTornadoHistory(true);
    renderSheet();
  } else if (el.id === "opacity") {
    // "input" fires on every drag tick; persist once on release.
    store("rng.opacity", state.opacity);
  }
  if (el.dataset.overlay === "canadianWarnings") {
    store("rng.canadianWarnings", el.checked);
    overlays?.setCanadianWarnings(el.checked);
  } else if (el.dataset.overlay) setOverlay(el.dataset.overlay as OverlayId | "wind" | "ai" | "satellite", el.checked);
});

function locate() {
  if (!navigator.geolocation) return toast("Location isn't available in this browser");
  const seq = ++locateSeq;
  navigator.geolocation.getCurrentPosition(
    async (pos) => {
      if (seq !== locateSeq) return;
      const { latitude, longitude } = pos.coords;
      const place = await reversePlace(latitude, longitude).catch(() => null);
      if (seq !== locateSeq) return;
      setPlace({ name: place?.name ?? "My location", admin1: place?.admin1, latitude, longitude });
    },
    (err) => {
      if (seq !== locateSeq) return;
      const card = cardAfterGeoError(err.code);
      if (card) renderLocationCard(card, true);
      else toast("Couldn't find your location");
    },
    { enableHighAccuracy: false, timeout: 10_000 },
  );
}

/** The pre-prompt before the browser's location dialog, or the recovery card after a denial. */
function renderLocationCard(kind: LocationCardKind | null, focus = false) {
  const el = $("location-card");
  el.hidden = !kind;
  if (!kind) return;
  const copy = LOCATION_CARD_COPY[kind];
  el.innerHTML =
    `<b>${copy.title}</b><p>${escapeHtml(copy.body(state.place.name))}</p><div class="actions">` +
    (copy.allow ? `<button data-action="allow" class="primary">Allow location</button>` : "") +
    `<button data-action="city" class="secondary">Choose a city</button></div>`;
  if (focus) el.querySelector<HTMLButtonElement>("button")?.focus();
}

$("location-card").addEventListener("click", (e) => {
  const action = (e.target as HTMLElement).closest<HTMLButtonElement>("button[data-action]")?.dataset.action;
  if (action === "allow") locate();
  else if (action === "city") {
    renderLocationCard(null);
    $("search-input").focus();
  }
});

$("locate").addEventListener("click", async () => {
  const step = locateClickStep(await queryLocationPermission());
  if (step === "locate") locate();
  else renderLocationCard(step, true);
});

const OVERLAY_KEYS: Record<string, OverlayId> = { w: "warnings", s: "storms", l: "lightning", h: "tropical" };

document.addEventListener("keydown", (e) => {
  if ((e.target as HTMLElement).closest("input") || e.metaKey || e.ctrlKey || e.altKey) return;
  const n = state.seq.length;
  if (e.key === " ") {
    e.preventDefault();
    setPlaying(!state.playing);
  } else if ((e.key === "ArrowRight" || e.key === "ArrowLeft") && n) {
    setPlaying(false);
    state.pos = (state.pos + (e.key === "ArrowRight" ? 1 : -1) + n) % n;
    showCurrentFrame();
  } else if (e.key === "Escape") {
    toggleSheet(false);
    toggleReplaySheet(false);
    closeAlertSheet();
    popup?.remove();
  } else if (OVERLAY_KEYS[e.key.toLowerCase()] && !replaying()) {
    const id = OVERLAY_KEYS[e.key.toLowerCase()];
    setOverlay(id, !state.overlays.has(id));
    toast(`${OVERLAYS.find((o) => o.id === id)!.name} ${state.overlays.has(id) ? "on" : "off"}`);
  }
});

// Click the map: an overlay feature if one is under the cursor, else the shown frame's value there.
const popup = map ? new maplibregl.Popup({ closeButton: true, maxWidth: "260px" }) : null;
let clickSeq = 0;
if (map && popup && overlays) {
  map.on("moveend", () => timings.mark("move"));
  map.on("webglcontextlost", () => timings.mark("contextlost"));
  map.on("click", async (e) => {
    const click = ++clickSeq;
    if (replaying()) return showReplayWarningPopup(e);
    const readout = timings.beginReadout();
    const outlook = pointOutlookHtml(e.lngLat.lng, e.lngLat.lat);
    const layers = overlays.clickable();
    const hit = layers.length ? map.queryRenderedFeatures(e.point, { layers })[0] : undefined;
    if (hit) {
      const html = describeFeature(hit, overlays.cells);
      if (html) {
        const isWarning = hit.layer.id.startsWith("ov-warnings");
        const rawAlertId = isWarning ? String(hit.properties?.id ?? "") : "";
        const alertId = isWarning && state.ai ? rawAlertId : "";
        const detailBtn = isWarning ? `<button type="button" class="popup-detail-btn" id="popup-alert-details">Full details ›</button>` : "";
        popup.setLngLat(e.lngLat).setHTML(`${html}${detailBtn}${alertId ? '<div class="explain muted">✦ Explaining…</div>' : ""}<div class="outlook-slot">Loading storm risk outlook…</div>`).addTo(map);
        if (isWarning) {
          document.getElementById("popup-alert-details")?.addEventListener("click", () => {
            const matched = state.alerts.find((a) => (a.id ?? a.feature?.properties?.id) === rawAlertId);
            if (matched) {
              openAlertSheet(matched);
            } else {
              const p = (hit.properties ?? {}) as Record<string, unknown>;
              openAlertSheet({
                id: rawAlertId || undefined,
                event: String(p.event ?? "Weather alert"),
                headline: p.headline ? String(p.headline) : null,
                severity: String(p.severity ?? "Unknown"),
                urgency: p.urgency ? String(p.urgency) : undefined,
                ends: p.ends ? String(p.ends) : null,
                expires: p.expires ? String(p.expires) : null,
                areaDesc: p.areaDesc ? String(p.areaDesc) : undefined,
                feature: {
                  id: rawAlertId || undefined,
                  geometry: (hit.geometry as { type: string; coordinates: unknown } | null) ?? null,
                  properties: { id: rawAlertId || undefined, event: String(p.event ?? "Weather alert"), severity: String(p.severity ?? "Unknown") },
                },
              });
            }
            popup.remove();
          });
        }
        void outlook.then((result) => {
          if (click !== clickSeq) return;
          const slot = popup.getElement()?.querySelector(".outlook-slot");
          if (slot) slot.innerHTML = result;
        });
        track("overlay_inspected", { layer: hit.layer.id });
        if (alertId) void fillExplanation(alertId, click);
        return;
      }
    }
    const frame = currentFrame();
    if (!frame) {
      popup.setLngLat(e.lngLat).setHTML('<div class="outlook-slot">Loading storm risk outlook…</div>').addTo(map);
      const html = await outlook;
      if (click === clickSeq) popup.setHTML(html);
      return;
    }
    const { lat, lng } = e.lngLat;
    popup.setLngLat(e.lngLat).setHTML('<div class="readout"><small>Reading…</small></div>').addTo(map);
    const detail: { note?: string | null } = {};
    const value = await readPoint(state.layer, frame.source, frame.timestamp, lat, lng, detail, readout).catch(() => null);
    if (click !== clickSeq || !popup.isOpen()) return;
    track("point_inspected", { layer: state.layer, source: frame.source, has_value: value != null });
    const title = forecastTitle(frame.source, frame.time, nowSec()) ?? SOURCE_TITLE[frame.source] ?? (LAYERS.find((l) => l.id === state.layer)?.name ?? severeLayer(state.layer)?.name ?? winterLayer(state.layer)?.name ?? "").toUpperCase();
    let text = "No data here";
    if (value != null) {
      if (state.layer === "radar") text = `${describeDbz(value)} <small>${Math.round(value)} dBZ</small>` + (detail.note ? `<small class="precip-note">${detail.note}</small>` : "");
      else if (state.layer === "air-quality") text = `AQI ${usAqiFromPm25(value)} · ${aqiLabel(usAqiFromPm25(value))} <small>${Math.round(value)} µg/m³</small>`;
      else if (state.layer === "ozone") text = `${Math.round(value)} ppb`;
      else if (["temperature", "feels-like", "dewpoint"].includes(state.layer)) text = `${Math.round(value)}°F`;
      else if (state.layer === "wind") text = `${Math.round(value)} mph`;
      else if (state.layer === "cloud") text = `${Math.round(value)}%`;
      else if (state.layer === NICE_DAY_LAYER.id) text = formatNiceDayReading(value) ?? `${Math.round(value)}`;
      else if (state.layer === STARGAZING_LAYER.id) text = (formatStargazingReading(value) ?? `${Math.round(value)}`) + (detail.note ? `<small class="precip-note">${escapeHtml(detail.note)}</small>` : "");
      else if (state.layer === TEMP_NORMAL_LAYER.id) text = formatAnomalyReading(value) ?? `${Math.round(value)}°F`;
      else if (state.layer === "precip-accum" || state.layer === "precip-24h") text = `${value.toFixed(2)} in`;
      else if (state.layer === "uv") text = `UV ${Math.round(value)} · ${uvCategory(value)}`;
      else if (severeLayer(state.layer)) text = formatSevereReading(state.layer, value) ?? `${value.toFixed(1)}`;
      else if (winterLayer(state.layer)) text = formatWinterReading(state.layer, value) ?? `${value.toFixed(2)}`;
      else text = `${value.toFixed(1)}`;
    }
    popup.setHTML(`<div class="readout"><b>${title}</b><div class="v">${text}</div><small>${lat.toFixed(3)}, ${lng.toFixed(3)}</small></div><div class="outlook-slot">Loading storm risk outlook…</div>`);
    if (readout) requestAnimationFrame(() => {
      if (click === clickSeq && popup.isOpen() && !document.hidden) readout.finish();
    });
    const outlookHtml = await outlook;
    if (click !== clickSeq) return;
    const slot = popup.getElement()?.querySelector(".outlook-slot");
    if (slot) slot.innerHTML = outlookHtml;
  });
}

/** Adds the LLM's plain-English take to an open warning popup, or quietly removes the placeholder. */
async function fillExplanation(alertId: string, click: number) {
  const x = await explainAlert(alertId);
  if (click !== clickSeq) return;
  const slot = popup?.getElement()?.querySelector<HTMLElement>(".explain");
  if (!slot) return;
  if (!x) return slot.remove();
  slot.classList.remove("muted");
  const extra = [x.timing ? `<p><strong>When:</strong> ${escapeHtml(x.timing)}</p>` : "", x.impact ? `<p><strong>Impact:</strong> ${escapeHtml(x.impact)}</p>` : ""].join("");
  slot.innerHTML = `<b>✦ In plain English</b><p>${escapeHtml(x.what)}</p>${extra}<p><strong>Do:</strong> ${escapeHtml(x.do)}</p>`;
}

if (map) {
  for (const id of ["ov-storm-cells", "ov-warnings-fill", "ov-tropical-position", "ov-tropical-points", "ov-watches-hit", "ov-discussions-hit", "tornado-history-lines", "tornado-history-points"]) {
    map.on("mouseenter", id, () => (map.getCanvas().style.cursor = "pointer"));
    map.on("mouseleave", id, () => (map.getCanvas().style.cursor = ""));
  }
}

// ---------- replay ----------

let l2PanelKey = "";

/** The Level II provenance line and panel for the shown sweep, and the MRMS fallback chip. */
function renderLevel2() {
  if (!level2) return;
  const fb = level2.fallback();
  const chip = $("level2-fallback");
  chip.hidden = !fb;
  if (fb) chip.textContent = `${fb.title} · ${fb.reason}`;
  const note = $("level2-note");
  const frame = closeUpOn && !replaying() ? currentFrame()?.level2 : undefined;
  note.hidden = !frame;
  if (!frame) {
    $("level2-panel").hidden = true;
    l2PanelKey = "";
    return;
  }
  const p = level2.provenanceHtml(frame);
  const key = `${frame.path}|${p.line}|${p.range}`;
  if (key === l2PanelKey) return;
  l2PanelKey = key;
  $("level2-line").textContent = p.line;
  $("level2-range").textContent = p.range;
  $("level2-rows").innerHTML = p.panel;
}

$("level2-note").addEventListener("click", () => {
  const panel = $("level2-panel");
  panel.hidden = !panel.hidden;
  $("level2-note").setAttribute("aria-expanded", String(!panel.hidden));
});

if (map && level2) {
  map.on("zoom", () => level2.sync());
  map.on("moveend", () => {
    level2.sync();
    renderLevel2();
    if (state.tornadoHistory) void syncTornadoHistory();
  });
}

const EMPTY_FC = { type: "FeatureCollection" as const, features: [] };
let liveLayer = state.layer;
let replayWarnKey = "";
let replayCases: ReplayCase[] = [];

const replayZone = () => state.replay?.case.timezone ?? "UTC";

/** Absolute historical date, time and zone; never "Now". */
function renderReplayTimeline(frame: Frame | undefined, slider: HTMLInputElement) {
  const layerName = LAYERS.find((l) => l.id === state.layer)?.name ?? severeLayer(state.layer)?.name ?? winterLayer(state.layer)?.name ?? "Radar";
  if (!frame) {
    $("frame-title").textContent = state.replay?.error ? "Replay unavailable" : "Loading replay…";
    $("frame-time").innerHTML = "&nbsp;";
    return;
  }
  const label = replayTimeLabel(frame.time, replayZone());
  const note = replayFrameNote(frame, replayZone());
  const product = state.layer === "radar" && state.product === "radar-composite" ? " · composite" : "";
  $("frame-title").textContent = `${layerName}${product} · Historical replay`;
  $("frame-time").textContent = note ? `${label} · ${note}` : label;
  slider.setAttribute("aria-valuetext", `Historical replay, ${label}`);
}

function renderReplayAxis() {
  const n = state.seq.length;
  $("track-segments").innerHTML = n ? `<span class="past" style="left:0;right:0"></span>` : "";
  $("axis").innerHTML = n
    ? [0, 0.25, 0.5, 0.75, 1].map((f) => `<span>${escapeHtml(replayClockLabel(state.frames[state.seq[Math.round(f * (n - 1))]].time, replayZone()))}</span>`).join("")
    : "";
}

function renderReplaySheet() {
  const seg = (group: string, items: [string, string, string?][], current: string) =>
    `<div class="segmented wide" role="radiogroup" data-group="${group}">${items
      .map(([id, name, hint]) => `<button role="radio" data-value="${id}" aria-checked="${id === current}"${hint ? ` title="${hint}"` : ""}>${name}</button>`)
      .join("")}</div>`;
  const severe = SEVERE_LAYERS.filter((l) => layerAvailable(l.id));
  $("sheet-body").innerHTML = `
    <div class="sheet-section"><div class="section-label">RADAR</div>
      ${layerAvailable("radar-composite") ? seg("product", (Object.keys(PRODUCTS) as ProductId[]).map((id) => [id, PRODUCTS[id].name, PRODUCTS[id].hint]), state.product) : ""}
      <p class="hint">${PRODUCTS[state.product].hint}</p>
      <label class="range-row"><span>Opacity</span><input id="opacity" type="range" min="0.3" max="1" step="0.05" value="${state.opacity}" aria-label="Radar opacity" /></label>
    </div>
    ${severe.length ? `<div class="sheet-section"><div class="section-label">SEVERE</div>
      ${seg("severe", severe.map((l) => [l.id, l.name, l.hint]), state.layer)}
      <p class="hint">${escapeHtml(severeLayer(state.layer)?.hint ?? "Hail, storm rotation and storm height")} · ${SEVERE_CREDIT}</p>
    </div>` : ""}
    <div class="sheet-section"><p class="hint">Replay shows archived radar and the warnings in force at each moment, in the classic palette. Live overlays, forecasts and point readings are off until you return to live.</p></div>`;
}

function renderReplayBanner() {
  const el = $("replay-banner");
  el.hidden = !state.replay;
  if (state.replay) el.innerHTML = bannerHtml(state.replay.case, state.replay.error);
}

/** Draw the warning versions in force at the playhead; only a changed set redraws. */
function syncReplayWarnings() {
  const r = state.replay;
  const frame = currentFrame();
  if (!replaying() || !r || !frame) return;
  const fc = replayWarningCollection(r.warnings, frame.time * 1000);
  const key = replayWarningKey(fc);
  if (key === replayWarnKey) return;
  replayWarnKey = key;
  overlays?.setReplayWarnings(fc as never);
}

function showReplayWarningPopup(e: maplibregl.MapMouseEvent) {
  if (!map || !overlays || !popup) return;
  const layers = overlays.clickable();
  const hit = layers.length ? map.queryRenderedFeatures(e.point, { layers })[0] : undefined;
  if (!hit) return popup.remove();
  const p = hit.properties as Record<string, unknown>;
  const copy = replayWarningCopy(p, replayZone());
  const color = WARNING_COLORS.find(([ev]) => ev === p.event)?.[1] ?? "#9aa4be";
  popup
    .setLngLat(e.lngLat)
    .setHTML(
      `<div class="readout"><b style="color:${color}">${escapeHtml(copy.title).toUpperCase()}</b>${copy.badge ? `<div class="pill danger">${escapeHtml(copy.badge)}</div>` : ""}` +
        `<div class="v">${escapeHtml(copy.lines[0] ?? "")}</div><small>${escapeHtml(copy.lines.slice(1).join(" · "))}</small></div>`,
    )
    .addTo(map);
}

const paddedBounds = (b: [number, number, number, number]): [[number, number], [number, number]] => {
  const dx = (b[2] - b[0]) / 2;
  const dy = (b[3] - b[1]) / 2;
  return [[b[0] - dx, b[1] - dy], [b[2] + dx, b[3] + dy]];
};

async function enterReplay(c: ReplayCase) {
  sourceGuard.cancel();
  const ticket = sourceGuard.ticket();
  if (!replaying()) liveLayer = state.layer;
  setPlaying(false);
  popup?.remove();
  toggleReplaySheet(false);
  toggleSheet(false);
  state.source = { kind: "replay", caseId: c.id, revision: c.revision };
  state.replay = { case: c, manifest: null, warnings: null, error: null };
  level2?.sync();
  closeUpOn = false;
  document.body.classList.remove("closeup");
  state.frames = [];
  state.seq = [];
  state.pos = 0;
  replayWarnKey = "";
  if (!(REPLAY_LAYERS as readonly string[]).includes(state.layer)) state.layer = "radar";
  clearFrames();
  syncPacked();
  satellite?.setEnabled(false);
  wind?.setEnabled(false);
  overlays?.setReplay(true);
  overlays?.setReplayWarnings(EMPTY_FC);
  document.body.classList.add("replay");
  map?.setMaxBounds(null);
  map?.fitBounds([[c.bounds[0], c.bounds[1]], [c.bounds[2], c.bounds[3]]], { padding: 40, duration: 0 });
  map?.setMaxBounds(paddedBounds(c.bounds));
  renderReplayBanner();
  renderRadarStatus();
  renderChips();
  renderLegend();
  renderTimeline();
  renderAxis();
  try {
    const [manifest, warnings] = await Promise.all([fetchReplayManifest(c, ticket.signal), fetchReplayWarnings(c, ticket.signal)]);
    if (!ticket.current()) return;
    state.replay.manifest = manifest;
    state.replay.warnings = warnings;
    renderChips();
    rebuildFrames();
  } catch (err) {
    if (!ticket.current()) return;
    console.error(err);
    state.replay.error = "Couldn't load this replay. The live radar is not shown in its place.";
    renderReplayBanner();
    renderTimeline();
  }
}

/** Leave replay: drop every case frame, then show live only after a fresh manifest arrives. */
async function returnToLive() {
  sourceGuard.cancel();
  setPlaying(false);
  popup?.remove();
  state.source = LIVE_SOURCE;
  state.replay = null;
  state.frames = [];
  state.seq = [];
  state.pos = 0;
  state.manifest = null;
  state.manifestLoading = true;
  state.layer = liveLayer;
  replayWarnKey = "";
  clearFrames();
  level2?.sync();
  document.body.classList.remove("replay");
  map?.setMaxBounds(null);
  overlays?.setReplay(false);
  satellite?.setEnabled(state.satellite);
  wind?.setEnabled(state.wind);
  syncPacked();
  renderReplayBanner();
  renderChips();
  renderLegend();
  renderTimeline();
  renderAxis();
  renderRadarStatus();
  await refreshManifest();
  if (!replaying()) showCurrentFrame();
}

function toggleReplaySheet(open?: boolean) {
  const sheet = $("replay-sheet");
  const show = open ?? sheet.hidden;
  const hadFocus = sheet.contains(document.activeElement);
  sheet.hidden = !show;
  $("storms").setAttribute("aria-expanded", String(show));
  if (!show) {
    if (hadFocus) $(PHONE.matches ? "sheet-toggle" : "storms").focus();
    return;
  }
  toggleSheet(false);
  closeAlertSheet();
  if (PHONE.matches) $("replay-close").focus();
  void loadCatalogue();
}

let catalogueTicket = 0;
async function loadCatalogue() {
  const mine = ++catalogueTicket;
  const body = $("replay-body");
  body.innerHTML = `<p class="hint">Loading famous storms…</p>`;
  try {
    const { cases } = await fetchReplayCatalogue();
    if (mine !== catalogueTicket) return;
    replayCases = cases;
    body.innerHTML = pickerHtml(cases);
  } catch (err) {
    if (mine !== catalogueTicket) return;
    console.error(err);
    body.innerHTML = `<p class="hint" role="alert">Couldn't load the replay list.</p><button id="replay-list-retry" class="retry" type="button">Retry</button>`;
  }
}

$("storms").addEventListener("click", () => toggleReplaySheet());
$("replay-close").addEventListener("click", () => toggleReplaySheet(false));
$("replay-body").addEventListener("click", (e) => {
  const t = e.target as HTMLElement;
  if (t.closest("#replay-list-retry")) return void loadCatalogue();
  const b = t.closest<HTMLButtonElement>("button[data-case]");
  const c = b && replayCases.find((x) => x.id === b.dataset.case && x.revision === b.dataset.revision);
  if (c) void enterReplay(c);
});
$("replay-banner").addEventListener("click", (e) => {
  const t = e.target as HTMLElement;
  if (t.closest("#return-live")) void returnToLive();
  else if (t.closest("#replay-retry") && state.replay) void enterReplay(state.replay.case);
});

// ---------- boot ----------

// Every style (first load and each switch) needs the overlays put back.
if (map) {
  map.on("style.load", () => {
    styleReady = true;
    overlays?.install();
    addPlaceMarker();
    showCurrentFrame();
    applyGlobeProjection();
    void syncIsobarsLayer();
    syncArchiveOverlay();
    if (state.tornadoHistory) void syncTornadoHistory(true);
  });
}

if (overlays) overlays.onStorms = renderThreat;

/** The basemap style is the one boot request that cannot be retried later; without it the page is blank. */
async function boot() {
  $("boot-error").hidden = true;
  renderRadarStatus();
  if (map) {
    try {
      const start = performance.now();
      const style = await loadStyle(state.mapStyle);
      map.once("load", () => timings.record("map", performance.now() - start));
      map.setStyle(style);
    } catch (err) {
      console.error(err);
      $("boot-error").hidden = false;
      $("panel-body").innerHTML = '<p class="muted">The radar API is unreachable.</p>';
      renderRadarStatus();
      return;
    }
    // Only reflectivity has a built-in table; other layers turn packed once the server tables arrive.
    if (packed)
      void serverPalettesReady.then((p) => {
        if (!p) return;
        packed.setServerPalettes(p);
        syncPacked();
        showCurrentFrame();
      });
    await refreshManifest();
    const alertBounds = new URL(location.href).searchParams.get("alertBounds");
    if (alertBounds) {
      try { openNotificationRadar(parseAlertBounds(JSON.parse(alertBounds))); } catch { /* invalid link */ }
      const url = new URL(location.href);
      url.searchParams.delete("alertBounds");
      history.replaceState(null, "", url);
    }
    startReplay();
    overlays?.start();
    if (rainAlerts.enabled) void rainAlerts.connect();
    if (state.wind) setOverlay("wind", true);
    void renderForecast();
  } else {
    void renderForecast();
    void refreshManifest();
    startReplay();
    if (rainAlerts.enabled) void rainAlerts.connect();
  }
  startPeriodic(() => void refreshManifest(), MANIFEST_POLL_MS);
  // Keep "Now" and the radar age honest between manifest polls.
  startPeriodic(() => {
    if (replaying()) return;
    renderTimeline();
    renderRadarStatus();
  }, 30_000);
  startPeriodic(() => void renderBriefing(), 10 * 60_000);
  startPeriodic(() => void renderNextHour(), 60_000);
  startPeriodic(() => void renderForecast(true), FORECAST_REFRESH_MS);
  startPeriodic(() => void renderAlerts(), ALERTS_REFRESH_MS);
}

document.addEventListener("click", (event) => {
  if (!(event.target as HTMLElement).closest("#test-nws-alert")) return;
  void nwsNotifications.test().then(ok => toast(ok ? "Test alert sent" : "Notifications are blocked or unavailable. Check browser permissions."));
});

$("boot-retry").addEventListener("click", () => void boot());
$("radar-notice").addEventListener("click", (e) => {
  const b = (e.target as HTMLElement).closest<HTMLButtonElement>("#radar-retry");
  if (!b) return;
  b.disabled = true;
  noticeKey = "";
  void refreshManifest();
});
document.documentElement.dataset.map = state.mapStyle;
renderChips();
renderRadarStatus();
const hasStoredPlace = (() => {
  try {
    return localStorage.getItem("rng.place") !== null;
  } catch {
    return false;
  }
})();
void queryLocationPermission().then((permission) => {
  const step = bootLocationStep(permission, hasStoredPlace);
  if (step === "locate") locate();
  else if (step === "card") renderLocationCard("undetermined");
});
void boot();
