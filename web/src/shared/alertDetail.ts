/**
 * Pure helpers for clickable NWS alerts across web and mobile:
 * structured description parsing, polygon bounds, severity tones, and end-time labels.
 */

export interface NwsSection {
  label: string;
  body: string;
}

export type AlertTone = "extreme" | "severe" | "moderate" | "minor" | "unknown";

const HEADING_RE = /^\*\s+([A-Z][A-Z0-9\s/&,-]{1,42}?)\.{2,}\s*(.*)$/;

function titleCaseLabel(raw: string): string {
  const cleaned = raw.trim().replace(/\s+/g, " ");
  if (cleaned === "WHAT") return "What";
  if (cleaned === "WHERE") return "Where";
  if (cleaned === "WHEN") return "When";
  if (cleaned === "IMPACTS") return "Impacts";
  if (cleaned === "ADDITIONAL DETAILS") return "Details";
  if (cleaned.startsWith("PRECAUTIONARY")) return "Precautionary actions";
  return cleaned.charAt(0) + cleaned.slice(1).toLowerCase();
}

function collapseHardWraps(text: string): string {
  return text
    .split(/\n{2,}/)
    .map((p) => p.replace(/\s+/g, " ").trim())
    .filter(Boolean)
    .join("\n\n");
}

/**
 * Parse NWS bullet descriptions (`* WHAT...`, `* WHERE...`, `* WHEN...`, `* IMPACTS...`).
 * Falls back to cleaned paragraph strings in `plain` when no structured headings are found.
 */
export function parseNwsDescription(text: string | null | undefined): {
  sections: NwsSection[];
  plain: string[];
} {
  if (!text || !text.trim()) return { sections: [], plain: [] };
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  const sections: NwsSection[] = [];
  const leading: string[] = [];
  let current: { label: string; lines: string[] } | null = null;

  for (const rawLine of lines) {
    const trimmed = rawLine.trim();
    const match = HEADING_RE.exec(trimmed);
    if (match) {
      if (current) {
        const body = collapseHardWraps(current.lines.join("\n"));
        if (body) sections.push({ label: current.label, body });
      }
      current = {
        label: titleCaseLabel(match[1]),
        lines: match[2].trim() ? [match[2].trim()] : [],
      };
      continue;
    }
    if (current) {
      current.lines.push(trimmed);
    } else {
      leading.push(trimmed);
    }
  }
  if (current) {
    const body = collapseHardWraps(current.lines.join("\n"));
    if (body) sections.push({ label: current.label, body });
  }

  const plain = collapseHardWraps(leading.join("\n"))
    .split(/\n{2,}/)
    .map((p) => p.trim())
    .filter(Boolean);

  if (sections.length === 0) {
    return { sections: [], plain };
  }
  return { sections, plain };
}

function collectRingPoints(coords: unknown, out: [number, number][]): void {
  if (!Array.isArray(coords)) return;
  if (
    coords.length >= 2 &&
    typeof coords[0] === "number" &&
    typeof coords[1] === "number" &&
    Number.isFinite(coords[0]) &&
    Number.isFinite(coords[1])
  ) {
    out.push([coords[0], coords[1]]);
    return;
  }
  for (const item of coords) collectRingPoints(item, out);
}

/**
 * Compute `[west, south, east, north]` for a GeoJSON Polygon or MultiPolygon geometry,
 * or `null` when missing or degenerate (fewer than 3 valid points).
 */
export function alertBounds(geometry: unknown): [number, number, number, number] | null {
  if (!geometry || typeof geometry !== "object") return null;
  const g = geometry as { type?: unknown; coordinates?: unknown };
  if (g.type !== "Polygon" && g.type !== "MultiPolygon") return null;
  const points: [number, number][] = [];
  collectRingPoints(g.coordinates, points);
  if (points.length < 3) return null;
  let west = Infinity;
  let south = Infinity;
  let east = -Infinity;
  let north = -Infinity;
  for (const [lon, lat] of points) {
    if (lon < west) west = lon;
    if (lon > east) east = lon;
    if (lat < south) south = lat;
    if (lat > north) north = lat;
  }
  if (!Number.isFinite(west) || !Number.isFinite(south) || !Number.isFinite(east) || !Number.isFinite(north)) {
    return null;
  }
  return [west, south, east, north];
}

/** Normalized CSS/UI severity tone for an NWS alert severity string. */
export function alertSeverityTone(severity: string | null | undefined): AlertTone {
  switch ((severity ?? "").toLowerCase()) {
    case "extreme":
      return "extreme";
    case "severe":
      return "severe";
    case "moderate":
      return "moderate";
    case "minor":
      return "minor";
    default:
      return "unknown";
  }
}

/**
 * Short display line for an alert's end time, distinguishing actual event end (`ends`)
 * from bulletin expiry (`expires`).
 */
export function alertEndSummary(
  ends: string | null | undefined,
  expires: string | null | undefined,
  locale?: string,
): string {
  const fmt = (raw: string | null | undefined, prefix: string): string | null => {
    if (!raw) return null;
    const ms = Date.parse(raw);
    if (!Number.isFinite(ms)) return null;
    const label = new Date(ms).toLocaleString(locale, {
      weekday: "short",
      hour: "numeric",
      minute: "2-digit",
    });
    return `${prefix} ${label}`;
  };
  return fmt(ends, "Until") ?? fmt(expires, "Expires") ?? "";
}
