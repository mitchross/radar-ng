import { requireOptionalNativeModule } from "expo-modules-core";

export interface NativeGpuLayerConfig {
  serverUrl: string;
  urlTemplate: string;
  layer: string;
  bucket: string;
  v: number;
  minZoom: number;
  maxZoom: number;
  tileSize: number;
  cols: number;
  slots: number;
  stride: number;
  smooth: boolean;
  lutRgbaBase64: string;
}

export interface NativeGpuTileCoord {
  layer: string;
  bucket: string;
  v: number;
  z: number;
  x: number;
  y: number;
}

interface RadarGpuLayerNative {
  isSupported(): boolean;
  configure(config: NativeGpuLayerConfig): boolean;
  setFrame(layer: string, bucket: string, slot: number, v: number, smooth: boolean, opacity: number): void;
  setOpacity(opacity: number): void;
  prefetch(tiles: NativeGpuTileCoord[]): void;
  clear(): void;
}

// Present only on native iOS/Android builds compiled with the radar-gpu-layer Expo module.
const native = requireOptionalNativeModule<RadarGpuLayerNative>("RadarGpuLayer");

const B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

export function uint8ToBase64(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const a = bytes[i];
    const b = i + 1 < bytes.length ? bytes[i + 1] : 0;
    const c = i + 2 < bytes.length ? bytes[i + 2] : 0;
    const n = (a << 16) | (b << 8) | c;
    out +=
      B64[(n >> 18) & 63] +
      B64[(n >> 12) & 63] +
      (i + 1 < bytes.length ? B64[(n >> 6) & 63] : "=") +
      (i + 2 < bytes.length ? B64[n & 63] : "=");
  }
  return out;
}

export function isNativeGpuRadarAvailable(): boolean {
  try {
    return Boolean(native?.isSupported());
  } catch {
    return false;
  }
}

export function configureNativeGpuLayer(config: NativeGpuLayerConfig): boolean {
  try {
    return native?.configure(config) === true;
  } catch {
    return false;
  }
}

export function setNativeGpuFrame(
  layer: string,
  bucket: string,
  slot: number,
  v: number,
  smooth: boolean,
  opacity: number,
): boolean {
  if (!native) return false;
  try {
    native.setFrame(layer, bucket, slot, v, smooth, opacity);
    return true;
  } catch {
    return false;
  }
}

export function setNativeGpuOpacity(opacity: number): boolean {
  if (!native) return false;
  try {
    native.setOpacity(opacity);
    return true;
  } catch {
    return false;
  }
}

export function prefetchNativeGpuTiles(tiles: NativeGpuTileCoord[]): boolean {
  if (!native) return false;
  if (tiles.length === 0) return true;
  try {
    native.prefetch(tiles);
    return true;
  } catch {
    return false;
  }
}

export function clearNativeGpuLayer(): void {
  try {
    native?.clear();
  } catch {
    // Teardown has no fallback left to switch to.
  }
}
