import { captureEvent, globalHandlersIntegration, init, setContext } from "@sentry/browser";
import type { SaveContext } from "./shared/flightRecorder";
import { analyticsEnabled } from "./analytics";
import { scrubCrash } from "./shared/crashPrivacy";
import { performanceTransactions, privateTransaction } from "./shared/performanceTransactions";

export let transaction: ReturnType<typeof performanceTransactions> | undefined;
export let crashContext: SaveContext | undefined;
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
    beforeSendTransaction: event => analyticsEnabled() ? privateTransaction(event) : null,
  });
  transaction = performanceTransactions(captureEvent, () => crypto.randomUUID());
  crashContext = value => setContext("radar", value);
}
