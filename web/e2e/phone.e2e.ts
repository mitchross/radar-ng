import { expect, test } from "@playwright/test";

const PHONE = { width: 393, height: 680 };
const DESKTOP = { width: 1280, height: 800 };
test.use({ viewport: PHONE, hasTouch: true, isMobile: true });

test("phone map stays clear and the sheet holds the controls", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator("#panel")).toHaveClass(/collapsed/);
  await expect(page.locator("#layers")).toBeHidden();
  await expect.poll(() => page.evaluate(() => {
    const box = (q: string) => document.querySelector(q)!.getBoundingClientRect();
    return box(".timeline").top - box(".controls").bottom;
  })).toBeGreaterThan(0);

  await page.locator("#sheet-toggle").click();
  for (const id of ["layers", "styles", "globe-toggle", "isobars-toggle", "storms", "speed"]) {
    await expect(page.locator(`#sheet #${id}`)).toBeVisible();
  }
  const other = await page.locator("#layers button[aria-checked='false']").first().getAttribute("data-layer");
  await page.locator(`#layers button[data-layer='${other}']`).click();
  await expect(page.locator("#sheet")).toBeHidden();
  await expect(page.locator(`#layers button[data-layer='${other}']`)).toHaveAttribute("aria-checked", "true");
});

test("controls and map credits survive a resize both ways", async ({ page }) => {
  await page.setViewportSize(DESKTOP);
  await page.goto("/");
  await expect(page.locator(".maplibregl-ctrl-bottom-right .maplibregl-ctrl-attrib")).toBeVisible();
  await page.setViewportSize(PHONE);
  await expect(page.locator(".maplibregl-ctrl-bottom-left .maplibregl-ctrl-attrib")).toBeVisible();
  await expect(page.locator("#layers")).toBeHidden();
  await page.setViewportSize(DESKTOP);
  await expect(page.locator(".controls > #layers")).toBeVisible();
  await expect(page.locator(".timeline-head > #storms")).toBeVisible();
  await expect(page.locator(".maplibregl-ctrl-bottom-right .maplibregl-ctrl-attrib")).toBeVisible();
});

test("a new city never keeps the last city's temperature or alert dot", async ({ page }) => {
  const alert = { type: "Feature", geometry: null, properties: { id: "e2e", event: "Wind Advisory", severity: "Moderate", headline: "Test", ends: null } };
  await page.route(/\/api\/alerts\?/, (route) => route.fulfill({ json: { type: "FeatureCollection", features: [alert] } }));
  await page.route(/\/api\/geocode/, (route) => route.fulfill({ json: { results: [{ name: "Testville", admin1: "Ohio", latitude: 40, longitude: -83 }] } }));
  await page.goto("/");
  await expect(page.locator("#panel-temp")).not.toBeEmpty();
  await expect(page.locator("#panel-toggle")).toHaveClass(/has-alerts/);

  await page.route(/\/api\/(?!geocode)/, (route) => route.abort());
  await page.locator("#search-input").fill("Testville");
  await page.locator("#search-results li[data-i]").first().click();
  await expect(page.locator("#panel-temp")).toBeEmpty();
  await expect(page.locator("#panel-toggle")).not.toHaveClass(/has-alerts/);
});

test("the storm picker takes focus and Escape gives it back", async ({ page }) => {
  await page.goto("/");
  await page.locator("#sheet-toggle").click();
  await page.locator("#storms").click();
  await expect(page.locator("#replay-close")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.locator("#replay-sheet")).toBeHidden();
  await expect(page.locator("#sheet-toggle")).toBeFocused();
});
