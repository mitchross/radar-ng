import { expect, it, vi } from "vitest";
import { performanceTransactions, privateTransaction } from "./performanceTransactions";
import { timingReporter } from "./timings";

it("links a measured request to Tempo and lets only bounded timing fields through the SDK", () => {
  const capture = vi.fn();
  const report = performanceTransactions(capture, () => crypto.randomUUID());
  const trace = "1".repeat(32);
  const parent = "2".repeat(16);
  report("ios", { operation: "tile", outcome: "ok", ms: 350,
    traceparent: `00-${trace}-${parent}-01`, started_ms: 1_000_000 }, 300);
  const input = capture.mock.calls[0][0];
  const event = privateTransaction({
    ...input, request: { url: "private" }, user: { id: "private" }, breadcrumbs: ["private"],
    contexts: { device: "private", trace: { ...input.contexts.trace, data: { url: "private" } } },
    spans: [...input.spans.map((s: object) => ({ ...s, data: { url: "private" } })), { op: "private" }],
  });
  expect(event).toMatchObject({ transaction: "ios / tile", start_timestamp: 1000, timestamp: 1000.35,
    contexts: { trace: { trace_id: trace, span_id: parent, status: "ok" } },
    spans: [
      { op: "radar.fetch", parent_span_id: parent, start_timestamp: 1000, timestamp: 1000.3 },
      { op: "radar.process", parent_span_id: parent, start_timestamp: 1000.3, timestamp: 1000.35 },
    ] });
  expect(JSON.stringify(event)).not.toContain("private");
  expect(privateTransaction({ ...input, transaction: "/api/alerts?private" })).toBeNull();
});

it("bounds tile bursts and the per-minute total while retaining local rendering timings", () => {
  const capture = vi.fn();
  const report = performanceTransactions(capture, () => crypto.randomUUID());
  const now = vi.spyOn(Date, "now").mockReturnValue(0);
  try {
    for (let i = 0; i < 500; i++) report("android", { operation: "tile", outcome: "cancelled", ms: 23 });
    expect(capture).toHaveBeenCalledTimes(1);
    expect(capture.mock.calls[0][0].contexts.trace.status).toBe("cancelled");
    for (let i = 0; i < 6; i++) {
      now.mockReturnValue(10_000 * i);
      for (const operation of ["paint", "map", "frame", "manifest"] as const) {
        report("web", { operation, outcome: "ok", ms: 200 });
      }
    }
    expect(capture).toHaveBeenCalledTimes(20);
    now.mockReturnValue(60_000);
    report("web", { operation: "paint", outcome: "ok", ms: 300 });
    expect(capture).toHaveBeenCalledTimes(21);
  } finally {
    now.mockRestore();
  }
});

it("respects opt-out and preserves API timing uploads if the crash SDK fails", async () => {
  let enabled = false;
  const send = vi.fn(async (_body: string) => {});
  const transaction = vi.fn(() => { throw new Error("SDK unavailable"); });
  const reporter = timingReporter("web", () => enabled, send, {
    uuid: () => crypto.randomUUID(), accepts: () => true, transaction,
  });
  reporter.record("paint", 4);
  expect(transaction).not.toHaveBeenCalled();
  enabled = true;
  await expect(reporter.measure("map", async () => 42)).resolves.toBe(42);
  const abort = { name: "AbortError" };
  await expect(reporter.measure("tile", async () => { throw abort; })).rejects.toBe(abort);
  await reporter.flush();
  expect(transaction).toHaveBeenCalledTimes(2);
  expect(JSON.parse(send.mock.calls[0][0]).samples).toMatchObject([
    { operation: "map", outcome: "ok" }, { operation: "tile", outcome: "cancelled" },
  ]);
});
