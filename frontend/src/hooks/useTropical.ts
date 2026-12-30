import { useQuery } from "@tanstack/react-query";
import { useIsFocused } from "expo-router";
import { useWeatherStore } from "../stores/useWeatherStore";
import { useAppActive } from "./useAppActive";
import { trace } from "../lib/telemetry";
import { fetchWithTimeout } from "../lib/api";

type TropicalFeature = GeoJSON.Feature<
  GeoJSON.Point | GeoJSON.LineString | GeoJSON.Polygon,
  {
    kind: "position" | "track" | "cone" | "forecast_point";
    storm_id: string;
    name: string;
    classification?: string;
    wind_mph?: number;
    wind_kt?: number;
    category?: number | null;
    pressure_mb?: number;
  }
>;

export interface TropicalCollection {
  type: "FeatureCollection";
  features: TropicalFeature[];
  generated_at: number;
  storm_count?: number;
}

export function useTropical() {
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const active = useAppActive();
  const focused = useIsFocused();
  const enabled = active && focused;

  return useQuery({
    queryKey: ["tropical", serverUrl],
    queryFn: ({ signal }): Promise<TropicalCollection> =>
      trace("api.fetchTropical", async (span, request) => {
        const r = await fetchWithTimeout(`${serverUrl}/api/tropical`, request, signal);
        span.setAttribute("http.status_code", r.status);
        if (!r.ok) throw new Error(`tropical fetch ${r.status}`);
        const json = (await r.json()) as TropicalCollection;
        span.setAttribute("radar.tropical.storms", json.storm_count ?? json.features.length);
        return json;
      }),
    enabled,
    refetchInterval: enabled ? 5 * 60_000 : false,
    refetchIntervalInBackground: false,
    staleTime: 5 * 60_000,
  });
}
