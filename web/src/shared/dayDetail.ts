/**
 * Per-day forecast breakdown shared by the web radar and the Expo app.
 * Builds human-readable stats and an hourly strip directly from Open-Meteo's
 * columnar `daily` + `hourly` arrays without extra API calls.
 */
import { CONDITION_HEADLINES, getCumulusCondition } from "./conditions";

const WALL_TIME = /^(\d{4})-(\d{2})-(\d{2})(?:T(\d{2}):(\d{2}))?/;
const DATE_ONLY = /^(\d{4})-(\d{2})-(\d{2})$/;
const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"] as const;
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] as const;

export interface DayDetailForecast {
  utc_offset_seconds?: number;
  hourly_units?: {
    snowfall?: string;
    precipitation?: string;
  };
  hourly: {
    time: readonly string[];
    temperature_2m: readonly (number | null)[];
    apparent_temperature?: readonly (number | null)[];
    precipitation: readonly (number | null)[];
    precipitation_probability?: readonly (number | null)[];
    snowfall?: readonly (number | null)[];
    weather_code: readonly (number | null)[];
    wind_speed_10m?: readonly (number | null)[];
    wind_gusts_10m?: readonly (number | null)[];
    relative_humidity_2m?: readonly (number | null)[];
    cloud_cover?: readonly (number | null)[];
  };
  daily: {
    time: readonly string[];
    temperature_2m_max: readonly (number | null)[];
    temperature_2m_min: readonly (number | null)[];
    weather_code: readonly (number | null)[];
    precipitation_sum: readonly (number | null)[];
    precipitation_probability_max?: readonly (number | null)[];
    uv_index_max?: readonly (number | null)[];
    sunrise: readonly (string | null)[];
    sunset: readonly (string | null)[];
  };
}

export interface DayHourSlot {
  time: string;
  hourLabel: string;
  temp: number | null;
  weatherCode: number | null;
  isNight: boolean;
  precipIn: number;
  snowIn: number;
  windMph: number | null;
  precipProb: number | null;
}

export interface DayDetail {
  date: string;
  dayIndex: number;
  fullDateLabel: string;
  conditionLabel: string;
  summary: string;
  snowIn: number;
  precipIn: number;
  precipProbMax: number | null;
  windMaxMph: number | null;
  gustMaxMph: number | null;
  feelsLo: number | null;
  feelsHi: number | null;
  humidityAvg: number | null;
  cloudAvg: number | null;
  uvMax: number | null;
  sunriseLabel: string | null;
  sunsetLabel: string | null;
  hours: DayHourSlot[];
}

export interface BuildDayDetailOptions {
  celsius?: boolean;
  nowDateKey?: string;
  nowHour?: number;
}

function parseWallHourMinute(value: string | null | undefined): { hour: number; minute: number } | null {
  if (!value) return null;
  const m = WALL_TIME.exec(value);
  if (!m || m[4] == null) return null;
  return { hour: Number(m[4]), minute: Number(m[5] ?? 0) };
}

function formatHourShort(hour: number): string {
  const h = ((hour % 24) + 24) % 24;
  if (h === 0) return "12am";
  if (h === 12) return "12pm";
  return h < 12 ? `${h}am` : `${h - 12}pm`;
}

function formatClockAmPm(value: string | null | undefined): string | null {
  const hm = parseWallHourMinute(value);
  if (!hm) return null;
  const period = hm.hour < 12 ? "AM" : "PM";
  const h12 = hm.hour % 12 === 0 ? 12 : hm.hour % 12;
  return `${h12}:${String(hm.minute).padStart(2, "0")} ${period}`;
}

function formatDateLabel(dateKey: string, isToday: boolean): string {
  const m = DATE_ONLY.exec(dateKey);
  if (!m) return isToday ? `Today · ${dateKey}` : dateKey;
  const dt = new Date(Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3])));
  const formatted = `${WEEKDAYS[dt.getUTCDay()]}, ${MONTHS[dt.getUTCMonth()]} ${dt.getUTCDate()}`;
  return isToday ? `Today · ${formatted}` : formatted;
}

function toInchesSnow(raw: number | null | undefined, unit: string | undefined): number {
  if (raw == null || !Number.isFinite(raw) || raw <= 0) return 0;
  return unit?.toLowerCase() === "cm" ? raw / 2.54 : raw;
}

function toInchesPrecip(raw: number | null | undefined, unit: string | undefined): number {
  if (raw == null || !Number.isFinite(raw) || raw <= 0) return 0;
  return unit?.toLowerCase() === "mm" ? raw / 25.4 : raw;
}

function toDisplayTemp(raw: number | null | undefined, celsius: boolean): number | null {
  if (raw == null || !Number.isFinite(raw)) return null;
  return Math.round(celsius ? ((raw - 32) * 5) / 9 : raw);
}

function finiteMax(values: (number | null | undefined)[]): number | null {
  let max: number | null = null;
  for (const v of values) {
    if (v != null && Number.isFinite(v) && (max === null || v > max)) max = v;
  }
  return max;
}

function finiteMin(values: (number | null | undefined)[]): number | null {
  let min: number | null = null;
  for (const v of values) {
    if (v != null && Number.isFinite(v) && (min === null || v < min)) min = v;
  }
  return min;
}

function finiteAvg(values: (number | null | undefined)[]): number | null {
  let sum = 0;
  let count = 0;
  for (const v of values) {
    if (v != null && Number.isFinite(v)) {
      sum += v;
      count += 1;
    }
  }
  return count > 0 ? Math.round(sum / count) : null;
}

function peakWindowLabel(entries: { hour: number; amount: number }[], floor: number): { label: string; peak: number } | null {
  let peakIdx = -1;
  let peak = 0;
  for (let i = 0; i < entries.length; i += 1) {
    if (entries[i].amount > peak) {
      peak = entries[i].amount;
      peakIdx = i;
    }
  }
  if (peakIdx < 0 || peak <= 0) return null;
  const threshold = Math.max(floor, peak * 0.5);
  let lo = peakIdx;
  let hi = peakIdx;
  while (lo > 0 && entries[lo - 1].amount >= threshold) lo -= 1;
  while (hi < entries.length - 1 && entries[hi + 1].amount >= threshold) hi += 1;
  const label =
    lo === hi
      ? `around ${formatHourShort(entries[lo].hour)}`
      : `${formatHourShort(entries[lo].hour)}–${formatHourShort(entries[hi].hour + 1)}`;
  return { label, peak };
}

function buildSummary(
  snowIn: number,
  precipIn: number,
  snowEntries: { hour: number; amount: number }[],
  precipEntries: { hour: number; amount: number }[],
  windMaxMph: number | null,
  gustMaxMph: number | null,
): string {
  if (snowIn >= 0.1) {
    const win = peakWindowLabel(snowEntries, 0.05);
    const totalStr = `${snowIn.toFixed(1)}" snow`;
    if (win) {
      const rateStr = win.peak >= 0.1 ? ` (${win.peak.toFixed(1)}"/h)` : "";
      return `${totalStr} · heaviest ${win.label}${rateStr}`;
    }
    return totalStr;
  }
  if (precipIn >= 0.05) {
    const win = peakWindowLabel(precipEntries, 0.02);
    const totalStr = `${precipIn.toFixed(2)}" precip`;
    return win ? `${totalStr} · wettest ${win.label}` : totalStr;
  }
  if (gustMaxMph != null && gustMaxMph >= 30) {
    return `Dry · breezy with gusts to ${Math.round(gustMaxMph)} mph`;
  }
  if (windMaxMph != null && windMaxMph >= 18) {
    return `Dry · breezy, wind to ${Math.round(windMaxMph)} mph`;
  }
  return "Dry · light winds";
}

export function buildDayDetail(
  fc: DayDetailForecast,
  dayIndex: number,
  opts: BuildDayDetailOptions = {},
): DayDetail | null {
  const date = fc.daily.time[dayIndex];
  if (!date) return null;

  const celsius = opts.celsius ?? false;
  const snowUnit = fc.hourly_units?.snowfall;
  const precipUnit = fc.hourly_units?.precipitation;
  const sunriseHm = parseWallHourMinute(fc.daily.sunrise[dayIndex]);
  const sunsetHm = parseWallHourMinute(fc.daily.sunset[dayIndex]);
  const sunriseMin = sunriseHm ? sunriseHm.hour * 60 + sunriseHm.minute : 6 * 60;
  const sunsetMin = sunsetHm ? sunsetHm.hour * 60 + sunsetHm.minute : 20 * 60;

  const allSlots: (DayHourSlot & { hour: number })[] = [];
  const snowEntries: { hour: number; amount: number }[] = [];
  const precipEntries: { hour: number; amount: number }[] = [];
  const feelsRaw: (number | null | undefined)[] = [];
  const windRaw: (number | null | undefined)[] = [];
  const gustRaw: (number | null | undefined)[] = [];
  const humidityRaw: (number | null | undefined)[] = [];
  const cloudRaw: (number | null | undefined)[] = [];
  const probRaw: (number | null | undefined)[] = [];

  for (let i = 0; i < fc.hourly.time.length; i += 1) {
    const t = fc.hourly.time[i];
    if (!t.startsWith(date)) continue;
    const hm = parseWallHourMinute(t);
    const hour = hm ? hm.hour : 0;
    const minute = hm ? hm.minute : 0;
    const minsOfDay = hour * 60 + minute;
    const isNight = minsOfDay < sunriseMin || minsOfDay > sunsetMin;
    const snowIn = toInchesSnow(fc.hourly.snowfall?.[i], snowUnit);
    const precipIn = toInchesPrecip(fc.hourly.precipitation[i], precipUnit);
    const wind = fc.hourly.wind_speed_10m?.[i] ?? null;
    const gust = fc.hourly.wind_gusts_10m?.[i] ?? null;
    const prob = fc.hourly.precipitation_probability?.[i] ?? null;

    snowEntries.push({ hour, amount: snowIn });
    precipEntries.push({ hour, amount: precipIn });
    feelsRaw.push(fc.hourly.apparent_temperature?.[i]);
    windRaw.push(wind);
    gustRaw.push(gust);
    humidityRaw.push(fc.hourly.relative_humidity_2m?.[i]);
    cloudRaw.push(fc.hourly.cloud_cover?.[i]);
    probRaw.push(prob);

    allSlots.push({
      time: t,
      hour,
      hourLabel: formatHourShort(hour),
      temp: toDisplayTemp(fc.hourly.temperature_2m[i], celsius),
      weatherCode: fc.hourly.weather_code[i] ?? null,
      isNight,
      precipIn,
      snowIn,
      windMph: wind != null && Number.isFinite(wind) ? Math.round(wind) : null,
      precipProb: prob != null && Number.isFinite(prob) ? Math.round(prob) : null,
    });
  }

  const snowIn = snowEntries.reduce((sum, e) => sum + e.amount, 0);
  const hourlyPrecipIn = precipEntries.reduce((sum, e) => sum + e.amount, 0);
  const dailyPrecipRaw = fc.daily.precipitation_sum[dayIndex];
  const precipIn =
    dailyPrecipRaw != null && Number.isFinite(dailyPrecipRaw)
      ? toInchesPrecip(dailyPrecipRaw, precipUnit)
      : hourlyPrecipIn;

  const dailyProb = fc.daily.precipitation_probability_max?.[dayIndex];
  const probMaxRaw =
    dailyProb != null && Number.isFinite(dailyProb) ? dailyProb : finiteMax(probRaw);
  const precipProbMax = probMaxRaw != null ? Math.round(probMaxRaw) : null;

  const windMaxRaw = finiteMax(windRaw);
  const gustMaxRaw = finiteMax(gustRaw);
  const windMaxMph = windMaxRaw != null ? Math.round(windMaxRaw) : null;
  const gustMaxMph = gustMaxRaw != null ? Math.round(gustMaxRaw) : null;

  const feelsLo = toDisplayTemp(finiteMin(feelsRaw), celsius);
  const feelsHi = toDisplayTemp(finiteMax(feelsRaw), celsius);
  const humidityAvg = finiteAvg(humidityRaw);
  const cloudAvg = finiteAvg(cloudRaw);
  const uvRaw = fc.daily.uv_index_max?.[dayIndex];
  const uvMax = uvRaw != null && Number.isFinite(uvRaw) ? Math.round(uvRaw * 10) / 10 : null;

  const isToday = opts.nowDateKey ? date === opts.nowDateKey : dayIndex === 0;
  const trimBefore =
    opts.nowDateKey === date && opts.nowHour != null && opts.nowHour > 0 ? opts.nowHour : -1;
  const hours: DayHourSlot[] = allSlots
    .filter((s) => s.hour >= trimBefore)
    .map(({ hour: _hour, ...slot }) => slot);

  return {
    date,
    dayIndex,
    fullDateLabel: formatDateLabel(date, isToday),
    conditionLabel: CONDITION_HEADLINES[getCumulusCondition(fc.daily.weather_code[dayIndex], false)],
    summary: buildSummary(snowIn, precipIn, snowEntries, precipEntries, windMaxMph, gustMaxMph),
    snowIn,
    precipIn,
    precipProbMax,
    windMaxMph,
    gustMaxMph,
    feelsLo,
    feelsHi,
    humidityAvg,
    cloudAvg,
    uvMax,
    sunriseLabel: formatClockAmPm(fc.daily.sunrise[dayIndex]),
    sunsetLabel: formatClockAmPm(fc.daily.sunset[dayIndex]),
    hours,
  };
}
