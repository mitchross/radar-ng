/** Guard MapLibre GL JS startup so the forecast, alerts and search still work without WebGL2. */

export function renderWebglFallback(container: HTMLElement): void {
  container.innerHTML = `<div id="map-fallback" class="map-fallback glass" role="status">
  <h2>Map unavailable — WebGL2 is turned off</h2>
  <p>WebGL2 is unavailable in this browser. Turn on graphics acceleration in your browser settings, then relaunch the browser to view the radar map.</p>
  <p class="muted">Forecast, alerts, and city search still work without the map.</p>
</div>`;
}

export function createMapOrFallback<T>(create: () => T, container: HTMLElement | null): T | null {
  try {
    return create();
  } catch (err) {
    console.error("Map initialization failed:", err);
    if (container) renderWebglFallback(container);
    return null;
  }
}
