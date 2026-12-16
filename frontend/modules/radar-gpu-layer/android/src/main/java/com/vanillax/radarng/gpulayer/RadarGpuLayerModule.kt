package com.vanillax.radarng.gpulayer

import android.util.Base64
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition

class RadarGpuLayerModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("RadarGpuLayer")

    Function("isSupported") {
      true
    }

    Function("configure") { cfg: Map<String, Any?> ->
      val serverUrl = cfg["serverUrl"] as? String ?: return@Function
      val urlTemplate = cfg["urlTemplate"] as? String ?: return@Function
      val tileSize = (cfg["tileSize"] as? Number)?.toInt() ?: 512
      val cols = (cfg["cols"] as? Number)?.toInt() ?: 2
      val stride = (cfg["stride"] as? Number)?.toInt() ?: 0
      val smooth = cfg["smooth"] as? Boolean ?: true
      val lutB64 = cfg["lutRgbaBase64"] as? String ?: return@Function
      val lutData = Base64.decode(lutB64, Base64.DEFAULT)
      PackedRadarGlesRenderer.configure(serverUrl, urlTemplate, tileSize, cols, stride, smooth, lutData)
    }

    Function("setFrame") { layer: String, bucket: String, slot: Int, _v: Int, smooth: Boolean, opacity: Double ->
      PackedRadarGlesRenderer.setFrame(layer, bucket, slot, smooth, opacity.toFloat())
    }

    Function("setOpacity") { opacity: Double ->
      PackedRadarGlesRenderer.setOpacity(opacity.toFloat())
    }

    Function("prefetch") { tiles: List<Map<String, Any?>> ->
      for (item in tiles) {
        val layer = item["layer"] as? String ?: continue
        val bucket = item["bucket"] as? String ?: continue
        val v = (item["v"] as? Number)?.toInt() ?: continue
        val z = (item["z"] as? Number)?.toInt() ?: continue
        val x = (item["x"] as? Number)?.toInt() ?: continue
        val y = (item["y"] as? Number)?.toInt() ?: continue
        PackedRadarGlesRenderer.prefetch(layer, bucket, v, z, x, y)
      }
    }

    Function("clear") {
      PackedRadarGlesRenderer.clear()
    }
  }
}
