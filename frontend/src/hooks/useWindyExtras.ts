import { useQuery } from "@tanstack/react-query";
import { fetchAltitude, fetchArchiveTimes, fetchIsobars } from "../lib/api";
import { locationKey, PRECISION } from "../lib/coordinates";
import { useWeatherStore } from "../stores/useWeatherStore";
import type { ArchiveKind } from "../../../web/src/shared/windyExtras";

const STALE_MS = 30 * 60_000;

export function useAltitude() {
  const latitude = useWeatherStore((s) => s.latitude);
  const longitude = useWeatherStore((s) => s.longitude);
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const position =
    latitude != null && longitude != null
      ? locationKey(latitude, longitude, PRECISION.WEATHER)
      : null;

  return useQuery({
    queryKey: ["altitude", position, serverUrl],
    queryFn: ({ signal }) => fetchAltitude(serverUrl, latitude!, longitude!, signal),
    enabled: latitude !== null && longitude !== null,
    staleTime: STALE_MS,
  });
}

export function useIsobars(enabled: boolean) {
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  return useQuery({
    queryKey: ["isobars", serverUrl],
    queryFn: ({ signal }) => fetchIsobars(serverUrl, signal),
    enabled,
    staleTime: STALE_MS,
  });
}

export function useArchiveTimes(kind: ArchiveKind, date: string, enabled: boolean) {
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  return useQuery({
    queryKey: ["archive-times", kind, date, serverUrl],
    queryFn: ({ signal }) => fetchArchiveTimes(serverUrl, kind, date, signal),
    enabled: enabled && Boolean(date),
    staleTime: 5 * 60_000,
  });
}
