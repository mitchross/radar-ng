import { forecastWords, MODEL_GUIDANCE } from "./frameWords";
import { offsetLabel } from "./offsetLabel";

const HOUR = 3600;
type Timed = { time: number };

/** Live playback must not wrap into a disconnected archive of old scans. */
export function recentRadar<T extends Timed>(frames: T[], now: number): T[] {
  const scans = frames.filter(f => f.time <= now).sort((a, b) => a.time - b.time);
  for (let i = scans.length - 1; i > 0; i--) {
    if (scans[i].time - scans[i - 1].time > HOUR) return scans.slice(i);
  }
  return scans;
}

/** Indices of the frames within an hour of now. Fewer than two cannot make a 1h loop. */
export function hourFrames(frames: readonly Timed[], now: number): number[] {
  return frames.flatMap((f, i) => (Math.abs(f.time - now) <= HOUR ? [i] : []));
}

export function longZoomLabel(frames: readonly Timed[], now: number): string {
  const hours = Math.round(((frames[frames.length - 1]?.time ?? now) - now) / HOUR);
  return hours > 1 ? `${hours}h` : "All";
}

/** Only offer a day when a real hourly frame falls within half an hour of it. */
export function forecastJumps(frames: readonly Timed[], sequence: readonly number[], now: number) {
  const jumps: { pos: number; label: string }[] = [];
  const last = sequence.length - 1;
  if (last < 0 || frames[sequence[last]].time < now + 23.5 * HOUR) return jumps;
  const add = (pos: number) => {
    const label = offsetLabel(frames[sequence[pos]].time, now);
    if (!jumps.some(j => j.label === label)) jumps.push({ pos, label });
  };
  const latest = sequence.findIndex(i => frames[i].time > now) - 1;
  if (latest >= 0) add(latest);
  for (const hours of [24, 48, 72, 96]) {
    const pos = sequence.findIndex(i => Math.abs(frames[i].time - now - hours * HOUR) <= HOUR / 2);
    if (pos >= 0) add(pos);
  }
  add(last);
  return jumps;
}

export function lessCertain(source: string | undefined, time: number, now: number) {
  return !!source && forecastWords(source, time, now) === MODEL_GUIDANCE;
}

export function modelDetail(source: string | undefined, km: number | undefined, time: number, previous?: number) {
  if (source !== "radar-gfs" && source !== "radar-hrrr") return "";
  const model = source === "radar-gfs" ? "GFS" : "HRRR";
  const step = previous === undefined ? 0 : (time - previous) / HOUR;
  const gap = step > 1.5 ? ` · ${Number(step.toFixed(1))}h jump` : "";
  return model + (km && km > 0 ? ` ${km} km` : "") + gap;
}
