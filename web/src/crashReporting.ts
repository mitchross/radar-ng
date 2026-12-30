import { globalHandlersIntegration, init } from "@sentry/browser";
import { analyticsEnabled } from "./analytics";
import { scrubCrash } from "./shared/crashPrivacy";

if (import.meta.env.PROD && location.origin === "https://radar.vanillax.me" && analyticsEnabled()) {
  init({
    dsn: "https://a8101ee4598b4275a52ae2c0c8985949@radar.vanillax.me/1",
    defaultIntegrations: false,
    integrations: [globalHandlersIntegration()],
    sendDefaultPii: false,
    sendClientReports: false,
    maxBreadcrumbs: 0,
    tracePropagationTargets: [],
    beforeSend: event => analyticsEnabled() ? scrubCrash(event) : null,
  });
}
