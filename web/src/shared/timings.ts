import { flightRecorder, type SaveContext } from "./flightRecorder";

export type Operation = "manifest" | "forecast" | "compare" | "alerts" | "nowcast" | "geocode"
  | "style" | "map" | "frame" | "tile" | "paint" | "wind" | "storms" | "lightning" | "inspect" | "tropical"
  | "marine" | "tides" | "altitude" | "isobars" | "archive" | "briefing" | "explain" | "snow" | "prefetch" | "status" | "other";
type Outcome = "ok" | "error" | "cancelled";
type Trace = { traceparent: string; started_ms: number };
export type Sample = { operation: Operation; ms: number; outcome: Outcome } & Partial<Trace>;
export type Readout = {
  measured: (sample: Sample, responseMs?: number) => void;
  finish: () => void;
};
export type TransactionSample = Sample | {
  operation: "readout"; ms: number; outcome: Outcome; started_ms: number;
  traceparent?: string; waitMs: number; processedMs: number;
};
export type TimedFetch = (url: string, init?: RequestInit) => Promise<Response>;
type Tracing = {
  uuid: () => string;
  accepts: (url: string) => boolean;
  transaction?: (platform: "web" | "ios" | "android", sample: TransactionSample, responseMs?: number) => void;
  context?: SaveContext;
};

export function timingReporter(
  platform: "web" | "ios" | "android",
  enabled: () => boolean,
  send: (body: string) => Promise<{ status: number } | void>,
  tracing?: Tracing,
) {
  const samples: Sample[] = [];
  const { mark, clear: clearContext } = flightRecorder(enabled, tracing?.context);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let generation = 0;

  function clear() {
    generation++;
    clearTimeout(timer);
    timer = undefined;
    samples.length = 0;
    clearContext();
  }

  // Reserve slots before the network call. Tile bursts leave eight slots for other work.
  let pending = 0;
  const hasSpace = (op: Operation) => samples.length + pending < (op === "tile" || op === "frame" ? 16 : 24);
  let retryAt = 0;
  const active = () => Date.now() >= retryAt && enabled();

  async function flush() {
    clearTimeout(timer);
    timer = undefined;
    const batch = samples.splice(0);
    if (!batch.length || !active()) return;
    try {
      const response = await send(JSON.stringify({ platform, samples: batch }));
      if (response?.status === 404) retryAt = Infinity;
      else if (response && response.status >= 400) retryAt = Date.now() + 60_000;
    } catch {
      retryAt = Date.now() + 60_000;
    }
  }

  function record(operation: Operation, elapsed: number, outcome: Outcome = "ok", trace?: Trace, responseMs?: number, readout?: Readout) {
    if (!active() || !Number.isFinite(elapsed) || elapsed < 0 || elapsed > 300_000) return;
    if (!trace && !hasSpace(operation)) return;
    const sample = { operation, ms: Math.round(elapsed), outcome, ...trace };
    samples.push(sample);
    timer ??= setTimeout(flush, 3000);
    if (operation === "tile" || operation === "frame" || operation === "map" ||
      operation === "inspect" || operation === "nowcast" || operation === "style") {
      mark(outcome === "error" ? "failure" : operation, sample.ms, trace?.traceparent);
    }
    readout?.measured(sample, responseMs);
    try { tracing?.transaction?.(platform, sample, responseMs); } catch { /* Diagnostics must never fail a request. */ }
  }

  // Each pin owns its measurement. Background requests must never claim its trace.
  function beginReadout(gesture: "tap" | "hold" = "tap"): Readout | undefined {
    if (!enabled()) return;
    const current = generation;
    const start = performance.now();
    const started_ms = Date.now();
    mark(gesture);
    let end: number | undefined;
    let network: Sample | undefined;
    let response: number | undefined;
    let finished = false;
    return {
      measured(sample, responseMs) {
        if (finished) return;
        end = Math.round(performance.now() - start);
        network = sample;
        response = responseMs;
      },
      finish() {
        if (finished) return;
        finished = true;
        const ms = Math.round(performance.now() - start);
        if (current !== generation || !enabled() || !Number.isFinite(ms) || ms < 0 || ms > 30_000) return;
        mark("readout", ms, network?.traceparent);
        if (!network || end === undefined || network.outcome === "cancelled") return;
        const waitMs = Math.max(0, end - network.ms);
        try {
          tracing?.transaction?.(platform, {
            operation: "readout", ms, started_ms, outcome: network.outcome,
            traceparent: network.traceparent, waitMs, processedMs: end,
          }, response === undefined ? undefined : Math.min(end, waitMs + response));
        } catch { /* Rendering must not depend on diagnostics. */ }
      },
    };
  }

  async function measure<T>(operation: Operation, work: (request: TimedFetch) => Promise<T>, readout?: Readout): Promise<T> {
    const current = generation;
    const start = performance.now();
    const started_ms = Date.now();
    let trace: Trace | undefined;
    let responseMs: number | undefined;
    let failed = false;
    const request: TimedFetch = async (url, init) => {
      if (current === generation && tracing && !trace && active() && hasSpace(operation)) {
        try {
          if (tracing.accepts(url)) {
            const id = () => tracing.uuid().replaceAll("-", "").toLowerCase();
            const traceparent = `00-${id()}-${id().slice(-16)}-01`;
            const headers = new Headers(init?.headers);
            headers.set("traceparent", traceparent);
            init = { ...init, headers };
            trace = { traceparent, started_ms };
            if (readout) mark("request", undefined, traceparent);
            pending++;
          }
        } catch { /* Missing platform UUID support must never block a request. */ }
      }
      const response = init ? await fetch(url, init) : await fetch(url);
      responseMs ??= Math.round(performance.now() - start);
      failed = response.status >= 400;
      return response;
    };
    try {
      const result = await work(request);
      if (current === generation) record(operation, performance.now() - start, failed ? "error" : "ok", trace, responseMs, readout);
      return result;
    } catch (err) {
      const cancelled = typeof err === "object" && err !== null && "name" in err && err.name === "AbortError";
      if (current === generation) record(operation, performance.now() - start, cancelled ? "cancelled" : "error", trace, responseMs, readout);
      throw err;
    } finally {
      if (trace) pending--;
    }
  }

  return { flush, record, measure, mark, clear, beginReadout };
}
