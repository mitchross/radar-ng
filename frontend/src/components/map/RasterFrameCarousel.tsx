import { Layer, RasterSource } from "@maplibre/maplibre-react-native";
import { assignSlots, assignSlotsInSequence, CAROUSEL_WINDOW, clampWindow, type PlaybackWindow } from "../../lib/radarCarousel";
import type { RadarFrame } from "../../types/weather";

/**
 * Radar and weather slots insert under this invisible layer. radar.tsx mounts it
 * after the weather overlays and before warnings, storm cells and the pin, so
 * slots that remount every tick stay below them (the web's order too).
 */
export const WEATHER_ANCHOR_ID = "weather-anchor";

export function WeatherAnchor() {
  return <Layer id={WEATHER_ANCHOR_ID} type="background" paint={{ "background-opacity": 0 }} />;
}

export interface CarouselFrameSpec {
  tileUrl: string;
  minZoom?: number;
  maxZoom: number;
  /** Distinguishes otherwise-identical frames (palette, layer) in source ids. */
  variant: string;
}

interface Props {
  idPrefix: string;
  frames: RadarFrame[];
  currentFrameIndex: number;
  playbackWindow: PlaybackWindow | null;
  /** Opacity of the visible slot; hidden slots are always 0. */
  opacity: number;
  minZoom: number;
  specFor: (frame: RadarFrame) => CarouselFrameSpec;
  /** Insert every slot under this layer; slots without it stack on top as they remount. */
  beforeId?: string;
}

/**
 * CAROUSEL_WINDOW raster sources, always mounted while frames exist; the current
 * frame is shown by opacity, the rest prefetch at opacity 0 (visible so MapLibre
 * still fetches their tiles). Each tick remounts exactly one HIDDEN slot.
 *
 * Returns a keyed array, never a Fragment with conditional children: the native
 * child count under MLRNMapView must not churn (iOS NSRangeException in
 * insertReactSubview:atIndex:). Empty frames → null, matching the pre-carousel
 * overlay; that transition happens once per manifest/layer load, not per tick.
 */
export function RasterFrameCarousel({
  idPrefix,
  frames,
  currentFrameIndex,
  playbackWindow,
  opacity,
  minZoom,
  specFor,
  beforeId,
}: Props) {
  if (frames.length === 0 || currentFrameIndex < 0) return null;
  const clampedIndex = Math.min(currentFrameIndex, frames.length - 1);

  const { start, end, sequence } = clampWindow(playbackWindow, frames.length);
  const { slots, visibleSlot } =
    (sequence && assignSlotsInSequence(clampedIndex, sequence, CAROUSEL_WINDOW)) ||
    assignSlots(clampedIndex, start, end, CAROUSEL_WINDOW);

  return slots.map((frameIndex, slot) => {
    // assignSlots only yields indices inside the clamped window; the fallback
    // exists so a slot can never render null (constant child count).
    const frame = frames[frameIndex] ?? frames[clampedIndex];
    const { tileUrl, minZoom: specMinZoom, maxZoom, variant } = specFor(frame);
    // Unique per assignment: RasterSource ids are frozen on mount, and iOS can
    // reuse a stale native source if a replacement briefly shares the id.
    const sourceId = `${idPrefix}-src-${slot}-${variant}-${frame.path}`;
    const isVisible = slot === visibleSlot;

    return (
      <RasterSource
        id={sourceId}
        key={sourceId}
        tiles={[tileUrl]}
        tileSize={256}
        minzoom={specMinZoom ?? minZoom}
        maxzoom={maxZoom}
      >
        <Layer
          type="raster"
          id={`${idPrefix}-layer-${slot}-${variant}-${frame.path}`}
          beforeId={beforeId}
          paint={{
            "raster-opacity": isVisible ? opacity : 0,
            "raster-fade-duration": 0,
          }}
        />
      </RasterSource>
    );
  });
}
