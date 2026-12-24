/**
 * "Snow at your spot": the `/api/snow/{lat}/{lon}` answer turned into card text and bars, shared
 * by the web forecast panel and the app Home tab. Every field is optional: a missing source drops
 * its line, never the card.
 */
import { forecastTimeMs } from "./forecastTime";

export interface SnowChance {
  inches: number;
  pct: number;
  windowEnd: number;
}

export interface SnowSpot {
  /** Hour stamps (ms); each value is the snow in the hour ending there, in inches. */
  hourly?: {
    time: number[];
    snowfallIn: (number | null)[];
    temperatureF?: (number | null)[];
    windMph?: (number | null)[];
    windGustsMph?: (number | null)[];
  };
  start?: number;
  end?: number;
  onGroundIn?: number;
  onGroundAt?: number;
  past24hIn?: number;
  past24hAt?: number;
  nbm24hIn?: number;
  nbm48hIn?: number;
  nbm72hIn?: number;
  ice72hIn?: number;
  nbmIssuedAt?: number;
  chance: SnowChance[];
  sources: string[];
}

export interface SnowClock {
  timeZone?: string;
  utcOffsetSeconds?: number;
}

/** Hours of bars on the card. */
export const SNOW_BAR_HOURS = 48;
/** The card shows when this much snow is due in the next 72 h ... */
export const SNOW_SHOW_FORECAST_IN = 0.1;
/** ... or this much is on the ground. */
export const SNOW_SHOW_GROUND_IN = 0.5;
/** NBM and Open-Meteo totals this close read as one number. */
export const SNOW_AGREE_IN = 0.5;
/** Open-Meteo weather codes for snow, used to reserve the card's space before the answer lands. */
const SNOW_CODES = new Set([71, 73, 75, 77, 85, 86]);
const HOUR_MS = 3_600_000;

const SOURCE_NAMES: Record<string, string> = {
  "open-meteo": "Open-Meteo",
  nbm: "NOAA NBM",
  snodas: "NOAA SNODAS",
  nohrsc: "NOAA NOHRSC",
  wpc: "NOAA WPC",
};

/** Same 0.1° cell the server caches on. */
export function snowSpotPath(lat: number, lon: number): string {
  return `/api/snow/${lat.toFixed(1)}/${lon.toFixed(1)}`;
}

const num = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);
const time = (v: unknown): number | undefined => {
  if (typeof v !== "string") return undefined;
  const t = Date.parse(v);
  return Number.isFinite(t) ? t : undefined;
};

/** Tolerant parse: anything malformed is dropped field by field. `null` only for a non-object. */
export function parseSnowSpot(body: unknown): SnowSpot | null {
  if (!body || typeof body !== "object" || Array.isArray(body)) return null;
  const b = body as Record<string, unknown>;
  const out: SnowSpot = { chance: [], sources: [] };
  const h = b.hourly as {
    time?: unknown;
    snowfall_in?: unknown;
    temperature_f?: unknown;
    wind_mph?: unknown;
    wind_gusts_mph?: unknown;
  } | undefined;
  if (h && Array.isArray(h.time) && Array.isArray(h.snowfall_in) && h.time.length === h.snowfall_in.length) {
    const times = h.time.map(time);
    if (times.every((t) => t !== undefined)) {
      const optNums = (arr: unknown): (number | null)[] | undefined =>
        Array.isArray(arr) && arr.length === times.length ? arr.map((v) => num(v) ?? null) : undefined;
      out.hourly = {
        time: times as number[],
        snowfallIn: h.snowfall_in.map((v) => num(v) ?? null),
        temperatureF: optNums(h.temperature_f),
        windMph: optNums(h.wind_mph),
        windGustsMph: optNums(h.wind_gusts_mph),
      };
    }
  }
  out.start = time(b.start);
  out.end = time(b.end);
  out.onGroundIn = num(b.on_ground_in);
  out.onGroundAt = time(b.on_ground_at);
  out.past24hIn = num(b.past_24h_in);
  out.past24hAt = time(b.past_24h_at);
  out.nbm24hIn = num(b.nbm_24h_in);
  out.nbm48hIn = num(b.nbm_48h_in);
  out.nbm72hIn = num(b.nbm_72h_in);
  out.ice72hIn = num(b.ice_72h_in);
  out.nbmIssuedAt = time(b.nbm_issued_at);
  if (Array.isArray(b.chance)) {
    for (const c of b.chance as Record<string, unknown>[]) {
      const inches = num(c?.inches);
      const pct = num(c?.pct);
      const windowEnd = time(c?.window_end);
      if (inches !== undefined && pct !== undefined && windowEnd !== undefined) out.chance.push({ inches, pct, windowEnd });
    }
  }
  if (Array.isArray(b.sources)) out.sources = b.sources.filter((s): s is string => typeof s === "string");
  return out;
}

/** Open-Meteo snow total from now through `untilMs` (hours ending after now). */
function hourlyTotal(spot: SnowSpot, nowMs: number, untilMs: number): number | undefined {
  if (!spot.hourly) return undefined;
  let sum = 0;
  spot.hourly.time.forEach((t, i) => {
    if (t > nowMs && t <= untilMs) sum += spot.hourly!.snowfallIn[i] ?? 0;
  });
  return sum;
}

/** The NBM total whose horizon covers `untilMs`, else the longest one we have. */
function nbmTotal(spot: SnowSpot, nowMs: number, untilMs?: number): { inches: number; hours: number } | undefined {
  const all = [
    [24, spot.nbm24hIn],
    [48, spot.nbm48hIn],
    [72, spot.nbm72hIn],
  ].filter((p): p is [number, number] => p[1] !== undefined);
  if (!all.length) return undefined;
  const hit = untilMs === undefined ? undefined : all.find(([h]) => nowMs + h * HOUR_MS >= untilMs);
  const [hours, inches] = hit ?? all[all.length - 1];
  return { inches, hours };
}

/** Snow is due in the next 72 h or lying on the ground. */
export function snowCardShows(spot: SnowSpot | null, nowMs: number): boolean {
  if (!spot) return false;
  const om = hourlyTotal(spot, nowMs, nowMs + 72 * HOUR_MS) ?? 0;
  const nbm = Math.max(spot.nbm24hIn ?? 0, spot.nbm48hIn ?? 0, spot.nbm72hIn ?? 0);
  return Math.max(om, nbm) >= SNOW_SHOW_FORECAST_IN || (spot.onGroundIn ?? 0) >= SNOW_SHOW_GROUND_IN;
}

/** The local forecast calls for snow in the next 72 h: reserve the card's space while it loads. */
export function snowLikely(hourly: { time: string[]; weather_code?: (number | null)[] } | null | undefined, nowMs: number, utcOffsetSeconds?: number): boolean {
  if (!hourly?.weather_code) return false;
  return hourly.time.some((t, i) => {
    const at = forecastTimeMs(t, utcOffsetSeconds);
    return at > nowMs - HOUR_MS && at <= nowMs + 72 * HOUR_MS && SNOW_CODES.has(hourly.weather_code![i] ?? -1);
  });
}

/** "6.2 in", "12 in", "under 0.1 in" for measured amounts. */
export function inches(v: number): string {
  if (v < 0.1) return "under 0.1 in";
  return v < 10 ? `${Number(v.toFixed(1))} in` : `${Math.round(v)} in`;
}

const numberOnly = (v: number) => (v < 1 ? (Math.round(v * 10) / 10).toFixed(1) : String(Math.round(v)));

/** "3–5 in", or one number when the two totals agree within half an inch (or round the same). */
export function snowRange(a: number | undefined, b: number | undefined): string | undefined {
  const vals = [a, b].filter((v): v is number => v !== undefined);
  if (!vals.length) return undefined;
  const lo = Math.min(...vals);
  const hi = Math.max(...vals);
  if (hi < SNOW_SHOW_FORECAST_IN) return undefined;
  if (hi - lo <= SNOW_AGREE_IN || numberOnly(lo) === numberOnly(hi)) return `${numberOnly((lo + hi) / 2)} in`;
  return `${numberOnly(Math.max(lo, 0.1))}–${numberOnly(hi)} in`;
}

function parts(ms: number, c: SnowClock): { day: string; dateKey: string; hour: string } {
  if (c.timeZone) {
    try {
      const f = new Intl.DateTimeFormat("en-US", { timeZone: c.timeZone, weekday: "long", year: "numeric", month: "2-digit", day: "2-digit", hour: "numeric", hourCycle: "h23" });
      const p = Object.fromEntries(f.formatToParts(new Date(ms)).map((x) => [x.type, x.value]));
      return { day: p.weekday, dateKey: `${p.year}-${p.month}-${p.day}`, hour: hourWord(Number(p.hour)) };
    } catch {
      // Unknown zone name: fall through to the offset.
    }
  }
  const at = new Date(ms + (c.utcOffsetSeconds ?? 0) * 1000);
  const day = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"][at.getUTCDay()];
  return { day, dateKey: at.toISOString().slice(0, 10), hour: hourWord(at.getUTCHours()) };
}

const hourWord = (h: number) => (h === 0 ? "midnight" : h === 12 ? "noon" : `${h % 12} ${h < 12 ? "am" : "pm"}`);

/** "7 am" today, else "Thursday 7 am". */
export function snowWhen(ms: number, nowMs: number, c: SnowClock): string {
  const p = parts(ms, c);
  return p.dateKey === parts(nowMs, c).dateKey ? p.hour : `${p.day} ${p.hour}`;
}

export type SnowScaleTier = "none" | "dusting" | "light" | "moderate" | "heavy" | "major" | "blizzard";

export interface SnowScale {
  tier: SnowScaleTier;
  label: string;
  summary: string;
}

export interface SnowHeaviest {
  rateInHr: number;
  hourAt: number;
  hourLabel: string;
  windowLabel?: string;
  windowIn?: number;
  summary: string;
}

export interface SnowWave {
  index: number;
  start: number;
  end: number;
  rangeLabel: string;
  amountIn: number;
  peakRateInHr: number;
  peakAt: number;
  peakLabel: string;
  isHeaviest: boolean;
  isNow: boolean;
}

export interface SnowBar {
  at: number;
  inches: number;
  cumulativeIn: number;
  /** 0..1 of the bar area. */
  height: number;
  timeLabel: string;
  shortLabel: string;
  tempF?: number;
  windMph?: number;
  gustsMph?: number;
  isPeak: boolean;
}

export interface SnowModelSummary {
  openMeteoIn?: number;
  nbm24hIn?: number;
  nbm48hIn?: number;
  nbm72hIn?: number;
  agreement: "agree" | "moderate" | "spread" | "single";
  label: string;
}

export interface SnowChanceItem {
  inches: number;
  pct: number;
  label: string;
}

export interface SnowSpotView {
  headline: string;
  peak?: string;
  window?: string;
  scale: SnowScale;
  heaviest?: SnowHeaviest;
  waves: SnowWave[];
  character?: string;
  drifting?: string;
  chances: SnowChanceItem[];
  models?: SnowModelSummary;
  bars: SnowBar[];
  barAxis: { label: string; index: number }[];
  /** Up to four short lines; missing sources drop theirs. */
  lines: string[];
  credit: string;
}

function shortAxisLabel(ms: number, c: SnowClock): string {
  const p = parts(ms, c);
  const shortDay = p.day.slice(0, 3);
  if (p.hour === "midnight") return `${shortDay} 12a`;
  if (p.hour === "noon") return `${shortDay} 12p`;
  const [n, ap] = p.hour.split(" ");
  return `${shortDay} ${n}${ap[0]}`;
}

function snowScaleOf(totalIn: number, peakRate: number, maxWind: number, maxGust: number, onGroundIn: number): SnowScale {
  if (totalIn < SNOW_SHOW_FORECAST_IN) {
    return onGroundIn >= SNOW_SHOW_GROUND_IN
      ? { tier: "none", label: "Snow on ground", summary: `${inches(onGroundIn)} currently lying on the ground` }
      : { tier: "none", label: "No snow", summary: "No accumulating snow in the next 72 hours" };
  }
  const blizzardWind = maxWind >= 35 || maxGust >= 40;
  if (blizzardWind && (totalIn >= 4 || peakRate >= 0.5)) {
    return {
      tier: "blizzard",
      label: "Blizzard conditions",
      summary: "Heavy snow with dangerous blowing and whiteout risk",
    };
  }
  if (totalIn >= 10) return { tier: "major", label: "Major storm", summary: "Significant travel disruption likely" };
  if (totalIn >= 6) return { tier: "heavy", label: "Heavy snow", summary: "Expect slow commutes and steady shoveling" };
  if (totalIn >= 3) return { tier: "moderate", label: "Moderate snow", summary: "Plowable snow and slick roads" };
  if (totalIn >= 1) return { tier: "light", label: "Light snow", summary: "Minor accumulation; slick spots possible" };
  return { tier: "dusting", label: "Light dusting", summary: "Just a coating — not a major storm" };
}

function snowCharacterOf(temps: number[]): string | undefined {
  if (!temps.length) return undefined;
  const sorted = [...temps].sort((a, b) => a - b);
  const mid = sorted[Math.floor(sorted.length / 2)];
  const rounded = Math.round(mid);
  if (mid >= 31) return `Wet & heavy snow (~${rounded}°F)`;
  if (mid >= 24) return `Packing snow (~${rounded}°F)`;
  if (mid >= 15) return `Dry & powdery (~${rounded}°F)`;
  return `Light & fluffy (~${rounded}°F)`;
}

function driftingOf(maxWind: number, maxGust: number): string | undefined {
  const g = maxGust > 0 ? Math.round(maxGust) : undefined;
  if (maxGust >= 40 || maxWind >= 30) {
    return g ? `Near-whiteout risk · gusts to ${g} mph` : `Near-whiteout risk · winds to ${Math.round(maxWind)} mph`;
  }
  if (maxGust >= 28 || maxWind >= 20) {
    return g ? `Blowing & drifting snow · gusts to ${g} mph` : `Blowing & drifting snow · winds to ${Math.round(maxWind)} mph`;
  }
  if (maxWind >= 15) return `Breezy · minor drifting (${Math.round(maxWind)} mph)`;
  return undefined;
}

function formatRate(rate: number): string {
  return rate >= 1 ? rate.toFixed(1) : Number(rate.toFixed(2)).toString();
}

function buildModelsSummary(spot: SnowSpot, om72: number | undefined): SnowModelSummary | undefined {
  const nbmBest = spot.nbm72hIn ?? spot.nbm48hIn ?? spot.nbm24hIn;
  if (om72 === undefined && nbmBest === undefined) return undefined;
  if (om72 !== undefined && nbmBest !== undefined) {
    const lo = Math.min(om72, nbmBest);
    const hi = Math.max(om72, nbmBest);
    const diff = hi - lo;
    const ratio = hi / Math.max(lo, 0.25);
    if (diff <= 0.75 || ratio <= 1.35) {
      return {
        openMeteoIn: Number(om72.toFixed(1)),
        nbm24hIn: spot.nbm24hIn,
        nbm48hIn: spot.nbm48hIn,
        nbm72hIn: spot.nbm72hIn,
        agreement: "agree",
        label: `Models agree: Open-Meteo ${inches(om72)} · NOAA NBM ${inches(nbmBest)}`,
      };
    }
    if (diff <= 2.5 && ratio <= 2.0) {
      return {
        openMeteoIn: Number(om72.toFixed(1)),
        nbm24hIn: spot.nbm24hIn,
        nbm48hIn: spot.nbm48hIn,
        nbm72hIn: spot.nbm72hIn,
        agreement: "moderate",
        label: `Moderate spread: Open-Meteo ${inches(om72)} vs NOAA NBM ${inches(nbmBest)}`,
      };
    }
    return {
      openMeteoIn: Number(om72.toFixed(1)),
      nbm24hIn: spot.nbm24hIn,
      nbm48hIn: spot.nbm48hIn,
      nbm72hIn: spot.nbm72hIn,
      agreement: "spread",
      label: `Wide spread: Open-Meteo ${inches(om72)} vs NOAA NBM ${inches(nbmBest)} — expect updates`,
    };
  }
  const single = om72 !== undefined ? `Open-Meteo ${inches(om72)}` : `NOAA NBM ${inches(nbmBest!)}`;
  return {
    openMeteoIn: om72 !== undefined ? Number(om72.toFixed(1)) : undefined,
    nbm24hIn: spot.nbm24hIn,
    nbm48hIn: spot.nbm48hIn,
    nbm72hIn: spot.nbm72hIn,
    agreement: "single",
    label: single,
  };
}

/** Card text and bars. Works with any subset of fields; `empty` still gives a headline. */
export function snowSpotView(spot: SnowSpot, nowMs: number, clock: SnowClock): SnowSpotView {
  const end = spot.end !== undefined && spot.end > nowMs ? spot.end : undefined;
  const nbm = nbmTotal(spot, nowMs, end);
  const om = hourlyTotal(spot, nowMs, end ?? nowMs + 72 * HOUR_MS);
  const om72 = hourlyTotal(spot, nowMs, nowMs + 72 * HOUR_MS);
  const range = snowRange(nbm?.inches, om !== undefined && om > 0 ? om : undefined);
  const by = end ?? (nbm ? nowMs + nbm.hours * HOUR_MS : undefined);
  let headline: string;
  if (range && by !== undefined) headline = `${range} by ${snowWhen(by, nowMs, clock)}`;
  else if (range) headline = `${range} in the next 72 h`;
  else if ((spot.onGroundIn ?? 0) >= SNOW_SHOW_GROUND_IN) headline = `${inches(spot.onGroundIn!)} on the ground`;
  else headline = "No snow expected";

  const when = (at: number) => snowWhen(at, nowMs, clock);
  const fmtRange = (s: number, e: number, isNow: boolean) => {
    const startLabel = isNow ? "Now" : when(s);
    const finish = parts(s, clock).dateKey === parts(e, clock).dateKey ? parts(e, clock).hour : when(e);
    return `${startLabel}–${finish}`;
  };

  const periods: { start: number; end: number; amount: number; peak: number; peakAt: number }[] = [];
  const hourly = spot.hourly;
  const futureSnowEntries: {
    at: number;
    amount: number;
    tempF?: number;
    windMph?: number;
    gustsMph?: number;
  }[] = [];

  hourly?.time.forEach((at, i) => {
    const amount = hourly.snowfallIn[i];
    if (at <= nowMs || at > nowMs + 72 * HOUR_MS) return;
    const tempF = hourly.temperatureF?.[i] ?? undefined;
    const windMph = hourly.windMph?.[i] ?? undefined;
    const gustsMph = hourly.windGustsMph?.[i] ?? undefined;
    if (amount != null && amount > 0) {
      futureSnowEntries.push({ at, amount, tempF, windMph, gustsMph });
    }
    if (amount == null || amount <= 0) return;
    const last = periods[periods.length - 1];
    if (!last || last.end !== at - HOUR_MS) {
      periods.push({ start: at - HOUR_MS, end: at, amount, peak: amount, peakAt: at });
      return;
    }
    last.end = at;
    last.amount += amount;
    if (amount > last.peak) {
      last.peak = amount;
      last.peakAt = at;
    }
  });

  let window: string | undefined;
  let peak: string | undefined;
  const next = periods[0];
  if (next) {
    window = `${periods.length > 1 ? "First of " + periods.length : "Forecast"} · ${fmtRange(next.start, next.end, next.start <= nowMs)} · ${inches(next.amount)}`;
    peak = `Peak ${next.peak} in/h · hour ending ${when(next.peakAt)}`;
  }

  // Waves across the full 72h.
  let heaviestWaveIdx = 0;
  periods.forEach((p, idx) => {
    if (p.peak > periods[heaviestWaveIdx].peak || (p.peak === periods[heaviestWaveIdx].peak && p.amount > periods[heaviestWaveIdx].amount)) {
      heaviestWaveIdx = idx;
    }
  });
  const waves: SnowWave[] = periods.map((p, idx) => {
    const isNow = p.start <= nowMs;
    return {
      index: idx + 1,
      start: p.start,
      end: p.end,
      rangeLabel: fmtRange(p.start, p.end, isNow),
      amountIn: Number(p.amount.toFixed(2)),
      peakRateInHr: p.peak,
      peakAt: p.peakAt,
      peakLabel: when(p.peakAt),
      isHeaviest: idx === heaviestWaveIdx,
      isNow,
    };
  });

  // Find overall heaviest hour & dump window across ALL 72h.
  let heaviest: SnowHeaviest | undefined;
  let overallPeakAt: number | undefined;
  let overallPeakRate = 0;
  if (futureSnowEntries.length > 0 && hourly) {
    let best = futureSnowEntries[0];
    for (const e of futureSnowEntries) {
      if (e.amount > best.amount) best = e;
    }
    overallPeakAt = best.at;
    overallPeakRate = best.amount;
    const threshold = Math.max(0.2, best.amount * 0.45);
    const peakIdxInHourly = hourly.time.findIndex((t) => t === best.at);
    let winStart = best.at - HOUR_MS;
    let winEnd = best.at;
    let winIn = best.amount;
    if (peakIdxInHourly >= 0) {
      let lo = peakIdxInHourly;
      let hi = peakIdxInHourly;
      while (lo > 0) {
        const prevAt = hourly.time[lo - 1];
        const prevAmt = hourly.snowfallIn[lo - 1] ?? 0;
        if (prevAt > nowMs && hourly.time[lo] - prevAt === HOUR_MS && prevAmt >= threshold) {
          lo--;
          winIn += prevAmt;
        } else break;
      }
      while (hi < hourly.time.length - 1) {
        const nextAt = hourly.time[hi + 1];
        const nextAmt = hourly.snowfallIn[hi + 1] ?? 0;
        if (nextAt <= nowMs + 72 * HOUR_MS && nextAt - hourly.time[hi] === HOUR_MS && nextAmt >= threshold) {
          hi++;
          winIn += nextAmt;
        } else break;
      }
      winStart = hourly.time[lo] - HOUR_MS;
      winEnd = hourly.time[hi];
    }
    // Check if a 3-hour rolling window packs more snow.
    let best3Start = winStart;
    let best3End = winEnd;
    let best3In = winIn;
    for (let i = 0; i <= hourly.time.length - 3; i++) {
      const t0 = hourly.time[i];
      const t1 = hourly.time[i + 1];
      const t2 = hourly.time[i + 2];
      if (t0 <= nowMs || t2 > nowMs + 72 * HOUR_MS) continue;
      if (t1 - t0 !== HOUR_MS || t2 - t1 !== HOUR_MS) continue;
      const sum = (hourly.snowfallIn[i] ?? 0) + (hourly.snowfallIn[i + 1] ?? 0) + (hourly.snowfallIn[i + 2] ?? 0);
      if (winEnd - winStart < 2 * HOUR_MS && sum > best3In) {
        best3Start = t0 - HOUR_MS;
        best3End = t2;
        best3In = sum;
      }
    }
    winStart = best3Start;
    winEnd = best3End;
    winIn = best3In;

    const hourLabel = when(best.at);
    const hasMultiHour = winEnd - winStart >= 2 * HOUR_MS;
    const windowLabel = hasMultiHour ? fmtRange(winStart, winEnd, winStart <= nowMs) : undefined;
    const summary = windowLabel && winIn >= 0.4
      ? `Dumps hardest ${windowLabel} (${inches(winIn)}) · peak ${formatRate(best.amount)} in/h at ${hourLabel}`
      : `Peaks at ${formatRate(best.amount)} in/h · hour ending ${hourLabel}`;
    heaviest = {
      rateInHr: best.amount,
      hourAt: best.at,
      hourLabel,
      windowLabel,
      windowIn: windowLabel ? Number(winIn.toFixed(2)) : undefined,
      summary,
    };
  }

  // Snow character and drifting risk during snowy hours.
  const snowTemps = futureSnowEntries.map((e) => e.tempF).filter((t): t is number => t !== undefined);
  const maxWind = futureSnowEntries.reduce((m, e) => Math.max(m, e.windMph ?? 0), 0);
  const maxGust = futureSnowEntries.reduce((m, e) => Math.max(m, e.gustsMph ?? 0), 0);
  const character = snowCharacterOf(snowTemps);
  const drifting = futureSnowEntries.length > 0 ? driftingOf(maxWind, maxGust) : undefined;

  const totalForScale = Math.max(om72 ?? 0, spot.nbm72hIn ?? 0, spot.nbm48hIn ?? 0, spot.nbm24hIn ?? 0);
  const scale = snowScaleOf(totalForScale, overallPeakRate, maxWind, maxGust, spot.onGroundIn ?? 0);

  const bars: SnowBar[] = [];
  if (spot.hourly) {
    let running = 0;
    spot.hourly.time.forEach((at, i) => {
      if (at > nowMs && bars.length < SNOW_BAR_HOURS) {
        const amt = spot.hourly!.snowfallIn[i] ?? 0;
        running += amt;
        bars.push({
          at,
          inches: amt,
          cumulativeIn: Number(running.toFixed(2)),
          height: 0,
          timeLabel: when(at),
          shortLabel: shortAxisLabel(at, clock),
          tempF: spot.hourly!.temperatureF?.[i] ?? undefined,
          windMph: spot.hourly!.windMph?.[i] ?? undefined,
          gustsMph: spot.hourly!.windGustsMph?.[i] ?? undefined,
          isPeak: overallPeakAt !== undefined && at === overallPeakAt && amt > 0,
        });
      }
    });
    const top = Math.max(0.5, ...bars.map((b) => b.inches));
    for (const b of bars) b.height = Math.min(1, b.inches / top);
  }

  const barAxis: { label: string; index: number }[] = [];
  if (bars.length >= 2) {
    const step = Math.max(1, Math.floor((bars.length - 1) / 4));
    for (let i = 0; i < bars.length; i += step) {
      barAxis.push({ label: i === 0 ? "Now" : bars[i].shortLabel, index: i });
    }
    const lastIdx = bars.length - 1;
    if (barAxis[barAxis.length - 1]?.index !== lastIdx && lastIdx - (barAxis[barAxis.length - 1]?.index ?? 0) >= 6) {
      barAxis.push({ label: bars[lastIdx].shortLabel, index: lastIdx });
    }
  }

  const chances: SnowChanceItem[] = [...spot.chance]
    .sort((a, b) => a.inches - b.inches)
    .map((c) => ({
      inches: c.inches,
      pct: Math.round(c.pct),
      label: `${c.inches}"+`,
    }));

  const models = buildModelsSummary(spot, om72);

  const lines: string[] = [];
  if (spot.onGroundIn !== undefined) lines.push(spot.onGroundIn >= 0.1 ? `${inches(spot.onGroundIn)} on the ground` : "No snow on the ground");
  if (spot.past24hIn !== undefined) lines.push(spot.past24hIn >= 0.1 ? `${inches(spot.past24hIn)} fell in the last 24 h` : "No snow in the last 24 h");
  if (spot.ice72hIn !== undefined && spot.ice72hIn >= 0.01) lines.push(`Ice up to ${spot.ice72hIn.toFixed(2)} in`);
  const four = spot.chance.find((c) => c.inches === 4);
  if (four) lines.push(`${Math.round(four.pct)}% chance of 4 in or more`);

  const credit = spot.sources.map((s) => SOURCE_NAMES[s] ?? s).join(" · ");
  return {
    headline,
    window,
    peak,
    scale,
    heaviest,
    waves,
    character,
    drifting,
    chances,
    models,
    bars,
    barAxis,
    lines: lines.slice(0, 4),
    credit,
  };
}

/** One sentence for screen readers. */
export function snowSpotLabel(v: SnowSpotView): string {
  return [v.headline, v.window, v.peak, ...v.lines].filter(Boolean).join(". ");
}

/** Small LRU capped by JSON size, so a long session of place changes cannot grow without bound. */
export class ByteCappedCache<V> {
  private map = new Map<string, { value: V; bytes: number; at: number }>();
  private total = 0;
  constructor(private readonly maxBytes: number, private readonly ttlMs: number) {}
  get(key: string, nowMs = Date.now()): V | undefined {
    const hit = this.map.get(key);
    if (!hit) return undefined;
    if (nowMs - hit.at > this.ttlMs) {
      this.delete(key);
      return undefined;
    }
    this.map.delete(key);
    this.map.set(key, hit);
    return hit.value;
  }
  set(key: string, value: V, bytes: number, nowMs = Date.now()): void {
    this.delete(key);
    if (bytes > this.maxBytes) return;
    this.map.set(key, { value, bytes, at: nowMs });
    this.total += bytes;
    for (const [k] of this.map) {
      if (this.total <= this.maxBytes) break;
      this.delete(k);
    }
  }
  get bytes(): number {
    return this.total;
  }
  private delete(key: string) {
    const hit = this.map.get(key);
    if (hit) this.total -= hit.bytes;
    this.map.delete(key);
  }
}
