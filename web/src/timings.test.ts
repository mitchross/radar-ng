import { expect, it, vi } from "vitest";
import { timingReporter } from "./shared/timings";
import { operationFor } from "./timings";

it("groups paths without retaining search text, coordinates or errors", async () => {
  const send = vi.fn(async (_body: string) => {});
  const reporter = timingReporter("web", () => true, send);
  expect(operationFor("/api/forecast/45/42/compare")).toBe("compare");
  expect(operationFor("/api/alerts/explain?id=private")).toBe("explain");
  expect(operationFor("/api/alerts?lat=1")).toBe("alerts");
  expect(operationFor("/api/manifest.json")).toBe("manifest");
  expect(operationFor("/api/private?q=me")).toBe("other");
  const failure = new Error("private");
  await expect(reporter.measure(operationFor("/api/geocode?q=private"), async () => { throw failure; })).rejects.toBe(failure);
  await expect(reporter.measure("map", async () => 123)).resolves.toBe(123);
  reporter.flush();
  const payload = JSON.parse(send.mock.calls[0][0]);
  expect(payload).toEqual({ platform: "web", samples: [
    { operation: "geocode", ms: expect.any(Number), outcome: "error" },
    { operation: "map", ms: expect.any(Number), outcome: "ok" },
  ] });
});

it("caps tile bursts, respects opt-out before flushing and drops invalid values", () => {
  const send = vi.fn(async (_body: string) => {});
  let enabled = true;
  const reporter = timingReporter("web", () => enabled, send);
  reporter.record("map", 100);
  enabled = false;
  reporter.flush();
  expect(send).not.toHaveBeenCalled();
  enabled = true;
  reporter.record("map", Infinity);
  for (let i = 0; i < 500; i++) reporter.record("tile", 12);
  reporter.record("forecast", 20);
  reporter.flush();
  expect(JSON.parse(send.mock.calls[0][0]).samples).toHaveLength(17);
});

it("stops for unsupported servers and backs off after rate limits", async () => {
  const now = vi.spyOn(Date, "now").mockReturnValue(0);
  try {
    const send = vi.fn().mockResolvedValueOnce({ status: 429 }).mockResolvedValue({ status: 404 });
    const reporter = timingReporter("web", () => true, send);
    for (const elapsed of [0, 1_000, 60_000, 200_000]) {
      now.mockReturnValue(elapsed);
      reporter.record("map", 100);
      await reporter.flush();
    }
    expect(send).toHaveBeenCalledTimes(2);
    expect(JSON.parse(send.mock.calls[1][0]).samples).toHaveLength(1);
  } finally {
    now.mockRestore();
  }
});

it("joins concurrent requests to their own timing without sharing URLs, headers or IDs across origins", async () => {
  const send = vi.fn(async (_body: string) => {});
  const network = vi.fn(async (_url: string, _init?: RequestInit) => new Response(null, { status: 204 }));
  vi.stubGlobal("fetch", network);
  let enabled = true;
  const reporter = timingReporter("web", () => enabled, send, {
    uuid: () => crypto.randomUUID(), accepts: url => url.startsWith("/api/"),
  });
  try {
    await Promise.all(["/api/forecast/private", "/api/alerts", "https://external.example"].map(url =>
      reporter.measure(operationFor(url), request => request(url, { headers: { Accept: "application/json" } }))));
    await reporter.flush();
    const samples = JSON.parse(send.mock.calls[0][0]).samples;
    expect(send.mock.calls[0][0]).not.toContain("private");
    const parents = network.mock.calls.map(([, init]) => new Headers(init?.headers).get("traceparent"));
    expect(parents[0]).toMatch(/^00-[a-f0-9]{32}-[a-f0-9]{16}-01$/);
    expect(parents[0]).not.toBe(parents[1]);
    expect(parents[2]).toBeNull();
    expect(samples[0]).toMatchObject({ operation: "forecast", traceparent: parents[0], started_ms: expect.any(Number) });
    expect(samples[1]).toMatchObject({ operation: "alerts", traceparent: parents[1] });
    expect(samples[2]).not.toHaveProperty("traceparent");
    expect(new Headers(network.mock.calls[0][1]?.headers).get("Accept")).toBe("application/json");
    enabled = false;
    await reporter.measure("alerts", request => request("/api/alerts"));
    expect(network.mock.calls[3][1]).toBeUndefined();
    await reporter.flush();
    expect(send).toHaveBeenCalledOnce();
  } finally {
    vi.unstubAllGlobals();
  }
});

it("bounds concurrent tile traces and keeps slots for other operations during cancellation", async () => {
  const send = vi.fn(async (_body: string) => {});
  const network = vi.fn(async (_url: string, _init?: RequestInit) => {
    throw Object.assign(new Error("pan"), { name: "AbortError" });
  });
  vi.stubGlobal("fetch", network);
  const reporter = timingReporter("web", () => true, send, {
    uuid: () => crypto.randomUUID(), accepts: () => true,
  });
  try {
    const tiles = Array.from({ length: 100 }, () => reporter.measure("tile", request => request("/tiles/x")));
    const point = reporter.measure("forecast", request => request("/api/forecast/x"));
    await Promise.allSettled([...tiles, point]);
    expect(network.mock.calls.filter(([, init]) => init?.headers)).toHaveLength(17);
    await reporter.flush();
    const samples = JSON.parse(send.mock.calls[0][0]).samples;
    expect(samples).toHaveLength(17);
    expect(samples[16]).toMatchObject({ operation: "forecast", outcome: "cancelled", traceparent: expect.any(String) });
  } finally {
    vi.unstubAllGlobals();
  }
});
