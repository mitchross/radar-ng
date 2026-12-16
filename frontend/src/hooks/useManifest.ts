import { useEffect, useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { fetchSelfHostedManifest } from "../lib/api";
import { useWeatherStore } from "../stores/useWeatherStore";
import { DEFAULTS } from "../lib/constants";
import { cacheManifestIfChanged, readCachedManifest } from "../lib/manifestCache";
import { longRangeFrames, recentRadar } from "../lib/playbackSequence";
import { isReplaySource } from "../lib/replaySource";
import { closeUpRadarFrames } from "../lib/level2";
import { liveFramesReady, replayRadarFrames } from "../lib/replayState";
import { useReplayManifestQuery } from "./useReplay";
import type { RadarFrame, SelfHostedManifest } from "../types/weather";
import { layerMinZoom } from "../../../web/src/shared/northAmericaLayers";

/**
 * Builds the frame list for the active layer.
 *
 * Radar/radar-hrrr: past MRMS (last hour) + nowcast (0..+60min) + HRRR (+1h..+48h)
 * + GFS (all available hours after HRRR).
 *
 * Non-radar layers (temperature/wind/cape/precip-type) always source from
 * their own HRRR series since we don't observe them in real time.
 */
function buildSelfHostedFrames(manifest: SelfHostedManifest, layer: string): RadarFrame[] {
  const toFrames = (layerKey: string, source?: RadarFrame["source"]): RadarFrame[] => {
    const entry = manifest.layers[layerKey];
    if (!entry) return [];
    const manifestFrames: NonNullable<typeof entry.frames> = entry.frames ?? entry.timestamps.map((timestamp) => ({
      timestamp,
      path: timestamp,
    }));
    return manifestFrames.map((frame) => ({
      time: Math.floor(new Date(frame.timestamp).getTime() / 1000),
      timestamp: frame.timestamp,
      path: frame.path,
      ...(source ? { source } : {}),
      ...(frame.kind ? { kind: frame.kind } : {}),
      ...(frame.issued_at ? { issuedAt: frame.issued_at } : {}),
      ...(frame.lead_minutes !== undefined ? { leadMinutes: frame.lead_minutes } : {}),
      ...(frame.spatial_resolution_km !== undefined
        ? { spatialResolutionKm: frame.spatial_resolution_km }
        : {}),
      minZoom: frame.min_zoom ?? entry.min_zoom ?? layerMinZoom(layerKey, source ?? layerKey),
      ...(frame.max_zoom !== undefined
        ? { maxZoom: frame.max_zoom }
        : entry.max_zoom !== undefined
          ? { maxZoom: entry.max_zoom }
          : {}),
    }));
  };
  const nowSec = Math.floor(Date.now() / 1000);

  if (layer === "radar" || layer === "radar-hrrr") {
    const past = recentRadar(toFrames("radar", "radar"), nowSec);
    const nowcast = toFrames("nowcast", "nowcast").filter((f) => f.time > nowSec && f.time <= nowSec + 60 * 60);
    const hrrr = toFrames("radar-hrrr", "radar-hrrr").filter((f) => f.time > nowSec + 60 * 60);
    const gfs = longRangeFrames(toFrames("radar-gfs", "radar-gfs"), hrrr, nowSec);
    return dedupe([...past, ...nowcast, ...hrrr, ...gfs].sort((a, b) => a.time - b.time));
  }

  const gfsExtension: Readonly<Record<string, "temperature-gfs" | "wind-gfs" | "cloud-gfs">> = {
    temperature: "temperature-gfs",
    wind: "wind-gfs",
    cloud: "cloud-gfs",
  };
  const extKey = gfsExtension[layer];
  if (extKey) {
    const hrrr = toFrames(layer);
    const gfs = longRangeFrames(toFrames(extKey, extKey), hrrr, nowSec);
    return dedupe([...hrrr, ...gfs].sort((a, b) => a.time - b.time));
  }

  return toFrames(layer);
}

function dedupe(frames: RadarFrame[]): RadarFrame[] {
  const seen = new Set<number>();
  const out: RadarFrame[] = [];
  for (const f of frames) {
    if (seen.has(f.time)) continue;
    seen.add(f.time);
    out.push(f);
  }
  return out;
}

/**
 * Picks the "Now" frame: the most recent OBSERVED frame (source !== nowcast/HRRR)
 * with `time <= now`. Falls back to the closest-to-now frame if no observation
 * exists (e.g. on a forecast-only layer like temperature). Returns -1 when the
 * frame list is empty.
 */
export function pickNowFrameIndex(frames: RadarFrame[]): number {
  if (frames.length === 0) return -1;
  const nowSec = Math.floor(Date.now() / 1000);
  for (let i = frames.length - 1; i >= 0; i--) {
    const f = frames[i];
    const isObserved =
      f.source !== "nowcast" &&
      f.source !== "radar-hrrr" &&
      f.source !== "radar-gfs" &&
      f.source !== "temperature-gfs" &&
      f.source !== "wind-gfs" &&
      f.source !== "cloud-gfs";
    if (isObserved && f.time <= nowSec) return i;
  }
  let best = 0;
  let bestDiff = Math.abs(frames[0].time - nowSec);
  for (let i = 1; i < frames.length; i++) {
    const d = Math.abs(frames[i].time - nowSec);
    if (d < bestDiff) {
      bestDiff = d;
      best = i;
    }
  }
  return best;
}

/**
 * The one manifest query. Radar tab, home mini-map and Settings all observe
 * this key, so one 30 s poll feeds all three (react-query dedupes by key).
 */
export function useManifestQuery() {
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  return useQuery({
    queryKey: ["manifest", serverUrl],
    queryFn: async ({ signal }) => {
      const manifest = await fetchSelfHostedManifest(serverUrl, signal);
      cacheManifestIfChanged(serverUrl, manifest);
      return manifest;
    },
    initialData: () => readCachedManifest(serverUrl),
    // The MMKV seed is stale by definition; without this react-query trusts it for a full 30 s.
    initialDataUpdatedAt: 0,
    refetchInterval: DEFAULTS.MANIFEST_REFETCH_MS,
    refetchIntervalInBackground: false,
  });
}

/** Manifest query + writes the active layer's frame list into the store. Mount once (radar tab). */
export function useManifest() {
  const setFrameTimeline = useWeatherStore((s) => s.setFrameTimeline);
  const setCurrentFrameIndex = useWeatherStore((s) => s.setCurrentFrameIndex);
  const activeLayer = useWeatherStore((s) => s.activeLayer);
  const source = useWeatherStore((s) => s.source);
  const liveReturnedAt = useWeatherStore((s) => s.liveReturnedAt);
  const closeUpView = useWeatherStore((s) => s.level2.view);
  const replaying = isReplaySource(source);

  const query = useManifestQuery();
  const replayManifest = useReplayManifestQuery().data;

  // Replay frames come only from the case manifest; the live manifest never fills in.
  const frames = useMemo(() => {
    if (replaying) return replayManifest ? replayRadarFrames(replayManifest, activeLayer) : [];
    // After Return to live, wait for a manifest fetched since, not the cached one.
    if (!query.data || !liveFramesReady(query.dataUpdatedAt, liveReturnedAt)) return [];
    const live = buildSelfHostedFrames(query.data, activeLayer);
    if (activeLayer !== "radar" || !closeUpView) return live;
    // Close-up: the last six Level II sweeps over their MRMS frames; no thinning, no forecast.
    return closeUpRadarFrames(closeUpView, live.filter((f) => f.source === "radar"));
  }, [replaying, replayManifest, query.data, query.dataUpdatedAt, liveReturnedAt, activeLayer, closeUpView]);
  const closeUp = !replaying && frames.some((f) => f.level2);

  useEffect(() => {
    // One Zustand transaction keeps consumers from observing new frames with
    // an index that still belongs to the previous manifest.
    setFrameTimeline(frames, replaying ? 0 : closeUp ? frames.length - 1 : pickNowFrameIndex(frames), source);
  }, [frames, replaying, closeUp, source, setFrameTimeline]);

  // Some navigation actions intentionally publish -1 as a request to snap to
  // now. Read the latest store value so a manifest update handled by the
  // atomic transaction above cannot be overwritten by a stale effect closure.
  // Subscribe to the store rather than the hook so playback ticks don't re-render the screen.
  useEffect(() => {
    if (frames.length === 0) return;
    const snapToNow = () => {
      const index = useWeatherStore.getState().currentFrameIndex;
      if (index < 0 || index >= frames.length) {
        setCurrentFrameIndex(replaying ? 0 : closeUp ? frames.length - 1 : pickNowFrameIndex(frames));
      }
    };
    snapToNow();
    return useWeatherStore.subscribe(snapToNow);
  }, [frames, replaying, closeUp, setCurrentFrameIndex]);

  return query;
}
