import { useState } from "react";
import { Pressable, Text, View } from "react-native";
import { useQueries } from "@tanstack/react-query";
import { useIsFocused } from "expo-router";
import {
  compareStormModels,
  stormOutlooks,
  weatherAhead,
  weekAhead,
  type Signal,
  type StormModelComparisonInput,
} from "../../../../web/src/shared/weatherAhead";
import { fetchOutlook } from "../../lib/api";
import { useForecastComparison } from "../../hooks/useForecast";
import { useSpcNow } from "../../hooks/useSpcNow";
import { useWeatherStore } from "../../stores/useWeatherStore";
import { useWeatherClearTheme } from "../../theme/WeatherClearThemeProvider";
import type { OpenMeteoResponse } from "../../types/weather";

function horizonLabel(h?: Signal["horizon"]): string {
  if (h === "next_week") return "NEXT WEEK · EARLY WATCH";
  if (h === "week") return "LATER THIS WEEK";
  return "NEXT 72 HOURS";
}

function sizeBadgeColors(size: Signal["size"], dark: boolean): { bg: string; fg: string; border: string } {
  switch (size) {
    case "major":
      return { bg: "rgba(220,38,38,0.15)", fg: dark ? "#fca5a5" : "#b91c1c", border: "rgba(220,38,38,0.38)" };
    case "significant":
      return { bg: "rgba(147,51,234,0.14)", fg: dark ? "#d8b4fe" : "#7e22ce", border: "rgba(147,51,234,0.34)" };
    case "moderate":
      return { bg: "rgba(79,70,229,0.13)", fg: dark ? "#c7d2fe" : "#4338ca", border: "rgba(79,70,229,0.28)" };
    default:
      return { bg: "rgba(148,163,184,0.15)", fg: dark ? "#cbd5e1" : "#475569", border: "rgba(148,163,184,0.3)" };
  }
}

export function WeatherAhead({ forecast }: { forecast: OpenMeteoResponse }) {
  const { theme } = useWeatherClearTheme();
  const { colors } = theme;
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const lat = useWeatherStore((s) => s.latitude);
  const lon = useWeatherStore((s) => s.longitude);
  const focused = useIsFocused();
  const now = useSpcNow(focused);
  const [expanded, setExpanded] = useState(false);

  const queries = useQueries({
    queries: ([1, 2, 3] as const).map((day) => ({
      queryKey: ["spc-outlook", serverUrl, day],
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchOutlook(serverUrl, day, signal),
      enabled: focused && lat != null && lon != null,
      staleTime: 600_000,
      refetchInterval: 600_000,
    })),
  });

  const hourlySignals = weatherAhead(forecast, now);
  const hasStormToCheck = hourlySignals.some(
    (s) => s.startMs != null && s.endMs != null && (s.kind === "snow" || s.kind === "rain" || s.kind === "ice") && (s.priority ?? 0) >= 1,
  );
  const { data: comparison } = useForecastComparison(focused && hasStormToCheck);

  if (lat == null || lon == null) return null;
  const risk = stormOutlooks(queries.map((q) => q.data), lon, lat, now, forecast.utc_offset_seconds);
  const { rows, heading, highlighted } = weekAhead(risk, hourlySignals);
  if (!rows.length) return null;

  const shown = expanded ? rows : rows.slice(0, 3);
  const compInput = comparison as unknown as StormModelComparisonInput | undefined;

  return (
    <View
      style={{
        backgroundColor: colors.surface,
        borderWidth: highlighted ? 1 : 0,
        borderColor: colors.accent,
        borderRadius: 16,
        padding: 14,
        gap: 10,
        marginVertical: 12,
        marginHorizontal: 16,
      }}
    >
      <Text style={{ fontSize: 11, fontWeight: "700", letterSpacing: 1, color: colors.textSecondary }}>
        {heading.toUpperCase()}
      </Text>
      {shown.map((row, i) => {
        const showHorizon = row.horizon && row.horizon !== shown[i - 1]?.horizon && shown.length > 1;
        const sizeStyle = row.size ? sizeBadgeColors(row.size, theme.dark) : null;
        const check =
          compInput &&
          row.startMs != null &&
          row.endMs != null &&
          (row.kind === "snow" || row.kind === "rain" || row.kind === "ice") &&
          (row.priority ?? 0) >= 1
            ? compareStormModels(compInput, row.startMs, row.endMs, row.kind)
            : null;
        const checkColors =
          check?.confidence === "high"
            ? { border: "rgba(22,163,74,0.35)", bg: "rgba(22,163,74,0.08)", fg: theme.dark ? "#86efac" : "#15803d" }
            : check?.confidence === "low"
              ? { border: "rgba(220,38,38,0.35)", bg: "rgba(220,38,38,0.08)", fg: theme.dark ? "#fca5a5" : "#b91c1c" }
              : { border: "rgba(217,119,6,0.35)", bg: "rgba(217,119,6,0.08)", fg: theme.dark ? "#fcd34d" : "#b45309" };

        return (
          <View key={row.title + row.when + i} style={{ gap: 6 }}>
            {showHorizon ? (
              <Text
                style={{
                  fontSize: 10,
                  fontWeight: "800",
                  letterSpacing: 0.9,
                  color: colors.textSecondary,
                  paddingTop: i === 0 ? 0 : 8,
                  borderTopWidth: i === 0 ? 0 : 1,
                  borderTopColor: colors.divider,
                }}
              >
                {horizonLabel(row.horizon)}
              </Text>
            ) : null}
            <View style={{ borderLeftWidth: 3, borderLeftColor: colors.accent, paddingLeft: 11, gap: 3 }}>
              <View style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                <Text style={{ fontSize: 12, fontWeight: "600", color: colors.textSecondary }}>{row.when}</Text>
                {row.sizeLabel && sizeStyle ? (
                  <View
                    style={{
                      paddingHorizontal: 7,
                      paddingVertical: 2,
                      borderRadius: 999,
                      backgroundColor: sizeStyle.bg,
                      borderWidth: 1,
                      borderColor: sizeStyle.border,
                    }}
                  >
                    <Text style={{ fontSize: 9.5, fontWeight: "800", letterSpacing: 0.5, color: sizeStyle.fg }}>
                      {row.sizeLabel.toUpperCase()}
                    </Text>
                  </View>
                ) : null}
              </View>
              <Text style={{ fontSize: highlighted && i === 0 ? 19 : 16, fontWeight: "700", color: colors.text }}>
                {row.title}
              </Text>
              <Text style={{ fontSize: 13, color: colors.textSecondary }}>{row.detail}</Text>
              {row.peakDetail ? (
                <Text style={{ fontSize: 12, fontWeight: "600", color: colors.text }}>{row.peakDetail}</Text>
              ) : null}
              {row.hypeNote ? (
                <Text style={{ fontSize: 11.5, fontStyle: "italic", color: colors.textSecondary }}>{row.hypeNote}</Text>
              ) : null}
              {check ? (
                <View
                  style={{
                    marginTop: 2,
                    paddingHorizontal: 8,
                    paddingVertical: 5,
                    borderRadius: 8,
                    borderWidth: 1,
                    borderColor: checkColors.border,
                    backgroundColor: checkColors.bg,
                  }}
                >
                  <Text style={{ fontSize: 11, fontWeight: "600", color: checkColors.fg }}>{check.summary}</Text>
                </View>
              ) : null}
            </View>
          </View>
        );
      })}
      {rows.length > 3 ? (
        <Pressable accessibilityRole="button" accessibilityState={{ expanded }} onPress={() => setExpanded(!expanded)} hitSlop={8}>
          <Text style={{ color: colors.text, fontWeight: "600" }}>
            {expanded ? "Show less" : `${rows.length - 3} more forecast events`}
          </Text>
        </Pressable>
      ) : null}
    </View>
  );
}
