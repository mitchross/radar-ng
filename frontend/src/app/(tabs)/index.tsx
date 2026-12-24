/**
 * Cumulus Home screen, Editorial Light design.
 * Warm paper background, display serif headers, Simple/Advanced layout gating.
 */
import { useCallback, useMemo, useState } from "react";
import { ScrollView, View, Text, StyleSheet, Pressable, RefreshControl } from "react-native";
import { LinearGradient } from "expo-linear-gradient";
import { ScreenBackground } from "../../components/ui/ScreenBackground";
import { SafeAreaView } from "react-native-safe-area-context";
import { useRouter } from "expo-router";
import { useQueryClient } from "@tanstack/react-query";
import { useForecast, useForecastComparison } from "../../hooks/useForecast";
import { useMarine, useTides } from "../../hooks/useMarine";
import { useAltitude } from "../../hooks/useWindyExtras";
import { formatAltitudeFt } from "../../../../web/src/shared/windyExtras";
import { buildDayDetail } from "../../../../web/src/shared/dayDetail";
import { wallClock } from "../../../../web/src/shared/forecastTime";
import {
  COMPARE_LOADING,
  COMPARE_UNAVAILABLE,
  FORECAST_MODELS,
  FORECAST_SOURCE_TITLE,
  MODEL_GUIDE,
  MODEL_GUIDE_LINK,
  compareHeader,
  forecastAgreement,
  forecastModelCaption,
  forecastModelSpec,
} from "../../../../web/src/shared/forecastModels";
import {
  compassDirection,
  formatTideTime,
  normalizeTideCurve,
  seaStateLabel,
} from "../../../../web/src/shared/marine";
import { useAlerts } from "../../hooks/useAlerts";
import { useRadarNowcast } from "../../hooks/useRadarNowcast";
import { useActiveLocation } from "../../hooks/useActiveLocation";
import { getAlertDisplayEnd } from "../../lib/alertLifecycle";
import { runOnlineRefresh } from "../../lib/queryLifecycle";
import { DEFAULT_PLACE, useWeatherStore } from "../../stores/useWeatherStore";
import { CONDITION_HEADLINES, conditionGradient, getCumulusCondition, getIconKind } from "../../lib/cumulusTheme";
import { displayTemperature, formatDegrees } from "../../lib/temperature";
import {
  dailyView,
  hourlyView,
  isNightAt,
  nextHourBanner,
  precipitationNext24h,
  sunTimesFor,
  weekRange,
} from "../../lib/forecastView";
import { getForecastScreenState } from "../../lib/weatherPresentation";
import { winterStart } from "../../lib/rainAlerts";
import {
  ScreenState,
  SectionLabel,
  SegmentedControl,
} from "../../components/ui/WeatherClearUI";
import { useWeatherClearTheme } from "../../theme/WeatherClearThemeProvider";
import type { WeatherClearTheme } from "../../theme/weatherClearTheme";
import WeatherIcon from "../../components/weather/WeatherIcon";
import { RadarMiniMap } from "../../components/home/RadarMiniMap";
import { LocationPermissionCard } from "../../components/home/LocationPermissionCard";
import { RainAlertButton } from "../../components/home/RainAlertButton";
import { requestDeviceLocation } from "../../hooks/useLocation";
import { ConditionTiles } from "../../components/home/ConditionTiles";
import { AiBriefingCard } from "../../components/home/AiBriefingCard";
import { WeatherAhead } from "../../components/home/WeatherAhead";
import { IncomingStormCard } from "../../components/home/IncomingStormCard";
import { NiceDayCard } from "../../components/home/NiceDayCard";
import { CountdownCard } from "../../components/home/CountdownCard";
import { WhiteChristmasCard } from "../../components/home/WhiteChristmasCard";
import { SkyTonightCard } from "../../components/home/SkyTonightCard";
import { SnowSpotCard } from "../../components/home/SnowSpotCard";
import { useNormals } from "../../hooks/useNormals";
import { normalsLine } from "../../lib/tempNormal";
import { useBriefing } from "../../hooks/useBriefing";
import { hourlyPrecipitation } from "../../lib/conditions";
import { useAirQualityNow } from "../../hooks/useAirQualityNow";
import { readingColumnStyle } from "../../lib/tabletLayout";

export default function HomeScreen() {
  const router = useRouter();
  const { theme } = useWeatherClearTheme();
  const styles = useMemo(() => createStyles(theme), [theme]);
  const location = useActiveLocation();
  const airQuality = useAirQualityNow().data;
  const hasCoordinates = useWeatherStore((s) => s.latitude !== null);
  const temperatureUnit = useWeatherStore((s) => s.temperatureUnit);
  const viewMode = useWeatherStore((s) => s.viewMode);
  const setViewMode = useWeatherStore((s) => s.setViewMode);
  const showWeatherExtras = useWeatherStore((s) => s.showWeatherExtras);
  const forecastModel = useWeatherStore((s) => s.forecastModel);
  const setForecastModel = useWeatherStore((s) => s.setForecastModel);
  const [compareModelsOpen, setCompareModelsOpen] = useState(false);
  const [modelGuideOpen, setModelGuideOpen] = useState(false);
  const [expandedDayKey, setExpandedDayKey] = useState<string | null>(null);

  const {
    data: forecast,
    isLoading,
    isError,
    isFetching,
    refetch,
    dataUpdatedAt,
  } = useForecast();
  const {
    data: forecastComparison,
    isLoading: isComparisonLoading,
    isError: isComparisonError,
  } = useForecastComparison(compareModelsOpen);
  const { data: marine } = useMarine();
  const { data: tides } = useTides();
  const { data: altitude } = useAltitude();
  const [altitudeIndex, setAltitudeIndex] = useState(0);
  const { data: alertData, alertStatus } = useAlerts();
  const briefing = useBriefing(location.name);
  const { data: radarNowcast } = useRadarNowcast();
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  // Lower 48 only; hidden until the server has built the normals.
  const { data: normals } = useNormals(serverUrl, forecast?.latitude ?? 0, forecast?.longitude ?? 0, forecast?.daily.time[0]);
  const activeAlerts = alertData?.features ?? [];
  const visibleAlerts = activeAlerts.slice(0, 3);
  const queryClient = useQueryClient();
  const [refreshing, setRefreshing] = useState(false);

  const onRefresh = useCallback(async () => {
    await runOnlineRefresh(async () => {
      setRefreshing(true);
      try {
        await Promise.all([
          queryClient.refetchQueries({ queryKey: ["forecast"] }),
          queryClient.refetchQueries({ queryKey: ["alerts"] }),
        ]);
      } finally {
        setRefreshing(false);
      }
    });
  }, [queryClient]);

  const presentation = getForecastScreenState({
    data: forecast,
    isLoading,
    isError,
    isFetching,
  });

  // Device mode with no fix yet: the forecast query is simply waiting, not failing.
  if (!hasCoordinates) {
    return (
      <View style={styles.stateContainer}>
        <ScreenState
          kind="loading"
          title="Finding your location"
          message="Weather appears as soon as your position is known."
        />
      </View>
    );
  }

  if (presentation.kind === "error") {
    return (
      <View style={styles.stateContainer}>
        <ScreenState
          kind="error"
          title="Couldn’t load weather"
          message="The forecast service is unreachable right now."
          actionLabel="Try again"
          onAction={() => refetch()}
        />
      </View>
    );
  }

  if (presentation.kind === "loading" || !forecast) {
    return (
      <View style={styles.stateContainer}>
        <ScreenState
          kind="loading"
          title="Loading weather"
          message="Fetching the latest local forecast."
        />
      </View>
    );
  }

  const now = new Date();
  const forecastAgeMin = dataUpdatedAt > 0 ? Math.floor((now.getTime() - dataUpdatedAt) / 60_000) : 0;
  const { sunrise, sunset } = sunTimesFor(forecast.daily, now, forecast.utc_offset_seconds);
  const isNight = isNightAt(now, forecast.daily, forecast.utc_offset_seconds);

  const weatherCode = forecast.current.weather_code;
  const condition = getCumulusCondition(weatherCode, isNight);
  const iconKind = getIconKind(weatherCode, isNight);
  const gradient = conditionGradient(condition, theme.dark);

  // Every value may be missing; each renders as "—" rather than a stand-in.
  const temperature = (value: number | null | undefined) => displayTemperature(value, temperatureUnit);
  const temp = temperature(forecast.current.temperature_2m);
  const feels = temperature(forecast.current.apparent_temperature);
  const hi = temperature(forecast.daily.temperature_2m_max[0]);
  const lo = temperature(forecast.daily.temperature_2m_min[0]);
  const vsNormal = normalsLine(forecast.daily.temperature_2m_max[0], normals ?? null, temperatureUnit === "celsius");

  const conditionLabel = CONDITION_HEADLINES[condition];
  const locationLabel = location.label;
  const locationName = location.name;

  const rainBanner = nextHourBanner(radarNowcast, forecast.minutely_15, now.getTime(), forecast.utc_offset_seconds);
  // Snow, mix or ice starting this hour takes the banner; old servers send no class and keep rain.
  const winter = winterStart(radarNowcast, now.getTime());
  const nowcastBanner = winter
    ? {
        headline: winter.words,
        sub: winter.endAt
          ? `Lasts ~${Math.max(1, Math.round((winter.endAt - winter.startAt) / 60_000))} min \u00B7 from radar`
          : "From radar",
      }
    : rainBanner;

  const hourly = hourlyView(forecast, temperatureUnit, now.getTime());
  const precipTotal = precipitationNext24h(forecast, now.getTime());
  const precipTotalIn = precipTotal === null ? "\u2014" : `${precipTotal.toFixed(2)}"`;

  // `date` is a date-only string ("2026-07-03"); `new Date(date)` parses it as
  // UTC midnight, the previous day in US timezones, so parse it as local.
  const rawDaily = dailyView(forecast, temperatureUnit, now);
  const daily = rawDaily.map((d) => ({
    ...d,
    day: d.isToday
      ? "Today"
      : new Date(`${d.date}T00:00:00`).toLocaleDateString(
          [],
          rawDaily.length > 7 ? { weekday: "short", day: "numeric" } : { weekday: "short" },
        ),
    now: d.isToday ? temp : null,
  }));
  const activeModelSpec = forecastModelSpec(forecastModel);
  const comparisonModels = (forecastComparison?.models ?? []).filter((m) => m.available && m.forecast);
  const comparisonDays = comparisonModels[0]?.forecast?.daily.time.slice(0, 7) ?? [];
  const agreement = forecastAgreement(comparisonModels);
  const week = weekRange(daily);

  const precipHours = hourlyPrecipitation(forecast, now.getTime(), 24);
  const precipPeak = Math.max(0.05, ...precipHours.map((v) => v ?? 0));
  const mph = (v: number | null | undefined) => (v == null ? null : Math.round(v));
  const conditions = {
    uv: forecast.daily.uv_index_max?.[0] ?? null,
    windMph: mph(forecast.current.wind_speed_10m),
    gustMph: mph(forecast.current.wind_gusts_10m),
    windFromDeg: forecast.current.wind_direction_10m ?? null,
    humidity: mph(forecast.current.relative_humidity_2m),
    dew: temperature(forecast.current.dew_point_2m),
    dewF: forecast.current.dew_point_2m ?? null,
    pressureHPa: forecast.current.surface_pressure ?? null,
    rainTodayIn: forecast.daily.precipitation_sum?.[0] ?? null,
    rainTomorrowIn: forecast.daily.precipitation_sum?.[1] ?? null,
    rainNext: precipHours.slice(0, 12),
    feels,
    actual: temp,
    feelsF: forecast.current.apparent_temperature ?? null,
    actualF: forecast.current.temperature_2m ?? null,
    sunrise,
    sunset,
    now,
    pm25: airQuality?.pm25 ?? null,
    ozonePpb: airQuality?.ozonePpb ?? null,
  };

  const isAdv = viewMode === "advanced";

  return (
    <ScreenBackground
      accessibilityLabel="Current weather"
      colors={gradient}
      style={styles.container}
    >
      <SafeAreaView style={styles.flex} edges={["top"]}>
        <ScrollView
          contentInsetAdjustmentBehavior="automatic"
          showsVerticalScrollIndicator={false}
          contentContainerStyle={[styles.scroll, readingColumnStyle]}
          refreshControl={
            <RefreshControl
              refreshing={refreshing}
              onRefresh={onRefresh}
              tintColor={theme.colors.text}
              colors={[theme.colors.accent]}
            />
          }
        >
          {/* Top bar: location and toggle */}
          <View style={styles.topBar}>
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={`Choose weather location. Current location: ${locationLabel}`}
              onPress={() => router.push("/settings")}
              style={styles.locationContainer}
            >
              <View style={styles.locationRow}>
                <View style={styles.locationDot} />
                <Text style={styles.locationLabelText}>
                  {location.isDevice && !location.isFallback ? "MY LOCATION" : location.isFallback ? "DEFAULT LOCATION" : "LOCATION"}
                </Text>
              </View>
              <View style={styles.locationNameRow}>
                <Text
                  numberOfLines={1}
                  style={styles.locationNameText}
                >
                  {locationName}
                </Text>
                <Text style={styles.expandChevron}>{"\u25BE"}</Text>
              </View>
            </Pressable>

            <SegmentedControl
              accessibilityLabel="Forecast detail"
              options={[
                { label: "Simple", value: "simple" },
                { label: "Adv", value: "advanced" },
              ]}
              value={viewMode}
              onChange={setViewMode}
            />
          </View>
          {location.permission ? (
            <LocationPermissionCard
              kind={location.permission}
              fallbackName={DEFAULT_PLACE.name}
              onAllow={() => void requestDeviceLocation()}
              onChooseCity={() => router.push("/settings")}
            />
          ) : location.notice ? (
            <Text
              accessibilityRole={location.isFallback ? "alert" : undefined}
              style={styles.staleNotice}
            >
              {location.notice}
            </Text>
          ) : null}
          {presentation.stale ? (
            <Text accessibilityRole="alert" style={styles.staleNotice}>
              Showing the last available forecast
            </Text>
          ) : forecastAgeMin >= 30 ? (
            // A forecast restored from disk at cold start, shown while it refreshes.
            <Text style={styles.staleNotice}>
              Updated {formatAge(forecastAgeMin)} ago{isFetching ? " · refreshing" : ""}
            </Text>
          ) : null}

          {/* Active alerts (up to 3 clickable + overflow link) */}
          {visibleAlerts.length > 0 ? (
            <>
              {visibleAlerts.map((alert) => {
                const end = getAlertDisplayEnd(alert);
                if (end === null) return null;
                const endLabel = `${end.label} ${new Date(end.time).toLocaleString([], {
                  weekday: "short",
                  hour: "numeric",
                  minute: "2-digit",
                })}`;
                const dotColor =
                  alert.properties.severity === "Extreme"
                    ? theme.colors.destructive
                    : alert.properties.severity === "Moderate"
                      ? theme.colors.warning
                      : alert.properties.severity === "Minor"
                        ? theme.colors.rain
                        : theme.colors.accent;
                return (
                  <Pressable
                    key={alert.id || alert.properties.id}
                    accessibilityRole="button"
                    accessibilityLabel={`${alert.properties.event}. ${endLabel}. ${
                      alertStatus.kind === "current" ? "" : `${alertStatus.accessibilityLabel} `
                    }Open alert details`}
                    style={styles.alertCard}
                    onPress={() =>
                      router.push({
                        pathname: "/alert/[id]",
                        params: { id: alert.properties.id || alert.id },
                      })
                    }
                  >
                    <View style={[styles.alertIndicatorDot, { backgroundColor: dotColor }]} />
                    <View style={{ flex: 1 }}>
                      <Text style={styles.alertTitle}>{alert.properties.event}</Text>
                      <Text style={styles.alertSub} numberOfLines={1}>
                        {endLabel}
                        {alertStatus.kind === "current" ? "" : ` · ${alertStatus.label}`}
                      </Text>
                    </View>
                    <Text style={styles.chevron}>{"\u203A"}</Text>
                  </Pressable>
                );
              })}
              {activeAlerts.length > 3 ? (
                <Pressable
                  accessibilityRole="button"
                  accessibilityLabel={`View all ${activeAlerts.length} active weather alerts`}
                  style={[styles.alertCard, { paddingVertical: 10 }]}
                  onPress={() => router.push("/alerts")}
                >
                  <View style={{ flex: 1 }}>
                    <Text style={styles.alertSub}>+{activeAlerts.length - 3} more active alerts</Text>
                  </View>
                  <Text style={styles.chevron}>{"\u203A"}</Text>
                </Pressable>
              ) : null}
            </>
          ) : alertStatus.kind !== "current" ? (
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={`${alertStatus.accessibilityLabel} Open weather alerts`}
              style={styles.alertCard}
              onPress={() => router.push("/alerts")}
            >
              <View style={styles.alertIndicatorDot} />
              <View style={{ flex: 1 }}>
                <Text accessibilityRole="alert" style={styles.alertTitle}>
                  Alert status {alertStatus.kind === "offline"
                    ? "offline"
                    : alertStatus.kind === "stale"
                      ? "stale"
                      : alertStatus.kind === "checking"
                        ? "checking"
                        : "unavailable"}
                </Text>
                <Text style={styles.alertSub} numberOfLines={2}>
                  {alertStatus.accessibilityLabel}
                </Text>
              </View>
              <Text style={styles.chevron}>{"\u203A"}</Text>
            </Pressable>
          ) : null}

          <WeatherAhead forecast={forecast} />

          {/* Hero section */}
          <View style={styles.hero}>
            <View style={styles.heroIcon}>
              <WeatherIcon kind={iconKind} size={76} time={isNight ? "night" : "day"} />
            </View>
            <Text style={styles.heroCondition}>{conditionLabel}</Text>
            <View style={styles.heroTempRow}>
              <Text
                testID="current-temperature"
                accessibilityLabel={temp === null ? "Temperature unavailable" : `${temp} degrees ${temperatureUnit}`}
                style={styles.heroTemp}
              >
                {temp ?? "\u2014"}
              </Text>
              {temp !== null ? <Text style={styles.heroDeg}>{"\u00B0"}</Text> : null}
            </View>
            <Text style={styles.heroMeta}>
              Feels {formatDegrees(feels)}   {"\u00B7"}   H {formatDegrees(hi)}   L {formatDegrees(lo)}
            </Text>
            {vsNormal ? (
              <Text testID="normals-line" style={styles.heroMeta}>
                {vsNormal}
              </Text>
            ) : null}
          </View>

          <AiBriefingCard briefing={briefing} />
          <IncomingStormCard />

          {/* Nowcast banner */}
          {nowcastBanner ? (
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={`${nowcastBanner.headline}. ${nowcastBanner.sub}`}
              style={styles.nowcastBanner}
              onPress={() => router.push("/nowcast")}
            >
              <View style={styles.nowcastIcon}>
                <WeatherIcon kind="rain" size={24} />
              </View>
              <View style={{ flex: 1 }}>
                <Text style={styles.nowcastHeadline}>{nowcastBanner.headline}</Text>
                <Text style={styles.nowcastSub}>{nowcastBanner.sub}</Text>
              </View>
              <RainAlertButton />
            </Pressable>
          ) : null}

          <SnowSpotCard forecast={forecast} nowMs={now.getTime()} />

          {/* Hourly strip */}
          <View style={styles.sectionWrap}>
            <SectionLabel>HOURLY</SectionLabel>
          </View>
          <ScrollView
            horizontal
            showsHorizontalScrollIndicator={false}
            contentContainerStyle={styles.hourlyStrip}
          >
            {hourly.map((h, i) => (
              <View
                key={i}
                accessible
                accessibilityLabel={`${h.isNow ? "Now" : h.label}, ${
                  h.temp === null ? "temperature unavailable" : `${h.temp} degrees`
                }, ${h.chance === null ? "precipitation chance unavailable" : `${h.chance} percent chance of precipitation`}`}
                style={[styles.hourlyCell, h.isNow ? styles.hourlyCellNow : null]}
              >
                <Text style={[styles.hourlyTime, h.isNow ? styles.hourlyTimeNow : null]}>
                  {h.label}
                </Text>
                <View style={{ marginVertical: 6 }}>
                  <WeatherIcon kind={h.icon} size={22} time={h.night ? "night" : "day"} />
                </View>
                <Text style={styles.hourlyTemp}>{formatDegrees(h.temp)}</Text>
              </View>
            ))}
          </ScrollView>
          {showWeatherExtras ? <NiceDayCard forecast={forecast} nowMs={now.getTime()} /> : null}

          {/* 24h precip chart */}
          <View style={styles.sectionWrap}>
            <SectionLabel trailing={precipTotalIn}>PRECIPITATION · NEXT 24H</SectionLabel>
          </View>
          <View
            accessible
            accessibilityLabel={
              precipTotal === null
                ? "Precipitation over the next 24 hours unavailable."
                : `${precipTotal.toFixed(2)} inches of precipitation expected over the next 24 hours. Bars show each hour's amount.`
            }
            style={styles.card}
          >
            <View style={styles.precipChart}>
              {precipHours.map((amount, i) => {
                // Bars are each hour's amount, scaled to the wettest hour; dry or
                // unknown hours are a faint stub. (The self-hosted Open-Meteo has
                // no precipitation probability, so amounts are what we can show.)
                const barH = amount ? Math.max(3, (amount / precipPeak) * 42) : 2;
                return (
                  <View key={i} style={styles.precipBarSlot}>
                    <View style={[styles.precipBar, { height: barH, opacity: amount ? 1 : 0.25 }]} />
                  </View>
                );
              })}
            </View>
            <View style={styles.precipAxis}>
              <Text style={styles.axisLabel}>NOW</Text>
              <Text style={styles.axisLabel}>+12H</Text>
              <Text style={styles.axisLabel}>+24H</Text>
            </View>
          </View>

          {/* Forecast model switcher & comparison */}
          <View style={[styles.sectionWrap, styles.modelHeaderRow]}>
            <SectionLabel>{FORECAST_SOURCE_TITLE}</SectionLabel>
            <View style={styles.modelActions}>
            <Pressable
              onPress={() => setModelGuideOpen((open) => !open)}
              style={styles.guideLink}
              accessibilityRole="button"
              accessibilityState={{ expanded: modelGuideOpen }}
              accessibilityLabel="Which forecast should I pick?"
            >
              <Text style={styles.guideLinkText}>{MODEL_GUIDE_LINK}</Text>
            </Pressable>
            <Pressable
              onPress={() => setCompareModelsOpen((open) => !open)}
              style={[styles.compareToggle, compareModelsOpen ? styles.compareToggleActive : null]}
              accessibilityRole="button"
              accessibilityLabel={compareModelsOpen ? "Hide model comparison" : "Compare forecast models"}
            >
              <Text style={[styles.compareToggleText, compareModelsOpen ? styles.compareToggleTextActive : null]}>
                {compareModelsOpen ? "Hide compare" : "Compare"}
              </Text>
            </Pressable>
            </View>
          </View>
          <View style={styles.card}>
            {modelGuideOpen ? (
              <View style={styles.guideBox}>
                {MODEL_GUIDE.map((line) => (
                  <Text key={line} style={styles.guideLine}>{`\u2022 ${line}`}</Text>
                ))}
              </View>
            ) : null}
            <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.modelPillRow}>
              {FORECAST_MODELS.map((m) => {
                const selected = m.id === forecastModel;
                return (
                  <Pressable
                    key={m.id}
                    onPress={() => setForecastModel(m.id)}
                    style={[styles.modelPill, selected ? styles.modelPillActive : null]}
                    accessibilityRole="radio"
                    accessibilityState={{ selected }}
                    accessibilityHint={`${m.technical} model`}
                  >
                    <Text style={[styles.modelPillText, selected ? styles.modelPillTextActive : null]}>
                      {m.label}
                    </Text>
                  </Pressable>
                );
              })}
            </ScrollView>
            <Text style={styles.modelBest}>{activeModelSpec.bestFor}</Text>
            <Text style={styles.modelCaption}>{forecastModelCaption(activeModelSpec)}</Text>
            {compareModelsOpen ? (
              <View style={styles.compareBox}>
                {isComparisonLoading ? (
                  <Text style={styles.compareEmpty}>{COMPARE_LOADING}</Text>
                ) : isComparisonError || comparisonModels.length === 0 ? (
                  <Text style={styles.compareEmpty}>{COMPARE_UNAVAILABLE}</Text>
                ) : (
                  <>
                  {agreement ? (
                    <Text style={[styles.compareAgree, agreement.agree ? null : styles.compareDisagree]}>{agreement.text}</Text>
                  ) : null}
                  <ScrollView horizontal showsHorizontalScrollIndicator={false}>
                    <View>
                      <View style={[styles.compareRow, styles.compareHeaderRow]}>
                        <Text style={[styles.compareDayCell, styles.compareHeaderText]}>Day</Text>
                        {comparisonModels.map((m) => {
                          const header = compareHeader(m.id, m.label, m.resolution_km);
                          return (
                            <View key={m.id} style={styles.compareCell}>
                              <Text style={styles.compareHeaderText}>{header.name}</Text>
                              <Text style={styles.compareSubText}>{header.detail}</Text>
                            </View>
                          );
                        })}
                      </View>
                      {comparisonDays.map((dateStr, idx) => {
                        const label =
                          idx === 0
                            ? "Today"
                            : new Date(`${dateStr}T00:00:00`).toLocaleDateString([], {
                                weekday: "short",
                                day: "numeric",
                              });
                        return (
                          <View key={dateStr} style={styles.compareRow}>
                            <Text style={styles.compareDayCell}>{label}</Text>
                            {comparisonModels.map((m) => {
                              const dIdx = m.forecast!.daily.time.indexOf(dateStr);
                              if (dIdx < 0) {
                                return (
                                  <View key={m.id} style={styles.compareCell}>
                                    <Text style={styles.compareMuted}>—</Text>
                                  </View>
                                );
                              }
                              const hiVal = displayTemperature(m.forecast!.daily.temperature_2m_max[dIdx], temperatureUnit);
                              const loVal = displayTemperature(m.forecast!.daily.temperature_2m_min[dIdx], temperatureUnit);
                              const rainVal = m.forecast!.daily.precipitation_sum[dIdx] ?? 0;
                              return (
                                <View key={m.id} style={styles.compareCell}>
                                  <Text style={styles.compareTempText}>
                                    {formatDegrees(hiVal)}/{formatDegrees(loVal)}
                                  </Text>
                                  {rainVal >= 0.05 ? (
                                    <Text style={styles.compareRainText}>{`${rainVal.toFixed(1)}″`}</Text>
                                  ) : null}
                                </View>
                              );
                            })}
                          </View>
                        );
                      })}
                    </View>
                  </ScrollView>
                  </>
                )}
              </View>
            ) : null}
          </View>

          {/* Extended daily forecast (up to 15 days) */}
          <View style={styles.sectionWrap}>
            <SectionLabel>{`${daily.length}-DAY FORECAST`}</SectionLabel>
          </View>
          <View style={[styles.card, { padding: 0, overflow: "hidden" }]}>
            {daily.map((d, i) => {
              // Days with a missing high or low get no bar rather than a fake range.
              const hasRange = week !== null && d.lo !== null && d.hi !== null;
              const range = week ? week.hi - week.lo || 1 : 1;
              const leftPct = hasRange ? (((d.lo as number) - week!.lo) / range) * 100 : 0;
              const widthPct = hasRange ? (((d.hi as number) - (d.lo as number)) / range) * 100 : 0;
              const nowPct = week && d.now != null ? ((d.now - week.lo) / range) * 100 : 0;
              const dayKey = `${locationName}:${forecastModel}:${d.date}`;
              const expanded = expandedDayKey === dayKey;
              const detail = expanded
                ? buildDayDetail(forecast, i, {
                    celsius: temperatureUnit === "celsius",
                    nowDateKey: wallClock(now.getTime(), forecast.utc_offset_seconds).dateKey,
                    nowHour: wallClock(now.getTime(), forecast.utc_offset_seconds).hour,
                  })
                : null;
              const precipStat = detail
                ? detail.snowIn >= 0.05
                  ? { label: "SNOW", value: `${detail.snowIn.toFixed(1)}"${detail.precipProbMax != null ? ` · ${detail.precipProbMax}%` : ""}` }
                  : detail.precipIn >= 0.01
                    ? { label: "PRECIP", value: `${detail.precipIn.toFixed(2)}"${detail.precipProbMax != null ? ` · ${detail.precipProbMax}%` : ""}` }
                    : { label: "PRECIP", value: `None${detail.precipProbMax != null ? ` · ${detail.precipProbMax}%` : ""}` }
                : null;
              const windText =
                detail?.windMaxMph == null
                  ? "—"
                  : `${detail.windMaxMph} mph${detail.gustMaxMph != null && detail.gustMaxMph > detail.windMaxMph + 3 ? ` · gusts ${detail.gustMaxMph}` : ""}`;
              const feelsText =
                detail?.feelsLo == null || detail?.feelsHi == null
                  ? "—"
                  : `${formatDegrees(detail.feelsLo)}–${formatDegrees(detail.feelsHi)}`;
              const sunText =
                detail?.sunriseLabel && detail?.sunsetLabel
                  ? `${detail.sunriseLabel} – ${detail.sunsetLabel}`
                  : "—";
              return (
                <View key={d.date} style={i > 0 ? styles.dailyRowBorder : null}>
                  <Pressable
                    onPress={() => setExpandedDayKey((cur) => (cur === dayKey ? null : dayKey))}
                    style={({ pressed }) => [styles.dailyRow, pressed ? { opacity: 0.72 } : null]}
                    accessibilityRole="button"
                    accessibilityState={{ expanded }}
                    accessibilityLabel={`${d.day}, low ${d.lo === null ? "unavailable" : `${d.lo} degrees`}, high ${
                      d.hi === null ? "unavailable" : `${d.hi} degrees`
                    }, ${d.chance === null ? "precipitation chance unavailable" : `${d.chance} percent chance of precipitation`}`}
                  >
                    <Text style={[styles.dailyDay, d.day === "Today" ? styles.dailyDayToday : null]}>
                      {d.day}
                    </Text>
                    <View style={{ width: 24, alignItems: "center" }}>
                      <WeatherIcon kind={d.icon} size={21} />
                    </View>
                    <Text style={styles.dailyLo}>{formatDegrees(d.lo)}</Text>
                    <View style={styles.dailyBarTrack}>
                      {hasRange ? (
                        <LinearGradient
                          colors={["#6db4d8", "#f0c34e", "#df6a3c"]}
                          start={{ x: 0, y: 0 }}
                          end={{ x: 1, y: 0 }}
                          style={{
                            position: "absolute",
                            left: `${leftPct}%`,
                            width: `${widthPct}%`,
                            height: "100%",
                            borderRadius: 3,
                          }}
                        />
                      ) : null}
                      {d.now != null ? (
                        <View
                          style={[
                            styles.dailyNowDot,
                            { left: `${nowPct}%` },
                          ]}
                        />
                      ) : null}
                    </View>
                    <Text style={styles.dailyHi}>{formatDegrees(d.hi)}</Text>
                    <Text style={styles.dailyChev}>{expanded ? "\u2304" : "\u203A"}</Text>
                  </Pressable>
                  {detail ? (
                    <View style={styles.dayDetail}>
                      <Text style={styles.dayDetailHead}>
                        <Text style={styles.dayDetailCond}>{detail.conditionLabel}</Text>
                        {` · ${detail.summary}`}
                      </Text>
                      <View style={styles.dayDetailStats}>
                        {precipStat ? (
                          <View style={styles.dayStat}>
                            <Text style={styles.dayStatLabel}>{precipStat.label}</Text>
                            <Text style={styles.dayStatValue}>{precipStat.value}</Text>
                          </View>
                        ) : null}
                        <View style={styles.dayStat}>
                          <Text style={styles.dayStatLabel}>WIND</Text>
                          <Text style={styles.dayStatValue}>{windText}</Text>
                        </View>
                        <View style={styles.dayStat}>
                          <Text style={styles.dayStatLabel}>FEELS</Text>
                          <Text style={styles.dayStatValue}>{feelsText}</Text>
                        </View>
                        <View style={styles.dayStat}>
                          <Text style={styles.dayStatLabel}>SUN</Text>
                          <Text style={styles.dayStatValue}>{sunText}</Text>
                        </View>
                        {viewMode === "advanced" && detail.humidityAvg != null ? (
                          <View style={styles.dayStat}>
                            <Text style={styles.dayStatLabel}>HUMIDITY</Text>
                            <Text style={styles.dayStatValue}>{`${detail.humidityAvg}%`}</Text>
                          </View>
                        ) : null}
                        {viewMode === "advanced" && detail.cloudAvg != null ? (
                          <View style={styles.dayStat}>
                            <Text style={styles.dayStatLabel}>CLOUDS</Text>
                            <Text style={styles.dayStatValue}>{`${detail.cloudAvg}%`}</Text>
                          </View>
                        ) : null}
                        {viewMode === "advanced" && detail.uvMax != null ? (
                          <View style={styles.dayStat}>
                            <Text style={styles.dayStatLabel}>UV MAX</Text>
                            <Text style={styles.dayStatValue}>{String(detail.uvMax)}</Text>
                          </View>
                        ) : null}
                      </View>
                      {detail.hours.length > 0 ? (
                        <ScrollView
                          horizontal
                          showsHorizontalScrollIndicator={false}
                          contentContainerStyle={styles.dayHoursRow}
                        >
                          {detail.hours.map((h) => (
                            <View key={h.time} style={styles.dayHour}>
                              <Text style={styles.dayHourLabel}>{h.hourLabel}</Text>
                              <WeatherIcon kind={getIconKind(h.weatherCode, h.isNight)} size={18} />
                              <Text style={styles.dayHourTemp}>{formatDegrees(h.temp)}</Text>
                              {h.snowIn >= 0.05 ? (
                                <Text style={styles.dayHourAmt}>{`${h.snowIn.toFixed(1)}"`}</Text>
                              ) : h.precipIn >= 0.02 ? (
                                <Text style={styles.dayHourAmt}>{`${h.precipIn.toFixed(2)}"`}</Text>
                              ) : null}
                            </View>
                          ))}
                        </ScrollView>
                      ) : null}
                    </View>
                  ) : null}
                </View>
              );
            })}
          </View>
          {showWeatherExtras ? (
            <>
              <CountdownCard forecast={forecast} nowMs={now.getTime()} />
              <WhiteChristmasCard forecast={forecast} nowMs={now.getTime()} />
              <SkyTonightCard forecast={forecast} nowMs={now.getTime()} />
            </>
          ) : null}

          {/* Waves & Tides (auto-shown for coastal / marine locations) */}
          {(marine?.available && marine.marine?.current) || (tides?.available && tides.station) ? (
            <>
              <View style={styles.sectionWrap}>
                <SectionLabel>WAVES &amp; TIDES</SectionLabel>
              </View>
              <View style={styles.card}>
                {marine?.available && marine.marine?.current ? (
                  <View style={styles.marineGrid}>
                    <View style={styles.marineTile}>
                      <Text style={styles.marineLabel}>WAVES</Text>
                      <Text style={styles.marineValue}>
                        {marine.marine.current.wave_height == null
                          ? "—"
                          : `${marine.marine.current.wave_height.toFixed(1)} ft`}
                      </Text>
                      <Text style={styles.marineSub}>
                        {`${seaStateLabel(marine.marine.current.wave_height)} · ${compassDirection(marine.marine.current.wave_direction)}`}
                      </Text>
                    </View>
                    <View style={styles.marineTile}>
                      <Text style={styles.marineLabel}>PERIOD</Text>
                      <Text style={styles.marineValue}>
                        {marine.marine.current.wave_period == null
                          ? "—"
                          : `${Math.round(marine.marine.current.wave_period)} s`}
                      </Text>
                      <Text style={styles.marineSub}>
                        {marine.marine.current.swell_wave_height == null
                          ? "—"
                          : `Swell ${marine.marine.current.swell_wave_height.toFixed(1)} ft`}
                      </Text>
                    </View>
                    <View style={styles.marineTile}>
                      <Text style={styles.marineLabel}>SEA TEMP</Text>
                      <Text style={styles.marineValue}>
                        {marine.marine.current.sea_surface_temperature == null
                          ? "—"
                          : `${Math.round(marine.marine.current.sea_surface_temperature)}°F`}
                      </Text>
                      <Text style={styles.marineSub}>
                        {marine.marine.current.wind_wave_height == null
                          ? "—"
                          : `Wind wave ${marine.marine.current.wind_wave_height.toFixed(1)} ft`}
                      </Text>
                    </View>
                  </View>
                ) : null}
                {tides?.available && tides.station ? (
                  <View style={marine?.available ? styles.tideSection : null}>
                    <Text style={styles.tideStationText}>
                      {`${tides.station.name}${tides.station.state ? `, ${tides.station.state}` : ""} · ${Math.round(tides.station.distance_km)} km`}
                    </Text>
                    {tides.hourly.length >= 2 ? (
                      <View style={styles.tideBars}>
                        {normalizeTideCurve(tides.hourly, 24).map((p, idx) => (
                          <View
                            key={idx}
                            style={[styles.tideBar, { height: `${Math.max(12, Math.round(p.y * 100))}%` }]}
                          />
                        ))}
                      </View>
                    ) : null}
                    {tides.hilo.slice(0, 6).map((p, idx) => (
                      <View key={`${p.time}-${idx}`} style={[styles.tideRow, idx > 0 ? styles.tideRowBorder : null]}>
                        <Text style={styles.tideKind}>{p.type === "H" ? "High" : "Low"}</Text>
                        <Text style={styles.tideTime}>{formatTideTime(p.time)}</Text>
                        <Text style={styles.tideHeight}>{`${p.height_ft.toFixed(1)} ft`}</Text>
                      </View>
                    ))}
                  </View>
                ) : null}
              </View>
            </>
          ) : null}

          {/* Altitude / pressure levels */}
          {altitude?.levels?.length ? (() => {
            const safeIdx = Math.min(altitudeIndex, altitude.levels.length - 1);
            const curAlt = altitude.levels[safeIdx];
            return (
              <>
                <View style={styles.sectionWrap}>
                  <SectionLabel>{`ALTITUDE · ${curAlt.label.toUpperCase()} (${formatAltitudeFt(curAlt.altitude_ft).toUpperCase()})`}</SectionLabel>
                </View>
                <View style={styles.card}>
                  <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.modelPillRow}>
                    {altitude.levels.map((lv, idx) => {
                      const selected = idx === safeIdx;
                      return (
                        <Pressable
                          key={lv.id}
                          onPress={() => setAltitudeIndex(idx)}
                          style={[styles.modelPill, selected ? styles.modelPillActive : null]}
                          accessibilityRole="radio"
                          accessibilityState={{ selected }}
                        >
                          <Text style={[styles.modelPillText, selected ? styles.modelPillTextActive : null]}>
                            {lv.label}
                          </Text>
                        </Pressable>
                      );
                    })}
                  </ScrollView>
                  <View style={[styles.marineGrid, { marginTop: 10 }]}>
                    <View style={styles.marineTile}>
                      <Text style={styles.marineLabel}>TEMP</Text>
                      <Text style={styles.marineValue}>
                        {formatDegrees(displayTemperature(curAlt.temp_f, temperatureUnit))}
                      </Text>
                      <Text style={styles.marineSub}>{`${curAlt.pressure_hpa} hPa`}</Text>
                    </View>
                    <View style={styles.marineTile}>
                      <Text style={styles.marineLabel}>WIND</Text>
                      <Text style={styles.marineValue}>
                        {curAlt.wind_mph == null ? "—" : `${Math.round(curAlt.wind_mph)} mph`}
                      </Text>
                      <Text style={styles.marineSub}>
                        {`${compassDirection(curAlt.wind_dir)} · ${formatAltitudeFt(curAlt.altitude_ft)}`}
                      </Text>
                    </View>
                  </View>
                </View>
              </>
            );
          })() : null}

          {/* Mini radar map */}
          <RadarMiniMap />

          {/* Advanced mode: condition tiles and daylight */}
          {isAdv ? (
            <>
              <View style={styles.sectionWrap}>
                <SectionLabel>CONDITIONS</SectionLabel>
              </View>
              <ConditionTiles {...conditions} />
            </>
          ) : null}

          <View style={{ height: 100 }} />
        </ScrollView>
      </SafeAreaView>
    </ScreenBackground>
  );
}

// ───────── helpers

function formatAge(minutes: number): string {
  if (minutes < 90) return `${minutes} min`;
  const hours = Math.round(minutes / 60);
  return `${hours} hr`;
}

function createStyles(theme: WeatherClearTheme) {
  const cumulus = {
    background: theme.colors.canvas,
    accent: theme.colors.accent,
    alert: theme.colors.destructive,
    rain: theme.colors.rain,
    ink: theme.colors.text,
    inkDim: theme.colors.textSecondary,
    inkMuted: theme.colors.textMuted,
    inkFaint: theme.colors.textFaint,
  };
  const cumulusFonts = {
    display: theme.typography.display,
    ui: theme.typography.ui,
  };

  return StyleSheet.create({
  container: { flex: 1 },
  flex: { flex: 1 },
  scroll: { paddingBottom: 32 },
  stateContainer: { flex: 1, backgroundColor: theme.colors.canvas },
  errorContainer: { flex: 1, backgroundColor: cumulus.background },
  loadingContainer: { flex: 1, backgroundColor: cumulus.background },
  loading: {
    color: cumulus.inkDim,
    fontSize: 16,
    textAlign: "center",
    marginTop: 120,
    fontFamily: cumulusFonts.ui,
  },
  center: { alignItems: "center", justifyContent: "center", paddingHorizontal: 32 },
  errorTitle: {
    color: cumulus.ink,
    fontSize: 20,
    fontWeight: "700",
    textAlign: "center",
    marginBottom: 8,
    fontFamily: cumulusFonts.ui,
  },
  errorBody: {
    color: cumulus.inkDim,
    fontSize: 14,
    textAlign: "center",
    marginBottom: 20,
    fontFamily: cumulusFonts.ui,
  },
  retryBtn: {
    backgroundColor: theme.colors.surfaceMuted,
    borderWidth: 1,
    borderColor: theme.colors.divider,
    paddingVertical: 12,
    paddingHorizontal: 28,
    borderRadius: 14,
  },
  retryText: { color: cumulus.ink, fontSize: 15, fontWeight: "600", fontFamily: cumulusFonts.ui },

  // Top Bar Location + Toggle
  topBar: {
    paddingHorizontal: 24,
    paddingTop: 16,
    paddingBottom: 8,
    flexDirection: "row",
    alignItems: "flex-start",
    justifyContent: "space-between",
  },
  locationContainer: {
    flex: 1,
    minWidth: 0,
    maxWidth: "68%",
    flexDirection: "column",
  },
  staleNotice: {
    paddingHorizontal: 24,
    paddingTop: 4,
    color: theme.colors.warning,
    fontFamily: theme.typography.uiSemibold,
    fontSize: 11,
  },
  locationRow: {
    flexDirection: "row",
    alignItems: "center",
  },
  locationDot: {
    width: 8,
    height: 8,
    borderRadius: 4,
    backgroundColor: cumulus.accent,
    marginRight: 8,
  },
  locationLabelText: {
    fontFamily: cumulusFonts.ui,
    fontSize: 11,
    fontWeight: "700",
    color: cumulus.inkDim,
    letterSpacing: 1.6,
  },
  locationNameRow: {
    flexDirection: "row",
    alignItems: "center",
    marginTop: 4,
  },
  locationNameText: {
    flexShrink: 1,
    fontFamily: cumulusFonts.display,
    fontSize: 29,
    fontWeight: "500",
    color: cumulus.ink,
    letterSpacing: -0.2,
  },
  expandChevron: {
    fontSize: 16,
    color: theme.colors.textFaint,
    marginLeft: 4,
    marginTop: 4,
  },

  toggleContainer: {
    flexDirection: "row",
    backgroundColor: theme.colors.surfaceMuted,
    borderRadius: 11,
    padding: 3,
    alignItems: "center",
  },
  toggleBtn: {
    paddingVertical: 5,
    paddingHorizontal: 9,
    borderRadius: 8,
  },
  toggleBtnActive: {
    backgroundColor: cumulus.accent,
  },
  toggleBtnText: {
    fontFamily: cumulusFonts.ui,
    fontSize: 10,
    fontWeight: "700",
    color: cumulus.inkMuted,
  },
  toggleBtnTextActive: {
    color: "#ffffff",
  },

  // Hero
  hero: {
    paddingHorizontal: 24,
    paddingTop: 12,
    paddingBottom: 16,
    position: "relative",
    minHeight: 168,
  },
  heroIcon: { position: "absolute", right: 24, top: 4, opacity: 0.95 },
  heroCondition: {
    color: cumulus.inkDim,
    fontSize: 19,
    fontFamily: cumulusFonts.display,
    fontStyle: "italic",
  },
  heroTempRow: { flexDirection: "row", alignItems: "flex-start", marginTop: 8 },
  heroTemp: {
    color: cumulus.ink,
    fontSize: 104,
    lineHeight: 104,
    fontWeight: "300",
    fontFamily: cumulusFonts.display,
    letterSpacing: -3,
  },
  heroDeg: {
    color: cumulus.ink,
    fontSize: 48,
    fontWeight: "300",
    fontFamily: cumulusFonts.display,
    marginTop: 4,
    opacity: 0.85,
  },
  heroMeta: {
    color: cumulus.inkMuted,
    fontSize: 12,
    fontWeight: "600",
    marginTop: 14,
    fontFamily: cumulusFonts.ui,
  },

  // Nowcast
  nowcastBanner: {
    marginHorizontal: 16,
    marginTop: 12,
    padding: 14,
    borderRadius: 20,
    backgroundColor: theme.colors.surface,
    borderWidth: 1,
    borderColor: theme.colors.border,
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    boxShadow: theme.dark
      ? "0 4px 12px rgba(0,0,0,0.28)"
      : "0 4px 12px rgba(60,50,40,0.08)",
  },
  nowcastIcon: {
    width: 34,
    height: 34,
    borderRadius: 10,
    backgroundColor: theme.colors.accentSoft,
    alignItems: "center",
    justifyContent: "center",
  },
  nowcastHeadline: { color: cumulus.ink, fontSize: 14, fontWeight: "600", fontFamily: cumulusFonts.ui },
  nowcastSub: { color: cumulus.inkDim, fontSize: 12, marginTop: 1, fontFamily: cumulusFonts.ui },

  // Alerts card
  alertCard: {
    marginHorizontal: 16,
    marginTop: 10,
    padding: 14,
    borderRadius: 20,
    backgroundColor: theme.dark
      ? "rgba(228,125,125,0.16)"
      : "rgba(223,106,106,0.12)",
    borderWidth: 1,
    borderColor: theme.dark
      ? "rgba(228,125,125,0.36)"
      : "rgba(223,106,106,0.3)",
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
  },
  alertIndicatorDot: { width: 8, height: 8, borderRadius: 4, backgroundColor: cumulus.alert },
  alertTitle: { color: cumulus.alert, fontSize: 14, fontWeight: "700", fontFamily: cumulusFonts.ui },
  alertSub: { color: cumulus.inkDim, fontSize: 12, marginTop: 1, fontFamily: cumulusFonts.ui },
  chevron: { color: cumulus.inkMuted, fontSize: 20, fontWeight: "400" },

  // Section Header
  sectionWrap: {
    paddingHorizontal: 24,
    paddingTop: 20,
    paddingBottom: 8,
  },
  sectionHeader: {
    flexDirection: "row",
    justifyContent: "space-between",
    alignItems: "baseline",
    paddingHorizontal: 24,
    paddingTop: 24,
    paddingBottom: 10,
  },
  sectionTitle: {
    color: cumulus.inkDim,
    fontSize: 10,
    fontWeight: "800",
    letterSpacing: 1.6,
    fontFamily: cumulusFonts.ui,
  },
  sectionRight: {
    color: cumulus.inkDim,
    fontSize: 11,
    fontWeight: "700",
    fontFamily: cumulusFonts.display,
  },

  // Hourly strip
  hourlyStrip: { paddingHorizontal: 16, gap: 8 },
  hourlyCell: {
    minWidth: 54,
    paddingVertical: 12,
    alignItems: "center",
    backgroundColor: theme.colors.surface,
    borderRadius: 16,
    borderWidth: 1,
    borderColor: theme.colors.border,
  },
  hourlyCellNow: {
    backgroundColor: theme.colors.surfaceMuted,
    borderColor: theme.colors.divider,
  },
  hourlyTime: {
    color: cumulus.inkDim,
    fontSize: 11,
    fontWeight: "700",
    fontFamily: cumulusFonts.ui,
  },
  hourlyTimeNow: { color: cumulus.accent },
  hourlyTemp: {
    color: cumulus.ink,
    fontSize: 17,
    fontWeight: "500",
    fontFamily: cumulusFonts.display,
  },

  // Card
  card: {
    marginHorizontal: 16,
    backgroundColor: theme.colors.surface,
    borderWidth: 1,
    borderColor: theme.colors.border,
    borderRadius: 20,
    padding: 16,
    boxShadow: theme.dark
      ? "0 3px 10px rgba(0,0,0,0.24)"
      : "0 3px 10px rgba(60,50,40,0.05)",
  },

  // Precip chart
  precipChart: {
    flexDirection: "row",
    alignItems: "flex-end",
    height: 44,
    gap: 3,
  },
  precipBarSlot: { flex: 1, justifyContent: "flex-end" },
  precipBar: {
    width: "100%",
    borderRadius: 3,
    backgroundColor: cumulus.rain,
  },
  precipAxis: {
    flexDirection: "row",
    justifyContent: "space-between",
    marginTop: 8,
  },
  axisLabel: {
    color: cumulus.inkDim,
    fontSize: 9,
    fontWeight: "700",
    fontFamily: cumulusFonts.ui,
  },

  // Daily row
  dailyRow: {
    flexDirection: "row",
    alignItems: "center",
    paddingVertical: 10,
    paddingHorizontal: 16,
    gap: 11,
  },
  dailyRowBorder: {
    borderTopWidth: 1,
    borderTopColor: theme.colors.divider,
  },
  dailyDay: {
    color: cumulus.ink,
    fontSize: 14,
    fontWeight: "600",
    fontFamily: cumulusFonts.ui,
    width: 58,
  },
  dailyDayToday: { fontWeight: "700" },
  dailyLo: {
    color: cumulus.inkMuted,
    fontSize: 13,
    width: 28,
    textAlign: "right",
    fontFamily: cumulusFonts.ui,
  },
  dailyHi: {
    color: cumulus.ink,
    fontSize: 13,
    fontWeight: "600",
    width: 28,
    textAlign: "right",
    fontFamily: cumulusFonts.ui,
  },
  dailyBarTrack: {
    flex: 1,
    height: 6,
    borderRadius: 3,
    backgroundColor: theme.colors.divider,
    position: "relative",
  },
  dailyNowDot: {
    position: "absolute",
    top: -3,
    width: 12,
    height: 12,
    borderRadius: 6,
    backgroundColor: theme.colors.surface,
    borderWidth: 3,
    borderColor: cumulus.accent,
    marginLeft: -6,
  },
  dailyChev: {
    color: cumulus.inkDim,
    fontSize: 16,
    fontWeight: "600",
    width: 12,
    textAlign: "center",
    fontFamily: cumulusFonts.ui,
  },
  dayDetail: {
    paddingHorizontal: 14,
    paddingBottom: 14,
    paddingTop: 2,
    gap: 10,
  },
  dayDetailHead: {
    color: cumulus.inkMuted,
    fontSize: 12,
    lineHeight: 17,
    fontFamily: cumulusFonts.ui,
  },
  dayDetailCond: {
    color: cumulus.ink,
    fontWeight: "700",
  },
  dayDetailStats: {
    flexDirection: "row",
    flexWrap: "wrap",
    gap: 6,
  },
  dayStat: {
    width: "48.8%",
    backgroundColor: theme.colors.surfaceMuted,
    borderWidth: 1,
    borderColor: theme.colors.divider,
    borderRadius: 10,
    paddingHorizontal: 10,
    paddingVertical: 7,
  },
  dayStatLabel: {
    color: cumulus.inkDim,
    fontSize: 10,
    fontWeight: "700",
    letterSpacing: 0.6,
    fontFamily: cumulusFonts.ui,
  },
  dayStatValue: {
    color: cumulus.ink,
    fontSize: 12,
    fontWeight: "600",
    marginTop: 2,
    fontFamily: cumulusFonts.ui,
  },
  dayHoursRow: {
    gap: 6,
    paddingVertical: 2,
  },
  dayHour: {
    width: 50,
    alignItems: "center",
    gap: 3,
    paddingVertical: 7,
    paddingHorizontal: 4,
    borderRadius: 10,
    backgroundColor: theme.colors.surfaceMuted,
    borderWidth: 1,
    borderColor: theme.colors.divider,
  },
  dayHourLabel: {
    color: cumulus.inkMuted,
    fontSize: 10,
    fontWeight: "600",
    fontFamily: cumulusFonts.ui,
  },
  dayHourTemp: {
    color: cumulus.ink,
    fontSize: 14,
    fontFamily: cumulusFonts.display,
  },
  dayHourAmt: {
    color: cumulus.accent,
    fontSize: 9,
    fontWeight: "700",
    fontFamily: cumulusFonts.ui,
  },

  // Model switcher & comparison
  modelHeaderRow: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
  },
  modelPillRow: {
    flexDirection: "row",
    gap: 8,
  },
  modelPill: {
    paddingHorizontal: 12,
    paddingVertical: 6,
    borderRadius: 999,
    borderWidth: 1,
    borderColor: theme.colors.divider,
    backgroundColor: theme.colors.surface,
  },
  modelPillActive: {
    backgroundColor: cumulus.accent,
    borderColor: cumulus.accent,
  },
  modelPillText: {
    color: cumulus.ink,
    fontSize: 13,
    fontWeight: "600",
    fontFamily: cumulusFonts.ui,
  },
  modelPillTextActive: {
    color: "#ffffff",
  },
  modelActions: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
  },
  guideLink: {
    paddingHorizontal: 4,
    paddingVertical: 4,
  },
  guideLinkText: {
    color: cumulus.accent,
    fontSize: 11,
    fontWeight: "600",
    fontFamily: cumulusFonts.ui,
    textDecorationLine: "underline",
  },
  guideBox: {
    marginBottom: 10,
    gap: 4,
  },
  guideLine: {
    color: cumulus.ink,
    fontSize: 12,
    lineHeight: 17,
    fontFamily: cumulusFonts.ui,
  },
  modelBest: {
    marginTop: 8,
    color: cumulus.ink,
    fontSize: 13,
    fontFamily: cumulusFonts.ui,
  },
  compareAgree: {
    marginBottom: 8,
    color: cumulus.ink,
    fontSize: 12,
    fontWeight: "600",
    fontFamily: cumulusFonts.ui,
  },
  compareDisagree: {
    color: cumulus.accent,
  },
  modelCaption: {
    marginTop: 4,
    color: cumulus.inkMuted,
    fontSize: 12,
    fontFamily: cumulusFonts.ui,
  },
  compareToggle: {
    paddingHorizontal: 10,
    paddingVertical: 4,
    borderRadius: 6,
    borderWidth: 1,
    borderColor: theme.colors.divider,
  },
  compareToggleActive: {
    backgroundColor: cumulus.accent,
    borderColor: cumulus.accent,
  },
  compareToggleText: {
    color: cumulus.ink,
    fontSize: 11,
    fontWeight: "600",
    fontFamily: cumulusFonts.ui,
  },
  compareToggleTextActive: {
    color: "#ffffff",
  },
  compareBox: {
    marginTop: 12,
    paddingTop: 10,
    borderTopWidth: 1,
    borderTopColor: theme.colors.divider,
  },
  compareEmpty: {
    color: cumulus.inkMuted,
    fontSize: 12,
    fontFamily: cumulusFonts.ui,
  },
  compareRow: {
    flexDirection: "row",
    alignItems: "center",
    paddingVertical: 6,
    borderTopWidth: 1,
    borderTopColor: theme.colors.divider,
  },
  compareHeaderRow: {
    borderTopWidth: 0,
    paddingTop: 0,
  },
  compareDayCell: {
    width: 66,
    color: cumulus.ink,
    fontSize: 12,
    fontWeight: "600",
    fontFamily: cumulusFonts.ui,
  },
  compareCell: {
    width: 74,
    paddingRight: 8,
  },
  compareHeaderText: {
    color: cumulus.ink,
    fontSize: 12,
    fontWeight: "700",
    fontFamily: cumulusFonts.ui,
  },
  compareSubText: {
    color: cumulus.inkMuted,
    fontSize: 10,
    fontFamily: cumulusFonts.ui,
  },
  compareTempText: {
    color: cumulus.ink,
    fontSize: 12,
    fontFamily: cumulusFonts.ui,
  },
  compareRainText: {
    color: "#4d7fb8",
    fontSize: 10,
    fontFamily: cumulusFonts.ui,
  },
  compareMuted: {
    color: cumulus.inkMuted,
    fontSize: 12,
    fontFamily: cumulusFonts.ui,
  },

  // Waves & Tides
  marineGrid: {
    flexDirection: "row",
    gap: 10,
  },
  marineTile: {
    flex: 1,
    padding: 8,
    borderRadius: 10,
    backgroundColor: theme.colors.surface,
    borderWidth: 1,
    borderColor: theme.colors.divider,
  },
  marineLabel: {
    fontSize: 10,
    fontWeight: "700",
    color: cumulus.inkMuted,
    fontFamily: cumulusFonts.ui,
  },
  marineValue: {
    fontSize: 16,
    fontWeight: "700",
    color: cumulus.ink,
    marginTop: 2,
    fontFamily: cumulusFonts.ui,
  },
  marineSub: {
    fontSize: 11,
    color: cumulus.inkMuted,
    marginTop: 2,
    fontFamily: cumulusFonts.ui,
  },
  tideSection: {
    marginTop: 12,
    paddingTop: 10,
    borderTopWidth: 1,
    borderTopColor: theme.colors.divider,
  },
  tideStationText: {
    fontSize: 12,
    fontWeight: "600",
    color: cumulus.inkMuted,
    marginBottom: 8,
    fontFamily: cumulusFonts.ui,
  },
  tideBars: {
    height: 44,
    flexDirection: "row",
    alignItems: "flex-end",
    gap: 2,
    marginBottom: 8,
  },
  tideBar: {
    flex: 1,
    borderRadius: 2,
    backgroundColor: "#4d7fb8",
    opacity: 0.75,
  },
  tideRow: {
    flexDirection: "row",
    alignItems: "center",
    paddingVertical: 5,
  },
  tideRowBorder: {
    borderTopWidth: 1,
    borderTopColor: theme.colors.divider,
  },
  tideKind: {
    width: 44,
    fontSize: 12,
    fontWeight: "700",
    color: cumulus.ink,
    fontFamily: cumulusFonts.ui,
  },
  tideTime: {
    flex: 1,
    fontSize: 12,
    color: cumulus.inkMuted,
    fontFamily: cumulusFonts.ui,
  },
  tideHeight: {
    fontSize: 12,
    fontWeight: "600",
    color: cumulus.ink,
    fontFamily: cumulusFonts.ui,
  },

  // Stats Grid
  });
}
