/**
 * "Snow at your spot": headline, storm scale badge, heaviest dump banner,
 * interactive 48h bars with axis and readout, WPC odds, waves/models (expanded in Adv),
 * and a shortcut to the snow map.
 */
import React, { useMemo, useState } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { useRouter } from "expo-router";
import { SectionLabel } from "../ui/WeatherClearUI";
import {
  inches,
  snowCardShows,
  snowLikely,
  snowSpotLabel,
  snowSpotView,
  type SnowBar,
  type SnowScaleTier,
} from "../../lib/snowSpot";
import { useSnowCardVisibility, useSnowSpot } from "../../hooks/useSnowSpot";
import { useWeatherStore } from "../../stores/useWeatherStore";
import { useWeatherClearTheme } from "../../theme/WeatherClearThemeProvider";
import type { WeatherClearTheme } from "../../theme/weatherClearTheme";
import type { OpenMeteoResponse } from "../../types/weather";

const CARD_HEIGHT = 214;
const BARS_HEIGHT = 48;

function formatBarReadout(bar: SnowBar): string {
  const amt = bar.inches > 0 ? `${bar.inches.toFixed(bar.inches >= 1 ? 1 : 2)} in/h` : "Dry";
  const parts = [bar.timeLabel, amt];
  if (bar.cumulativeIn > 0) parts.push(`${inches(bar.cumulativeIn)} total`);
  if (bar.tempF !== undefined) parts.push(`${Math.round(bar.tempF)}°F`);
  if (bar.gustsMph !== undefined && bar.gustsMph >= 20) parts.push(`gusts ${Math.round(bar.gustsMph)} mph`);
  else if (bar.windMph !== undefined && bar.windMph >= 15) parts.push(`wind ${Math.round(bar.windMph)} mph`);
  return parts.join(" · ");
}

function scaleColors(tier: SnowScaleTier, theme: WeatherClearTheme): { bg: string; fg: string; border: string } {
  switch (tier) {
    case "blizzard":
    case "major":
      return { bg: "rgba(220,38,38,0.16)", fg: theme.dark ? "#fca5a5" : "#b91c1c", border: "rgba(220,38,38,0.38)" };
    case "heavy":
      return { bg: "rgba(147,51,234,0.15)", fg: theme.dark ? "#d8b4fe" : "#7e22ce", border: "rgba(147,51,234,0.35)" };
    case "moderate":
      return { bg: "rgba(79,70,229,0.14)", fg: theme.dark ? "#c7d2fe" : "#4338ca", border: "rgba(79,70,229,0.3)" };
    case "light":
      return { bg: "rgba(59,130,246,0.14)", fg: theme.dark ? "#93c5fd" : "#1d4ed8", border: "rgba(59,130,246,0.3)" };
    default:
      return { bg: theme.colors.surfaceMuted, fg: theme.colors.textSecondary, border: theme.colors.border };
  }
}

export function SnowSpotCard({ forecast, nowMs }: { forecast: OpenMeteoResponse; nowMs: number }) {
  const router = useRouter();
  const { theme } = useWeatherClearTheme();
  const styles = useMemo(() => createStyles(theme), [theme]);
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const viewMode = useWeatherStore((s) => s.viewMode);
  const setActiveLayer = useWeatherStore((s) => s.setActiveLayer);
  const { data, isPending } = useSnowSpot(serverUrl, forecast.latitude, forecast.longitude);
  const shows = snowCardShows(data ?? null, nowMs);
  useSnowCardVisibility(shows);
  const [selectedIdx, setSelectedIdx] = useState<number | null>(null);
  const [detailsOpen, setDetailsOpen] = useState(false);

  if (isPending) {
    if (!snowLikely(forecast.hourly, nowMs, forecast.utc_offset_seconds)) return null;
    return (
      <>
        <View style={styles.sectionWrap}>
          <SectionLabel>SNOW AT YOUR SPOT</SectionLabel>
        </View>
        <View style={styles.card} accessibilityLabel="Loading snow at your spot" accessibilityState={{ busy: true }}>
          <View style={[styles.skel, { width: "60%", height: 20 }]} />
          <View style={styles.skel} />
          <View style={[styles.skel, { height: BARS_HEIGHT }]} />
          <View style={styles.skel} />
        </View>
      </>
    );
  }
  if (!data || !shows) return null;

  const v = snowSpotView(data, nowMs, { timeZone: forecast.timezone, utcOffsetSeconds: forecast.utc_offset_seconds });
  const peakIdx = v.bars.findIndex((b) => b.isPeak);
  const activeIdx = selectedIdx != null && selectedIdx < v.bars.length
    ? selectedIdx
    : peakIdx >= 0
      ? peakIdx
      : v.bars.findIndex((b) => b.inches > 0);
  const activeBar = activeIdx >= 0 ? v.bars[activeIdx] : undefined;
  const chips = [v.character, v.drifting].filter((x): x is string => Boolean(x));
  const showDetails = viewMode === "advanced" || detailsOpen;
  const badge = v.scale.tier !== "none" ? scaleColors(v.scale.tier, theme) : null;

  return (
    <>
      <View style={styles.sectionWrap}>
        <SectionLabel>SNOW AT YOUR SPOT</SectionLabel>
      </View>
      <View style={styles.card} accessible={false} accessibilityLabel={snowSpotLabel(v)}>
        <View style={styles.headRow}>
          <Text style={styles.head} numberOfLines={1}>{v.headline}</Text>
          {badge ? (
            <View style={[styles.scalePill, { backgroundColor: badge.bg, borderColor: badge.border }]}>
              <Text style={[styles.scaleText, { color: badge.fg }]}>{v.scale.label}</Text>
            </View>
          ) : null}
        </View>

        {v.heaviest ? (
          <View style={styles.peakBanner}>
            <Text style={styles.peakBannerText}>{v.heaviest.summary}</Text>
          </View>
        ) : null}

        {chips.length > 0 ? (
          <View style={styles.chips}>
            {chips.map((c) => (
              <Text key={c} style={styles.chip}>{c}</Text>
            ))}
          </View>
        ) : null}

        <Text style={styles.window}>{v.window ?? " "}</Text>
        {v.peak && !v.heaviest ? <Text style={styles.window}>{v.peak}</Text> : null}

        {activeBar ? (
          <Text style={styles.readout}>{formatBarReadout(activeBar)}</Text>
        ) : null}

        <View style={styles.bars}>
          {v.bars.map((b, i) => (
            <Pressable
              key={b.at}
              accessibilityRole="button"
              accessibilityLabel={formatBarReadout(b)}
              onPress={() => setSelectedIdx(i)}
              style={styles.barHit}
            >
              <View
                style={[
                  styles.bar,
                  { height: Math.max(b.inches > 0 ? 3 : 1, Math.round(b.height * BARS_HEIGHT)) },
                  b.inches > 0 ? styles.barOn : null,
                  b.isPeak ? styles.barPeak : null,
                  activeIdx === i ? styles.barSelected : null,
                ]}
              />
            </Pressable>
          ))}
        </View>

        {v.barAxis.length > 0 ? (
          <View style={styles.axisRow}>
            {v.barAxis.map((a) => (
              <Text key={`${a.index}-${a.label}`} style={styles.axisText}>{a.label}</Text>
            ))}
          </View>
        ) : null}

        {v.chances.length > 0 ? (
          <View style={styles.chances}>
            {v.chances.map((c) => (
              <View key={c.inches} style={styles.chanceRow}>
                <Text style={styles.chanceLabel}>{c.label}</Text>
                <View style={styles.chanceTrack}>
                  <View style={[styles.chanceFill, { width: `${Math.max(2, Math.min(100, c.pct))}%` }]} />
                </View>
                <Text style={styles.chancePct}>{c.pct}%</Text>
              </View>
            ))}
          </View>
        ) : null}

        <View style={styles.lines}>
          {v.lines.map((l) => (
            <Text key={l} style={styles.line}>{l}</Text>
          ))}
        </View>

        {(v.waves.length > 0 || v.models) ? (
          <>
            {viewMode !== "advanced" ? (
              <Pressable
                accessibilityRole="button"
                accessibilityState={{ expanded: detailsOpen }}
                onPress={() => setDetailsOpen((o) => !o)}
                hitSlop={6}
                style={styles.moreBtn}
              >
                <Text style={styles.moreText}>
                  {detailsOpen
                    ? "Hide rounds & model details"
                    : v.waves.length > 1
                      ? `Show all ${v.waves.length} rounds & model details`
                      : "Round timing & model details"}
                </Text>
              </Pressable>
            ) : null}
            {showDetails ? (
              <View style={styles.detailsBox}>
                {v.waves.map((w) => (
                  <View key={w.index} style={[styles.waveRow, w.isHeaviest ? styles.waveHeaviest : null]}>
                    <Text style={styles.waveTitle}>{w.isNow ? "Now" : `Round ${w.index}`} · {w.rangeLabel}</Text>
                    <Text style={styles.waveSub}>
                      {inches(w.amountIn)} · peak {w.peakRateInHr} in/h @ {w.peakLabel}
                      {w.isHeaviest && v.waves.length > 1 ? " · Heaviest" : ""}
                    </Text>
                  </View>
                ))}
                {v.models ? (
                  <Text
                    style={[
                      styles.modelsNote,
                      v.models.agreement === "agree" ? styles.modelsAgree : null,
                      v.models.agreement === "moderate" ? styles.modelsModerate : null,
                      v.models.agreement === "spread" ? styles.modelsSpread : null,
                    ]}
                  >
                    {v.models.label}
                  </Text>
                ) : null}
              </View>
            ) : null}
          </>
        ) : null}

        <View style={styles.footRow}>
          <Text style={styles.credit} numberOfLines={1}>{v.credit || " "}</Text>
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="View snow forecast map"
            onPress={() => {
              setActiveLayer("snowfall-forecast");
              router.push("/radar");
            }}
            style={styles.mapBtn}
            hitSlop={6}
          >
            <Text style={styles.mapBtnText}>Snow map →</Text>
          </Pressable>
        </View>
      </View>
    </>
  );
}

const createStyles = (theme: WeatherClearTheme) =>
  StyleSheet.create({
    sectionWrap: { paddingHorizontal: 24, paddingTop: 20, paddingBottom: 8 },
    card: {
      marginHorizontal: 16,
      minHeight: CARD_HEIGHT,
      overflow: "hidden",
      backgroundColor: theme.colors.surface,
      borderWidth: 1,
      borderColor: theme.colors.border,
      borderRadius: 20,
      paddingHorizontal: 16,
      paddingVertical: 12,
    },
    headRow: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 },
    head: { flex: 1, color: theme.colors.text, fontSize: 20, lineHeight: 26, fontFamily: theme.typography.display },
    scalePill: { paddingHorizontal: 8, paddingVertical: 3, borderRadius: 999, borderWidth: 1 },
    scaleText: { fontSize: 10, fontWeight: "800", letterSpacing: 0.4, textTransform: "uppercase", fontFamily: theme.typography.ui },
    peakBanner: {
      marginTop: 8,
      marginBottom: 6,
      paddingHorizontal: 10,
      paddingVertical: 7,
      borderRadius: 10,
      borderLeftWidth: 3,
      borderLeftColor: theme.colors.accent,
      backgroundColor: theme.dark ? "rgba(59,130,246,0.14)" : "rgba(59,130,246,0.08)",
    },
    peakBannerText: { color: theme.colors.text, fontSize: 12.5, lineHeight: 17, fontWeight: "700", fontFamily: theme.typography.ui },
    chips: { flexDirection: "row", flexWrap: "wrap", gap: 6, marginBottom: 6 },
    chip: {
      fontSize: 11,
      fontWeight: "600",
      color: theme.colors.textSecondary,
      backgroundColor: theme.colors.surfaceMuted,
      borderWidth: 1,
      borderColor: theme.colors.border,
      borderRadius: 999,
      paddingHorizontal: 8,
      paddingVertical: 2,
      overflow: "hidden",
      fontFamily: theme.typography.ui,
    },
    window: { color: theme.colors.textSecondary, fontSize: 13, lineHeight: 18, fontFamily: theme.typography.ui },
    readout: { marginTop: 6, fontSize: 11.5, fontWeight: "600", color: theme.colors.accent, fontFamily: theme.typography.ui },
    bars: { flexDirection: "row", alignItems: "flex-end", gap: 1, height: BARS_HEIGHT, marginTop: 4, marginBottom: 2 },
    barHit: { flex: 1, height: "100%", justifyContent: "flex-end" },
    bar: { width: "100%", borderRadius: 1, backgroundColor: theme.colors.border },
    barOn: { backgroundColor: theme.colors.accent, opacity: 0.85 },
    barPeak: { backgroundColor: "#dc2626", opacity: 1 },
    barSelected: { borderWidth: 1, borderColor: theme.colors.text },
    axisRow: { flexDirection: "row", justifyContent: "space-between", marginBottom: 8 },
    axisText: { fontSize: 10, fontWeight: "600", color: theme.colors.textSecondary, fontFamily: theme.typography.ui },
    chances: { gap: 4, marginBottom: 8 },
    chanceRow: { flexDirection: "row", alignItems: "center", gap: 8 },
    chanceLabel: { width: 32, fontSize: 11.5, fontWeight: "700", color: theme.colors.text, fontFamily: theme.typography.ui },
    chanceTrack: { flex: 1, height: 6, borderRadius: 999, backgroundColor: theme.colors.border, overflow: "hidden" },
    chanceFill: { height: "100%", borderRadius: 999, backgroundColor: theme.colors.accent },
    chancePct: { width: 34, textAlign: "right", fontSize: 11.5, fontWeight: "600", color: theme.colors.textSecondary, fontFamily: theme.typography.ui },
    lines: { flexDirection: "row", flexWrap: "wrap", minHeight: 40, columnGap: 8 },
    line: { width: "48%", color: theme.colors.text, fontSize: 13, lineHeight: 20, fontFamily: theme.typography.ui },
    moreBtn: { marginTop: 8, paddingTop: 6, borderTopWidth: 1, borderTopColor: theme.colors.divider },
    moreText: { fontSize: 12, fontWeight: "600", color: theme.colors.accent, fontFamily: theme.typography.ui },
    detailsBox: { marginTop: 8, gap: 5 },
    waveRow: { paddingLeft: 8, paddingVertical: 4, borderLeftWidth: 3, borderLeftColor: theme.colors.border },
    waveHeaviest: { borderLeftColor: "#dc2626" },
    waveTitle: { fontSize: 11.5, fontWeight: "700", color: theme.colors.text, fontFamily: theme.typography.ui },
    waveSub: { fontSize: 11, color: theme.colors.textSecondary, fontFamily: theme.typography.ui },
    modelsNote: {
      marginTop: 4,
      fontSize: 11.5,
      fontWeight: "600",
      paddingHorizontal: 8,
      paddingVertical: 6,
      borderRadius: 8,
      borderWidth: 1,
      borderColor: theme.colors.border,
      color: theme.colors.textSecondary,
      fontFamily: theme.typography.ui,
    },
    modelsAgree: { borderColor: "rgba(22,163,74,0.35)", color: theme.dark ? "#86efac" : "#15803d", backgroundColor: "rgba(22,163,74,0.08)" },
    modelsModerate: { borderColor: "rgba(217,119,6,0.35)", color: theme.dark ? "#fcd34d" : "#b45309", backgroundColor: "rgba(217,119,6,0.08)" },
    modelsSpread: { borderColor: "rgba(220,38,38,0.35)", color: theme.dark ? "#fca5a5" : "#b91c1c", backgroundColor: "rgba(220,38,38,0.08)" },
    footRow: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8, marginTop: 8 },
    credit: { flex: 1, color: theme.colors.textSecondary, fontSize: 11, lineHeight: 15, fontFamily: theme.typography.ui },
    mapBtn: { paddingHorizontal: 8, paddingVertical: 4, borderRadius: 8, borderWidth: 1, borderColor: theme.colors.border, backgroundColor: theme.colors.surfaceMuted },
    mapBtnText: { color: theme.colors.accent, fontSize: 11, fontWeight: "700", fontFamily: theme.typography.ui },
    skel: { height: 14, borderRadius: 6, marginBottom: 12, backgroundColor: theme.colors.border, opacity: 0.6 },
  });
