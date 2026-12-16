import { useEffect, useMemo, useRef } from "react";
import { publishSharedState } from "../../modules/radar-shared-state";
import { sharedStateJson } from "../lib/sharedState";
import { useWeatherStore } from "../stores/useWeatherStore";

/** Mount once at the root: keeps the widget, CarPlay and Watch in step without running on frame ticks. */
export function useSharedStatePublisher() {
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const activePalette = useWeatherStore((s) => s.activePalette);
  const temperatureUnit = useWeatherStore((s) => s.temperatureUnit);
  const locationMode = useWeatherStore((s) => s.locationMode);
  const latitude = useWeatherStore((s) => s.latitude);
  const longitude = useWeatherStore((s) => s.longitude);
  const selectedPlace = useWeatherStore((s) => s.selectedPlace);
  const devicePlace = useWeatherStore((s) => s.devicePlace);
  const lastFixAt = useWeatherStore((s) => s.lastFixAt);

  const json = useMemo(
    () =>
      sharedStateJson({
        serverUrl,
        activePalette,
        temperatureUnit,
        locationMode,
        latitude,
        longitude,
        selectedPlace,
        devicePlace,
        lastFixAt,
      }),
    [serverUrl, activePalette, temperatureUnit, locationMode, latitude, longitude, selectedPlace, devicePlace, lastFixAt],
  );
  const lastPublishedRef = useRef<string | null>(null);
  useEffect(() => {
    if (lastPublishedRef.current === json) return;
    lastPublishedRef.current = json;
    publishSharedState(json);
  }, [json]);
}
