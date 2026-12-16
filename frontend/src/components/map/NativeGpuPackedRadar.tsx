// InMapPackedRadar draws packed frames. EXPO_PUBLIC_NATIVE_GPU_RADAR=1 also runs the native
// Metal/GLES driver beside it; that renderer does not draw to the map yet.
import { useIsFocused } from "expo-router";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useWindowDimensions } from "react-native";
import { useSharedValue } from "react-native-reanimated";
import {
  clearNativeGpuLayer,
  configureNativeGpuLayer,
  isNativeGpuRadarAvailable,
  prefetchNativeGpuTiles,
  setNativeGpuFrame,
  setNativeGpuOpacity,
  uint8ToBase64,
} from "../../../modules/radar-gpu-layer";
import { useAppActive } from "../../hooks/useAppActive";
import type { PackedFrames } from "../../hooks/usePackedFrames";
import { tileCover, type TileId } from "../../lib/packed";
import { useWeatherStore } from "../../stores/useWeatherStore";
import { InMapPackedRadar } from "./InMapPackedRadar";
import { packedZoomBounds, usePackedCoverView, type CoverView } from "./usePackedCoverView";
import type { SharedCamera } from "./WindParticlesOverlay";

export interface NativeGpuPackedRadarProps {
  packed: PackedFrames;
  camera: SharedCamera;
  opacity?: number;
  onFallback?: (reason: string | null) => void;
}

const NATIVE_SETTLE_MS = 120;

export const NATIVE_GPU_RADAR_ENABLED = process.env.EXPO_PUBLIC_NATIVE_GPU_RADAR === "1";

interface NativeGpuDriverProps {
  packed: PackedFrames;
  camera: SharedCamera;
  opacity?: number;
  onFailure: () => void;
}

function NativeGpuDriver({ packed, camera, opacity: layerOpacity, onFailure }: NativeGpuDriverProps) {
  const active = useAppActive();
  const focused = useIsFocused();
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const currentFrameIndex = useWeatherStore((s) => s.currentFrameIndex);
  const smooth = useWeatherStore((s) => !s.steppedBands);
  const radarOpacity = useWeatherStore((s) => layerOpacity ?? s.radarOpacity);
  const paused = !active || !focused;

  const { width, height } = useWindowDimensions();
  const size = useSharedValue({ width, height });
  useEffect(() => {
    size.set({ width, height });
  }, [width, height, size]);

  const zoomBounds = useMemo(() => packedZoomBounds(packed.locations), [packed.locations]);
  const view = usePackedCoverView(camera, size, zoomBounds);
  const [settled, setSettled] = useState<CoverView | null>(null);
  const hasSettledRef = useRef(false);
  useEffect(() => {
    if (!view) return;
    const delay = hasSettledRef.current ? NATIVE_SETTLE_MS : 0;
    const id = setTimeout(() => {
      hasSettledRef.current = true;
      setSettled(view);
    }, delay);
    return () => clearTimeout(id);
  }, [view]);

  const currentLoc = packed.locations[currentFrameIndex] ?? packed.locations.find(Boolean) ?? null;

  const lutBase64 = useMemo(() => {
    if (!currentLoc) return null;
    const bytes = packed.luts[currentLoc.lutKey];
    return bytes ? uint8ToBase64(bytes) : null;
  }, [packed.luts, currentLoc]);

  useEffect(() => {
    if (paused || !currentLoc || !lutBase64) return;
    const bucket = currentLoc.meta.buckets.find((b) => b.id === currentLoc.bucket);
    const ok = configureNativeGpuLayer({
      serverUrl,
      urlTemplate: currentLoc.meta.url_template,
      layer: currentLoc.layer,
      bucket: currentLoc.bucket,
      v: currentLoc.v,
      minZoom: currentLoc.meta.min_zoom,
      maxZoom: currentLoc.meta.max_zoom,
      tileSize: currentLoc.meta.tile_size,
      cols: currentLoc.meta.cols,
      slots: bucket?.slots.length ?? currentLoc.meta.max_slots,
      stride: currentLoc.meta.types?.stride ?? 0,
      smooth,
      lutRgbaBase64: lutBase64,
    });
    if (!ok) onFailure();
  }, [paused, serverUrl, currentLoc, lutBase64, smooth, onFailure]);

  useEffect(() => {
    if (paused || !currentLoc) return;
    const ok = setNativeGpuFrame(
      currentLoc.layer,
      currentLoc.bucket,
      currentLoc.slot,
      currentLoc.v,
      smooth,
      radarOpacity,
    );
    if (!ok) onFailure();
  }, [paused, currentLoc, smooth, radarOpacity, onFailure]);

  useEffect(() => {
    if (!paused && !setNativeGpuOpacity(radarOpacity)) onFailure();
  }, [paused, radarOpacity, onFailure]);

  useEffect(() => {
    if (paused || !settled || !currentLoc) return;
    const tiles: TileId[] = tileCover(
      settled.camera,
      settled.screen,
      currentLoc.meta.min_zoom,
      currentLoc.meta.max_zoom,
    );
    const ok = prefetchNativeGpuTiles(
      tiles.map((t) => ({
        layer: currentLoc.layer,
        bucket: currentLoc.bucket,
        v: currentLoc.v,
        z: t.z,
        x: t.x,
        y: t.y,
      })),
    );
    if (!ok) onFailure();
  }, [paused, settled, currentLoc, onFailure]);

  useEffect(() => clearNativeGpuLayer, []);

  return null;
}

export function NativeGpuPackedRadar(props: NativeGpuPackedRadarProps) {
  const [nativeFailed, setNativeFailed] = useState(false);
  const onNativeFailure = useCallback(() => setNativeFailed(true), []);
  const runNative = NATIVE_GPU_RADAR_ENABLED && !nativeFailed && isNativeGpuRadarAvailable();

  // Only InMap reports fallback, so rasters drop packed frames only after InMap draws them.
  return (
    <>
      <InMapPackedRadar {...props} />
      {runNative ? (
        <NativeGpuDriver packed={props.packed} camera={props.camera} opacity={props.opacity} onFailure={onNativeFailure} />
      ) : null}
    </>
  );
}
