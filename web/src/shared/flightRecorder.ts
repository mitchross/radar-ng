const events = [
  "tap", "hold", "move", "credits", "source", "memory", "map", "frame", "tile",
  "inspect", "nowcast", "style", "readout", "request", "contextlost", "failure",
] as const;
type MapEvent = typeof events[number];
export type SaveContext = (value: Record<string, string> | null) => void;

// Push a small snapshot to the native crash scope before a fatal signal bypasses JS.
export function flightRecorder(enabled: () => boolean, save?: SaveContext) {
  let recent: { at: number; label: string }[] = [];
  const last = new Map<MapEvent, number>();
  function clear() {
    if (!recent.length) return;
    recent = [];
    last.clear();
    try { save?.(null); } catch { /* The crash SDK may be unavailable. */ }
  }
  function mark(event: MapEvent, ms?: number, traceparent?: string) {
    if (!save || !events.includes(event)) return;
    if (!enabled()) return clear();
    const now = Date.now();
    if (event === "tile" || event === "frame" || event === "source" || event === "move") {
      const previous = last.get(event);
      if (previous !== undefined && now - previous < 1000) return;
      last.set(event, now);
    }
    const id = traceparent?.match(/^00-([a-f0-9]{32})-[a-f0-9]{16}-01$/)?.[1];
    const duration = ms !== undefined && ms >= 0 && ms <= 300_000 ? ` ${Math.round(ms)}ms` : "";
    const label = `${new Date(now).toISOString()} ${event}${duration}${id ? " " + id : ""}`;
    recent = recent.filter(e => now - e.at <= 20_000).slice(-15);
    recent.push({ at: now, label });
    try {
      save(Object.fromEntries(recent.map((e, i) => [`event_${String(i + 1).padStart(2, "0")}`, e.label])));
    } catch { /* A failed diagnostic must never block a gesture. */ }
  }
  return { mark, clear };
}
