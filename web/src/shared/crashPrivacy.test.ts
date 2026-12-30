import { expect, test } from "vitest";
import { scrubCrash } from "./crashPrivacy";

test("keeps symbolication data and removes request and exception details", () => {
  const frame = { filename: "app.js?private", abs_path: "/app.js#private", vars: { lat: "private" }, lineno: 17 };
  const event = scrubCrash({
    message: "private", user: "private", request: "private", extra: "private", breadcrumbs: ["private"],
    exception: { values: [{ type: "TypeError", value: "private", stacktrace: { frames: [frame] } }] },
    debug_meta: { images: [{ debug_id: "test" }] },
  });
  expect(JSON.stringify(event)).not.toContain("private");
  expect(event.exception.values[0].type).toBe("TypeError");
  expect(frame).toEqual({ filename: "app.js", abs_path: "/app.js", lineno: 17 });
  expect(event.debug_meta.images[0].debug_id).toBe("test");
});
