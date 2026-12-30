import { bindTimingStack, operationFor, timings } from "../../src/lib/timings";
import { explainAlert, fetchBriefing } from "../../src/lib/api";
import { SELF_HOSTED } from "../../src/lib/constants";
import { timingReporter } from "../../../web/src/shared/timings";

it("reports bounded operation names and distinguishes cancelled work", async () => {
  const send = jest.fn(async (_body: string) => {});
  const reporter = timingReporter("ios", () => true, send);
  expect(operationFor("api.fetchSelfHostedManifest")).toBe("manifest");
  expect(operationFor("api.fetchForecast")).toBe("forecast");
  expect(operationFor("unknown/private")).toBe("other");
  const err = Object.assign(new Error("private"), { name: "AbortError" });
  await expect(reporter.measure("forecast", async () => { throw err; })).rejects.toBe(err);
  reporter.flush();
  expect(JSON.parse(send.mock.calls[0][0])).toEqual({
    platform: "ios",
    samples: [{ operation: "forecast", outcome: "cancelled", ms: expect.any(Number) }],
  });
});

it("sends production timings only on the default stack", async () => {
  const globals = globalThis as typeof globalThis & { __DEV__: boolean };
  const dev = globals.__DEV__;
  const post = jest.spyOn(globalThis, "fetch").mockResolvedValue({ status: 204 } as Response);
  let serverUrl = SELF_HOSTED.DEFAULT_URL;
  bindTimingStack(() => serverUrl);
  try {
    globals.__DEV__ = true;
    timings.record("manifest", 1);
    await timings.flush();
    globals.__DEV__ = false;
    timings.record("map", 2);
    serverUrl = "https://custom.example";
    await timings.flush();
    timings.record("forecast", 3);
    await timings.flush();
    expect(post).not.toHaveBeenCalled();
    serverUrl = SELF_HOSTED.DEFAULT_URL;
    post.mockResolvedValueOnce({ ok: false, status: 503 } as Response);
    await expect(fetchBriefing(serverUrl, 1, 2, "private")).resolves.toBeNull();
    post.mockRejectedValueOnce(Object.assign(new Error("private"), { name: "AbortError" }));
    await expect(explainAlert(serverUrl, "private")).resolves.toBeNull();
    timings.record("forecast", 4);
    await timings.flush();
    const body = JSON.parse(post.mock.calls[2][1]?.body as string);
    const parents = post.mock.calls.slice(0, 2).map(([, init]) => new Headers(init?.headers).get("traceparent"));
    expect(parents[0]).toMatch(/^00-[a-f0-9]{32}-[a-f0-9]{16}-01$/);
    expect(parents[0]).not.toBe(parents[1]);
    expect(body.samples[0]).toMatchObject({ operation: "briefing", outcome: "error", traceparent: parents[0], started_ms: expect.any(Number) });
    expect(body.samples[1]).toMatchObject({ operation: "explain", outcome: "cancelled", traceparent: parents[1] });
    expect(JSON.stringify(body)).not.toContain("private");
    expect(post).toHaveBeenCalledWith(SELF_HOSTED.DEFAULT_URL + "/api/performance",
      expect.objectContaining({ credentials: "omit", body: expect.stringContaining('"ms":4') }));
  } finally {
    globals.__DEV__ = dev;
    post.mockRestore();
  }
});
