import { expect, test } from "@playwright/test";

function mockManifest() {
  const ts = "2026-12-30T19:00:00+00:00";
  const frame = (kind: string, palettes: string[] = ["classic", "muted", "vivid"]) => ({
    timestamp: ts,
    path: ts,
    palettes,
    issued_at: ts,
    kind,
    lead_minutes: 0,
    max_zoom: 7,
    source: "mock",
  });
  const layer = (kind = "observation") => ({
    frames: [frame(kind)],
    timestamps: [ts],
    latest: ts,
    palettes: ["classic", "muted", "vivid"],
  });
  return {
    schema_version: 2,
    tile_url_template: "/tiles/{layer}/{palette}/{path}/{z}/{x}/{y}.png",
    updated_at: ts,
    layers: {
      radar: layer("observation"),
      "radar-composite": layer("observation"),
      "snowfall-forecast": layer("forecast"),
      "ice-forecast": layer("forecast"),
      "snow-depth": layer("observation"),
      "snowfall-24h": layer("observation"),
      "snow-chance-1": layer("forecast"),
      "snow-chance-4": layer("forecast"),
      "snow-chance-8": layer("forecast"),
    },
  };
}

test("desktop right sheet clears controls and legend and wraps winter buttons", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.route(/\/api\/manifest\.json/, (route) => route.fulfill({ json: mockManifest() }));
  await page.goto("/");

  await page.locator("#sheet-toggle").click();
  await expect(page.locator("#sheet")).toBeVisible();
  await expect(page.locator('#sheet [data-group="winter"] button')).toHaveCount(5);

  const layout = await page.evaluate(() => {
    const rect = (q: string) => {
      const el = document.querySelector<HTMLElement>(q);
      if (!el || el.hidden) return null;
      const r = el.getBoundingClientRect();
      return { left: r.left, right: r.right, top: r.top, bottom: r.bottom };
    };
    const scroll = document.querySelector<HTMLElement>("#sheet .sheet-scroll")!;
    const scrollRect = scroll.getBoundingClientRect();
    const buttons = [...document.querySelectorAll<HTMLButtonElement>('#sheet [data-group="winter"] button')].map((b) => {
      const r = b.getBoundingClientRect();
      return { text: b.textContent?.trim(), left: r.left, right: r.right };
    });
    return {
      sheet: rect("#sheet"),
      controls: rect(".controls"),
      legend: rect("#legend"),
      scroll: {
        left: scrollRect.left,
        right: scrollRect.right,
        scrollWidth: scroll.scrollWidth,
        clientWidth: scroll.clientWidth,
      },
      buttons,
    };
  });

  expect(layout.sheet).not.toBeNull();
  expect(layout.controls).not.toBeNull();
  expect(layout.controls!.right).toBeLessThanOrEqual(layout.sheet!.left + 1);
  if (layout.legend) {
    expect(layout.legend.right).toBeLessThanOrEqual(layout.sheet!.left + 1);
  }
  expect(layout.scroll.scrollWidth).toBeLessThanOrEqual(layout.scroll.clientWidth + 1);
  for (const btn of layout.buttons) {
    expect(btn.left, btn.text).toBeGreaterThanOrEqual(layout.scroll.left - 1);
    expect(btn.right, btn.text).toBeLessThanOrEqual(layout.scroll.right + 1);
  }
});
