/**
 * Historical 1-year radar or satellite archive tile overlay (`/tiles/archive/{kind}/{path}/{z}/{x}/{y}.png`).
 * Renders nothing when `archiveOverlay` is null (live mode).
 */
import { RasterSource, Layer } from "@maplibre/maplibre-react-native";
import { useWeatherStore } from "../../stores/useWeatherStore";

export function ArchiveOverlay() {
  const archive = useWeatherStore((s) => s.archiveOverlay);
  const opacity = useWeatherStore((s) => s.radarOpacity);
  if (!archive) return null;

  return (
    <RasterSource
      key={archive.tileUrl}
      id="archive-overlay-src"
      tiles={[archive.tileUrl]}
      tileSize={256}
      maxzoom={archive.maxZoom}
    >
      <Layer
        type="raster"
        id="archive-overlay-layer"
        paint={{ "raster-opacity": opacity }}
      />
    </RasterSource>
  );
}
