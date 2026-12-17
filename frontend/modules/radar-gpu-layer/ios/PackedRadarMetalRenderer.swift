import Foundation
import Metal
import simd
import UIKit

struct PackedGpuUniforms {
  var matrix: simd_float4x4
  var uvRect: SIMD4<Float>
  var origin: SIMD2<Int32>
  var channel: Int32
  var tileSize: Int32
  var stride: Int32
  var smoothMode: Int32
  var opacity: Float
}

final class PackedRadarMetalRenderer {
  static let shared = PackedRadarMetalRenderer()

  private let device: MTLDevice?
  private var pipeline: MTLRenderPipelineState?
  private var vertexBuffer: MTLBuffer?
  private var lutTexture: MTLTexture?
  private let atlasCache = NSCache<NSString, MTLTexture>()
  private let inflightLock = NSLock()
  private var inflightKeys = Set<String>()
  private let session: URLSession

  private var serverUrl = ""
  private var urlTemplate = ""
  private var currentLayer = ""
  private var currentBucket = ""
  private var currentSlot: Int32 = 0
  private var tileSize: Int32 = 512
  private var cols: Int32 = 2
  private var stride: Int32 = 0
  private var smoothMode: Int32 = 1
  private var opacity: Float = 0.8

  private init() {
    self.device = MTLCreateSystemDefaultDevice()
    atlasCache.totalCostLimit = 64 * 1024 * 1024
    let cfg = URLSessionConfiguration.default
    cfg.httpMaximumConnectionsPerHost = 6
    cfg.timeoutIntervalForRequest = 10
    self.session = URLSession(configuration: cfg)
    buildPipeline()
  }

  var isSupported: Bool {
    device != nil && pipeline != nil
  }

  private func buildPipeline() {
    guard let device else { return }
    let bundle = Bundle(for: PackedRadarMetalRenderer.self)
    guard let url = bundle.url(forResource: "PackedRadarShaders", withExtension: "metal"),
          let src = try? String(contentsOf: url, encoding: .utf8),
          let lib = try? device.makeLibrary(source: src, options: nil),
          let vfn = lib.makeFunction(name: "packedRadarVertex"),
          let ffn = lib.makeFunction(name: "packedRadarFragment") else {
      return
    }
    let desc = MTLRenderPipelineDescriptor()
    desc.vertexFunction = vfn
    desc.fragmentFunction = ffn
    desc.colorAttachments[0].pixelFormat = .bgra8Unorm
    desc.colorAttachments[0].isBlendingEnabled = true
    desc.colorAttachments[0].rgbBlendOperation = .add
    desc.colorAttachments[0].alphaBlendOperation = .add
    desc.colorAttachments[0].sourceRGBBlendFactor = .one
    desc.colorAttachments[0].destinationRGBBlendFactor = .oneMinusSourceAlpha
    desc.colorAttachments[0].sourceAlphaBlendFactor = .one
    desc.colorAttachments[0].destinationAlphaBlendFactor = .oneMinusSourceAlpha
    let vdesc = MTLVertexDescriptor()
    vdesc.attributes[0].format = .float2
    vdesc.attributes[0].offset = 0
    vdesc.attributes[0].bufferIndex = 0
    vdesc.layouts[0].stride = MemoryLayout<SIMD2<Float>>.stride
    desc.vertexDescriptor = vdesc
    pipeline = try? device.makeRenderPipelineState(descriptor: desc)
    let quad: [SIMD2<Float>] = [SIMD2(0, 0), SIMD2(1, 0), SIMD2(0, 1), SIMD2(1, 1)]
    vertexBuffer = device.makeBuffer(bytes: quad, length: MemoryLayout<SIMD2<Float>>.stride * 4, options: [])
  }

  func configure(serverUrl: String, urlTemplate: String, tileSize: Int, cols: Int, stride: Int, smooth: Bool, lutData: Data) -> Bool {
    self.serverUrl = serverUrl
    self.urlTemplate = urlTemplate
    self.tileSize = Int32(tileSize)
    self.cols = Int32(max(1, cols))
    self.stride = Int32(stride)
    self.smoothMode = smooth ? 1 : 0
    lutTexture = nil
    uploadLut(lutData)
    return isSupported && lutTexture != nil
  }

  func setFrame(layer: String, bucket: String, slot: Int, v: Int, smooth: Bool, opacity: Float) {
    self.currentLayer = layer
    self.currentBucket = bucket
    self.currentSlot = Int32(slot)
    self.smoothMode = smooth ? 1 : 0
    self.opacity = opacity
  }

  func setOpacity(_ value: Float) {
    self.opacity = value
  }

  func prefetch(layer: String, bucket: String, v: Int, z: Int, x: Int, y: Int) {
    let key = "\(layer)|\(bucket)|\(z)/\(x)/\(y)|\(v)"
    if atlasCache.object(forKey: key as NSString) != nil { return }
    inflightLock.lock()
    let inserted = inflightKeys.insert(key).inserted
    inflightLock.unlock()
    guard inserted, !serverUrl.isEmpty, !urlTemplate.isEmpty else { return }
    let resolved = urlTemplate
      .replacingOccurrences(of: "{layer}", with: layer)
      .replacingOccurrences(of: "{bucket}", with: bucket)
      .replacingOccurrences(of: "{z}", with: String(z))
      .replacingOccurrences(of: "{x}", with: String(x))
      .replacingOccurrences(of: "{y}", with: String(y))
      .replacingOccurrences(of: "{v}", with: String(v))
    guard let url = URL(string: "\(serverUrl)\(resolved)") else { return }
    session.dataTask(with: url) { [weak self] data, response, _ in
      defer {
        self?.inflightLock.lock()
        self?.inflightKeys.remove(key)
        self?.inflightLock.unlock()
      }
      guard let self,
            (response as? HTTPURLResponse)?.statusCode == 200,
            let data,
            let cg = UIImage(data: data)?.cgImage else { return }
      self.uploadAtlas(key: key, cgImage: cg)
    }.resume()
  }

  func clear() {
    atlasCache.removeAllObjects()
    lutTexture = nil
    currentLayer = ""
    currentBucket = ""
  }

  private func uploadLut(_ lutData: Data) {
    guard let device, lutData.count >= 256 * 4 else { return }
    let desc = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba8Unorm, width: 256, height: 1, mipmapped: false)
    desc.usage = [.shaderRead]
    guard let tex = device.makeTexture(descriptor: desc) else { return }
    lutData.withUnsafeBytes { ptr in
      if let base = ptr.baseAddress {
        tex.replace(region: MTLRegionMake2D(0, 0, 256, 1), mipmapLevel: 0, withBytes: base, bytesPerRow: 256 * 4)
      }
    }
    self.lutTexture = tex
  }

  private func uploadAtlas(key: String, cgImage: CGImage) {
    guard let device else { return }
    let w = cgImage.width
    let h = cgImage.height
    var rgba = [UInt8](repeating: 0, count: w * h * 4)
    guard let cs = CGColorSpace(name: CGColorSpace.sRGB),
          let ctx = CGContext(data: &rgba, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: cs, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
      return
    }
    ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: w, height: h))
    let desc = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba8Unorm, width: w, height: h, mipmapped: false)
    desc.usage = [.shaderRead]
    guard let tex = device.makeTexture(descriptor: desc) else { return }
    tex.replace(region: MTLRegionMake2D(0, 0, w, h), mipmapLevel: 0, withBytes: &rgba, bytesPerRow: w * 4)
    atlasCache.setObject(tex, forKey: key as NSString, cost: w * h * 4)
  }

  func drawTile(encoder: MTLRenderCommandEncoder, atlasKey: String, matrix: simd_float4x4, uvRect: SIMD4<Float>) {
    guard let pipeline, let vertexBuffer, let lutTexture,
          let atlas = atlasCache.object(forKey: atlasKey as NSString) else { return }
    let block = currentSlot / 3
    let channel = currentSlot % 3
    let origin = SIMD2<Int32>((block % cols) * tileSize, (block / cols) * tileSize)
    var uniforms = PackedGpuUniforms(
      matrix: matrix,
      uvRect: uvRect,
      origin: origin,
      channel: channel,
      tileSize: tileSize,
      stride: stride,
      smoothMode: smoothMode,
      opacity: opacity
    )
    encoder.setRenderPipelineState(pipeline)
    encoder.setVertexBuffer(vertexBuffer, offset: 0, index: 0)
    encoder.setVertexBytes(&uniforms, length: MemoryLayout<PackedGpuUniforms>.stride, index: 1)
    encoder.setFragmentBytes(&uniforms, length: MemoryLayout<PackedGpuUniforms>.stride, index: 1)
    encoder.setFragmentTexture(atlas, index: 0)
    encoder.setFragmentTexture(lutTexture, index: 1)
    encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
  }
}
