import { expect, test } from "@playwright/test";

test("live radar switches renderers on globe toggle and reload", async ({ page }) => {
  const toggle = page.locator("#globe-toggle");
  const tile = (prefix: string) => page.waitForResponse(
    (r) => new URL(r.url()).pathname.startsWith(prefix) && r.ok(),
    { timeout: 60_000 },
  );
  const packed = "/tiles/packed/radar/";
  const raster = "/tiles/radar/classic/";
  await Promise.all([tile(packed), page.goto("/#map=6.65/43.053/-83.992")]);
  await Promise.all([tile(raster), toggle.click()]);
  await expect(toggle).toHaveAttribute("aria-pressed", "true");

  await Promise.all([tile(raster), page.reload()]);
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  await Promise.all([tile(packed), toggle.click()]);
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
});
