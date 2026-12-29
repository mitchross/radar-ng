/**
 * One sheet for everything that changes what the map shows: the weather
 * layer, the base map style and the storm/lightning overlays. Replaces the
 * layer popover and the separate style sheet, so the map keeps two buttons.
 */
import { SPC_OVERLAYS } from "../../lib/spc";
import { ARCHIVE_HINT } from "../../lib/satellite";
import { BottomSheet, RNHostView } from "@expo/ui";
import { useMemo, useState } from "react";
import { View, Text, StyleSheet, Pressable, Switch, ScrollView, useWindowDimensions } from "react-native";
import { SymbolView } from "expo-symbols";
import { useWeatherStore } from "../../stores/useWeatherStore";
import { fetchArchiveTimes } from "../../lib/api";
import { utcDateKey, type ArchiveKind } from "../../../../web/src/shared/windyExtras";
import { selectionHaptic } from "../../lib/haptics";
import { useWeatherClearTheme } from "../../theme/WeatherClearThemeProvider";
import type { WeatherClearTheme } from "../../theme/weatherClearTheme";
import type { MapStyle } from "../../types/weather";
import { LAYER_SYMBOLS, liveLayerOptions, SATELLITE_OVERLAY, SEVERE_OPTIONS, WINTER_OPTIONS, replayLayerOptions } from "./radarLayers";
import { useManifestQuery } from "../../hooks/useManifest";
import { useSnowCardVisible } from "../../hooks/useSnowSpot";
import { SEVERE_CREDIT } from "../../../../web/src/shared/severe";
import { WINTER_EMPTY_HINT, winterPickerRows, winterRowChips, winterSheetHint } from "../../../../web/src/shared/winterLayers";
import { TORNADO_EF_STOPS, TORNADO_FILTER_OPTIONS } from "../../../../web/src/shared/tornadoHistory";

const MAP_STYLES: { id: MapStyle; label: string; color: string }[] = [
  { id: "light", label: "Light", color: "#e8ece5" },
  { id: "dark", label: "Dark", color: "#263342" },
  { id: "satellite", label: "Satellite", color: "#385346" },
];

function archiveDateDaysAgo(daysAgo: number): string {
  return utcDateKey(Date.now() - daysAgo * 86_400_000);
}

export function MapOptionsSheet({ visible, onClose }: { visible: boolean; onClose: () => void }) {
  const { width, height } = useWindowDimensions();
  const { theme } = useWeatherClearTheme();
  const styles = useMemo(() => createStyles(theme), [theme]);
  const activeLayer = useWeatherStore((s) => s.activeLayer);
  const setActiveLayer = useWeatherStore((s) => s.setActiveLayer);
  const mapStyle = useWeatherStore((s) => s.mapStyle);
  const setMapStyle = useWeatherStore((s) => s.setMapStyle);
  const spcWatchesVisible = useWeatherStore((s) => s.spcWatchesVisible);
  const spcDiscussionsVisible = useWeatherStore((s) => s.spcDiscussionsVisible);
  const setSpcVisible = useWeatherStore((s) => s.setSpcVisible);
  const canada = useWeatherStore((s) => s.canadianWarnings);
  const setCanada = useWeatherStore((s) => s.setCanadianWarnings);
  const tornadoHistoryVisible = useWeatherStore((s) => s.tornadoHistoryVisible);
  const setTornadoHistoryVisible = useWeatherStore((s) => s.setTornadoHistoryVisible);
  const tornadoHistoryMinEf = useWeatherStore((s) => s.tornadoHistoryMinEf);
  const setTornadoHistoryMinEf = useWeatherStore((s) => s.setTornadoHistoryMinEf);
  const extrasVisible = useWeatherStore((s) => s.extrasVisible);
  const toggleExtras = useWeatherStore((s) => s.toggleExtras);
  const satelliteVisible = useWeatherStore((s) => s.satelliteVisible);
  const setSatelliteVisible = useWeatherStore((s) => s.setSatelliteVisible);
  const isobarsVisible = useWeatherStore((s) => s.isobarsVisible);
  const setIsobarsVisible = useWeatherStore((s) => s.setIsobarsVisible);
  const serverUrl = useWeatherStore((s) => s.serverUrl);
  const archiveOverlay = useWeatherStore((s) => s.archiveOverlay);
  const setArchiveOverlay = useWeatherStore((s) => s.setArchiveOverlay);
  const [archiveKind, setArchiveKind] = useState<ArchiveKind>("radar");
  const [archiveBusy, setArchiveBusy] = useState(false);

  const loadArchivePreset = async (daysAgo: number) => {
    setArchiveBusy(true);
    try {
      const date = archiveDateDaysAgo(daysAgo);
      const res = await fetchArchiveTimes(serverUrl, archiveKind, date);
      const frame = res.frames[res.frames.length - 1];
      if (frame) {
        const tileUrl = `${serverUrl}${res.tile_url_template.replace("{path}", encodeURIComponent(frame.path))}`;
        setArchiveOverlay({
          kind: archiveKind,
          date,
          timestamp: frame.timestamp,
          tileUrl,
          maxZoom: frame.max_zoom ?? 7,
        });
      }
    } catch {
      // Soft fail; leave current map view intact.
    } finally {
      setArchiveBusy(false);
    }
  };
  const replayCase = useWeatherStore((s) => s.replayCase);
  // Replay offers only the case's layers; live overlays have no historical data.
  const replaying = useWeatherStore((s) => s.source.kind === "replay");
  // The Severe group lists only layers the server has frames for.
  const manifestLayers = useManifestQuery().data?.layers;
  const layerOptions = replaying ? replayLayerOptions(replayCase?.layers ?? []) : liveLayerOptions(manifestLayers);
  const severeOptions = replaying
    ? []
    : SEVERE_OPTIONS.filter((o) => (manifestLayers?.[o.id]?.frames?.length ?? manifestLayers?.[o.id]?.timestamps?.length ?? 0) > 0);
  const severeHint = severeOptions.find((o) => o.id === activeLayer)?.hint ?? "Hail, storm rotation and storm height";
  const winterAvailable = replaying
    ? []
    : WINTER_OPTIONS.filter((o) => (manifestLayers?.[o.id]?.frames?.length ?? manifestLayers?.[o.id]?.timestamps?.length ?? 0) > 0);
  // Snow chance is one tile; its 1 / 4 / 8 in chips show under the grid while it is selected.
  const winterOptions = winterPickerRows(winterAvailable, activeLayer);
  const winterChips = winterRowChips(winterAvailable, activeLayer);
  const winterHint = winterOptions.length
    ? winterSheetHint(activeLayer)
    : WINTER_EMPTY_HINT;
  // Match phone sheet insets and keep the iPad form sheet compact.
  const contentWidth = Math.min(500, width - 32);
  const tileWidth = (contentWidth - 2 * 10) / 3;

  // While the Home snow card shows, the Winter group opens first.
  const snowFirst = useSnowCardVisible((s) => s.visible);
  const winterSection = replaying ? null : (
    <>
      <Text style={styles.section}>WINTER</Text>
      {winterOptions.length > 0 && (
        <View style={styles.grid}>
          {winterOptions.map((opt) => {
            const active = activeLayer === opt.id;
            return (
              <Pressable
                key={opt.id}
                accessibilityRole="radio"
                accessibilityLabel={`${opt.name} layer. ${opt.hint}`}
                accessibilityState={{ checked: active }}
                onPress={() => { selectionHaptic(); setActiveLayer(opt.id); onClose(); }}
                style={({ pressed }) => [
                  styles.layerTile,
                  { width: tileWidth },
                  active ? styles.layerTileActive : null,
                  pressed ? styles.pressed : null,
                ]}
              >
                <SymbolView
                  name={LAYER_SYMBOLS[opt.icon]}
                  size={24}
                  tintColor={active ? theme.colors.accent : theme.colors.text}
                  type="hierarchical"
                />
                <Text style={[styles.layerName, active ? { color: theme.colors.accent } : null]} numberOfLines={1}>
                  {opt.name}
                </Text>
              </Pressable>
            );
          })}
        </View>
      )}
      {winterChips.length > 1 && (
        <View style={styles.chipRow} accessibilityRole="radiogroup">
          {winterChips.map((opt) => {
            const active = activeLayer === opt.id;
            return (
              <Pressable
                key={opt.id}
                accessibilityRole="radio"
                accessibilityLabel={`${opt.chip ?? opt.name}. ${opt.hint}`}
                accessibilityState={{ checked: active }}
                onPress={() => { selectionHaptic(); setActiveLayer(opt.id); }}
                style={({ pressed }) => [styles.chip, active ? styles.chipActive : null, pressed ? styles.pressed : null]}
              >
                <Text style={[styles.layerName, active ? { color: theme.colors.accent } : null]}>{opt.chip ?? opt.name}</Text>
              </Pressable>
            );
          })}
        </View>
      )}
      <Text style={styles.tip}>{winterHint}</Text>
    </>
  );

  return (
    <BottomSheet isPresented={visible} onDismiss={onClose} containerColor={theme.colors.surface}>
      <RNHostView matchContents>
        <ScrollView style={{ maxHeight: height * 0.85, width: contentWidth, flexGrow: 0 }} contentContainerStyle={styles.content}>
          <View style={styles.header}>
            <Text accessibilityRole="header" style={styles.title}>Map</Text>
            <Pressable accessibilityRole="button" accessibilityLabel="Close map options" onPress={onClose} style={styles.done}>
              <Text style={styles.doneText}>Done</Text>
            </Pressable>
          </View>

          {snowFirst ? winterSection : null}

          <Text style={styles.section}>WEATHER LAYER</Text>
          <View style={styles.grid}>
            {layerOptions.map((opt) => {
              const active = activeLayer === opt.id;
              return (
                <Pressable
                  key={opt.id}
                  accessibilityRole="radio"
                  accessibilityLabel={`${opt.name} radar layer`}
                  accessibilityState={{ checked: active }}
                  onPress={() => { selectionHaptic(); setActiveLayer(opt.id); onClose(); }}
                  style={({ pressed }) => [
                    styles.layerTile,
                    { width: tileWidth },
                    active ? styles.layerTileActive : null,
                    pressed ? styles.pressed : null,
                  ]}
                >
                  <SymbolView
                    name={LAYER_SYMBOLS[opt.icon]}
                    size={24}
                    tintColor={active ? theme.colors.accent : theme.colors.text}
                    type="hierarchical"
                  />
                  <Text style={[styles.layerName, active ? { color: theme.colors.accent } : null]} numberOfLines={1}>
                    {opt.name}
                  </Text>
                </Pressable>
              );
            })}
          </View>

          {snowFirst ? null : winterSection}

          {severeOptions.length > 0 && (
            <>
              <Text style={styles.section}>SEVERE</Text>
              <View style={styles.grid}>
                {severeOptions.map((opt) => {
                  const active = activeLayer === opt.id;
                  return (
                    <Pressable
                      key={opt.id}
                      accessibilityRole="radio"
                      accessibilityLabel={`${opt.name} layer. ${opt.hint}`}
                      accessibilityState={{ checked: active }}
                      onPress={() => { selectionHaptic(); setActiveLayer(opt.id); onClose(); }}
                      style={({ pressed }) => [
                        styles.layerTile,
                        { width: tileWidth },
                        active ? styles.layerTileActive : null,
                        pressed ? styles.pressed : null,
                      ]}
                    >
                      <SymbolView
                        name={LAYER_SYMBOLS[opt.icon]}
                        size={24}
                        tintColor={active ? theme.colors.accent : theme.colors.text}
                        type="hierarchical"
                      />
                      <Text style={[styles.layerName, active ? { color: theme.colors.accent } : null]} numberOfLines={1}>
                        {opt.name}
                      </Text>
                    </Pressable>
                  );
                })}
              </View>
              <Text style={styles.tip}>{severeHint} · {SEVERE_CREDIT}</Text>
            </>
          )}

          {replaying ? null : <View style={styles.switchRow}>
            <SymbolView name={SATELLITE_OVERLAY.symbol} size={22} tintColor={theme.colors.text} type="hierarchical" />
            <View style={{ flex: 1 }}>
              <Text style={styles.switchTitle}>{SATELLITE_OVERLAY.name}</Text>
              <Text style={styles.switchDetail}>{SATELLITE_OVERLAY.detail}</Text>
            </View>
            <Switch
              value={satelliteVisible}
              onValueChange={setSatelliteVisible}
              trackColor={{ true: theme.colors.accent }}
              style={styles.switch}
              accessibilityLabel="Toggle satellite clouds"
            />
          </View>}

          {replaying ? null : <View style={styles.switchRow}>
            <SymbolView name={{ ios: "gauge.with.dots.needle.33percent", android: "speed" }} size={22} tintColor={theme.colors.text} type="hierarchical" />
            <View style={{ flex: 1 }}>
              <Text style={styles.switchTitle}>Pressure isobars</Text>
              <Text style={styles.switchDetail}>4 hPa sea-level contours and H/L centers</Text>
            </View>
            <Switch
              value={isobarsVisible}
              onValueChange={setIsobarsVisible}
              trackColor={{ true: theme.colors.accent }}
              style={styles.switch}
              accessibilityLabel="Toggle pressure isobars"
            />
          </View>}

          {replaying ? null : (
            <>
              <Text style={styles.section}>1-YEAR ARCHIVE</Text>
              <View style={styles.archiveKindRow}>
                {(["radar", "satellite"] as const).map((k) => {
                  const active = archiveKind === k;
                  return (
                    <Pressable
                      key={k}
                      onPress={() => { selectionHaptic(); setArchiveKind(k); }}
                      style={[styles.archiveChip, active ? styles.archiveChipActive : null]}
                    >
                      <Text style={[styles.archiveChipText, active ? styles.archiveChipTextActive : null]}>
                        {k === "radar" ? "Radar" : "Satellite"}
                      </Text>
                    </Pressable>
                  );
                })}
                {archiveOverlay ? (
                  <Pressable
                    onPress={() => { selectionHaptic(); setArchiveOverlay(null); }}
                    style={styles.archiveChip}
                  >
                    <Text style={styles.archiveChipText}>Back to Live</Text>
                  </Pressable>
                ) : null}
              </View>
              <View style={styles.archiveKindRow}>
                {[
                  { label: "1d ago", days: 1 },
                  { label: "7d", days: 7 },
                  { label: "30d", days: 30 },
                  { label: "90d", days: 90 },
                  { label: "180d", days: 180 },
                  { label: "1y", days: 365 },
                ].map((preset) => (
                  <Pressable
                    key={preset.days}
                    disabled={archiveBusy}
                    onPress={() => { selectionHaptic(); void loadArchivePreset(preset.days); }}
                    style={styles.archiveChip}
                  >
                    <Text style={styles.archiveChipText}>{preset.label}</Text>
                  </Pressable>
                ))}
              </View>
              {archiveOverlay ? (
                <Text style={styles.tip}>
                  {`Showing ${archiveOverlay.kind} archive: ${archiveOverlay.timestamp}`}
                </Text>
              ) : (
                <Text style={styles.tip}>{ARCHIVE_HINT}</Text>
              )}
            </>
          )}

          <Text style={styles.section}>MAP STYLE</Text>
          <View style={styles.grid}>
            {MAP_STYLES.map((opt) => {
              const active = mapStyle === opt.id;
              return (
                <Pressable
                  key={opt.id}
                  accessibilityRole="radio"
                  accessibilityLabel={`${opt.label} map style`}
                  accessibilityState={{ checked: active }}
                  onPress={() => { selectionHaptic(); setMapStyle(opt.id); }}
                  style={({ pressed }) => [styles.styleTile, { width: tileWidth }, pressed ? styles.pressed : null]}
                >
                  <View style={[styles.swatch, { backgroundColor: opt.color }, active ? styles.swatchActive : null]} />
                  <Text style={[styles.layerName, active ? { color: theme.colors.accent } : null]}>{opt.label}</Text>
                </Pressable>
              );
            })}
          </View>

          {replaying ? null : <View style={styles.switchRow}>
            <SymbolView name={{ ios: "cloud.bolt.fill", android: "thunderstorm" }} size={22} tintColor={theme.colors.text} type="hierarchical" />
            <View style={{ flex: 1 }}>
              <Text style={styles.switchTitle}>Storms & lightning</Text>
              <Text style={styles.switchDetail}>Warnings, storm cells and strikes</Text>
            </View>
            <Switch
              value={extrasVisible}
              onValueChange={toggleExtras}
              trackColor={{ true: theme.colors.accent }}
              style={styles.switch}
              accessibilityLabel="Toggle storm and lightning overlays"
            />
          </View>}

          {replaying ? null : <View style={styles.switchRow}>
            <View style={{ flex: 1 }}>
              <Text style={styles.switchTitle}>Canadian alerts</Text>
              <Text style={styles.switchDetail}>Include Environment Canada polygons with Storms &amp; lightning</Text>
            </View>
            <Switch value={canada} onValueChange={setCanada} accessibilityLabel="Canadian alerts"
              trackColor={{ true: theme.colors.accent }} style={styles.switch} />
          </View>}

          {replaying ? null : SPC_OVERLAYS.map((overlay) => (
            <View key={overlay.id} style={styles.switchRow}>
              <View style={{ flex: 1 }}>
                <Text style={styles.switchTitle}>{overlay.name}</Text>
                <Text style={styles.switchDetail}>{overlay.hint}</Text>
              </View>
              <Switch value={overlay.id === "watches" ? spcWatchesVisible : spcDiscussionsVisible}
                onValueChange={(on) => setSpcVisible(overlay.id, on)} trackColor={{ true: theme.colors.accent }}
                accessibilityLabel={`Toggle ${overlay.name}`} />
            </View>
          ))}

          {replaying ? null : (
            <>
              <View style={styles.switchRow}>
                <View style={{ flex: 1 }}>
                  <Text style={styles.switchTitle}>Historical tornado tracks</Text>
                  <Text style={styles.switchDetail}>1950–2025 NOAA SPC paths by F/EF rating</Text>
                </View>
                <Switch
                  value={tornadoHistoryVisible}
                  onValueChange={(on) => { selectionHaptic(); setTornadoHistoryVisible(on); }}
                  trackColor={{ true: theme.colors.accent }}
                  style={styles.switch}
                  accessibilityLabel="Toggle historical tornado tracks"
                />
              </View>
              {tornadoHistoryVisible ? (
                <View style={{ marginTop: 8 }}>
                  <View style={styles.chipRow}>
                    {TORNADO_FILTER_OPTIONS.map((opt) => {
                      const active = tornadoHistoryMinEf === opt.value;
                      return (
                        <Pressable
                          key={opt.value}
                          accessibilityRole="radio"
                          accessibilityState={{ checked: active }}
                          onPress={() => { selectionHaptic(); setTornadoHistoryMinEf(opt.value); }}
                          style={[styles.chip, active ? styles.chipActive : null]}
                        >
                          <Text style={[styles.layerName, active ? { color: theme.colors.accent } : null]}>{opt.label}</Text>
                        </Pressable>
                      );
                    })}
                  </View>
                  <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 10, marginTop: 8, paddingHorizontal: 4 }}>
                    {TORNADO_EF_STOPS.map((stop) => (
                      <View key={stop.ef} style={{ flexDirection: "row", alignItems: "center", gap: 4 }}>
                        <View style={{ width: 8, height: 8, borderRadius: 4, backgroundColor: stop.color }} />
                        <Text style={{ color: theme.colors.textSecondary, fontSize: 11 }}>{stop.label}</Text>
                      </View>
                    ))}
                  </View>
                </View>
              ) : null}
            </>
          )}

          {replaying ? null : <Text style={styles.tip}>Tip: tap the map to read its value and Day 1-3 outlook.</Text>}
        </ScrollView>
      </RNHostView>
    </BottomSheet>
  );
}

function createStyles(theme: WeatherClearTheme) {
  return StyleSheet.create({
    content: { paddingBottom: theme.spacing.xl },
    header: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
    title: { color: theme.colors.text, fontFamily: theme.typography.uiSemibold, fontSize: 22 },
    done: { minHeight: 44, minWidth: 60, alignItems: "center", justifyContent: "center" },
    doneText: { color: theme.colors.accent, fontFamily: theme.typography.uiSemibold, fontSize: 17 },
    section: {
      color: theme.colors.textMuted,
      fontFamily: theme.typography.uiSemibold,
      fontSize: 11,
      letterSpacing: 0.8,
      marginTop: theme.spacing.md,
      marginBottom: theme.spacing.sm,
    },
    grid: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
    layerTile: {
      minHeight: 72,
      borderRadius: 14,
      borderCurve: "continuous",
      backgroundColor: theme.colors.surfaceStrong,
      borderWidth: 1.5,
      borderColor: theme.colors.border,
      alignItems: "center",
      justifyContent: "center",
      gap: 6,
      paddingHorizontal: 4,
    },
    layerTileActive: { borderColor: theme.colors.accent, backgroundColor: theme.colors.accentSoft },
    chipRow: { flexDirection: "row", gap: 8, marginTop: 10 },
    chip: {
      flex: 1,
      minHeight: 44,
      borderRadius: 22,
      borderWidth: 1.5,
      borderColor: theme.colors.border,
      backgroundColor: theme.colors.surfaceStrong,
      alignItems: "center",
      justifyContent: "center",
    },
    chipActive: { borderColor: theme.colors.accent, backgroundColor: theme.colors.accentSoft },
    layerName: { color: theme.colors.text, fontFamily: theme.typography.uiMedium, fontSize: 13 },
    styleTile: { alignItems: "center", gap: 6, minHeight: 44 },
    swatch: {
      width: "100%",
      height: 48,
      borderRadius: 12,
      borderCurve: "continuous",
      borderWidth: 1.5,
      borderColor: theme.colors.border,
    },
    swatchActive: { borderColor: theme.colors.accent, borderWidth: 2.5 },
    pressed: { opacity: 0.7 },
    switchRow: {
      flexDirection: "row",
      alignItems: "center",
      gap: 12,
      minHeight: 60,
      marginTop: theme.spacing.lg,
      paddingHorizontal: 12,
      borderRadius: 14,
      backgroundColor: theme.colors.surfaceStrong,
    },
    switch: { alignSelf: "center" },
    switchTitle: { color: theme.colors.text, fontFamily: theme.typography.uiMedium, fontSize: 16 },
    switchDetail: { color: theme.colors.textSecondary, fontFamily: theme.typography.ui, fontSize: 12, marginTop: 2 },
    tip: {
      color: theme.colors.textMuted,
      fontFamily: theme.typography.ui,
      fontSize: 12,
      textAlign: "center",
      marginTop: theme.spacing.md,
    },
    archiveKindRow: { flexDirection: "row", flexWrap: "wrap", gap: 8, marginBottom: 8 },
    archiveChip: {
      paddingHorizontal: 10,
      paddingVertical: 6,
      borderRadius: 999,
      borderWidth: 1,
      borderColor: theme.colors.divider,
      backgroundColor: theme.colors.surface,
    },
    archiveChipActive: {
      backgroundColor: theme.colors.accent,
      borderColor: theme.colors.accent,
    },
    archiveChipText: { color: theme.colors.text, fontSize: 12, fontWeight: "600" },
    archiveChipTextActive: { color: "#ffffff" },
  });
}
