import type { FeatureCollection } from "geojson";
import { forecastTimeMs } from "./forecastTime";
import { outlookAt } from "./spc";

type Series = (number | null)[];
interface ForecastInput {
  utc_offset_seconds?: number;
  hourly_units?: { snowfall?: string };
  hourly: {
    time: string[];
    temperature_2m: Series;
    weather_code: Series;
    precipitation: Series;
    wind_speed_10m?: Series;
    snowfall?: Series;
  };
}
export interface Signal { when: string; title: string; detail: string }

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
      when: (start <= now ? "Now" : stamp(start, offset)) + " – " + stamp(end, offset),
      title: "Severe storm risk · " + (rank + 1) + "/5",
      detail: "NOAA SPC · " + names[rank] + " risk area",
    });
  }
  return rows;
}

// Heuristics for the forecast card only. Never create notifications or official alerts.
export function weatherAhead(fc: ForecastInput, now: number): Signal[] {
  const h = fc.hourly;
  const offset = fc.utc_offset_seconds ?? -new Date(now).getTimezoneOffset() * 60;
  const hours = h.time.map((t, i) => ({
    at: forecastTimeMs(t, offset), temp: h.temperature_2m[i], code: h.weather_code[i],
    wind: h.wind_speed_10m?.[i], snow: fc.hourly_units?.snowfall === "inch" ? h.snowfall?.[i] : null,
    precip: h.precipitation[i],
  })).filter(x => x.at > now && x.at <= now + 72 * HOUR);
  const rows: (Signal & { at: number })[] = [];
  const events = (match: (x: typeof hours[number]) => boolean, describe: (group: typeof hours) => [string, string]) => {
    const groups: (typeof hours)[] = [];
    for (const x of hours.filter(match)) {
      const last = groups[groups.length - 1];
      if (!last || x.at - last[last.length - 1].at > HOUR) groups.push([x]);
      else last.push(x);
    }
    for (const group of groups) {
      const [title, detail] = describe(group);
      const at = group[0].at;
      const when = stamp(at, offset) + (group.length > 1 ? " – " + stamp(group[group.length - 1].at, offset) : "");
      rows.push({ at, when, title, detail });
    }
  };
  events(x => [95, 96, 99].includes(x.code ?? -1), g => ["Thunderstorms", g.some(x => x.code === 96 || x.code === 99) ? "Hail possible" : "Lightning possible"]);
  events(x => [56, 57, 66, 67].includes(x.code ?? -1), () => ["Freezing precipitation", "Icy surfaces possible"]);
  events(x => (x.snow ?? 0) > 0 || [71, 73, 75, 77, 85, 86].includes(x.code ?? -1), g => {
    const total = g.reduce((n, x) => n + Math.max(0, x.snow ?? 0), 0);
    const amount = total > 0 && g.every(x => x.snow != null) ? (total < 0.1 ? "<0.1" : total.toFixed(1)) + " in forecast" : "Snow possible";
    const windy = g.some(x => (x.wind ?? 0) >= 20);
    return [windy ? "Wind and snow" : "Snowfall", amount + (windy ? " · Reduced visibility possible" : "")];
  });
  events(x => (x.wind ?? 0) >= 30, g => ["Strong wind", "Sustained up to " + Math.round(Math.max(...g.map(x => x.wind ?? 0))) + " mph"]);
  hours.forEach((x, i) => {
    const prev = hours[i - 1];
    if (!prev || x.at - prev.at !== HOUR || x.temp == null || x.temp > 32 || prev.temp == null || prev.temp <= 32) return;
    const recent = hours.slice(0, i).filter(y => x.at - y.at <= 6 * HOUR);
    const wet = recent.some(y => (y.precip ?? 0) > 0 && (y.temp ?? 0) > 32);
    const drop = Math.max(...recent.map(y => y.temp ?? -Infinity)) - x.temp;
    if (wet || drop >= 15) rows.push({ at: x.at, when: stamp(x.at, offset), title: wet ? "Refreeze possible" : "Rapid freeze",
      detail: wet ? "Freezing after precipitation · Slick spots possible" : "Temperature falls to freezing within six hours" });
  });
  return rows.sort((a, b) => a.at - b.at);
}
