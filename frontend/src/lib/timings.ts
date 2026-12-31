import { uuid } from "expo";
import { Platform } from "react-native";
import { timingReporter, type Operation } from "../../../web/src/shared/timings";
import { SELF_HOSTED } from "./constants";
import { crashContext, transaction } from "./crashReporting";

const operations: Record<string, Operation> = {
  "api.fetchSelfHostedManifest": "manifest",
  "api.fetchForecast": "forecast",
  "api.fetchForecastComparison": "compare",
  "api.fetchAlerts": "alerts",
  "api.fetchRadarNowcast": "nowcast",
  "api.fetchLightning": "lightning",
  "api.fetchStormCells": "storms",
  "api.fetchTropical": "tropical",
  "api.fetchWindField": "wind",
  "api.inspectPoint": "inspect",
  "api.fetchMarine": "marine",
  "api.fetchTides": "tides",
  "api.fetchAltitude": "altitude",
  "api.fetchIsobars": "isobars",
  "api.fetchArchiveTimes": "archive",
  "api.fetchStormPrefetchPlan": "prefetch",
  "api.fetchServerStatus": "status",
  "map.fetchStyle": "style",
};

export const operationFor = (name: string): Operation =>
  Object.hasOwn(operations, name) ? operations[name] : "other";

let onDefaultStack = () => false;

export function bindTimingStack(serverUrl: () => string) {
  onDefaultStack = () => serverUrl() === SELF_HOSTED.DEFAULT_URL;
}

export const timings = timingReporter(
  Platform.OS === "ios" ? "ios" : "android",
  () => typeof __DEV__ !== "undefined" && !__DEV__
    && process.env.EXPO_PUBLIC_PERFORMANCE_ENABLED !== "0" && onDefaultStack()
    && (Platform.OS === "ios" || Platform.OS === "android"),
  async body => {
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 5000);
    try {
      return await fetch(SELF_HOSTED.DEFAULT_URL + "/api/performance", {
        method: "POST", headers: { "Content-Type": "application/json" }, body,
        credentials: "omit", signal: controller.signal,
      });
    } finally {
      clearTimeout(timeout);
    }
  },
  { uuid: () => uuid.v4(), accepts: url => url.startsWith(SELF_HOSTED.DEFAULT_URL + "/"), transaction, context: crashContext },
);
