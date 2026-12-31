import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// A client span for one Radar request. Never retain a URL, error text or location.
struct RadarTiming: Sendable {
    enum Client: String, Encodable, Sendable { case watchos, carplay, widget }
    enum Operation: String, Encodable, Sendable { case forecast, alerts, manifest, tile, map, frame }
    enum Outcome: String, Encodable, Sendable { case ok, error, cancelled }

    struct Sample: Encodable, Sendable {
        let operation: Operation
        let ms: Int
        let outcome: Outcome
        let traceparent: String?
        let started_ms: Int64?
    }

    private let client: Client
    private let operation: Operation
    private let start = DispatchTime.now().uptimeNanoseconds
    private let wall = Int64(Date().timeIntervalSince1970 * 1000)
    private let parent: String?

    static var enabled: Bool {
        #if DEBUG
        return false
        #else
        guard let shared = RadarShared.current(), shared.performanceEnabled == true else { return false }
        return shared.serverUrl == RadarShared.defaultServer || shared.serverUrl == RadarShared.defaultServer + "/"
        #endif
    }

    init?(_ client: Client, _ operation: Operation, url: URL? = nil, enabled: Bool = Self.enabled) {
        guard enabled else { return nil }
        self.client = client
        self.operation = operation
        if operation == .map || operation == .frame {
            // The separate basemap renderer and local refreshes have no API parent.
            parent = nil
        } else {
            guard let url, url.absoluteString.hasPrefix(RadarShared.defaultServer + "/") else { return nil }
            func id() -> String { UUID().uuidString.lowercased().replacingOccurrences(of: "-", with: "") }
            parent = "00-\(id())-\(id().suffix(16))-01"
        }
    }

    func attach(to request: inout URLRequest) {
        if let parent { request.setValue(parent, forHTTPHeaderField: "traceparent") }
    }

    func sample(_ outcome: Outcome) -> Sample {
        Sample(operation: operation, ms: Int((DispatchTime.now().uptimeNanoseconds - start) / 1_000_000),
               outcome: outcome, traceparent: parent, started_ms: parent == nil ? nil : wall)
    }

    func finish(_ outcome: Outcome) {
        let record = sample(outcome)
        guard record.ms <= 300_000 else { return }
        Task { await Batch.shared.append(record, for: client) }
    }

    static func data(for request: URLRequest, client: Client, operation: Operation) async throws -> (Data, URLResponse) {
        var request = request
        let timing = RadarTiming(client, operation, url: request.url)
        timing?.attach(to: &request)
        do {
            let result = try await URLSession.shared.data(for: request)
            let code = (result.1 as? HTTPURLResponse)?.statusCode ?? 0
            let ok = operation == .tile ? RadarTileStatus.of(code) != .failure : (200..<300).contains(code)
            timing?.finish(ok ? .ok : .error)
            return result
        } catch {
            timing?.finish(Task.isCancelled || (error as? URLError)?.code == .cancelled ? .cancelled : .error)
            throw error
        }
    }

    private actor Batch {
        static let shared = Batch()
        struct Report: Encodable { let platform: Client; let samples: [Sample] }
        private var batch: [Client: [Sample]] = [:]
        private var retryAfter = Date.distantPast

        func append(_ sample: Sample, for client: Client) async {
            let count = batch[client]?.count ?? 0
            guard Date() >= retryAfter, count < (sample.operation == .tile ? 12 : 16) else { return }
            batch[client, default: []].append(sample)
            // WidgetKit may suspend the extension as soon as its snapshot returns.
            if client == .widget && sample.operation == .frame {
                await flush(client)
                return
            }
            guard count == 0 else { return }
            Task {
                try? await Task.sleep(nanoseconds: 500_000_000)
                await flush(client)
            }
        }

        private func flush(_ client: Client) async {
            guard let samples = batch.removeValue(forKey: client), RadarTiming.enabled, Date() >= retryAfter,
                  let url = URL(string: RadarShared.defaultServer + "/api/performance"),
                  let body = try? JSONEncoder().encode(Report(platform: client, samples: samples)) else { return }
            var request = URLRequest(url: url, timeoutInterval: 5)
            request.httpMethod = "POST"
            request.httpShouldHandleCookies = false
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = body
            let response = try? await URLSession.shared.data(for: request)
            if (response?.1 as? HTTPURLResponse)?.statusCode != 204 {
                retryAfter = Date().addingTimeInterval(60)
            }
        }
    }
}
