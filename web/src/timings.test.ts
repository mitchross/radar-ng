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
