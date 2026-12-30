import SwiftUI
import CoreLocation

/// Self-hosted MRMS radar and basemap, initially centered on the forecast place.
/// watchOS has no MKTileOverlay, so slippy-map tiles are composited by hand:
/// only visible radar tiles are layered over the snapshot, offset so that
/// place sits at screen center.
struct RadarMapView: View {
    @EnvironmentObject var store: WatchStore
    @Binding var exploring: Bool
    @Binding var zoom: Double
    @State private var exploredCenter: CLLocationCoordinate2D?
    @GestureState private var drag: CGSize = .zero
    @State private var failedTiles: Set<String> = []

    private let tileSize: CGFloat = 256

    var body: some View {
        TimelineView(.periodic(from: .now, by: 30)) { context in
            radarMap(at: context.date)
        }
    }

    private func radarMap(at now: Date) -> some View {
        let coord = exploredCenter ?? store.displayLocation
        let maxZoom = max(1, min(store.radarFrame?.maxZoom ?? 7, 7))
        let z = max(1, min(Int(zoom.rounded()), maxZoom))
        let n = 1 << z
        let (xf, yf) = Self.tilePoint(coord, n: n)
        let latitude = min(85.0511, max(-85.0511, coord.latitude))
        let covered = (20...55).contains(coord.latitude) && (-130 ... -60).contains(coord.longitude)

        return GeometryReader { geo in
            let center = CGPoint(x: geo.size.width / 2, y: geo.size.height / 2)
            ZStack {
                WatchBasemapView(latitude: latitude, longitude: coord.longitude, zoom: z, size: geo.size)
                ForEach(-1...1, id: \.self) { dy in
                    ForEach(-1...1, id: \.self) { dx in
                        let tx = Int(floor(xf)) + dx
                        let ty = Int(floor(yf)) + dy
                        if ty >= 0 && ty < n {
                            let wx = ((tx % n) + n) % n
                            let pos = CGPoint(
                                x: center.x + CGFloat(Double(tx) + 0.5 - xf) * tileSize,
                                y: center.y + CGFloat(Double(ty) + 0.5 - yf) * tileSize
                            )
                            if pos.x > -tileSize / 2 && pos.x < geo.size.width + tileSize / 2 &&
                                pos.y > -tileSize / 2 && pos.y < geo.size.height + tileSize / 2 {
                            if covered, let frame = store.radarFrame, frame.isFresh(at: now) {
                                TileImage(frame: frame, z: z, x: wx, y: ty, reload: store.radarRefreshID) { key, failed in
                                    if failed { failedTiles.insert(key) } else { failedTiles.remove(key) }
                                }
                                    .opacity(0.82)
                                    .position(pos)
                            }
                            }
                        }
                    }
                }
                if let here = store.location {
                    let dot = Self.tilePoint(here, n: n)
                    Circle()
                        .fill(.blue)
                        .frame(width: 9, height: 9)
                        .overlay(Circle().stroke(.white, lineWidth: 1.5))
                        .position(x: center.x + CGFloat(dot.x - xf) * tileSize,
                                  y: center.y + CGFloat(dot.y - yf) * tileSize)
                }
            }
            .frame(width: geo.size.width, height: geo.size.height)
            .offset(drag)
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 5)
                .updating($drag) { value, state, _ in state = value.translation }
                .onEnded { value in
                    let point = WatchBasemap.panned(latitude: latitude, longitude: coord.longitude,
                                                    zoom: z, translation: value.translation)
                    exploredCenter = CLLocationCoordinate2D(latitude: point.lat, longitude: point.lon)
                }, including: exploring ? .all : .none)
            .clipped()
        }
        .ignoresSafeArea()
        .focusable()
        .digitalCrownRotation($zoom, from: Double(min(4, maxZoom)), through: Double(maxZoom), by: 1, sensitivity: .low)
        .overlay(alignment: .trailing) {
            Button {
                exploring.toggle()
            } label: {
                Image(systemName: exploring ? "checkmark" : "arrow.up.and.down.and.arrow.left.and.right")
                    .font(.body.bold()).frame(width: 40, height: 40).contentShape(Circle())
            }
            .buttonStyle(.plain)
            .background(.regularMaterial, in: Circle())
            .accessibilityLabel(exploring ? "Done exploring" : "Pan map")
            .accessibilityIdentifier(exploring ? "watch-pan-done" : "watch-pan")
            .accessibilityHint(exploring ? "Returns to your forecast location" : "Drag the map, then tap Done to return")
        }
        .overlay(alignment: .top) {
            VStack(spacing: 2) {
                radarStatus(at: now, covered: covered)
                if exploring {
                    Text("Drag to pan").font(.caption2).padding(3).background(.regularMaterial, in: Capsule())
                } else if let notice = store.locationNotice ?? (store.location == nil ? "Showing Grand Rapids" : nil) {
                    Text(notice).font(.system(size: 9)).padding(3).background(.ultraThinMaterial, in: Capsule())
                }
            }
        }
        .overlay(alignment: .bottom) { controls }
        .onChange(of: store.radarFrame?.maxZoom) { _, maxZoom in
            zoom = min(zoom, Double(maxZoom ?? 7))
        }
    }

    /// Fractional slippy-map tile coordinates of `coord` at the zoom with `n` tiles per side.
    private static func tilePoint(_ coord: CLLocationCoordinate2D, n: Int) -> (x: Double, y: Double) {
        let latRad = min(85.0511, max(-85.0511, coord.latitude)) * .pi / 180
        return (Double(n) * (coord.longitude + 180) / 360,
                Double(n) * (1 - log(tan(latRad) + 1 / cos(latRad)) / .pi) / 2)
    }

    @ViewBuilder
    private func radarStatus(at now: Date, covered: Bool) -> some View {
        if !covered || store.radarFrame.map({ !$0.isFresh(at: now) }) == true {
            Text(!covered ? "Radar: continental US only" : "Radar expired · refresh")
                .font(.system(size: 9, weight: .semibold))
                .padding(6).background(.ultraThinMaterial, in: Capsule())
        } else if !failedTiles.isEmpty {
            Text("Radar incomplete · refresh").font(.system(size: 9, weight: .semibold))
                .padding(6).background(.ultraThinMaterial, in: Capsule())
        } else if let frame = store.radarFrame {
            Label(store.radarErrorMessage == nil ? Self.ageLabel(frame.timestamp, now: now) : "Offline · saved radar", systemImage: "dot.radiowaves.left.and.right")
                .font(.system(size: 9, weight: .semibold))
                .padding(.horizontal, 7)
                .padding(.vertical, 4)
                .background(.ultraThinMaterial, in: Capsule())
                .padding(.top, 3)
        } else if store.isRadarLoading {
            ProgressView()
                .controlSize(.mini)
                .padding(6)
                .background(.ultraThinMaterial, in: Circle())
                .padding(.top, 3)
        } else {
            Text(store.radarErrorMessage ?? "Radar unavailable")
                .font(.system(size: 9, weight: .semibold))
                .lineLimit(1)
                .padding(.horizontal, 7)
                .padding(.vertical, 4)
                .background(.ultraThinMaterial, in: Capsule())
                .padding(.top, 3)
        }
    }

    private var controls: some View {
        let upper = Double(store.radarFrame?.maxZoom ?? 7)
        let lower = min(4, upper)
        return HStack(spacing: 2) {
            Button { zoom = max(lower, zoom - 1) } label: {
                Image(systemName: "minus").font(.body.bold())
                    .frame(width: 40, height: 40).contentShape(Circle())
            }
            .accessibilityLabel("Zoom out")
            .accessibilityIdentifier("watch-zoom-out")
            .disabled(zoom <= lower)
            .opacity(zoom <= lower ? 0.55 : 1)
            .buttonStyle(.plain)
            .frame(width: 40, height: 40)
            .background(.ultraThinMaterial, in: Circle())

            Spacer(minLength: 0)

            Button {
                if exploring { exploredCenter = nil }
                else { Task { await store.refreshRadar() } }
            } label: {
                Group {
                    if exploring {
                        Image(systemName: "location.fill").font(.body.bold())
                    } else if store.isRadarLoading {
                        ProgressView().controlSize(.mini)
                    } else {
                        Image(systemName: "arrow.clockwise").font(.body.bold())
                    }
                }
                .frame(width: 40, height: 40).contentShape(Circle())
            }
            .accessibilityLabel(exploring ? "Recenter on forecast location" : "Refresh radar")
            .accessibilityIdentifier(exploring ? "watch-recenter" : "watch-radar-refresh")
            .disabled(exploring ? exploredCenter == nil : store.isRadarLoading)
            .buttonStyle(.plain)
            .frame(width: 40, height: 40)
            .background(.ultraThinMaterial, in: Circle())

            Spacer(minLength: 0)

            Button { zoom = min(upper, zoom + 1) } label: {
                Image(systemName: "plus").font(.body.bold())
                    .frame(width: 40, height: 40).contentShape(Circle())
            }
            .accessibilityLabel("Zoom in")
            .accessibilityIdentifier("watch-zoom-in")
            .disabled(zoom >= upper)
            .opacity(zoom >= upper ? 0.55 : 1)
            .buttonStyle(.plain)
            .frame(width: 40, height: 40)
            .background(.ultraThinMaterial, in: Circle())
        }
        .padding(.horizontal, 4)
        .padding(.bottom, 4)
    }

    private static func ageLabel(_ timestamp: String, now: Date) -> String {
        guard let date = RadarFrame.date(timestamp) else { return "Radar time unknown" }
        let minutes = max(0, Int(now.timeIntervalSince(date) / 60))
        return minutes < 1 ? "Radar now" : "Radar \(minutes)m ago"
    }
}

private struct TileImage: View {
    let frame: WatchRadarFrame
    let z: Int
    let x: Int
    let y: Int
    let reload: Int
    let reportFailure: (String, Bool) -> Void
    @State private var image: UIImage?
    @State private var failed = false
    @State private var reportedKey: String?
    private var requestKey: String { "\(frame.path):\(frame.palette):\(z):\(x):\(y):\(reload)" }

    var body: some View {
        Group {
            if let image {
                Image(uiImage: image).resizable()
            } else if failed {
                Color.black.opacity(0.55).overlay {
                    Label("Radar unavailable", systemImage: "wifi.slash")
                        .font(.caption2).padding(8)
                }
            } else {
                Color.black.opacity(0.25).overlay { ProgressView().controlSize(.mini) }
            }
        }
        .frame(width: 256, height: 256)
        .onDisappear { if let reportedKey { reportFailure(reportedKey, false) } }
        .task(id: requestKey) {
            if let reportedKey { reportFailure(reportedKey, false) }
            reportedKey = requestKey
            image = nil
            failed = false
            // 204/404 is a dry tile (RadarTileStatus); other failures report.
            guard let url = frame.tileURL(z: z, x: x, y: y) else { return }
            do {
                var request = URLRequest(url: url)
                request.timeoutInterval = 8
                let (data, response) = try await RadarTiming.data(for: request, client: .watchos, operation: .tile)
                guard !Task.isCancelled else { return }
                let status = RadarTileStatus.of((response as? HTTPURLResponse)?.statusCode)
                if status == .clear { return }
                if status == .image, let decoded = UIImage(data: data) {
                    image = decoded
                    return
                }
            } catch {
                if Task.isCancelled { return }
            }
            failed = true
            reportFailure(requestKey, true)
        }
    }
}
