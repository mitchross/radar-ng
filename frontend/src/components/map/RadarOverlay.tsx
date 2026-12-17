import { useWeatherStore } from "../../stores/useWeatherStore";
import { buildReplayTileUrl, buildSelfHostedTileUrl } from "../../lib/tileUrl";
import { sourceKey } from "../../lib/replaySource";
import { useReplayTileTemplate } from "../../hooks/useReplay";
import type { CarouselFrameSpec } from "./RasterFrameCarousel";
import { RasterOverlay } from "./RasterOverlay";
import type { RadarFrame } from "../../types/weather";
import { layerMinZoom } from "../../../../web/src/shared/northAmericaLayers";

// Real pyramid ceiling per product (MRMS 7, nowcast/HRRR 6); a manifest
// `max_zoom` overrides. Overstating it makes MapLibre fetch 404 tiles and paint nothing.
const SOURCE_MAX_ZOOM: Record<string, number> = {
  radar: 7,
  "radar-hrrr": 6,
  "radar-gfs": 6,
  nowcast: 6,
};

// Pyramids start at z4 (CONUS only); lower zooms are 404s that starve real tile fetches.
const SOURCE_MIN_ZOOM = 4;

/** `isPacked[i]`: frame i draws on InMapPackedRadar, so the carousel skips it. */
export function RadarOverlay({ isPacked }: { isPacked?: readonly boolean[] }) {
  const radarOpacity = useWeatherStore((s) => s.radarOpacity);
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const activeLayer = useWeatherStore((s) => s.activeLayer);
  const activePalette = useWeatherStore((s) => s.activePalette);
  const source = useWeatherStore((s) => s.source);
  const replayTemplate = useReplayTileTemplate();

  const specFor = (frame: RadarFrame): CarouselFrameSpec => {
    // In forecast mode the frame list is a merged radar + nowcast + HRRR stream,
    // per-frame `source` tells us which tile subtree to hit.
    const layerForUrl = frame.source ?? activeLayer;
    if (source.kind === "replay" && replayTemplate) {
      return {
        tileUrl: buildReplayTileUrl(serverUrl, replayTemplate, layerForUrl, frame.path),
        minZoom: frame.minZoom ?? layerMinZoom(activeLayer, layerForUrl),
        maxZoom: frame.maxZoom ?? 7,
        variant: `${sourceKey(source).replace(/\W/g, "_")}-${layerForUrl}`,
      };
    }
    return {
      tileUrl: buildSelfHostedTileUrl(serverUrl, layerForUrl, frame.path, activePalette),
      minZoom: frame.minZoom ?? layerMinZoom(activeLayer, layerForUrl),
      maxZoom: frame.maxZoom ?? SOURCE_MAX_ZOOM[layerForUrl] ?? 7,
      variant: `${activePalette}-${layerForUrl}`,
    };
  };

  return (
    <RasterOverlay
      idPrefix="radar"
      opacity={radarOpacity}
      minZoom={SOURCE_MIN_ZOOM}
      specFor={specFor}
      isPacked={isPacked}
    />
  );
}
