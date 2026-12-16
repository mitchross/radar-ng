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
  configure(config: NativeGpuLayerConfig): void;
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
  if (!native) return false;
  native.configure(config);
  return true;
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
  native.setFrame(layer, bucket, slot, v, smooth, opacity);
  return true;
}

export function setNativeGpuOpacity(opacity: number): void {
  native?.setOpacity(opacity);
}

export function prefetchNativeGpuTiles(tiles: NativeGpuTileCoord[]): void {
  if (!native || tiles.length === 0) return;
  native.prefetch(tiles);
}

export function clearNativeGpuLayer(): void {
  native?.clear();
}
