import type { FeatureCollection } from "geojson";
import { forecastTimeMs } from "./forecastTime";
import { outlookAt } from "./spc";

type Series = (number | null)[];
interface ForecastInput {
  utc_offset_seconds?: number;
  hourly_units?: { snowfall?: string; precipitation?: string };
  hourly: {
    time: string[];
    temperature_2m: Series;
    weather_code: Series;
    precipitation: Series;
    wind_speed_10m?: Series;
    wind_gusts_10m?: Series;
    snowfall?: Series;
  };
}

export type SignalKind = "snow" | "ice" | "storm" | "wind" | "rain" | "freeze" | "outlook";
export type SignalHorizon = "soon" | "week" | "next_week";
export type SignalSize = "small" | "moderate" | "significant" | "major";

export interface Signal {
  when: string;
  title: string;
  detail: string;
  priority?: number;
  startMs?: number;
  endMs?: number;
  kind?: SignalKind;
  horizon?: SignalHorizon;
  size?: SignalSize;
  sizeLabel?: string;
  peakDetail?: string;
  hypeNote?: string;
}

export interface StormModelComparisonInput {
  models: {
    id: string;
    label: string;
    available: boolean;
    forecast: {
      utc_offset_seconds?: number;
      hourly_units?: { snowfall?: string; precipitation?: string };
      hourly?: {
        time: string[];
        snowfall?: Series;
        precipitation?: Series;
      };
    } | null;
  }[];
}

export interface StormModelCheck {
  confidence: "high" | "mixed" | "low";
  summary: string;
  models: { label: string; inches: number }[];
}

const HOUR = 3600000;
const categories = ["MRGL", "SLGT", "ENH", "MDT", "HIGH"];
const names = ["Marginal", "Slight", "Enhanced", "Moderate", "High"];
const days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

// Forecast times are wall times in the selected city. SPC validity is absolute UTC.
function stamp(ms: number, offset: number) {
  const d = new Date(ms + offset * 1000);
  const h = d.getUTCHours();
  return days[d.getUTCDay()] + " " + (h % 12 || 12) + (h < 12 ? "am" : "pm");
}

function dateLabel(ms: number, offset: number, nextWeek: boolean) {
  const date = new Date(ms + offset * 1000);
  const base = days[date.getUTCDay()] + " " + (date.getUTCMonth() + 1) + "/" + date.getUTCDate();
  return nextWeek ? "Next " + base : base;
}

function snowSize(total: number, windy: boolean): { size: SignalSize; label: string; hype: string } {
  if (total >= 10) return { size: "major", label: "Major storm", hype: "Major snow potential — plan ahead" };
  if (total >= 6) return { size: "significant", label: "Big storm", hype: "Real winter storm signal" };
  if (total >= 3) {
    return {
      size: "moderate",
      label: "Moderate",
      hype: windy ? "Plowable snow with gusty winds" : "Moderate snow — not a blockbuster",
    };
  }
  return {
    size: "small",
    label: "Small",
    hype: windy ? "Small total, breezy — slick spots" : "Routine snow · not a big storm",
  };
}

export function stormOutlooks(collections: (FeatureCollection | null | undefined)[], lon: number, lat: number, now: number, offset = 0): Signal[] {
  const rows: Signal[] = [];
  for (const fc of collections) {
    if (!fc?.features?.length) continue;
    const reading = outlookAt({ ...fc, features: fc.features.filter(f => f?.geometry) }, [lon, lat], now);
    if (reading.status !== "risk") continue;
    const label = reading.text.split(" ")[0];
    const rank = categories.indexOf(label);
    if (rank < 0) continue;
    const props = fc.features.find(f => f.properties?.label === label && Date.parse(f.properties.expire) > now)?.properties;
    const start = Date.parse(props?.valid);
    const end = Date.parse(props?.expire);
    if (!(start < end && start < now + 72 * HOUR)) continue;
    rows.push({
      priority: 10 + rank,
      when: (start <= now ? "Now" : stamp(start, offset)) + " – " + stamp(end, offset),
      title: "Severe storm risk · " + (rank + 1) + "/5",
      detail: "NOAA SPC · " + names[rank] + " risk area",
      startMs: start,
      endMs: end,
      kind: "outlook",
      horizon: "soon",
      size: rank >= 3 ? "major" : rank === 2 ? "significant" : rank === 1 ? "moderate" : "small",
      sizeLabel: names[rank],
    });
  }
  return rows;
}

// Heuristics for the forecast card only. Never create notifications or official alerts.
export function weatherAhead(fc: ForecastInput, now: number): Signal[] {
  const h = fc.hourly;
  const offset = fc.utc_offset_seconds ?? -new Date(now).getTimezoneOffset() * 60;
  const hours = h.time.map((t, i) => ({
    at: forecastTimeMs(t, offset),
    temp: h.temperature_2m[i],
    code: h.weather_code[i],
    wind: h.wind_speed_10m?.[i],
    gust: h.wind_gusts_10m?.[i],
    snow: fc.hourly_units?.snowfall === "inch" ? h.snowfall?.[i] : null,
    precip: h.precipitation[i],
  })).filter(x => x.at > now && x.at <= now + 336 * HOUR);
  const rows: (Signal & { at: number })[] = [];

  const events = (
    match: (x: typeof hours[number]) => boolean,
    describe: (group: typeof hours, later: boolean, nextWeek: boolean) => Omit<Signal, "when"> | null,
    maxGapHours = 1,
  ) => {
    const groups: (typeof hours)[] = [];
    for (const x of hours.filter(match)) {
      const last = groups[groups.length - 1];
      if (!last || x.at - last[last.length - 1].at > maxGapHours * HOUR) groups.push([x]);
      else last.push(x);
    }
    for (const group of groups) {
      const at = group[0].at;
      const end = group[group.length - 1].at;
      const later = at > now + 72 * HOUR;
      const nextWeek = at > now + 168 * HOUR;
      const desc = describe(group, later, nextWeek);
      if (!desc) continue;
      const priority = desc.priority ?? 0;
      if (later && !priority) continue;
      const label = (t: number) => (!later ? stamp(t, offset) : dateLabel(t, offset, t > now + 168 * HOUR));
      const when = label(at) + (label(end) !== label(at) ? " – " + label(end) : "");
      const horizon: SignalHorizon = nextWeek ? "next_week" : later ? "week" : "soon";
      const detail = later
        ? "Model forecast · " + desc.detail + " · Timing may shift"
        : desc.detail;
      const hypeNote = nextWeek
        ? (desc.hypeNote ? desc.hypeNote + " · " : "") + "Early long-range signal · track & totals will shift"
        : desc.hypeNote;
      rows.push({
        at,
        when,
        ...desc,
        detail,
        startMs: desc.startMs ?? at,
        endMs: desc.endMs ?? end,
        horizon,
        hypeNote,
      });
    }
  };

  events(x => [95, 96, 99].includes(x.code ?? -1), g => {
    const hail = g.some(x => x.code === 96 || x.code === 99);
    return {
      title: "Thunderstorms possible",
      detail: hail ? "Hail possible" : "Lightning possible",
      priority: hail ? 4 : 1,
      kind: "storm",
      size: hail ? "significant" : "moderate",
      sizeLabel: hail ? "Strong" : "Moderate",
    };
  });

  events(x => [56, 57, 66, 67].includes(x.code ?? -1), () => ({
    title: "Freezing precipitation",
    detail: "Icy surfaces possible",
    priority: 3,
    kind: "ice",
    size: "moderate",
    sizeLabel: "Ice risk",
    hypeNote: "Even light ice makes roads slick",
  }));

  events(
    x => (x.snow ?? 0) > 0 || [71, 73, 75, 77, 85, 86].includes(x.code ?? -1),
    (g, later) => {
      const hasSnowAmounts = g.every(x => x.snow != null);
      const total = g.reduce((n, x) => n + Math.max(0, x.snow ?? 0), 0);
      // Filter meaningless trace flurries in days 4-14.
      if (later && hasSnowAmounts && total < 1.5) return null;
      const amount = total > 0 && hasSnowAmounts ? (total < 0.1 ? "<0.1" : total.toFixed(1)) + " in forecast" : "Snow possible";
      const windy = g.some(x => (x.wind ?? 0) >= 20 || (x.gust ?? 0) >= 30);
      const heavy = g.some((x, i) => g.slice(i, i + 24)
        .filter(y => y.at - x.at < 24 * HOUR).reduce((sum, y) => sum + (y.snow ?? 0), 0) >= 4);
      const sized = total > 0 ? snowSize(total, windy) : null;
      let peakHour = g[0];
      for (const x of g) if ((x.snow ?? 0) > (peakHour.snow ?? 0)) peakHour = x;
      const peakRate = peakHour.snow ?? 0;
      const peakDetail = peakRate >= 0.1
        ? `Heaviest ${stamp(peakHour.at, offset)} · ${peakRate >= 1 ? peakRate.toFixed(1) : Number(peakRate.toFixed(2))} in/h`
        : undefined;
      const priority = heavy || total >= 6 ? 5 : total >= 3 ? 3 : windy ? 2 : total >= 1.5 ? 1 : 0;
      const title = total >= 10
        ? "Major snowstorm possible"
        : heavy || total >= 6
          ? "Heavy snow possible"
          : windy
            ? "Wind and snow"
            : "Snowfall";
      return {
        title,
        detail: amount + (windy ? " · Reduced visibility possible" : ""),
        priority,
        kind: "snow",
        size: sized?.size,
        sizeLabel: sized?.label,
        peakDetail,
        hypeNote: sized?.hype,
      };
    },
    3,
  );

  events(x => (x.wind ?? 0) >= 30, g => {
    const peakWind = Math.round(Math.max(...g.map(x => x.wind ?? 0)));
    return {
      title: "Strong wind",
      detail: "Sustained up to " + peakWind + " mph",
      priority: 3,
      kind: "wind",
      size: peakWind >= 45 ? "significant" : "moderate",
      sizeLabel: peakWind >= 45 ? "High wind" : "Windy",
    };
  });

  events(
    x => fc.hourly_units?.precipitation === "inch" && (x.precip ?? 0) >= 0.5 &&
      [61, 63, 65, 80, 81, 82, 95, 96, 99].includes(x.code ?? -1),
    g => {
      const peakRain = Math.max(...g.map(x => x.precip ?? 0));
      return {
        title: "Heavy rain possible",
        detail: "Up to " + peakRain.toFixed(2) + " in per hour",
        priority: 3,
        kind: "rain",
        size: peakRain >= 1.0 ? "significant" : "moderate",
        sizeLabel: peakRain >= 1.0 ? "Big rain" : "Moderate",
      };
    },
  );

  hours.forEach((x, i) => {
    if (x.at > now + 72 * HOUR) return;
    const prev = hours[i - 1];
    if (!prev || x.at - prev.at !== HOUR || x.temp == null || x.temp > 32 || prev.temp == null || prev.temp <= 32) return;
    const recent = hours.slice(0, i).filter(y => x.at - y.at <= 6 * HOUR);
    const wet = recent.some(y => (y.precip ?? 0) > 0 && (y.temp ?? 0) > 32);
    const drop = Math.max(...recent.map(y => y.temp ?? -Infinity)) - x.temp;
    if (wet || drop >= 15) rows.push({
      at: x.at,
      when: stamp(x.at, offset),
      title: wet ? "Refreeze possible" : "Rapid freeze",
      detail: wet ? "Freezing after precipitation · Slick spots possible" : "Temperature falls to freezing within six hours",
      startMs: x.at,
      endMs: x.at,
      kind: "freeze",
      horizon: "soon",
    });
  });

  return rows.sort((a, b) => a.at - b.at);
}

/**
 * Cross-check weather models for one storm window (±6h padding for timing shifts).
 * Returns an anti-hype agreement readout for ECMWF, GFS, ICON, and HRRR.
 */
export function compareStormModels(
  comparison: StormModelComparisonInput | null | undefined,
  startMs: number,
  endMs: number,
  kind: SignalKind | undefined,
): StormModelCheck | null {
  if (!comparison?.models?.length) return null;
  const field = kind === "snow" ? "snowfall" : "precipitation";
  const padStart = startMs - 6 * HOUR;
  const padEnd = endMs + 6 * HOUR;
  const items: { label: string; inches: number }[] = [];
  for (const m of comparison.models) {
    if (!m.available || !m.forecast?.hourly) continue;
    const fc = m.forecast;
    const unit = field === "snowfall" ? fc.hourly_units?.snowfall : fc.hourly_units?.precipitation;
    if (unit !== "inch") continue;
    const times = fc.hourly?.time ?? [];
    const vals = (field === "snowfall" ? fc.hourly?.snowfall : fc.hourly?.precipitation) ?? [];
    let sum = 0;
    // Hours past a model's horizon are missing or null. A partial total would read as disagreement.
    let lastValueAt = -Infinity;
    for (let i = 0; i < times.length; i++) {
      const t = forecastTimeMs(times[i], fc.utc_offset_seconds);
      const v = vals[i];
      if (typeof v !== "number" || !Number.isFinite(v)) continue;
      lastValueAt = Math.max(lastValueAt, t);
      if (t >= padStart && t <= padEnd && v > 0) sum += v;
    }
    if (lastValueAt >= endMs) items.push({ label: m.label, inches: Number(sum.toFixed(1)) });
  }
  if (items.length < 2) return null;
  const sorted = [...items].sort((a, b) => b.inches - a.inches);
  const hi = sorted[0];
  const lo = sorted[sorted.length - 1];
  const spread = hi.inches - lo.inches;
  const ratio = hi.inches / Math.max(lo.inches, 0.25);
  const fmtList = items.map(x => `${x.label} ${x.inches.toFixed(1)}″`).join(" · ");

  if ((hi.inches >= 4 && lo.inches < 1.5) || (spread >= 3 && ratio >= 2.2)) {
    return {
      confidence: "low",
      summary: `Hype check: ${hi.label} ${hi.inches.toFixed(1)}″ vs ${lo.label} ${lo.inches.toFixed(1)}″ — models split, too early to lock in`,
      models: items,
    };
  }
  if (spread <= 1.5 || ratio <= 1.5) {
    return {
      confidence: "high",
      summary: `Models agree: ${fmtList}`,
      models: items,
    };
  }
  return {
    confidence: "mixed",
    summary: `Some spread: ${fmtList}`,
    models: items,
  };
}

// Display priority only. Keep the strongest outlook and model event above the fold.
export function weekAhead(risks: Signal[], hourly: Signal[]) {
  const strongest = (items: Signal[]) => items.reduce<Signal | undefined>((best, item) =>
    (item.priority ?? 0) > (best?.priority ?? 0) ? item : best, undefined);
  const outlook = strongest(risks);
  const model = strongest(hourly);
  const featured = [outlook, model].filter((s): s is Signal => !!s);
  const rows = [...featured, ...risks.filter(s => s !== outlook), ...hourly.filter(s => s !== model)];
  const hasNextWeek = rows.some(r => r.horizon === "next_week");
  const heading = featured.length
    ? (hasNextWeek ? "Storm watch · Next 14 days" : "Heads up · Week ahead")
    : "Weather ahead · Forecast";
  return { rows, highlighted: featured.length > 0, heading };
}
