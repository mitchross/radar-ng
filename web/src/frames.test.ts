import { describe, expect, it } from "vitest";
import { buildFrames, isForecastSource, longZoomLabel, nowIndex, offsetLabel, playbackSequence, refreshKeepTime, sameFrames, type Manifest } from "./frames";

const NOW = 1_800_000_000;
const iso = (s: number) => new Date(s * 1000).toISOString();
const manifest: Manifest = {
  layers: {
    radar: { frames: Array.from({ length: 121 }, (_, i) => ({ timestamp: iso(NOW - (120 - i) * 120), path: `r${i}` })) },
    nowcast: { frames: Array.from({ length: 12 }, (_, i) => ({ timestamp: iso(NOW + (i + 1) * 300), path: `n${i}` })) },
    "radar-hrrr": { frames: Array.from({ length: 47 }, (_, i) => ({ timestamp: iso(NOW + (i + 1) * 3600), path: `h${i}` })) },
  },
};

describe("buildFrames", () => {
  it("merges observed, nowcast (to +60m) and HRRR (beyond) in time order", () => {
    const frames = buildFrames(manifest, "radar", NOW);
    expect(frames.filter((f) => f.source === "nowcast")).toHaveLength(12);
    // HRRR's +1h frame is covered by the nowcast window.
    expect(frames.filter((f) => f.source === "radar-hrrr")).toHaveLength(46);
    for (let i = 1; i < frames.length; i++) expect(frames[i].time).toBeGreaterThan(frames[i - 1].time);
    expect(frames[nowIndex(frames, NOW)].time).toBe(NOW);
  });
});

describe("GFS long range", () => {
  const withGfs: Manifest = {
    layers: {
      ...manifest.layers,
      "radar-gfs": { frames: Array.from({ length: 61 }, (_, i) => ({ timestamp: iso(NOW + (i + 24) * 3600), path: `g${i}` })) },
    },
  };

  it("plays GFS only after HRRR's last frame and stops at +84h", () => {
    const frames = buildFrames(withGfs, "radar", NOW);
    const gfs = frames.filter((f) => f.source === "radar-gfs");
    expect(gfs[0].time).toBe(NOW + 48 * 3600);
    expect(gfs[gfs.length - 1].time).toBe(NOW + 84 * 3600);
    expect(gfs).toHaveLength(37);
    expect(gfs.every((f) => f.maxZoom === 6)).toBe(true);
    expect(frames.filter((f) => f.source === "radar-hrrr")).toHaveLength(46);
    expect(longZoomLabel(frames, NOW)).toBe("84h");
    expect(longZoomLabel(buildFrames(manifest, "radar", NOW), NOW)).toBe("47h");
  });

  it("fills from +1h when HRRR is missing, and is never the live frame", () => {
    const { "radar-hrrr": _hrrr, ...rest } = withGfs.layers;
    const frames = buildFrames({ layers: rest }, "radar", NOW);
    expect(frames.find((f) => f.source === "radar-gfs")!.time).toBe(NOW + 24 * 3600);
    expect(isForecastSource("radar-gfs")).toBe(true);
    expect(frames[nowIndex(frames, NOW)].source).toBe("radar");
  });

  it("extends temperature past HRRR with temperature-gfs out to +84h", () => {
    const tempManifest: Manifest = {
      layers: {
        temperature: { frames: Array.from({ length: 48 }, (_, i) => ({ timestamp: iso(NOW + i * 3600), path: `t${i}` })) },
        "temperature-gfs": { frames: Array.from({ length: 61 }, (_, i) => ({ timestamp: iso(NOW + (i + 24) * 3600), path: `tg${i}` })) },
      },
    };
    const frames = buildFrames(tempManifest, "temperature", NOW);
    const gfs = frames.filter((f) => f.source === "temperature-gfs");
    expect(gfs[0].time).toBe(NOW + 48 * 3600);
    expect(gfs[gfs.length - 1].time).toBe(NOW + 84 * 3600);
    expect(gfs).toHaveLength(37);
    expect(gfs.every((f) => f.maxZoom === 6)).toBe(true);
    expect(gfs.every((f) => f.minZoom === 3)).toBe(true);
    expect(isForecastSource("temperature-gfs")).toBe(true);
    expect(longZoomLabel(frames, NOW)).toBe("84h");
  });

  it("extends wind and cloud past HRRR with wind-gfs and cloud-gfs at z3", () => {
    const m: Manifest = {
      layers: {
        wind: { frames: Array.from({ length: 48 }, (_, i) => ({ timestamp: iso(NOW + i * 3600), path: `w${i}` })) },
        "wind-gfs": {
          min_zoom: 3,
          frames: Array.from({ length: 61 }, (_, i) => ({ timestamp: iso(NOW + (i + 24) * 3600), path: `wg${i}` })),
        },
        cloud: { frames: Array.from({ length: 48 }, (_, i) => ({ timestamp: iso(NOW + i * 3600), path: `c${i}` })) },
        "cloud-gfs": {
          min_zoom: 3,
          frames: Array.from({ length: 61 }, (_, i) => ({ timestamp: iso(NOW + (i + 24) * 3600), path: `cg${i}` })),
        },
        "radar-na": { min_zoom: 2, max_zoom: 9, frames: [{ timestamp: iso(NOW - 360), path: "2026-12-16T22:54:00Z" }] },
        "precip-sat": { min_zoom: 2, max_zoom: 6, frames: [{ timestamp: iso(NOW - 1800), path: "2026-12-16T22:30:00Z" }] },
      },
    };
    const windGfs = buildFrames(m, "wind", NOW).filter((f) => f.source === "wind-gfs");
    const cloudGfs = buildFrames(m, "cloud", NOW).filter((f) => f.source === "cloud-gfs");
    expect(windGfs).toHaveLength(37);
    expect(windGfs[0].minZoom).toBe(3);
    expect(cloudGfs).toHaveLength(37);
    expect(cloudGfs[0].minZoom).toBe(3);
    expect(isForecastSource("wind-gfs")).toBe(true);
    expect(isForecastSource("cloud-gfs")).toBe(true);

    const radarNa = buildFrames(m, "radar-na", NOW);
    expect(radarNa).toHaveLength(1);
    expect(radarNa[0].minZoom).toBe(2);
    expect(radarNa[0].maxZoom).toBe(9);
    const precipSat = buildFrames(m, "precip-sat", NOW);
    expect(precipSat).toHaveLength(1);
    expect(precipSat[0].minZoom).toBe(2);
    expect(precipSat[0].maxZoom).toBe(6);
  });
});

describe("playbackSequence", () => {
  it("makes the 48h loop mostly future", () => {
    const frames = buildFrames(manifest, "radar", NOW);
    const seq = playbackSequence(frames, "48h", NOW);
    const future = seq.filter((i) => frames[i].time > NOW).length;
    expect(future).toBe(58);
    expect(seq.length - future).toBeLessThanOrEqual(17);
  });
  it("keeps 1h to an hour either side", () => {
    const frames = buildFrames(manifest, "radar", NOW);
    const seq = playbackSequence(frames, "1h", NOW);
    for (const i of seq) expect(Math.abs(frames[i].time - NOW)).toBeLessThanOrEqual(3600);
  });
  it("plays every frame of a 6-hourly layer, which has no 1h loop", () => {
    const snow = [-87, 273, 633, 993].map((m) => ({ time: NOW + m * 60, timestamp: iso(NOW + m * 60), path: "", source: "snowfall-forecast" as const, maxZoom: 6 }));
    expect(playbackSequence(snow, "1h", NOW)).toEqual([0, 1, 2, 3]);
    expect(playbackSequence(snow.slice(0, 1), "1h", NOW)).toEqual([0]);
  });
});

describe("offsetLabel", () => {
  it("formats offsets", () => {
    expect(offsetLabel(NOW + 120, NOW)).toBe("Now");
    expect(offsetLabel(NOW + 45 * 60, NOW)).toBe("+45m");
    expect(offsetLabel(NOW - 4 * 3600, NOW)).toBe("−4h");
  });
});

describe("refreshKeepTime", () => {
  const frames = buildFrames(manifest, "radar", NOW);
  const live = frames[nowIndex(frames, NOW)];
  const scrubbed = frames[nowIndex(frames, NOW) - 5];
  it("holds the playhead while playing, even on the live frame", () => {
    expect(refreshKeepTime(live, live, true)).toBe(live.time);
    expect(refreshKeepTime(scrubbed, live, true)).toBe(scrubbed.time);
  });
  it("holds a scrubbed playhead and follows now only when parked on live", () => {
    expect(refreshKeepTime(scrubbed, live, false)).toBe(scrubbed.time);
    expect(refreshKeepTime(live, live, false)).toBeUndefined();
    expect(refreshKeepTime(undefined, live, false)).toBeUndefined();
  });
});

describe("buildFrames observed product", () => {
  it("uses the composite for past frames when asked, falling back to base", () => {
    const withComposite: Manifest = {
      layers: { ...manifest.layers, "radar-composite": { frames: [{ timestamp: iso(NOW - 60), path: "c0" }] } },
    };
    expect(buildFrames(withComposite, "radar", NOW, "radar-composite").filter((f) => f.time <= NOW).map((f) => f.source)).toEqual(["radar-composite"]);
    expect(buildFrames(manifest, "radar", NOW, "radar-composite").some((f) => f.source === "radar")).toBe(true);
  });
});

describe("sameFrames", () => {
  it("treats a rebuild from an unchanged manifest as the same timeline", () => {
    const a = buildFrames(manifest, "radar", NOW);
    const b = buildFrames(manifest, "radar", NOW);
    expect(a).not.toBe(b);
    expect(sameFrames(a, b)).toBe(true);
  });

  it("sees a new frame, a moved path or a new source", () => {
    const a = buildFrames(manifest, "radar", NOW);
    expect(sameFrames(a, a.slice(1))).toBe(false);
    expect(sameFrames(a, a.map((f, i) => (i === 3 ? { ...f, path: "other" } : f)))).toBe(false);
    expect(sameFrames(a, a.map((f, i) => (i === 3 ? { ...f, source: "radar-composite" } : f)))).toBe(false);
  });
});
