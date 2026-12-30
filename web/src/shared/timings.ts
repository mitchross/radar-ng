export type Operation = "manifest" | "forecast" | "compare" | "alerts" | "nowcast" | "geocode"
  | "style" | "map" | "frame" | "tile" | "paint" | "wind" | "storms" | "lightning" | "inspect" | "tropical"
  | "marine" | "tides" | "altitude" | "isobars" | "archive" | "briefing" | "explain" | "snow" | "prefetch" | "status" | "other";
type Outcome = "ok" | "error" | "cancelled";
type Sample = { operation: Operation; ms: number; outcome: Outcome };

export function timingReporter(platform: "web" | "ios" | "android", enabled: () => boolean, send: (body: string) => Promise<{ status: number } | void>) {
  const samples: Sample[] = [];
  let timer: ReturnType<typeof setTimeout> | undefined;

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

  function record(operation: Operation, elapsed: number, outcome: Outcome = "ok") {
    if (!active() || !Number.isFinite(elapsed) || elapsed < 0 || elapsed > 300_000) return;
    // Reserve space for non-tile operations and errors during map pans.
    if (samples.length >= 24 || (samples.length >= 16 && outcome === "ok" && (operation === "tile" || operation === "frame"))) return;
    samples.push({ operation, ms: Math.round(elapsed), outcome });
    timer ??= setTimeout(flush, 3000);
  }

  async function measure<T>(operation: Operation, work: () => Promise<T>): Promise<T> {
    const start = performance.now();
    try {
      const result = await work();
      record(operation, performance.now() - start);
      return result;
    } catch (err) {
      record(operation, performance.now() - start, err instanceof Error && err.name === "AbortError" ? "cancelled" : "error");
      throw err;
    }
  }

  return { flush, record, measure };
}
