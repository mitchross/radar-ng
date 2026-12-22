import { useState } from "react";
import { Pressable, Text, View } from "react-native";
import { useQueries } from "@tanstack/react-query";
import { useIsFocused } from "expo-router";
import { stormOutlooks, weatherAhead, weekAhead } from "../../../../web/src/shared/weatherAhead";
import { fetchOutlook } from "../../lib/api";
import { useSpcNow } from "../../hooks/useSpcNow";
import { useWeatherStore } from "../../stores/useWeatherStore";
import { useWeatherClearTheme } from "../../theme/WeatherClearThemeProvider";
import type { OpenMeteoResponse } from "../../types/weather";

export function WeatherAhead({ forecast }: { forecast: OpenMeteoResponse }) {
  const { theme: { colors } } = useWeatherClearTheme();
  const serverUrl = useWeatherStore(s => s.serverUrl);
  const lat = useWeatherStore(s => s.latitude);
  const lon = useWeatherStore(s => s.longitude);
  const focused = useIsFocused();
  const now = useSpcNow(focused);
  const [expanded, setExpanded] = useState(false);
  const queries = useQueries({ queries: ([1, 2, 3] as const).map(day => ({
    queryKey: ["spc-outlook", serverUrl, day],
    queryFn: ({ signal }: { signal: AbortSignal }) => fetchOutlook(serverUrl, day, signal),
    enabled: focused && lat != null && lon != null,
    staleTime: 600_000,
    refetchInterval: 600_000,
  })) });
  if (lat == null || lon == null) return null;
  const risk = stormOutlooks(queries.map(q => q.data), lon, lat, now, forecast.utc_offset_seconds);
  const { rows, heading, highlighted } = weekAhead(risk, weatherAhead(forecast, now));
  if (!rows.length) return null;
  return (
    <View style={{ backgroundColor: colors.surface, borderWidth: highlighted ? 1 : 0, borderColor: colors.accent, borderRadius: 16, padding: 14, gap: 12, marginVertical: 12 }}>
      <Text style={{ fontSize: 11, fontWeight: "700", letterSpacing: 1, color: colors.textSecondary }}>{heading.toUpperCase()}</Text>
      {(expanded ? rows : rows.slice(0, 3)).map((row, i) => (
        <View key={row.title + row.when + i} style={{ borderLeftWidth: 3, borderLeftColor: colors.accent, paddingLeft: 11, gap: 3 }}>
          <Text style={{ fontSize: 12, fontWeight: "600", color: colors.textSecondary }}>{row.when}</Text>
          <Text style={{ fontSize: highlighted && i === 0 ? 19 : 16, fontWeight: "700", color: colors.text }}>{row.title}</Text>
          <Text style={{ fontSize: 13, color: colors.textSecondary }}>{row.detail}</Text>
        </View>
      ))}
      {rows.length > 3 && <Pressable accessibilityRole="button" accessibilityState={{ expanded }} onPress={() => setExpanded(!expanded)} hitSlop={8}>
        <Text style={{ color: colors.text }}>{expanded ? "Show less" : (rows.length - 3) + " more forecast events"}</Text>
      </Pressable>}
    </View>
  );
}
