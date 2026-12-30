import { scrubCrash } from "../../../web/src/shared/crashPrivacy";

const dsn = process.env.EXPO_PUBLIC_GLITCHTIP_DSN;
if (typeof __DEV__ !== "undefined" && !__DEV__ && dsn) {
  // Avoid loading native bindings in tests and unconfigured builds.
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  const { init } = require("@sentry/react-native") as typeof import("@sentry/react-native");
  init({
    dsn,
    enableNativeCrashHandling: true,
    enableAutoPerformanceTracing: false,
    enableAutoSessionTracking: false,
    enableAutoBreadcrumbTracking: false,
    enableNetworkBreadcrumbs: false,
    enableAppStartTracking: false,
    enableNativeFramesTracking: false,
    sendDefaultPii: false,
    sendClientReports: false,
    maxBreadcrumbs: 0,
    tracePropagationTargets: [],
    beforeSend: event => scrubCrash(event),
  });
}
