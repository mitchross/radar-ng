import ExpoModulesCore
import Foundation

public class RadarGpuLayerModule: Module {
  public func definition() -> ModuleDefinition {
    Name("RadarGpuLayer")

    Function("isSupported") { () -> Bool in
      PackedRadarMetalRenderer.shared.isSupported
    }

    Function("configure") { (cfg: [String: Any]) -> Bool in
      guard let serverUrl = cfg["serverUrl"] as? String,
            let urlTemplate = cfg["urlTemplate"] as? String,
            let tileSize = cfg["tileSize"] as? Int,
            let cols = cfg["cols"] as? Int,
            let stride = cfg["stride"] as? Int,
            let lutB64 = cfg["lutRgbaBase64"] as? String,
            let lutData = Data(base64Encoded: lutB64) else {
        return false
      }
      let smooth = (cfg["smooth"] as? Bool) ?? true
      return PackedRadarMetalRenderer.shared.configure(
        serverUrl: serverUrl,
        urlTemplate: urlTemplate,
        tileSize: tileSize,
        cols: cols,
        stride: stride,
        smooth: smooth,
        lutData: lutData
      )
    }

    Function("setFrame") { (layer: String, bucket: String, slot: Int, v: Int, smooth: Bool, opacity: Double) in
      PackedRadarMetalRenderer.shared.setFrame(
        layer: layer,
        bucket: bucket,
        slot: slot,
        v: v,
        smooth: smooth,
        opacity: Float(opacity)
      )
    }

    Function("setOpacity") { (opacity: Double) in
      PackedRadarMetalRenderer.shared.setOpacity(Float(opacity))
    }

    Function("prefetch") { (tiles: [[String: Any]]) in
      for item in tiles {
        guard let layer = item["layer"] as? String,
              let bucket = item["bucket"] as? String,
              let v = item["v"] as? Int,
              let z = item["z"] as? Int,
              let x = item["x"] as? Int,
              let y = item["y"] as? Int else { continue }
        PackedRadarMetalRenderer.shared.prefetch(layer: layer, bucket: bucket, v: v, z: z, x: x, y: y)
      }
    }

    Function("clear") {
      PackedRadarMetalRenderer.shared.clear()
    }
  }
}
