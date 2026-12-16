const plugin = require("../../plugins/withRadarGpuLayer");

describe("withRadarGpuLayer plugin", () => {
  it("adds GLES 3.0 optional feature to AndroidManifest idempotently", () => {
    const manifest = { manifest: {} };
    plugin.applyGlesFeature(manifest);
    expect(manifest.manifest["uses-feature"]).toEqual([
      { $: { "android:glEsVersion": plugin.GLES_VERSION, "android:required": "false" } },
    ]);
    plugin.applyGlesFeature(manifest);
    expect(manifest.manifest["uses-feature"]).toHaveLength(1);
  });

  it("adds metal device capability to Info.plist idempotently", () => {
    const plist = { UIRequiredDeviceCapabilities: ["arm64"] };
    plugin.applyMetalCapabilities(plist);
    expect(plist.UIRequiredDeviceCapabilities).toEqual(["arm64", "metal"]);
    plugin.applyMetalCapabilities(plist);
    expect(plist.UIRequiredDeviceCapabilities).toEqual(["arm64", "metal"]);
  });
});
