import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

enum RadarAPI {
    static var serverURL: String { RadarShared.serverURL }

    static func latestFrame() async throws -> RadarFrame {
        var request = URLRequest(url: URL(string: "\(serverURL)/api/manifest.json")!)
        request.setValue("RadarNG-CarPlay", forHTTPHeaderField: "User-Agent")
        request.timeoutInterval = 10
        request.cachePolicy = .reloadIgnoringLocalCacheData
        let (data, response) = try await RadarTiming.data(for: request, client: .carplay, operation: .manifest)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        // The overlay needs the layer's palettes to honour the user's choice.
        guard let frame = try RadarFrame.latest(inManifest: data), frame.palettes?.isEmpty == false else {
            throw URLError(.cannotParseResponse)
        }
        return frame
    }
}
