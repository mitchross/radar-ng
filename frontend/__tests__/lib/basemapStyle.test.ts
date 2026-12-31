import { absolutizeStyle, DEFAULT_LABEL_FONT, labelFontFor, mapCreditsFor } from "../../src/lib/basemapStyle";

describe("mapCreditsFor", () => {
  it("credits the deployed VersaTiles style even without attribution metadata", () => {
    const text = mapCreditsFor({ sources: { "versatiles-shortbread": {} } }, false);
    expect(text).toContain("VersaTiles");
    expect(text).toContain("OpenStreetMap contributors");
    expect(text).toContain("openstreetmap.org/copyright");
  });

  it("renders source credits as plain text once, including custom styles", () => {
    const source = { attribution: '<a href="https://maps.example">Protomaps</a> © <a>OpenStreetMap</a>' };
    const text = mapCreditsFor({ sources: { base: source, labels: source, extra: { attribution: "A &amp; B" } } }, false);
    expect(text).toContain("Protomaps © OpenStreetMap\nA & B");
    expect(text.match(/Protomaps/g)).toHaveLength(1);
    expect(text).not.toContain("<");
  });

  it("keeps credits available before an external style loads", () => {
    expect(mapCreditsFor(undefined, false)).toContain("OpenStreetMap");
    const imagery = mapCreditsFor(undefined, true);
    expect(imagery).toContain("USDA, USGS");
    expect(imagery).not.toContain("OpenStreetMap");
  });
});

describe("absolutizeStyle", () => {
  it("rewrites relative tiles, glyphs and sprite onto the server and leaves absolute URLs alone", () => {
    const style = absolutizeStyle(
      {
        glyphs: "/basemap/fonts/{fontstack}/{range}.pbf",
        sprite: "/basemap/sprites/basics",
        sources: {
          basemap: { tiles: ["/basemap/tiles/{z}/{x}/{y}.mvt"] },
          other: { url: "https://maps.example/tiles.json" },
        },
      },
      "https://radar.example",
    );

    expect(style.glyphs).toBe("https://radar.example/basemap/fonts/{fontstack}/{range}.pbf");
    expect(style.sprite).toBe("https://radar.example/basemap/sprites/basics");
    expect(style.sources?.basemap.tiles).toEqual(["https://radar.example/basemap/tiles/{z}/{x}/{y}.mvt"]);
    expect(style.sources?.other.url).toBe("https://maps.example/tiles.json");
  });
});

describe("labelFontFor", () => {
  it("reuses a regular fontstack the basemap already serves (VersaTiles naming)", () => {
    const font = labelFontFor({
      layers: [
        { layout: { "text-font": ["noto_sans_bold"] } },
        { layout: { "text-font": ["noto_sans_regular"] } },
      ],
    });
    expect(font).toEqual(["noto_sans_regular"]);
  });

  it("skips data-driven text-font expressions", () => {
    expect(
      labelFontFor({ layers: [{ layout: { "text-font": ["literal", ["x"]] as unknown } }, { layout: { "text-font": ["Noto Sans Regular"] } }] }),
    ).toEqual(["Noto Sans Regular"]);
  });

  it("falls back to the bundled fontstack before a style has loaded", () => {
    expect(labelFontFor(undefined)).toEqual(DEFAULT_LABEL_FONT);
  });
});
