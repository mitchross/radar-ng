import { useQuery } from "@tanstack/react-query";
import { fetchMarine, fetchTides } from "../lib/api";
import { locationKey, PRECISION } from "../lib/coordinates";
import { useWeatherStore } from "../stores/useWeatherStore";

const MARINE_STALE_MS = 30 * 60_000;

export function useMarine() {
  const latitude = useWeatherStore((s) => s.latitude);
  const longitude = useWeatherStore((s) => s.longitude);
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const position =
    latitude != null && longitude != null
      ? locationKey(latitude, longitude, PRECISION.WEATHER)
      : null;

  return useQuery({
    queryKey: ["marine", position, serverUrl],
    queryFn: ({ signal }) => fetchMarine(serverUrl, latitude!, longitude!, signal),
    enabled: latitude !== null && longitude !== null,
    staleTime: MARINE_STALE_MS,
  });
}

export function useTides() {
  const latitude = useWeatherStore((s) => s.latitude);
  const longitude = useWeatherStore((s) => s.longitude);
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const position =
    latitude != null && longitude != null
      ? locationKey(latitude, longitude, PRECISION.WEATHER)
      : null;

  return useQuery({
    queryKey: ["tides", position, serverUrl],
    queryFn: ({ signal }) => fetchTides(serverUrl, latitude!, longitude!, signal),
    enabled: latitude !== null && longitude !== null,
    staleTime: MARINE_STALE_MS,
  });
}
