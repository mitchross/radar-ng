jest.mock("expo-modules-core", () => ({
  requireOptionalNativeModule: jest.fn(() => null),
}));
jest.mock("expo-file-system", () => ({
  Directory: class {},
  File: class {},
  Paths: { cache: { uri: "file:///tmp" } },
}));
jest.mock("expo-router", () => ({ useIsFocused: () => true }));
jest.mock("react-native-reanimated", () => ({
  useSharedValue: (v: unknown) => ({ value: v, set: () => {} }),
  useAnimatedReaction: jest.fn(),
}));
jest.mock("react-native-worklets", () => ({
  scheduleOnRN: jest.fn(),
}));
jest.mock("@maplibre/maplibre-react-native", () => ({
  Layer: () => null,
  RasterSource: () => null,
}));
jest.mock("@shopify/react-native-skia", () => ({
  Skia: { RuntimeEffect: { Make: () => null } },
}));
jest.mock("../../src/lib/storage", () => ({
  getString: jest.fn((_k: string, d: string) => d),
  setString: jest.fn(),
}));

import {
  clearNativeGpuLayer,
  configureNativeGpuLayer,
  isNativeGpuRadarAvailable,
  setNativeGpuFrame,
  uint8ToBase64,
} from "../../modules/radar-gpu-layer";
import { NATIVE_GPU_RADAR_ENABLED } from "../../src/components/map/NativeGpuPackedRadar";

const config = {
  serverUrl: "https://example.test",
  urlTemplate: "/tiles/packed/{layer}/{bucket}/{z}/{x}/{y}.png?v={v}",
  layer: "radar",
  bucket: "b1",
  v: 1,
  minZoom: 2,
  maxZoom: 7,
  tileSize: 512,
  cols: 2,
  slots: 24,
  stride: 0,
  smooth: true,
  lutRgbaBase64: uint8ToBase64(new Uint8Array(1024)),
};

describe("NativeGpuPackedRadar & radar-gpu-layer bridge", () => {
  it("keeps the native driver off by default and reports unavailable without the module", () => {
    expect(NATIVE_GPU_RADAR_ENABLED).toBe(false);
    expect(isNativeGpuRadarAvailable()).toBe(false);
  });

  it("reports not ready when a present module rejects or throws", () => {
    jest.isolateModules(() => {
      const modulesCore = jest.requireMock("expo-modules-core") as { requireOptionalNativeModule: jest.Mock };
      const throwing = () => {
        throw new Error("bridge failed");
      };
      modulesCore.requireOptionalNativeModule.mockReturnValueOnce({
        isSupported: () => true,
        configure: jest.fn().mockReturnValueOnce(false).mockImplementationOnce(throwing),
        setFrame: throwing,
        setOpacity: throwing,
        prefetch: throwing,
        clear: throwing,
      });
      // eslint-disable-next-line @typescript-eslint/no-require-imports
      const bridge = require("../../modules/radar-gpu-layer") as typeof import("../../modules/radar-gpu-layer");
      expect(bridge.isNativeGpuRadarAvailable()).toBe(true);
      expect(bridge.configureNativeGpuLayer(config)).toBe(false);
      expect(bridge.configureNativeGpuLayer(config)).toBe(false);
      expect(bridge.setNativeGpuFrame("radar", "b1", 0, 1, true, 0.8)).toBe(false);
      expect(bridge.setNativeGpuOpacity(0.5)).toBe(false);
      expect(bridge.prefetchNativeGpuTiles([{ layer: "radar", bucket: "b1", v: 1, z: 3, x: 1, y: 2 }])).toBe(false);
      expect(() => bridge.clearNativeGpuLayer()).not.toThrow();
    });
  });

  it("no-ops safely when native module is absent", () => {
    expect(configureNativeGpuLayer(config)).toBe(false);
    expect(setNativeGpuFrame("radar", "b1", 0, 1, true, 0.8)).toBe(false);
    expect(() => clearNativeGpuLayer()).not.toThrow();
  });

  it("encodes LUT bytes cleanly to base64", () => {
    const encoded = uint8ToBase64(new Uint8Array([0, 255, 128, 64]));
    expect(encoded).toBe("AP+AQA==");
    expect(uint8ToBase64(new Uint8Array(256 * 4)).length).toBe(Math.ceil((256 * 4) / 3) * 4);
  });
});
