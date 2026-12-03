/**
 * Synoptic 4 hPa MSLP pressure isobars and H/L center markers (/api/isobars).
 * Always mounted; renders an empty collection when `isobarsVisible` is off.
 */
import { useMemo } from "react";
import { GeoJSONSource, Layer } from "@maplibre/maplibre-react-native";
import { useIsFocused } from "expo-router";
import { useIsobars } from "../../hooks/useWindyExtras";
import { useWeatherStore } from "../../stores/useWeatherStore";
import { EMPTY_FEATURE_COLLECTION } from "../../lib/emptyGeoJSON";

export function IsobarsOverlay() {
  const isobarsVisible = useWeatherStore((s) => s.isobarsVisible && s.source.kind === "live");
  const focused = useIsFocused();
  const { data } = useIsobars(isobarsVisible && focused);
  const geojson = useMemo(
    () => (isobarsVisible && data?.features?.length ? data : EMPTY_FEATURE_COLLECTION),
    [data, isobarsVisible],
  );

  return (
    <GeoJSONSource id="isobars-src" data={geojson}>
      <Layer
        type="line"
        id="isobars-line"
        filter={["==", ["get", "kind"], "isobar"] as never}
        paint={{ "line-color": "rgba(255,255,255,0.78)", "line-width": 1.4 }}
      />
      <Layer
        type="symbol"
        id="isobars-label"
        filter={["==", ["get", "kind"], "center"] as never}
        layout={{
          "text-field": ["concat", ["get", "label"], "\n", ["to-string", ["get", "pressure_hpa"]]] as never,
          "text-size": 14,
          "text-allow-overlap": true,
        }}
        paint={{
          "text-color": ["case", ["==", ["get", "label"], "H"], "#3b82f6", "#ef4444"] as never,
          "text-halo-color": "#ffffff",
          "text-halo-width": 2,
        }}
      />
    </GeoJSONSource>
  );
}
