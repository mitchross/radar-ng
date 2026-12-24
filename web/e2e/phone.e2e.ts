import { expect, test } from "@playwright/test";

test.use({ viewport: { width: 393, height: 680 }, hasTouch: true, isMobile: true });

test("phone map stays clear and the sheet holds the controls", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator("#panel")).toHaveClass(/collapsed/);
  await expect(page.locator("#layers")).toBeHidden();

  const rail = (await page.locator(".controls").boundingBox())!;
  const dock = (await page.locator(".timeline").boundingBox())!;
  expect(rail.y + rail.height).toBeLessThan(dock.y);
  expect(dock.height).toBeLessThan(160);

  await page.locator("#sheet-toggle").click();
  for (const id of ["layers", "styles", "globe-toggle", "isobars-toggle", "storms", "speed"]) {
    await expect(page.locator(`#sheet #${id}`)).toBeVisible();
  }
  await page.locator("#layers button[data-layer='temperature']").click();
  await expect(page.locator("#sheet")).toBeHidden();
  await expect(page.locator("#frame-title")).toContainText("Temperature");

  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(page.locator(".controls > #layers")).toBeVisible();
  await expect(page.locator(".timeline-head > #storms")).toBeVisible();
});
