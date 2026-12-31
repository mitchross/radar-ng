import { expect, it, vi } from "vitest";
import { flightRecorder } from "./flightRecorder";
import { timingReporter } from "./timings";
import { performanceTransactions, privateTransaction } from "./performanceTransactions";

it("keeps only recent, bounded, fixed map events on the crash scope", () => {
  const save = vi.fn();
  let enabled = true;
  const recorder = flightRecorder(() => enabled, save);
  const now = vi.spyOn(Date, "now").mockReturnValue(1000);
  try {
    recorder.mark("tap");
    for (let i = 0; i < 500; i++) recorder.mark("tile", 20);
    expect(save).toHaveBeenCalledTimes(2);
    recorder.mark("private" as "tap", NaN, "https://example.com/private");
    recorder.mark("credits", 1, "private");
    expect(JSON.stringify(save.mock.lastCall)).not.toContain("private");
    for (let i = 0; i < 50; i++) recorder.mark("tap");
    expect(Object.keys(save.mock.lastCall![0]).length).toBeLessThanOrEqual(16);
    now.mockReturnValue(22_000);
    recorder.mark("memory");
    expect(Object.values(save.mock.lastCall![0])).toHaveLength(1);
    enabled = false;
    recorder.mark("tap");
    expect(save).toHaveBeenLastCalledWith(null);
    enabled = true;
    recorder.mark("credits");
    expect(JSON.stringify(save.mock.lastCall)).not.toContain("memory");
  } finally {
    now.mockRestore();
  }
});

it("drops queued and unfinished work across opt-out or a server change", async () => {
  const send = vi.fn(async (_body: string) => {});
  const context = vi.fn();
  const transaction = vi.fn();
  let enabled = true;
  const t = timingReporter("web", () => enabled, send, {
    uuid: () => crypto.randomUUID(), accepts: () => true, context, transaction,
  });
  t.record("map", 10);
  const point = t.beginReadout();
  const pending = t.measure("inspect", async () => 1, point);
  enabled = false;
  t.clear();
  expect(context).toHaveBeenLastCalledWith(null);
  expect(t.beginReadout()).toBeUndefined();
  enabled = true;
  await pending;
  point?.finish();
  await t.flush();
  expect(send).not.toHaveBeenCalled();
  expect(transaction).toHaveBeenCalledTimes(1);
  expect(context).toHaveBeenLastCalledWith(null);
});

it("joins a point's tap, request and display opportunity to its own API trace", async () => {
  const capture = vi.fn();
  const send = vi.fn(async (_body: string) => {});
  const uuid = () => crypto.randomUUID();
  const scope = vi.fn();
  const t = timingReporter("ios", () => true, send, {
    uuid, accepts: () => true, transaction: performanceTransactions(capture, uuid), context: scope,
  });
  vi.useFakeTimers();
  vi.stubGlobal("fetch", vi.fn(async () => {
    vi.advanceTimersByTime(70);
    return new Response("{}");
  }));
  try {
    const point = t.beginReadout();
    vi.advanceTimersByTime(20);
    await t.measure("inspect", async request => {
      await request("/api/inspect/private");
      vi.advanceTimersByTime(30);
    }, point);
    await t.measure("nowcast", request => request("/api/nowcast/private"));
    vi.advanceTimersByTime(10);
    point?.finish();
    point?.finish();
    await t.flush();
    const samples = JSON.parse(send.mock.calls[0][0]).samples;
    expect(samples).toHaveLength(2);
    const id = samples[0].traceparent.split("-")[1];
    const readouts = capture.mock.calls.filter(([e]) => e.transaction === "ios / readout");
    expect(readouts).toHaveLength(1);
    const event = privateTransaction(readouts[0][0])!;
    expect(event.contexts.trace.trace_id).toBe(id);
    expect(event.contexts.trace.span_id).not.toBe(samples[0].traceparent.split("-")[2]);
    expect(event.spans?.map(s => [s.op, Math.round((s.timestamp! - s.start_timestamp) * 1000)])).toEqual([
      ["radar.wait", 20], ["radar.fetch", 70], ["radar.process", 30], ["radar.display", 80],
    ]);
    expect(JSON.stringify(scope.mock.lastCall)).toContain(id);
    expect(JSON.stringify([scope.mock.calls, capture.mock.calls])).not.toContain("private");
  } finally {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  }
});
