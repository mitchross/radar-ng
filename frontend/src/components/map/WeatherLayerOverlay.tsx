import { useWeatherStore } from "../../stores/useWeatherStore";
import { buildReplayTileUrl, buildSelfHostedTileUrl } from "../../lib/tileUrl";
import { sourceKey } from "../../lib/replaySource";
import { useReplayTileTemplate } from "../../hooks/useReplay";
import type { LayerType, RadarFrame } from "../../types/weather";
import { LAYERS } from "../../lib/constants";
import type { CarouselFrameSpec } from "./RasterFrameCarousel";
import { RasterOverlay } from "./RasterOverlay";
import { layerMinZoom } from "../../../../web/src/shared/northAmericaLayers";

interface Props {
  layerId: LayerType;
  opacity?: number;
  /** `isPacked[i]`: frame i draws on InMapPackedRadar, so the carousel skips it. */
  isPacked?: readonly boolean[];
}

export function WeatherLayerOverlay({ layerId, opacity = 0.7, isPacked }: Props) {
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const activePalette = useWeatherStore((s) => s.activePalette);
  const source = useWeatherStore((s) => s.source);
  const replayTemplate = useReplayTileTemplate();

  const layerConfig = LAYERS.find((l) => l.id === layerId);
  if (!layerConfig) return null;

  const specFor = (frame: RadarFrame): CarouselFrameSpec => {
    const tileLayer =
      frame.source === "temperature-gfs" ||
      frame.source === "wind-gfs" ||
      frame.source === "cloud-gfs"
        ? frame.source
        : layerId;
    const minZoom = frame.minZoom ?? layerMinZoom(layerId, frame.source ?? layerId);
    return source.kind === "replay" && replayTemplate
      ? {
          tileUrl: buildReplayTileUrl(serverUrl, replayTemplate, layerId, frame.path),
          minZoom,
          maxZoom: frame.maxZoom ?? layerConfig.maxZoom,
          variant: `${sourceKey(source).replace(/\W/g, "_")}-${layerId}`,
        }
      : {
          tileUrl: buildSelfHostedTileUrl(serverUrl, tileLayer, frame.path, activePalette),
          // Model pyramids stop at the frame's max_zoom (z6 for HRRR/GFS/AQM); deeper requests are 404s.
          minZoom,
          maxZoom: frame.maxZoom ?? layerConfig.maxZoom,
          variant: `${tileLayer}-${activePalette}`,
        };
  };

  return (
    <RasterOverlay
      idPrefix={layerId}
      opacity={opacity}
      minZoom={layerConfig.minZoom}
      specFor={specFor}
      isPacked={isPacked}
    />
  );
}
