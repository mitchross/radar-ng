import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

@main
struct TimingChecks {
    static func main() throws {
        let api = URL(string: RadarShared.defaultServer + "/api/forecast/12.34/56.78")!
        let foreign = URL(string: RadarShared.defaultServer + ".invalid/api/manifest.json")!
        precondition(RadarTiming(.watchos, .forecast, url: api, enabled: false) == nil)
        precondition(RadarTiming(.carplay, .manifest, url: foreign, enabled: true) == nil)
        for client in [RadarTiming.Client.watchos, .carplay, .widget] {
            let timing = RadarTiming(client, .forecast, url: api, enabled: true)!
            var request = URLRequest(url: api)
            timing.attach(to: &request)
            let header = request.value(forHTTPHeaderField: "traceparent")!
            precondition(header.range(of: "^00-[0-9a-f]{32}-[0-9a-f]{16}-01$", options: .regularExpression) != nil)
            let sample = timing.sample(.cancelled)
            precondition(sample.traceparent == header && sample.started_ms != nil && sample.ms >= 0)
            let json = String(decoding: try JSONEncoder().encode(sample), as: UTF8.self)
            precondition(json.contains("cancelled") && !json.contains("12.34") && !json.contains("http"))
            let map = RadarTiming(client, .map, url: foreign, enabled: true)!
            var other = URLRequest(url: foreign)
            map.attach(to: &other)
            precondition(other.value(forHTTPHeaderField: "traceparent") == nil)
            precondition(map.sample(.ok).started_ms == nil)
        }
        print("Native trace and privacy checks passed")
    }
}
