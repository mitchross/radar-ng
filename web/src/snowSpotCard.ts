/** "Snow at your spot" card for the forecast panel. Minimum height, so the skeleton and card never shift the panel. */
import { escapeHtml } from "./html";
import { inches, snowSpotLabel, snowSpotView, type SnowBar, type SnowClock, type SnowSpot } from "./shared/snowSpot";

const LABEL = `<div class="section-label">SNOW AT YOUR SPOT</div>`;

/** Same box as the card, shown while the answer loads. */
export function snowSpotSkeletonHtml(): string {
  return `${LABEL}<div class="snow-card snow-skeleton" aria-busy="true" aria-label="Loading snow at your spot"><i></i><i></i><i class="snow-skel-bars"></i><i></i></div>`;
}

export function formatSnowBarReadout(bar: SnowBar): string {
  const amt = bar.inches > 0 ? `${bar.inches.toFixed(bar.inches >= 1 ? 1 : 2)} in/h` : "Dry";
  const parts = [bar.timeLabel, amt];
  if (bar.cumulativeIn > 0) parts.push(`${inches(bar.cumulativeIn)} total`);
  if (bar.tempF !== undefined) parts.push(`${Math.round(bar.tempF)}°F`);
  if (bar.gustsMph !== undefined && bar.gustsMph >= 20) parts.push(`gusts ${Math.round(bar.gustsMph)} mph`);
  else if (bar.windMph !== undefined && bar.windMph >= 15) parts.push(`wind ${Math.round(bar.windMph)} mph`);
  return parts.join(" · ");
}

export interface SnowCardOptions {
  advanced?: boolean;
  canOpenSnowMap?: boolean;
}

export function snowSpotCardHtml(
  spot: SnowSpot,
  nowMs: number,
  clock: SnowClock,
  opts: SnowCardOptions = {},
): string {
  const v = snowSpotView(spot, nowMs, clock);
  const scaleBadge = v.scale.tier !== "none"
    ? `<span class="snow-scale snow-scale--${v.scale.tier}" title="${escapeHtml(v.scale.summary)}">${escapeHtml(v.scale.label)}</span>`
    : "";
  const chips = [v.character, v.drifting].filter((x): x is string => Boolean(x));
  const peakIdx = v.bars.findIndex((b) => b.isPeak);
  const defaultIdx = peakIdx >= 0 ? peakIdx : v.bars.findIndex((b) => b.inches > 0);
  const defaultReadout = defaultIdx >= 0 ? formatSnowBarReadout(v.bars[defaultIdx]) : "";

  const bars = v.bars
    .map((b, i) => {
      const cls = [b.inches > 0 ? "on" : "", b.isPeak ? "peak" : ""].filter(Boolean).join(" ");
      const title = escapeHtml(formatSnowBarReadout(b));
      return `<span style="height:${Math.max(b.inches > 0 ? 6 : 2, Math.round(b.height * 100))}%"${cls ? ` class="${cls}"` : ""} data-snow-bar="${i}" tabindex="0" title="${title}"></span>`;
    })
    .join("");
  const axis = v.barAxis.length
    ? `<div class="snow-axis" aria-hidden="true">${v.barAxis.map((a) => `<span>${escapeHtml(a.label)}</span>`).join("")}</div>`
    : "";

  const chancesHtml = v.chances.length
    ? `<div class="snow-chances" aria-label="Snowfall odds">${v.chances
        .map(
          (c) => `<div class="snow-chance"><b>${escapeHtml(c.label)}</b><div class="snow-chance-bar"><i style="width:${Math.max(2, Math.min(100, c.pct))}%"></i></div><span>${c.pct}%</span></div>`,
        )
        .join("")}</div>`
    : "";

  const wavesHtml = v.waves.length > 0
    ? `<div class="snow-waves">${v.waves
        .map(
          (w) => `<div class="snow-wave${w.isHeaviest ? " heaviest" : ""}"><b>${w.isNow ? "Now" : `Round ${w.index}`} · ${escapeHtml(w.rangeLabel)}</b><span>${escapeHtml(inches(w.amountIn))} · peak ${w.peakRateInHr} in/h @ ${escapeHtml(w.peakLabel)}${w.isHeaviest && v.waves.length > 1 ? " · Heaviest" : ""}</span></div>`,
        )
        .join("")}</div>`
    : "";

  const modelsHtml = v.models
    ? `<div class="snow-models snow-models--${v.models.agreement}">${escapeHtml(v.models.label)}</div>`
    : "";

  const detailsBody = `${wavesHtml}${modelsHtml}`;
  const detailsSection = detailsBody
    ? opts.advanced
      ? detailsBody
      : `<details class="snow-more"><summary>${v.waves.length > 1 ? `All ${v.waves.length} rounds &amp; model spread` : "Round timing &amp; model spread"}</summary>${detailsBody}</details>`
    : "";

  const lines = v.lines.map((l) => `<span>${escapeHtml(l)}</span>`).join("");
  const mapBtn = opts.canOpenSnowMap
    ? `<button type="button" class="snow-map-btn" data-open-snow-map="1">View snow map →</button>`
    : "";

  return `${LABEL}<div class="snow-card" role="group" aria-label="${escapeHtml(snowSpotLabel(v))}">
      <div class="snow-head-row"><div class="snow-head">${escapeHtml(v.headline)}</div>${scaleBadge}</div>
      ${v.heaviest ? `<div class="snow-peak-banner">${escapeHtml(v.heaviest.summary)}</div>` : ""}
      ${chips.length ? `<div class="snow-meta-chips">${chips.map((c) => `<span>${escapeHtml(c)}</span>`).join("")}</div>` : ""}
      <div class="snow-window">${v.window ? escapeHtml(v.window) : "&nbsp;"}</div>
      ${v.peak && !v.heaviest ? `<div class="snow-window">${escapeHtml(v.peak)}</div>` : ""}
      ${v.bars.length ? `<div class="snow-bar-readout" data-snow-readout="1">${escapeHtml(defaultReadout || "Hover bars for hourly rate")}</div>` : ""}
      <div class="snow-bars" aria-label="Hourly snowfall forecast">${bars}</div>
      ${axis}
      ${chancesHtml}
      <div class="snow-lines">${lines}</div>
      ${detailsSection}
      <div class="snow-foot"><small>${v.credit ? escapeHtml(v.credit) : "&nbsp;"}</small>${mapBtn}</div>
    </div>`;
}
