import MapKit

final class RadarTileOverlay: MKTileOverlay {
    let frame: RadarFrame
    /// Identifies CarPlay traffic in server logs; the scene shares the app's process.
    static let userAgent = "RadarNG-CarPlay/\(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "?")"
    let palette: String
    /// Read once so every tile of this overlay comes from one server.
    private let server = RadarAPI.serverURL
    var onFailure: (() -> Void)?
    /// Optional diagnostics receive the exact tile data delivered to MapKit.
    var onTileLoaded: ((MKTileOverlayPath, Data) -> Void)?
    /// Every requested tile's outcome, on the main queue; drives the status button.
    var onTileStatus: ((MKTileOverlayPath, RadarTileStatus) -> Void)?

    /// Lowest zoom the server renders directly; lower zooms composite these tiles.
    private static let minServerZoom = 4

    init(frame: RadarFrame) {
        self.frame = frame
        self.palette = frame.palette
        super.init(urlTemplate: nil)
        canReplaceMapContent = false
        tileSize = CGSize(width: 256, height: 256)
        // Composite z4 children for z2-z3 so zoomed-out views never drop the radar overlay.
        minimumZ = 2
        // Navigation zooms far beyond the radar's native resolution. Serve
        // enlarged parent tiles there, rather than dropping the overlay.
        maximumZ = 19
    }

    override func url(forTilePath path: MKTileOverlayPath) -> URL {
        // Radar NG publishes XYZ tiles; the old IEM feed required inverted Y.
        // loadTile only asks the server for zooms 4...7; MapKit may still ask for the URL of a
        // composited or overzoomed tile, so fall back to the server root rather than crash.
        frame.tileURL(server: server, palette: palette, z: path.z, x: path.x, y: path.y) ?? URL(string: server)!
    }

    override func loadTile(at path: MKTileOverlayPath, result: @escaping (Data?, Error?) -> Void) {
        if path.z < Self.minServerZoom {
            loadUnderzoomTile(at: path, result: result)
            return
        }
        let level = min(path.z, min(7, max(Self.minServerZoom, frame.maxZoom ?? 7)))
        let factor = 1 << (path.z - level)
        let source = MKTileOverlayPath(x: path.x / factor, y: path.y / factor,
                                       z: level, contentScaleFactor: path.contentScaleFactor)
        RadarParentTiles.shared.fetch(url(forTilePath: source)) { [weak self] parent in
            guard let self else { result(nil, nil); return }
            self.deliver(parent, requested: path, factor: factor, result: result)
        }
    }

    private func loadUnderzoomTile(at path: MKTileOverlayPath, result: @escaping (Data?, Error?) -> Void) {
        let factor = 1 << (Self.minServerZoom - path.z)
        let limit = 1 << Self.minServerZoom
        let group = DispatchGroup()
        let lock = NSLock()
        var entries: [(dx: Int, dy: Int, entry: RadarParentTiles.Entry)] = []
        for dy in 0..<factor {
            for dx in 0..<factor {
                let x = path.x * factor + dx
                let y = path.y * factor + dy
                guard (0..<limit).contains(x), (0..<limit).contains(y) else { continue }
                let child = MKTileOverlayPath(x: x, y: y, z: Self.minServerZoom,
                                              contentScaleFactor: path.contentScaleFactor)
                group.enter()
                RadarParentTiles.shared.fetch(url(forTilePath: child)) { entry in
                    lock.lock()
                    entries.append((dx, dy, entry))
                    lock.unlock()
                    group.leave()
                }
            }
        }
        group.notify(queue: .global(qos: .userInitiated)) { [weak self] in
            guard let self else { result(nil, nil); return }
            let images = entries.compactMap { item -> (dx: Int, dy: Int, image: CGImage)? in
                guard item.entry.status == .image, let image = item.entry.image else { return nil }
                return (item.dx, item.dy, image)
            }
            if !images.isEmpty {
                if let png = Self.composite(images, factor: factor) {
                    self.finishDelivery(requested: path, status: .image, data: png, result: result)
                } else {
                    self.finishDelivery(requested: path, status: .failure, data: nil, result: result)
                }
            } else if entries.contains(where: { $0.entry.status == .failure }) {
                self.finishDelivery(requested: path, status: .failure, data: nil, result: result)
            } else {
                self.finishDelivery(requested: path, status: .clear, data: nil, result: result)
            }
        }
    }

    private func deliver(_ parent: RadarParentTiles.Entry, requested: MKTileOverlayPath, factor: Int,
                         result: @escaping (Data?, Error?) -> Void) {
        var status = parent.status
        var data: Data?
        if status == .image, let image = parent.image {
            data = factor == 1 ? parent.data : Self.crop(image, x: requested.x, y: requested.y, factor: factor)
            if data == nil { status = .failure }
        }
        finishDelivery(requested: requested, status: status, data: data, result: result)
    }

    private func finishDelivery(requested: MKTileOverlayPath, status: RadarTileStatus, data: Data?,
                                result: @escaping (Data?, Error?) -> Void) {
        DispatchQueue.main.async { [weak self] in
            self?.onTileStatus?(requested, status)
            if let data { self?.onTileLoaded?(requested, data) }
            if status == .failure { self?.onFailure?() }
        }
        // 204/404 is a dry tile (RadarTileStatus); anything else reports, never silently clear.
        switch status {
        case .image: result(data, nil)
        case .clear: result(nil, nil)
        case .failure: result(nil, URLError(.badServerResponse))
        }
    }

    /// Draws z4 child tiles into one 256x256 PNG so wide views keep showing radar.
    private static func composite(_ images: [(dx: Int, dy: Int, image: CGImage)], factor: Int) -> Data? {
        autoreleasepool {
            let format = UIGraphicsImageRendererFormat()
            format.scale = 1
            return UIGraphicsImageRenderer(size: CGSize(width: 256, height: 256), format: format).pngData { context in
                context.cgContext.interpolationQuality = .high
                for item in images {
                    let cell = RadarMapViewport.underzoomCell(dx: item.dx, dy: item.dy, factor: factor, targetSize: 256)
                    UIImage(cgImage: item.image).draw(in: CGRect(x: cell.x, y: cell.y, width: cell.size, height: cell.size))
                }
            }
        }
    }

    /// Crops the child's square out of the parent before scaling, so the work is one 256x256 bitmap.
    private static func crop(_ image: CGImage, x: Int, y: Int, factor: Int) -> Data? {
        autoreleasepool {
            let square = RadarMapViewport.overzoomCrop(childX: x, childY: y, factor: factor, sourceSize: image.width)
            guard let piece = image.cropping(to: CGRect(x: square.x, y: square.y, width: square.size, height: square.size))
            else { return nil }
            let format = UIGraphicsImageRendererFormat()
            format.scale = 1
            return UIGraphicsImageRenderer(size: CGSize(width: 256, height: 256), format: format).pngData { context in
                context.cgContext.interpolationQuality = .high  // smooth the enlarged radar cells
                UIImage(cgImage: piece).draw(in: CGRect(x: 0, y: 0, width: 256, height: 256))
            }
        }
    }
}

/// Parent tiles shared by every overzoomed child: one download per parent, decoded once.
final class RadarParentTiles: @unchecked Sendable {
    static let shared = RadarParentTiles()

    final class Entry {
        let status: RadarTileStatus
        let data: Data?
        let image: CGImage?
        init(status: RadarTileStatus, data: Data? = nil, image: CGImage? = nil) {
            self.status = status; self.data = data; self.image = image
        }
    }

    private let cache = NSCache<NSString, Entry>()
    private let session: URLSession
    private let lock = NSLock()
    private var waiting: [String: [(Entry) -> Void]] = [:]

    private init() {
        cache.countLimit = 128  // URLs carry the frame path, so old frames age out
        cache.totalCostLimit = 24 * 1024 * 1024
        let config = URLSessionConfiguration.default
        config.httpMaximumConnectionsPerHost = 6
        config.timeoutIntervalForRequest = 8
        config.timeoutIntervalForResource = 12
        self.session = URLSession(configuration: config)
    }

    func fetch(_ url: URL, completion: @escaping (Entry) -> Void) {
        let key = url.absoluteString
        if let hit = cache.object(forKey: key as NSString) { completion(hit); return }
        lock.lock()
        let first = waiting[key] == nil
        waiting[key, default: []].append(completion)
        lock.unlock()
        guard first else { return }  // this parent is already downloading
        var request = URLRequest(url: url)
        request.timeoutInterval = 8
        request.setValue(RadarTileOverlay.userAgent, forHTTPHeaderField: "User-Agent")
        let timing = RadarTiming(.carplay, .tile, url: url)
        timing?.attach(to: &request)
        session.dataTask(with: request) { [weak self] data, response, error in
            let status = error == nil ? RadarTileStatus.of((response as? HTTPURLResponse)?.statusCode) : .failure
            var entry = Entry(status: status == .image ? .failure : status)
            if status == .image, let data, let image = UIImage(data: data)?.cgImage {
                entry = Entry(status: .image, data: data, image: image)
            }
            let cancelled = (error as? URLError)?.code == .cancelled
            timing?.finish(cancelled ? .cancelled : (entry.status == .failure ? .error : .ok))
            self?.finish(key, entry)
        }.resume()
    }

    private func finish(_ key: String, _ entry: Entry) {
        if entry.status != .failure {
            // Charge the decoded bitmap as well as the PNG.
            let decoded = entry.image.map { $0.bytesPerRow * $0.height } ?? 0
            cache.setObject(entry, forKey: key as NSString, cost: max(64, (entry.data?.count ?? 0) + decoded))  // failures retry
        }
        lock.lock()
        let callbacks = waiting.removeValue(forKey: key) ?? []
        lock.unlock()
        callbacks.forEach { $0(entry) }
    }
}
