import { afterEach, describe, expect, it, vi } from "vitest";
import type { Map as MLMap, MapGeoJSONFeature } from "maplibre-gl";
import { advance, compass, describeFeature, distanceKm, incomingStorm, lightningWithAge, Overlays, parseStorms, stormGeoJSON, type StormCell } from "./overlays";

const cell = (over: Partial<StormCell> = {}): StormCell => ({
  history: [[0, -86.4, 42.96], [300, -86.3, 42.96], [600, -86.2, 42.96]],
  id: 1,
  lon: -86.2,
  lat: 42.96,
  peakDbz: 56,
  areaKm2: 120,
  speedMph: 37.3,
  bearing: 90,
  confidence: 0.9,
  eastKmh: 60,
  northKmh: 0,

  ...over,
});

describe("storm tracks", () => {
  it("parses the /api/storms payload", () => {
    const [c] = parseStorms({
      type: "FeatureCollection",
      features: [{
        type: "Feature",
        geometry: { type: "Point", coordinates: [-100, 45] },
        properties: { cell_id: 7, peak_dbz: 58, area_km2: 40, tracking_confidence: 0.8, tracking_vector: { east_kmh: 30, north_kmh: 10, speed_kmh: 31.6, bearing_deg: 71.6 }, track_history: [[1, -100.1, 45], [2, -100, 45]] },
      }],
    });
    expect(c).toMatchObject({ id: 7, peakDbz: 58, eastKmh: 30, bearing: 71.6 });
    expect(c.speedMph).toBeCloseTo(19.6, 1);
    expect(c.history).toHaveLength(2);
  });

  it("advances 60 km/h east by ~60 km in an hour", () => {
    const [lon, lat] = advance(-86, 43, 60, 0, 60);
    expect(distanceKm([-86, 43], [lon, lat])).toBeCloseTo(60, 0);
    expect(lat).toBeCloseTo(43, 6);
  });

  it("draws paths only for confidently tracked, moving cells", () => {
    const g = stormGeoJSON([cell(), cell({ id: 2, confidence: 0.1 }), cell({ id: 3, speedMph: 1 }), cell({ id: 4, history: [] })]);
    expect(g.cells.features).toHaveLength(4);
    expect(g.tracks.features).toHaveLength(1);
    expect(g.ticks.features.map((f) => f.properties?.label)).toEqual(["15", "30", "45", "60"]);
    expect(g.cones.features).toHaveLength(1);
  });
});

describe("incomingStorm", () => {
  const grandRapids: [number, number] = [-85.67, 42.96];

  it("finds a cell whose path crosses the place and when", () => {
    // ~43 km west moving east at 60 km/h → ~40-45 min out.
    const t = incomingStorm([cell()], grandRapids);
    expect(t).not.toBeNull();
    expect(t!.minutes).toBeGreaterThanOrEqual(30);
    expect(t!.minutes).toBeLessThanOrEqual(50);
  });

  it("reports a cell already overhead as now", () => {
    expect(incomingStorm([cell({ lon: -85.68 })], grandRapids)?.minutes).toBe(0);
  });

  it("ignores cells moving away or untracked", () => {
    expect(incomingStorm([cell({ eastKmh: -60, bearing: 270 })], grandRapids)).toBeNull();
    expect(incomingStorm([cell({ confidence: 0 })], grandRapids)).toBeNull();
  });
});

describe("helpers", () => {
  it("labels compass bearings", () => {
    expect([0, 44, 91, 180, 270, 359].map(compass)).toEqual(["N", "NE", "E", "S", "W", "N"]);
  });

  it("adds strike age", () => {
    const fc = lightningWithAge({ type: "FeatureCollection", features: [{ type: "Feature", geometry: { type: "Point", coordinates: [0, 0] }, properties: { time: 100 } }] }, 160);
    expect(fc.features[0].properties?.age_s).toBe(60);
  });
});

describe("describeFeature", () => {
  const feature = (layer: string, properties: Record<string, unknown>) => ({ layer: { id: layer }, properties }) as unknown as MapGeoJSONFeature;

  it("escapes tropical category and wind fields", () => {
    const xss = '<img src=x onerror="alert(1)">';
    for (const [layer, props] of [
      ["ov-tropical-position", { name: "A", category: xss, wind_mph: xss }],
      ["ov-tropical-points", { name: "A", wind_mph: xss }],
    ] as const) {
      const html = describeFeature(feature(layer, props), []);
      expect(html).not.toContain("<img");
      expect(html).toContain("&lt;img");
    }
  });
});

describe("SPC product panels", () => {
  it("shows escaped full text, watch probabilities and source", () => {
    const f = { layer: { id: "ov-watches-hit" }, properties: { id: "2026-ww-0001", type: "tornado", number: 1,
      issued: "2026-11-08T00:00:00Z", expires: "2099-01-01T00:00:00Z", text: "Full <script>text</script>",
      geometry_note: "Aviation watch approximation", probabilities: JSON.stringify([{ label: "Strong tornadoes", value: "<5%" }]) } } as unknown as MapGeoJSONFeature;
    const html = describeFeature(f, []);
    expect(html).toContain("Tornado watch #1");
    expect(html).toContain("Full &lt;script&gt;text&lt;/script&gt;");
    expect(html).toContain("Strong tornadoes");
    expect(html).toContain("&lt;5%");
    expect(html).toContain("NOAA/NWS Storm Prediction Center");
    expect(html).toContain("Aviation watch approximation");
    f.properties.expires = "2000-01-01T00:00:00Z";
    expect(describeFeature(f, [])).toBe("");
  });
});

describe("Overlays lightning pulse lifecycle", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("does not run the 20 fps pulse loop when lightning is disabled or empty, and stops when turned off", async () => {
    vi.useFakeTimers();
    const rafCallbacks: FrameRequestCallback[] = [];
    const raf = vi.fn((cb: FrameRequestCallback) => {
      rafCallbacks.push(cb);
      return rafCallbacks.length;
    });
    const caf = vi.fn();
    vi.stubGlobal("window", globalThis);
    vi.stubGlobal("document", { visibilityState: "visible", addEventListener: vi.fn() });
    vi.stubGlobal("requestAnimationFrame", raf);
    vi.stubGlobal("cancelAnimationFrame", caf);
    vi.stubGlobal("fetch", vi.fn(async (url: string) => ({
      ok: true,
      json: async () =>
        url === "/api/lightning"
          ? { type: "FeatureCollection", features: [{ type: "Feature", geometry: { type: "Point", coordinates: [-85, 42] }, properties: { time: Date.now() / 1000 } }] }
          : { type: "FeatureCollection", features: [] },
    })));

    const setPaintProperty = vi.fn();
    const map = {
      getLayer: vi.fn((id: string) => (id === "ov-lightning-pulse" ? {} : undefined)),
      getSource: vi.fn(() => ({ setData: vi.fn() })),
      getStyle: vi.fn(() => ({ layers: [] })),
      setLayoutProperty: vi.fn(),
      setPaintProperty,
    } as unknown as MLMap;

    const overlays = new Overlays(map, new Set());
    overlays.start(true);
    expect(raf).not.toHaveBeenCalled();

    overlays.setEnabled("lightning", true);
    await vi.advanceTimersByTimeAsync(0);
    expect(raf).toHaveBeenCalledTimes(1);

    // Run one pulse frame and verify paint updates.
    rafCallbacks.shift()!(16);
    expect(setPaintProperty).toHaveBeenCalledWith("ov-lightning-pulse", "circle-radius", expect.any(Number));

    // Disabling lightning cancels the scheduled timer so no further frames fire.
    overlays.setEnabled("lightning", false);
    setPaintProperty.mockClear();
    vi.advanceTimersByTime(500);
    expect(setPaintProperty).not.toHaveBeenCalled();
  });
});

describe("Overlays visibility catch-up", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("expires stale warnings and refreshes overdue overlays when the tab shows again", async () => {
    vi.useFakeTimers();
    const listeners: (() => void)[] = [];
    const doc = { visibilityState: "visible", addEventListener: (_: string, fn: () => void) => listeners.push(fn) };
    vi.stubGlobal("window", globalThis);
    vi.stubGlobal("document", doc);
    vi.stubGlobal("requestAnimationFrame", vi.fn());
    vi.stubGlobal("cancelAnimationFrame", vi.fn());
    const ends = new Date(Date.now() + 60_000).toISOString();
    const fetchMock = vi.fn(async (url: string) => ({
      ok: true,
      json: async () => ({
        type: "FeatureCollection",
        features: url === "/api/alerts/map" ? [{ type: "Feature", geometry: null, properties: { event: "Tornado Warning", ends } }] : [],
      }),
    }));
    vi.stubGlobal("fetch", fetchMock);
    const warningData: number[] = [];
    const map = {
      getLayer: vi.fn(() => undefined),
      getSource: vi.fn((id: string) => ({ setData: (fc: { features: unknown[] }) => id === "ov-warnings" && warningData.push(fc.features.length) })),
      getStyle: vi.fn(() => ({ layers: [] })),
      setLayoutProperty: vi.fn(),
      setPaintProperty: vi.fn(),
    } as unknown as MLMap;

    const overlays = new Overlays(map, new Set(["warnings"]));
    overlays.start(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(warningData).toEqual([1]);
    const warningFetches = () => fetchMock.mock.calls.filter(([u]) => u === "/api/alerts/map").length;
    expect(warningFetches()).toBe(1);

    doc.visibilityState = "hidden";
    await vi.advanceTimersByTimeAsync(5 * 60_000);
    expect(warningFetches()).toBe(1);

    doc.visibilityState = "visible";
    fetchMock.mockImplementation(async () => new Promise(() => {}));
    listeners.forEach((fn) => fn());
    expect(warningData.at(-1)).toBe(0);
    expect(warningFetches()).toBe(2);
  });
});
