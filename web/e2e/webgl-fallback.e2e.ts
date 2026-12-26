import { expect, test } from "@playwright/test";

// Disable WebGL / WebGL2 the same way issue #460 reproduces.
test.use({
  launchOptions: { args: ["--disable-3d-apis"] },
});

function buildForecast(tempF: number) {
  const now = new Date();
  now.setMinutes(0, 0, 0);
  const hourlyTime: string[] = [];
  const hourlyTemp: number[] = [];
  const hourlyPrecip: number[] = [];
  const hourlyCode: number[] = [];
  for (let i = 0; i < 48; i++) {
    const t = new Date(now.getTime() + i * 3600_000);
    hourlyTime.push(t.toISOString().slice(0, 16));
    hourlyTemp.push(tempF - (i % 6));
    hourlyPrecip.push(0);
    hourlyCode.push(3);
  }
  const dailyTime: string[] = [];
  const dailyMax: number[] = [];
  const dailyMin: number[] = [];
  const dailyCode: number[] = [];
  const dailyPrecip: number[] = [];
  const sunrise: string[] = [];
  const sunset: string[] = [];
  for (let d = 0; d < 7; d++) {
    const day = new Date(now.getTime() + d * 86_400_000).toISOString().slice(0, 10);
    dailyTime.push(day);
    dailyMax.push(tempF + 4);
    dailyMin.push(tempF - 8);
    dailyCode.push(3);
    dailyPrecip.push(0);
    sunrise.push(`${day}T07:30`);
    sunset.push(`${day}T17:15`);
  }
  return {
    timezone: "UTC",
    utc_offset_seconds: 0,
    current: {
      temperature_2m: tempF,
      apparent_temperature: tempF - 5,
      relative_humidity_2m: 72,
      dew_point_2m: tempF - 7,
      surface_pressure: 1016,
      weather_code: 3,
      wind_speed_10m: 8,
      wind_gusts_10m: 15,
      wind_direction_10m: 270,
    },
    hourly: {
      time: hourlyTime,
      temperature_2m: hourlyTemp,
      apparent_temperature: hourlyTemp.map((t) => t - 4),
      precipitation: hourlyPrecip,
      precipitation_probability: hourlyPrecip.map(() => 10),
      weather_code: hourlyCode,
      cloud_cover: hourlyPrecip.map(() => 80),
      relative_humidity_2m: hourlyPrecip.map(() => 72),
      wind_speed_10m: hourlyPrecip.map(() => 8),
      wind_gusts_10m: hourlyPrecip.map(() => 15),
    },
    daily: {
      time: dailyTime,
      temperature_2m_max: dailyMax,
      temperature_2m_min: dailyMin,
      weather_code: dailyCode,
      precipitation_sum: dailyPrecip,
      precipitation_probability_max: dailyPrecip.map(() => 20),
      uv_index_max: dailyPrecip.map(() => 2),
      sunrise,
      sunset,
    },
  };
}

test("forecast, alerts and search still work when WebGL2 is unavailable", async ({ page }) => {
  const pageErrors: Error[] = [];
  page.on("pageerror", (err) => pageErrors.push(err));

  await page.route(/\/api\/palettes/, (route) => route.fulfill({ json: {} }));
  await page.route(/\/api\/manifest\.json/, (route) => route.fulfill({ json: { layers: {} } }));
  await page.route(/\/api\/forecast/, (route) => {
    const pathname = new URL(route.request().url()).pathname;
    const temp = pathname.includes("/41.88/") ? 55 : 28;
    return route.fulfill({ json: buildForecast(temp) });
  });
  await page.route(/\/api\/alerts/, (route) =>
    route.fulfill({
      json: {
        type: "FeatureCollection",
        features: [
          {
            type: "Feature",
            geometry: {
              type: "Polygon",
              coordinates: [[[-86.1, 42.7], [-85.2, 42.7], [-85.2, 43.3], [-86.1, 43.3], [-86.1, 42.7]]],
            },
            properties: {
              id: "test-wsw-1",
              event: "Winter Storm Warning",
              severity: "Severe",
              urgency: "Expected",
              headline: "Winter Storm Warning in effect",
              description: "* WHAT...Heavy snow possible.",
              instruction: "Avoid unnecessary travel.",
              areaDesc: "Kent County",
              ends: null,
            },
          },
        ],
      },
    }),
  );
  await page.route(/\/api\/geocode/, (route) =>
    route.fulfill({
      json: {
        results: [{ name: "Chicago", admin1: "Illinois", latitude: 41.8781, longitude: -87.6298 }],
      },
    }),
  );
  await page.route(/\/api\/(briefing|nowcast|snow|normals|outlooks|marine|tides)/, (route) =>
    route.fulfill({ status: 404, json: {} }),
  );

  await page.goto("/");

  // Confirm WebGL2 is genuinely disabled in this Chromium instance.
  const webgl2Available = await page.evaluate(() => Boolean(document.createElement("canvas").getContext("webgl2")));
  expect(webgl2Available).toBe(false);

  const fallback = page.locator("#map-fallback");
  await expect(fallback).toBeVisible();
  await expect(fallback).toContainText(/WebGL2/i);
  await expect(fallback).toContainText(/graphics acceleration/i);
  await expect(fallback).toContainText(/relaunch/i);

  const panelBody = page.locator("#panel-body");
  await expect(panelBody).not.toContainText("Loading forecast…");
  await expect(panelBody).toContainText("Grand Rapids");
  await expect(panelBody).toContainText("28°");

  // Alert renders and clicking opens details without a map zoom button.
  await expect(panelBody).toContainText("Winter Storm Warning");
  await panelBody.getByRole("button", { name: /Winter Storm Warning/i }).click();
  await expect(page.locator("#alert-sheet")).toBeVisible();
  await expect(page.locator("#alert-sheet-title")).toContainText("Winter Storm Warning");
  await expect(page.locator("#alert-show-map")).toHaveCount(0);
  await page.locator("#alert-sheet-close").click();

  // Form submit via Enter must not reload the page to /?.
  const searchInput = page.locator("#search-input");
  const initialUrl = page.url();
  await searchInput.fill("Chicago");
  await searchInput.press("Enter");
  expect(page.url()).toBe(initialUrl);
  expect(page.url()).not.toContain("/?");

  // Selecting a search result updates the forecast without reloading.
  await page.locator("#search-results li[data-i]").first().click();
  await expect(panelBody).toContainText("Chicago");
  await expect(panelBody).toContainText("55°");
  expect(page.url()).not.toContain("/?");

  expect(pageErrors).toEqual([]);
});
