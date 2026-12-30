import { timings } from "../lib/timings";
import { useQuery } from "@tanstack/react-query";
import {
  tornadoHistoryPath,
  type TornadoHistoryResponse,
} from "../../../web/src/shared/tornadoHistory";
import { useWeatherStore } from "../stores/useWeatherStore";

async function fetchTornadoHistory(
  serverUrl: string,
  bounds: [number, number, number, number],
  minEf: number,
  signal?: AbortSignal,
): Promise<TornadoHistoryResponse> {
  const res = await timings.measure("other", request => request(`${serverUrl}${tornadoHistoryPath(bounds, minEf)}`, { signal }));
  if (!res.ok) throw new Error(`tornado-tracks: ${res.status}`);
  return (await res.json()) as TornadoHistoryResponse;
}

export function useTornadoHistory(
  bounds: [number, number, number, number] | null,
  minEf: number,
  enabled: boolean,
) {
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const key = bounds ? tornadoHistoryPath(bounds, minEf) : null;
  return useQuery({
    queryKey: ["tornado-history", serverUrl, key],
    queryFn: ({ signal }) => fetchTornadoHistory(serverUrl, bounds!, minEf, signal),
    enabled: enabled && bounds !== null,
    staleTime: 60 * 60_000,
    placeholderData: (prev) => prev,
  });
}
