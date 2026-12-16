package com.vanillax.radarng.gpulayer

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.opengl.GLES30
import android.opengl.GLUtils
import android.util.LruCache
import java.net.HttpURLConnection
import java.net.URL
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.FutureTask
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

object PackedRadarGlesRenderer {
  const val VERTEX_SHADER = """#version 300 es
uniform mat4 u_matrix;
uniform vec4 u_uv;
in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = u_uv.xy + a_pos * u_uv.zw;
  gl_Position = u_matrix * vec4(a_pos, 0.0, 1.0);
}"""

  const val FRAGMENT_SHADER = """#version 300 es
precision highp float;
precision highp int;
uniform sampler2D u_atlas;
uniform sampler2D u_lut;
uniform ivec2 u_origin;
uniform int u_channel;
uniform int u_size;
uniform int u_stride;
uniform int u_smooth;
uniform float u_opacity;
in vec2 v_uv;
out vec4 fragColor;
int code(ivec2 p) {
  vec3 t = texelFetch(u_atlas, u_origin + p, 0).rgb;
  float c = u_channel == 0 ? t.r : (u_channel == 1 ? t.g : t.b);
  return int(c * 255.0 + 0.5);
}
vec4 bspline(float t) {
  float s = 1.0 - t;
  float t2 = t * t;
  return vec4(s * s * s, 3.0 * t2 * t - 6.0 * t2 + 4.0, -3.0 * t2 * t + 3.0 * t2 + 3.0 * t + 1.0, t2 * t) / 6.0;
}
void main() {
  ivec2 maxCoord = ivec2(u_size - 1);
  if (u_smooth == 1) {
    vec2 f = v_uv * float(u_size) - 0.5;
    vec2 i = floor(f);
    vec4 wx = bspline(f.x - i.x);
    vec4 wy = bspline(f.y - i.y);
    float csum[8] = float[8](0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    float cw[8] = float[8](0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    float coverage = 0.0;
    for (int y = 0; y < 4; y++) {
      for (int x = 0; x < 4; x++) {
        int c = code(clamp(ivec2(i) + ivec2(x - 1, y - 1), ivec2(0), maxCoord));
        int k = u_stride > 0 ? min(c / u_stride, 7) : 0;
        int q = u_stride > 0 ? c - (c / u_stride) * u_stride : c;
        if (q == 0) continue;
        float w = wx[x] * wy[y];
        coverage += w;
        csum[k] += w * float(q);
        cw[k] += w;
      }
    }
    int best = 0;
    for (int k = 1; k < 8; k++) if (cw[k] > cw[best]) best = k;
    if (cw[best] <= 0.0) discard;
    int qmax = u_stride > 0 ? u_stride - 1 : 255;
    int lutBase = u_stride > 0 ? best * u_stride : 0;
    float m = clamp(csum[best] / cw[best], 1.0, float(qmax));
    int lo = int(floor(m));
    int hi = min(lo + 1, qmax);
    vec4 c0 = texelFetch(u_lut, ivec2(lutBase + lo, 0), 0);
    vec4 c1 = texelFetch(u_lut, ivec2(lutBase + hi, 0), 0);
    vec4 p = mix(vec4(c0.rgb * c0.a, c0.a), vec4(c1.rgb * c1.a, c1.a), m - float(lo));
    float a = u_opacity * smoothstep(0.15, 0.65, coverage);
    if (p.a * a <= 0.0) discard;
    fragColor = p * a;
    return;
  }
  vec2 f = v_uv * float(u_size) - 0.5;
  vec2 i = floor(f);
  vec2 w = f - i;
  ivec2 p0 = clamp(ivec2(i), ivec2(0), maxCoord);
  ivec2 p1 = clamp(ivec2(i) + 1, ivec2(0), maxCoord);
  int codes[4] = int[4](code(p0), code(ivec2(p1.x, p0.y)), code(ivec2(p0.x, p1.y)), code(p1));
  float weights[4] = float[4]((1.0 - w.x) * (1.0 - w.y), w.x * (1.0 - w.y), (1.0 - w.x) * w.y, w.x * w.y);
  int cls[4];
  int q[4];
  float coverage = 0.0;
  int best = -1;
  float bestW = -1.0;
  for (int k = 0; k < 4; k++) {
    cls[k] = u_stride > 0 ? codes[k] / u_stride : 0;
    q[k] = u_stride > 0 ? codes[k] - cls[k] * u_stride : codes[k];
    if (q[k] == 0) continue;
    coverage += weights[k];
    if (weights[k] > bestW) { bestW = weights[k]; best = k; }
  }
  if (best < 0) discard;
  float sum = 0.0;
  float wsum = 0.0;
  for (int k = 0; k < 4; k++) {
    if (q[k] == 0 || cls[k] != cls[best]) continue;
    sum += weights[k] * float(q[k]);
    wsum += weights[k];
  }
  float mean = wsum > 0.0 ? sum / wsum : float(q[best]);
  int qmax = u_stride > 0 ? u_stride - 1 : 255;
  int qi = clamp(int(floor(mean + 0.5)), 1, qmax);
  int lutIndex = (u_stride > 0 ? cls[best] * u_stride : 0) + qi;
  vec4 color = texelFetch(u_lut, ivec2(lutIndex, 0), 0);
  float a = color.a * u_opacity * smoothstep(0.15, 0.65, coverage);
  if (a <= 0.0) discard;
  fragColor = vec4(color.rgb * a, a);
}"""

  // Full queue rejects new prefetches instead of growing without bound.
  private val ioExecutor = ThreadPoolExecutor(4, 4, 0L, TimeUnit.MILLISECONDS, ArrayBlockingQueue(64))
  private val inflight = ConcurrentHashMap<String, FutureTask<Unit>>()
  private val generation = AtomicInteger(0)
  private val deadTextureKeys = ConcurrentLinkedQueue<String>()
  private val bitmaps = object : LruCache<String, Bitmap>(64 * 1024 * 1024) {
    override fun sizeOf(key: String, value: Bitmap): Int = value.byteCount
    override fun entryRemoved(evicted: Boolean, key: String, oldValue: Bitmap, newValue: Bitmap?) {
      deadTextureKeys.add(key)
      if (!oldValue.isRecycled) oldValue.recycle()
    }
  }
  private val glTextures = HashMap<String, Int>()
  @Volatile private var lutBytes: ByteArray? = null
  private var lutTextureId: Int = 0
  private var programId: Int = 0

  @Volatile var serverUrl: String = ""
  @Volatile var urlTemplate: String = ""
  @Volatile var currentLayer: String = ""
  @Volatile var currentBucket: String = ""
  @Volatile var currentSlot: Int = 0
  @Volatile var tileSize: Int = 512
  @Volatile var cols: Int = 2
  @Volatile var stride: Int = 0
  @Volatile var smoothMode: Int = 1
  @Volatile var opacity: Float = 0.8f

  fun configure(serverUrl: String, urlTemplate: String, tileSize: Int, cols: Int, stride: Int, smooth: Boolean, lutData: ByteArray): Boolean {
    if (serverUrl.isEmpty() || urlTemplate.isEmpty() || tileSize <= 0 || lutData.size < 256 * 4) return false
    this.serverUrl = serverUrl
    this.urlTemplate = urlTemplate
    this.tileSize = tileSize
    this.cols = maxOf(1, cols)
    this.stride = stride
    this.smoothMode = if (smooth) 1 else 0
    this.lutBytes = lutData
    return true
  }

  fun setFrame(layer: String, bucket: String, slot: Int, smooth: Boolean, opacity: Float) {
    this.currentLayer = layer
    this.currentBucket = bucket
    this.currentSlot = slot
    this.smoothMode = if (smooth) 1 else 0
    this.opacity = opacity
  }

  fun prefetch(layer: String, bucket: String, v: Int, z: Int, x: Int, y: Int) {
    val key = "$layer|$bucket|$z/$x/$y|$v"
    if (bitmaps.get(key) != null || serverUrl.isEmpty() || urlTemplate.isEmpty()) return
    val resolved = urlTemplate
      .replace("{layer}", layer)
      .replace("{bucket}", bucket)
      .replace("{z}", z.toString())
      .replace("{x}", x.toString())
      .replace("{y}", y.toString())
      .replace("{v}", v.toString())
    val url = "$serverUrl$resolved"
    val gen = generation.get()
    lateinit var task: FutureTask<Unit>
    task = FutureTask(Runnable {
      try {
        download(url, key, gen)
      } finally {
        inflight.remove(url, task)
      }
    }, Unit)
    if (inflight.putIfAbsent(url, task) != null) return
    try {
      ioExecutor.execute(task)
    } catch (_: RejectedExecutionException) {
      inflight.remove(url, task)
    }
  }

  private fun download(url: String, key: String, gen: Int) {
    try {
      val conn = (URL(url).openConnection() as HttpURLConnection).apply {
        connectTimeout = 8000
        readTimeout = 10000
      }
      try {
        if (conn.responseCode != 200) return
        val opts = BitmapFactory.Options().apply { inPreferredConfig = Bitmap.Config.ARGB_8888 }
        val bmp = BitmapFactory.decodeStream(conn.inputStream, null, opts) ?: return
        // A download that outlived clear() must not refill the cache.
        if (gen == generation.get()) bitmaps.put(key, bmp) else bmp.recycle()
      } finally {
        conn.disconnect()
      }
    } catch (_: Throwable) {}
  }

  fun clear() {
    generation.incrementAndGet()
    inflight.values.forEach { it.cancel(true) }
    inflight.clear()
    ioExecutor.purge()
    bitmaps.evictAll()
    lutBytes = null
    currentLayer = ""
    currentBucket = ""
  }

  fun ensureLutTexture(): Int {
    val bytes = lutBytes ?: return 0
    if (lutTextureId == 0) {
      val ids = IntArray(1)
      GLES30.glGenTextures(1, ids, 0)
      lutTextureId = ids[0]
    }
    val buf = ByteBuffer.allocateDirect(bytes.size).order(ByteOrder.nativeOrder()).put(bytes)
    buf.position(0)
    GLES30.glBindTexture(GLES30.GL_TEXTURE_2D, lutTextureId)
    GLES30.glTexParameteri(GLES30.GL_TEXTURE_2D, GLES30.GL_TEXTURE_MIN_FILTER, GLES30.GL_NEAREST)
    GLES30.glTexParameteri(GLES30.GL_TEXTURE_2D, GLES30.GL_TEXTURE_MAG_FILTER, GLES30.GL_NEAREST)
    GLES30.glTexImage2D(GLES30.GL_TEXTURE_2D, 0, GLES30.GL_RGBA8, 256, 1, 0, GLES30.GL_RGBA, GLES30.GL_UNSIGNED_BYTE, buf)
    return lutTextureId
  }

  // GL thread only: deletes textures whose bitmap left the cache, and the LUT after clear().
  fun releaseDeadTextures() {
    while (true) {
      val key = deadTextureKeys.poll() ?: break
      glTextures.remove(key)?.let { GLES30.glDeleteTextures(1, intArrayOf(it), 0) }
    }
    if (lutBytes == null && lutTextureId != 0) {
      GLES30.glDeleteTextures(1, intArrayOf(lutTextureId), 0)
      lutTextureId = 0
    }
  }

  fun bindAtlasTexture(key: String): Int {
    releaseDeadTextures()
    glTextures[key]?.let { return it }
    val bmp = bitmaps.get(key) ?: return 0
    val ids = IntArray(1)
    GLES30.glGenTextures(1, ids, 0)
    GLES30.glBindTexture(GLES30.GL_TEXTURE_2D, ids[0])
    GLES30.glTexParameteri(GLES30.GL_TEXTURE_2D, GLES30.GL_TEXTURE_MIN_FILTER, GLES30.GL_NEAREST)
    GLES30.glTexParameteri(GLES30.GL_TEXTURE_2D, GLES30.GL_TEXTURE_MAG_FILTER, GLES30.GL_NEAREST)
    GLUtils.texImage2D(GLES30.GL_TEXTURE_2D, 0, bmp, 0)
    glTextures[key] = ids[0]
    return ids[0]
  }
}
