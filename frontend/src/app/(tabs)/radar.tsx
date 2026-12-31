/**
 * Cumulus radar screen: full-bleed MapLibre map.
 *
 *   • LayerLegendCard  (top-left, layer-aware vertical scale)
 *   • LayerLocationMarker  (user location pill w/ live layer value + tail)
 *   • Close button     (the tab bar is hidden on this route)
 *   • RadarStatusChip  (LIVE / UPDATED 12M AGO / OFFLINE, same as Home)
 *   • RadarStatusNotice (loading, offline or unavailable card)
 *   • RadarFABs        (map options + locate capsule)
 *   • SatelliteOverlay (GOES imagery under every weather layer)
 *   • MapOptionsSheet  (layer, satellite, map style, storm overlays)
 *   • EyedropperPin    (long-press map → readout)
 *   • TimelineBar      ("Reflectivity / Sunday, April 19 2026" header)
 */
import { useState } from "react";
import { View, StyleSheet, Text, Pressable } from "react-native";
import { useIsFocused, useLocalSearchParams, useRouter } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { SymbolView } from "expo-symbols";
import { MapChromeSurface } from "../../components/ui/MapChromeSurface";
import { WeatherMap } from "../../components/map/WeatherMap";
import { RadarOverlay } from "../../components/map/RadarOverlay";
import { Level2Overlay } from "../../components/map/Level2Overlay";
import { Level2Note } from "../../components/map/Level2Note";
import { useLevel2 } from "../../hooks/useLevel2";
import { WeatherLayerOverlay } from "../../components/map/WeatherLayerOverlay";
import { AlertPolygon } from "../../components/map/AlertPolygon";
import { LightningOverlay } from "../../components/map/LightningOverlay";
import {
  TropicalOverlay,
  type TropicalStormDetails,
} from "../../components/map/TropicalOverlay";
import { TropicalDetailSheet } from "../../components/map/TropicalDetailSheet";
import { StormCellsOverlay } from "../../components/map/StormCellsOverlay";
import { WarningsOverlay, type WarningDetails } from "../../components/map/WarningsOverlay";
import { OutlookOverlay } from "../../components/map/OutlookOverlay";
import { IsobarsOverlay } from "../../components/map/IsobarsOverlay";
import { ArchiveOverlay } from "../../components/map/ArchiveOverlay";
import { WhiteChristmasOverlay } from "../../components/map/WhiteChristmasOverlay";
import { TornadoHistoryOverlay, type TornadoTrackDetails } from "../../components/map/TornadoHistoryOverlay";
import { TORNADO_EF_STOPS } from "../../../../web/src/shared/tornadoHistory";
import { SpcOverlay, type SpcSelection } from "../../components/map/SpcOverlay";
import { SpcSheet } from "../../components/map/SpcSheet";
import { StormCellSheet, TornadoTrackSheet, WarningSheet } from "../../components/map/FeatureSheets";
import type { StormCellInfo } from "../../lib/stormTracks";
import { WindParticlesOverlay, useSharedCamera } from "../../components/map/WindParticlesOverlay";
import { WeatherAnchor } from "../../components/map/RasterFrameCarousel";
import { useInMapFrameState } from "../../hooks/useInMapStats";
import { NativeGpuPackedRadar } from "../../components/map/NativeGpuPackedRadar";
import { SatelliteOverlay } from "../../components/map/SatelliteOverlay";
import { DEFAULTS, MAP_CHROME_MAX_FONT_SCALE } from "../../lib/constants";
import { LayerLegendCard } from "../../components/map/LayerLegendCard";
import { LayerLocationMarker } from "../../components/map/LayerLocationMarker";
import { TimelineBar } from "../../components/timeline/TimelineBar";
import { RadarFABs } from "../../components/map/RadarFABs";
import { RadarStatusChip } from "../../components/map/RadarStatusChip";
import { RadarStatusNotice } from "../../components/map/RadarStatusNotice";
import { MapOptionsSheet } from "../../components/map/MapOptionsSheet";
import { ReplayBanner } from "../../components/map/ReplayBanner";
import { FamousStormsSheet } from "../../components/map/FamousStormsSheet";
import { EyedropperPin, InspectorPanel, useInspectReading, type PinnedPoint } from "../../components/inspector/Eyedropper";
import { timings } from "../../lib/timings";
import { useManifest } from "../../hooks/useManifest";
import { useMapChromeInsets } from "../../hooks/useMapChromeInsets";
import { useAlerts } from "../../hooks/useAlerts";
import { useRadarStatus } from "../../hooks/useRadarStatus";
import { usePackedFrames } from "../../hooks/usePackedFrames";
import { useWeatherStore } from "../../stores/useWeatherStore";
import { useIsReplay } from "../../hooks/useReplay";
import { sourceKey } from "../../lib/replaySource";
import type { LayerType } from "../../types/weather";

/** Model layers drawn by WeatherLayerOverlay (rasters) or InMapPackedRadar (packed frames). */
const WEATHER_LAYERS: readonly LayerType[] = [
  "radar-na",
  "precip-sat",
  "temperature",
  "feels-like",
  "dewpoint",
  "precip-type",
  "wind",
  "cape",
  "precip-accum",
  "precip-24h",
  "cloud",
  "uv",
  "air-quality",
  "ozone",
  "hail-size",
  "rotation-track",
  "echo-top",
  "snowfall-forecast",
  "ice-forecast",
  "snow-depth",
  "snowfall-24h",
  "nice-day",
  "temp-anomaly",
  "stargazing",
  "snow-chance-1",
  "snow-chance-4",
  "snow-chance-8",
];
/** Layers with a fixed opacity; the rest follow the radar opacity setting. */
const FIXED_LAYER_OPACITY: Partial<Record<LayerType, number>> = {
  wind: 0.6,
  cape: 0.5,
  cloud: 0.65,
  uv: 0.6,
  "air-quality": 0.75,
  ozone: 0.75,
};

export default function RadarScreen() {
  useManifest();
  const { onCamera: onLevel2Camera } = useLevel2();
  const { alertStatus } = useAlerts();
  const radar = useRadarStatus();
  const hasFrames = useWeatherStore((s) => s.frames.length > 0);
  const router = useRouter();
  // The Home White Christmas card opens the map with `?wxmas=1`.
  const { wxmas } = useLocalSearchParams<{ wxmas?: string }>();
  // Replay swaps the data source; live-only overlays and readouts stay mounted but empty.
  const replaying = useIsReplay();
  const currentSource = useWeatherStore((s) => sourceKey(s.source));

  const activeLayer = useWeatherStore((s) => s.activeLayer);
  const radarOpacity = useWeatherStore((s) => s.radarOpacity);
  const mapStyle = useWeatherStore((s) => s.mapStyle);
  const setIsPlaying = useWeatherStore((s) => s.setIsPlaying);
  const focused = useIsFocused();
  const chrome = useMapChromeInsets();

  const [pinned, setPinned] = useState<PinnedPoint | null>(null);
  const inspect = useInspectReading(pinned);
  const [selectedPoint, setSelectedPoint] = useState<PinnedPoint | undefined>();
  const [selectedSpc, setSelectedSpc] = useState<SpcSelection | null>(null);
  const [selectedTropical, setSelectedTropical] = useState<TropicalStormDetails | null>(null);
  const [selectedCell, setSelectedCell] = useState<StormCellInfo | null>(null);
  const [selectedWarning, setSelectedWarning] = useState<WarningDetails | null>(null);
  const [selectedTornado, setSelectedTornado] = useState<TornadoTrackDetails | null>(null);
  const tornadoHistoryVisible = useWeatherStore((s) => s.tornadoHistoryVisible);
  const setTornadoHistoryVisible = useWeatherStore((s) => s.setTornadoHistoryVisible);
  const [mapBounds, setMapBounds] = useState<[number, number, number, number] | null>(() => {
    const lat = useWeatherStore.getState().latitude ?? DEFAULTS.LATITUDE;
    const lon = useWeatherStore.getState().longitude ?? DEFAULTS.LONGITUDE;
    return [lon - 5, lat - 4, lon + 5, lat + 4];
  });
  const [mapOptionsOpen, setMapOptionsOpen] = useState(false);
  const [stormsOpen, setStormsOpen] = useState(false);

  // A new source drops pins and open sheets that belong to the old one.
  const [seenSource, setSeenSource] = useState(currentSource);
  if (seenSource !== currentSource) {
    setSeenSource(currentSource);
    setPinned(null);
    setSelectedPoint(undefined);
    setSelectedSpc(null);
    setSelectedTropical(null);
    setSelectedCell(null);
    setSelectedWarning(null);
    setSelectedTornado(null);
  }

  // Same start as WeatherMap's initial view, so overlays line up before the first region event.
  const camera = useSharedCamera(
    useWeatherStore.getState().longitude ?? DEFAULTS.LONGITUDE,
    useWeatherStore.getState().latitude ?? DEFAULTS.LATITUDE,
    DEFAULTS.ZOOM,
  );
  // Radar frames with packed tiles draw through InMapPackedRadar; the rest stay MapLibre rasters.
  const packed = usePackedFrames();
  const frameState = useInMapFrameState();
  // Set while In-map has drawn nothing it can show (no frame in time, or a file missing): the
  // raster overlays then draw every frame, as with Fast radar off, and In-map keeps trying behind them.
  const [inMapFallback, setInMapFallback] = useState<string | null>(null);
  const inMapPacked = packed && !inMapFallback ? packed.isPacked : undefined;
  const layerOpacity = FIXED_LAYER_OPACITY[activeLayer] ?? radarOpacity;
  // Particles also run over the air-quality heatmap (the IQAir Earth look):
  // the wind field is what carries the smoke plume, so seeing it flow over
  // the PM2.5 wash explains where the plume is headed.
  const windParticlesOn = !replaying && (activeLayer === "wind" || activeLayer === "air-quality");
  const wxmasOn = wxmas === "1" && !replaying;

  return (
    <View style={styles.container}>
      {/* Status text follows the basemap, not the app theme; only while this tab shows. */}
      {focused ? <StatusBar style={mapStyle === "light" ? "dark" : "light"} /> : null}
      <WeatherMap
        onPress={(lat, lon) => {
          if (replaying) return;
          setIsPlaying(false);
          setPinned({ lat, lon, readout: timings.beginReadout() });
        }}
        onLongPress={(lat, lon) => {
          if (replaying) return;
          // Readings load only while paused, so pinning a point stops the loop.
          setIsPlaying(false);
          setPinned({ lat, lon, readout: timings.beginReadout("hold") });
        }}
        trackCameraContinuously={windParticlesOn || packed != null}
        allowPitch={packed == null}
        onCameraChanged={(c) => {
          camera.lon.set(c.lon);
          camera.lat.set(c.lat);
          camera.zoom.set(c.zoom);
          camera.bearing.set(c.bearing);
          setMapBounds(c.bounds);
          onLevel2Camera(c);
        }}
      >
        {/* First child: its anchor layer must sit below every weather layer. */}
        <SatelliteOverlay />
        {(activeLayer === "radar" || activeLayer === "radar-hrrr" || (replaying && activeLayer === "radar-composite")) && (
          <RadarOverlay isPacked={inMapPacked} />
        )}
        {activeLayer === "radar" && !replaying ? <Level2Overlay /> : null}
        {WEATHER_LAYERS.includes(activeLayer) && (
          <WeatherLayerOverlay key={activeLayer} layerId={activeLayer} opacity={layerOpacity} isPacked={inMapPacked} />
        )}
        {/* Radar and weather slots insert under this; everything after it draws above them. */}
        {/* Fast radar: InMapPackedRadar draws packed frames under the anchor; the native GPU driver is opt-in. */}
        {packed ? <NativeGpuPackedRadar packed={packed} opacity={layerOpacity} camera={camera} onFallback={setInMapFallback} /> : null}
        <WeatherAnchor />
        {/* Always mounted: each overlay renders an empty collection / hidden pin when
            it has nothing to show, so the map's native child count never churns. */}
        <OutlookOverlay />
        <IsobarsOverlay />
        <ArchiveOverlay />
        <SpcOverlay kind="watches" onSelect={setSelectedSpc} />
        <SpcOverlay kind="discussions" onSelect={setSelectedSpc} />
        <TornadoHistoryOverlay bounds={mapBounds} onSelect={setSelectedTornado} />
        <WarningsOverlay onSelect={(value, point) => {
          setSelectedPoint(point);
          setSelectedWarning(value);
        }} />
        <AlertPolygon />
        <TropicalOverlay onSelect={(value, point) => {
          setSelectedPoint(point);
          setSelectedTropical(value);
        }} />
        <StormCellsOverlay onSelect={(value, point) => {
          setSelectedPoint(point);
          setSelectedCell(value);
        }} />
        <LightningOverlay />
        <WhiteChristmasOverlay visible={wxmasOn} />
        <LayerLocationMarker inspecting={pinned != null} />
        <EyedropperPin pinned={pinned} readout={inspect.readout} />
      </WeatherMap>

      {/* The tab bar is hidden on this full-screen route, so this is the way back. */}
      <MapChromeSurface
        style={[styles.close, { top: chrome.top, left: chrome.left }]}
        fallbackStyle={styles.closeFill}
        colorScheme="light"
        interactive
      >
        <Pressable
          onPress={() => (router.canGoBack() ? router.back() : router.navigate("/"))}
          style={({ pressed }) => [styles.closeButton, pressed ? { opacity: 0.55 } : null]}
          accessibilityRole="button"
          accessibilityLabel="Close radar"
          testID={`radar-close-${packed ? frameState : "pending"}`}
        >
          <SymbolView name={{ ios: "xmark", android: "close" }} size={17} tintColor="#1a2030" weight="bold" />
        </Pressable>
      </MapChromeSurface>

      {replaying ? (
        <ReplayBanner />
      ) : (
        <>
          {wxmasOn ? (
            <Pressable
              accessibilityRole="button"
              accessibilityLabel="White Christmas stations. Hide"
              onPress={() => router.setParams({ wxmas: undefined })}
              style={[styles.wxmasChip, { bottom: chrome.aboveTimeline + 8, left: chrome.left }]}
            >
              <Text maxFontSizeMultiplier={MAP_CHROME_MAX_FONT_SCALE} style={styles.wxmasChipText}>
                White Christmas odds · NOAA 1991–2020 · Hide
              </Text>
            </Pressable>
          ) : null}
          {tornadoHistoryVisible ? (
            <Pressable
              accessibilityRole="button"
              accessibilityLabel="Historical tornado tracks legend. Hide"
              onPress={() => setTornadoHistoryVisible(false)}
              style={[styles.wxmasChip, { bottom: chrome.aboveTimeline + (wxmasOn ? 58 : 8), left: chrome.left }]}
            >
              <Text maxFontSizeMultiplier={MAP_CHROME_MAX_FONT_SCALE} style={styles.wxmasChipText}>
                Tornado tracks 1950–2025 · SPC · Hide
              </Text>
              <View style={styles.tornadoLegendRow}>
                {TORNADO_EF_STOPS.map((stop) => (
                  <View key={stop.ef} style={styles.tornadoLegendItem}>
                    <View style={[styles.tornadoDot, { backgroundColor: stop.color }]} />
                    <Text maxFontSizeMultiplier={MAP_CHROME_MAX_FONT_SCALE} style={styles.tornadoLegendLabel}>
                      {stop.label.replace("F/EF-", "")}
                    </Text>
                  </View>
                ))}
              </View>
            </Pressable>
          ) : null}
          <RadarStatusChip status={radar.status} style={[styles.statusChip, { top: chrome.top + 14, left: chrome.left + 58 }]} />
          <Level2Note top={chrome.belowClose + 40} />
          <RadarStatusNotice status={radar.status} hasFrames={hasFrames} onRetry={radar.refetch} top={chrome.belowClose} />
        </>
      )}

      {/* Only when alerts are stale or failing; left of the map controls. */}
      {!replaying && alertStatus.kind !== "current" ? (
        <Text maxFontSizeMultiplier={MAP_CHROME_MAX_FONT_SCALE}
          accessibilityRole="alert"
          accessibilityLabel={alertStatus.accessibilityLabel}
          pointerEvents="none"
          style={[styles.alertStatus, { top: chrome.top, right: chrome.right + 58 }]}
        >
          ALERTS {alertStatus.label}
        </Text>
      ) : null}

      {/* Wind particles: Skia canvas overlay, active on the wind layer */}
      <WindParticlesOverlay enabled={windParticlesOn} camera={camera} />

      {/* Vertical legend card (top-left) */}
      <LayerLegendCard activeLayer={activeLayer} />

      {/* Readout for a long-pressed point: above the map chrome, clear of legend and buttons. */}
      {replaying ? null : <InspectorPanel pinned={pinned} inspect={inspect} onClear={() => setPinned(null)} />}

      {/* Map options + locate. The inspector panel's own button clears a pin. */}
      <RadarFABs onOpenMapOptions={() => setMapOptionsOpen(true)} onOpenStorms={() => setStormsOpen(true)} />

      <MapOptionsSheet visible={mapOptionsOpen} onClose={() => setMapOptionsOpen(false)} />
      <FamousStormsSheet visible={stormsOpen} onClose={() => setStormsOpen(false)} />

      {/* Timeline: past observed + nowcast + HRRR forecast in one stream */}
      <TimelineBar />
      <TropicalDetailSheet
        storm={selectedTropical}
        point={selectedPoint}
        onClose={() => setSelectedTropical(null)}
      />
      <SpcSheet selection={selectedSpc} onClose={() => setSelectedSpc(null)} />
      <StormCellSheet cell={selectedCell} point={selectedPoint} onClose={() => setSelectedCell(null)} />
      <WarningSheet warning={selectedWarning} point={selectedPoint} onClose={() => setSelectedWarning(null)} />
      <TornadoTrackSheet track={selectedTornado} onClose={() => setSelectedTornado(null)} />
    </View>
  );
}

const styles = StyleSheet.create({
  container: { flex: 1, backgroundColor: "#0a0e1a" },
  close: { position: "absolute", zIndex: 15, width: 48, height: 48, borderRadius: 24, overflow: "hidden" },
  closeFill: {
    backgroundColor: "rgba(255,255,255,0.92)",
    borderWidth: StyleSheet.hairlineWidth,
    borderColor: "rgba(10,20,40,0.12)",
    shadowColor: "#000",
    shadowOpacity: 0.14,
    shadowRadius: 8,
    shadowOffset: { width: 0, height: 2 },
    elevation: 4,
  },
  closeButton: { width: 48, height: 48, alignItems: "center", justifyContent: "center" },
  statusChip: { position: "absolute", zIndex: 15 },
  wxmasChip: { position: "absolute", zIndex: 15, minHeight: 44, justifyContent: "center", paddingHorizontal: 12, paddingVertical: 8, borderRadius: 18, backgroundColor: "rgba(0,0,0,0.82)" },
  wxmasChipText: { color: "#fff", fontSize: 12, fontWeight: "600" },
  tornadoLegendRow: { flexDirection: "row", flexWrap: "wrap", gap: 8, marginTop: 4 },
  tornadoLegendItem: { flexDirection: "row", alignItems: "center", gap: 3 },
  tornadoDot: { width: 8, height: 8, borderRadius: 4 },
  tornadoLegendLabel: { color: "#e5e7eb", fontSize: 10, fontWeight: "700" },
  alertStatus: {
    position: "absolute",
    zIndex: 15,
    minHeight: 44,
    paddingHorizontal: 12,
    lineHeight: 44,
    textAlignVertical: "center",
    borderRadius: 12,
    overflow: "hidden",
    color: "#FFFFFF",
    backgroundColor: "rgba(10,10,20,0.82)",
    fontSize: 10,
    fontWeight: "800",
    letterSpacing: 0.8,
  },
});
