/**
 * Historical NOAA/NWS SPC tornado tracks (1950–2025) color-coded by F/EF rating.
 * Always mounted; empty unless `visible` and outside replay.
 */
import { useMemo } from "react";
import { GeoJSONSource, Layer } from "@maplibre/maplibre-react-native";
import {
  tornadoCircleRadiusExpression,
  tornadoEfColorExpression,
  tornadoLineWidthExpression,
  type TornadoTrackProps,
} from "../../../../web/src/shared/tornadoHistory";
import { useTornadoHistory } from "../../hooks/useTornadoHistory";
import { useWeatherStore } from "../../stores/useWeatherStore";
import { EMPTY_FEATURE_COLLECTION } from "../../lib/emptyGeoJSON";

export type TornadoTrackDetails = TornadoTrackProps;

export function TornadoHistoryOverlay({
  bounds,
  onSelect,
}: {
  bounds: [number, number, number, number] | null;
  onSelect?: (track: TornadoTrackDetails) => void;
}) {
  const visible = useWeatherStore((s) => s.tornadoHistoryVisible && s.source.kind === "live");
  const minEf = useWeatherStore((s) => s.tornadoHistoryMinEf);
  const { data } = useTornadoHistory(bounds, minEf, visible);
  const geojson = useMemo<GeoJSON.FeatureCollection>(
    () => (visible && data?.features?.length ? (data as GeoJSON.FeatureCollection) : EMPTY_FEATURE_COLLECTION),
    [data, visible],
  );

  return (
    <GeoJSONSource
      id="tornado-history-src"
      data={geojson}
      onPress={(event) => {
        const p = event.nativeEvent.features[0]?.properties as TornadoTrackProps | undefined;
        if (!p || typeof p.ef !== "number") return;
        event.stopPropagation();
        onSelect?.({
          d: typeof p.d === "string" ? p.d : undefined,
          y: typeof p.y === "number" ? p.y : undefined,
          ef: p.ef,
          st: typeof p.st === "string" ? p.st : undefined,
          len: typeof p.len === "number" ? p.len : undefined,
          wid: typeof p.wid === "number" ? p.wid : undefined,
          inj: typeof p.inj === "number" ? p.inj : undefined,
          fat: typeof p.fat === "number" ? p.fat : undefined,
        });
      }}
    >
      <Layer
        type="line"
        id="tornado-history-lines"
        filter={["==", ["geometry-type"], "LineString"] as never}
        layout={{ "line-cap": "round" }}
        paint={{
          "line-color": tornadoEfColorExpression() as never,
          "line-width": tornadoLineWidthExpression() as never,
          "line-opacity": 0.85,
        }}
      />
      <Layer
        type="circle"
        id="tornado-history-points"
        filter={["==", ["geometry-type"], "Point"] as never}
        paint={{
          "circle-color": tornadoEfColorExpression() as never,
          "circle-radius": tornadoCircleRadiusExpression() as never,
          "circle-stroke-color": "#111827",
          "circle-stroke-width": 0.75,
          "circle-opacity": 0.85,
        }}
      />
    </GeoJSONSource>
  );
}
