import { buildSelfHostedTileUrl } from "../../src/lib/tileUrl";
import { inspectSourceFor } from "../../src/lib/inspector";
import { LAYER_OPTIONS } from "../../src/components/map/radarLayers";
import {
  COVERAGE_BOUNDS,
  isNoPaletteProxyLayer,
  isWithinCoverageBounds,
  layerMinZoom,
  sanitizeMapHash,
} from "../../../web/src/shared/northAmericaLayers";

describe("North America weather layers", () => {
  it("offers the Canadian composite last, not beside the main radar", () => {
    expect(LAYER_OPTIONS[0].id).toBe("radar");
    expect(LAYER_OPTIONS.at(-1)).toMatchObject({ id: "radar-na", name: "Canada Radar" });
  });

  it("builds palette-free proxy tile URLs for radar-na and precip-sat", () => {
    expect(isNoPaletteProxyLayer("radar-na")).toBe(true);
    expect(isNoPaletteProxyLayer("precip-sat")).toBe(true);
    expect(isNoPaletteProxyLayer("radar-gfs")).toBe(false);

    expect(
      buildSelfHostedTileUrl("https://radar.example", "radar-na", "2026-12-16T23:06:00Z", "classic"),
    ).toBe("https://radar.example/tiles/radar-na/2026-12-16T23:06:00Z/{z}/{x}/{y}.png");

    expect(
      buildSelfHostedTileUrl("https://radar.example", "precip-sat", "2026-12-16T23:00:00Z", "classic"),
    ).toBe("https://radar.example/tiles/precip-sat/2026-12-16T23:00:00Z/{z}/{x}/{y}.png");

    expect(
      buildSelfHostedTileUrl("https://radar.example", "wind-gfs", "2026-12-16T18:00:00+00:00", "vivid"),
    ).toBe("https://radar.example/tiles/wind-gfs/vivid/2026-12-16T18:00:00+00:00/{z}/{x}/{y}.png");

    expect(
      buildSelfHostedTileUrl("https://radar.example", "cloud-gfs", "2026-12-16T18:00:00+00:00", "classic"),
    ).toBe("https://radar.example/tiles/cloud-gfs/classic/2026-12-16T18:00:00+00:00/{z}/{x}/{y}.png");
  });

  it("routes wind-gfs and cloud-gfs inspector queries and computes continental minZoom", () => {
    expect(inspectSourceFor("wind", "wind-gfs")).toBe("wind-gfs");
    expect(inspectSourceFor("cloud", "cloud-gfs")).toBe("cloud-gfs");
    expect(inspectSourceFor("temperature", "temperature-gfs")).toBe("temperature-gfs");

    expect(layerMinZoom("radar-na", "eccc-radar")).toBe(2);
    expect(layerMinZoom("precip-sat", "nasa-imerg")).toBe(2);
    expect(layerMinZoom("wind", "wind-gfs")).toBe(3);
    expect(layerMinZoom("cloud", "cloud-gfs")).toBe(3);
    expect(layerMinZoom("radar", "radar")).toBe(4);
  });

  it("clamps map coverage to North America and strips out-of-bounds map hashes", () => {
    expect(COVERAGE_BOUNDS).toEqual([-170, 7, -50, 72]);
    expect(isWithinCoverageBounds(42.96, -85.66)).toBe(true);
    expect(isWithinCoverageBounds(-31.44, -89.86)).toBe(false);
    expect(sanitizeMapHash("#map=5.05/-31.44/-89.86")).toBe("");
    expect(sanitizeMapHash("#map=5.05/42.96/-85.66")).toBe("#map=5.05/42.96/-85.66");
  });
});
