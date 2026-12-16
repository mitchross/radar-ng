const { withAndroidManifest, withInfoPlist } = require("@expo/config-plugins");

const GLES_VERSION = "0x00030000";

function applyGlesFeature(manifest) {
  const root = manifest.manifest;
  if (!root) throw new Error("AndroidManifest.xml missing root manifest element");
  const existing = root["uses-feature"] ?? [];
  const hasGles = existing.some((f) => f.$?.["android:glEsVersion"] === GLES_VERSION);
  if (!hasGles) {
    root["uses-feature"] = [
      ...existing,
      { $: { "android:glEsVersion": GLES_VERSION, "android:required": "false" } },
    ];
  }
  return manifest;
}

function applyMetalCapabilities(infoPlist) {
  const caps = Array.isArray(infoPlist.UIRequiredDeviceCapabilities)
    ? infoPlist.UIRequiredDeviceCapabilities
    : [];
  if (!caps.includes("metal")) {
    infoPlist.UIRequiredDeviceCapabilities = [...caps, "metal"];
  }
  return infoPlist;
}

const withRadarGpuLayer = (config) => {
  config = withAndroidManifest(config, (c) => {
    c.modResults = applyGlesFeature(c.modResults);
    return c;
  });
  return withInfoPlist(config, (c) => {
    c.modResults = applyMetalCapabilities(c.modResults);
    return c;
  });
};

module.exports = withRadarGpuLayer;
module.exports.applyGlesFeature = applyGlesFeature;
module.exports.applyMetalCapabilities = applyMetalCapabilities;
module.exports.GLES_VERSION = GLES_VERSION;
