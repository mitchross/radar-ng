import { analyticsEnabled } from "./analytics";
import { crashContext, transaction } from "./crashReporting";
import { timingReporter, type Operation } from "./shared/timings";

export const timings = timingReporter("web", () => import.meta.env.PROD && analyticsEnabled(), body =>
  fetch("/api/performance", {
    method: "POST", headers: { "Content-Type": "application/json" }, body,
    credentials: "omit", referrerPolicy: "no-referrer", keepalive: true,
  }), {
    uuid: () => crypto.randomUUID(),
    transaction,
    context: crashContext,
    accepts: url => new URL(url, location.href).origin === location.origin,
  });

export const timedFetch = (url: string, init?: RequestInit) =>
  timings.measure(operationFor(url), request => request(url, init));

export function operationFor(url: string): Operation {
  const key = url.split(/[/?]/, 4)[2];
  switch (key) {
    case "manifest.json": return "manifest";
    case "forecast": return url.endsWith("/compare") ? "compare" : "forecast";
    case "geocode": case "reverse-geocode": return "geocode";
    case "marine": case "tides": case "altitude": case "isobars": case "archive": case "briefing": return key;
    case "alerts": return url.startsWith("/api/alerts/explain?") ? "explain" : "alerts";
    case "inspect": case "nowcast": case "storms": case "lightning": case "tropical": return key;
    case "wind-field": return "wind";
    default: return "other";
  }
}
