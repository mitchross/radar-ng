/**
 * MapLibre custom layer that draws packed data tiles (docs/reference/packed-tiles.md): one atlas
 * texture per (layer, bucket, tile), colored on the GPU through a 256-entry table.
 * Changing frame, palette or opacity re-renders without any network request.
 * Mercator only: under globe projection the layer draws nothing.
 */
import type { CustomLayerInterface, CustomRenderMethodInput, Map as MLMap } from "maplibre-gl";
import { timings } from "../timings";
import type { PaletteId } from "../palettes";
import { colorTable, type ServerPalettes } from "./colorTables";
import {
  atlasSize,
  buildRampLut,
  locateFrame,
  packedTileUrl,
  parsePackedMeta,
  slotAddress,
  tileCover,
  tileMatrix,
  type FrameLocation,
  type PackedMeta,
  type TileId,
} from "./format";

export interface PackedFrameRef {
  /** The manifest layer the frame belongs to (radar, radar-composite, nowcast, ...). */
  layer: string;
  timestamp: string;
}

interface Entry {
  /** null: the server had no tile (204) or the fetch failed. */
  tex: WebGLTexture | null;
  /** Slots the tile holds at least: the bucket's slot count when it was requested. */
  slots: number;
  bytes: number;
  /** Set on failure: refetch after this time. */
  retryAt?: number;
}

interface Request {
  key: string;
  url: string;
  slots: number;
}

const CONCURRENCY = 6;
/** GPU budget for atlases; a full 24-slot atlas is 1024 x 2048 (8 MB as RGBA). */
const MAX_BYTES = 384 * 2 ** 20;
/** Prefetch stops once the loop ahead of the playhead needs this much. */
const PREFETCH_BYTES = 256 * 2 ** 20;
const MAX_ENTRIES = 1000;
const MAX_COVER_TILES = 36;
const UPLOADS_PER_FRAME = 4;
const RETRY_MS = 30_000;
const MOVE_THROTTLE_MS = 150;

const VERTEX = `#version 300 es
uniform mat4 u_matrix;
uniform vec4 u_uv;
in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = u_uv.xy + a_pos * u_uv.zw;
  gl_Position = u_matrix * vec4(a_pos, 0.0, 1.0);
}`;

/**
 * Manual bilinear over decoded texels; filter.ts (smoothSample, sampleColor) is the tested
 * TypeScript twin of this math, keep them in step. The atlas and the LUT stay NEAREST: raw codes must
 * never be blended, and a linear LUT fetch would blend across class ramps.
 * u_smooth = 0 is PR #364's stepped path, unchanged (bilinear, rounded q, one LUT entry).
 * u_smooth = 1 (smoothMain) samples a 4x4 cubic B-spline and blends the fractional q between the
 * two neighbouring entries of the same class, on a smooth LUT.
 */
export const FRAGMENT = `#version 300 es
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
// Cubic B-spline weights of the 4 taps around a texel fraction t (non-negative, sum to 1).
vec4 bspline(float t) {
  float s = 1.0 - t;
  float t2 = t * t;
  return vec4(s * s * s, 3.0 * t2 * t - 6.0 * t2 + 4.0, -3.0 * t2 * t + 3.0 * t2 + 3.0 * t + 1.0, t2 * t) / 6.0;
}
// Smooth mode: 4x4 B-spline over the texels instead of 2x2 bilinear, with #364's rules: missing
// taps only lower coverage, the class with the most weight wins, and only its taps are averaged.
// The fractional mean q blends the class's two neighbouring LUT entries (lutBlend in shared/packed).
void smoothMain() {
  vec2 f = v_uv * float(u_size) - 0.5;
  vec2 i = floor(f);
  vec4 wx = bspline(f.x - i.x);
  vec4 wy = bspline(f.y - i.y);
  float csum[8] = float[8](0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
  float cw[8] = float[8](0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
  float coverage = 0.0;
  for (int y = 0; y < 4; y++) {
    for (int x = 0; x < 4; x++) {
      int c = code(clamp(ivec2(i) + ivec2(x - 1, y - 1), ivec2(0), ivec2(u_size - 1)));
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
  int base = u_stride > 0 ? best * u_stride : 0;
  float m = clamp(csum[best] / cw[best], 1.0, float(qmax));
  int lo = int(floor(m));
  int hi = min(lo + 1, qmax);
  vec4 c0 = texelFetch(u_lut, ivec2(base + lo, 0), 0);
  vec4 c1 = texelFetch(u_lut, ivec2(base + hi, 0), 0);
  vec4 p = mix(vec4(c0.rgb * c0.a, c0.a), vec4(c1.rgb * c1.a, c1.a), m - float(lo));
  float a = u_opacity * smoothstep(0.15, 0.65, coverage);
  if (p.a * a <= 0.0) discard;
  fragColor = p * a;
}
void main() {
  if (u_smooth == 1) {
    smoothMain();
    return;
  }
  vec2 f = v_uv * float(u_size) - 0.5;
  vec2 i = floor(f);
  vec2 w = f - i;
  // Clamped to this slot's block: never a neighbouring block of the atlas.
  ivec2 p0 = clamp(ivec2(i), ivec2(0), ivec2(u_size - 1));
  ivec2 p1 = clamp(ivec2(i) + 1, ivec2(0), ivec2(u_size - 1));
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
}`;

type Uniform = "u_matrix" | "u_uv" | "u_atlas" | "u_lut" | "u_origin" | "u_channel" | "u_size" | "u_stride" | "u_smooth" | "u_opacity";

const tileKey = (layer: string, bucket: string, t: TileId) => `${layer}|${bucket}|${t.z}/${t.x}/${t.y}`;

export class PackedRadarLayer implements CustomLayerInterface {
  readonly id = "packed-radar";
  readonly type = "custom" as const;
  readonly renderingMode = "2d" as const;
  /** True when WebGL setup failed; callers fall back to raster frames. */
  failed = false;

  private map: MLMap | null = null;
  private gl: WebGL2RenderingContext | null = null;
  private program: WebGLProgram | null = null;
  private vao: WebGLVertexArrayObject | null = null;
  private buffer: WebGLBuffer | null = null;
  private uniforms = {} as Record<Uniform, WebGLUniformLocation | null>;

  private metas: Record<string, PackedMeta> = {};
  /** layer -> timestamp -> slot, rebuilt per manifest. */
  private index = new Map<string, Map<string, FrameLocation | null>>();
  private server: ServerPalettes | null = null;
  private sequence: PackedFrameRef[] = [];
  private frame: PackedFrameRef | null = null;
  private luts = new Map<string, WebGLTexture>();

  /** Tile atlases, least recently drawn first. */
  private entries = new Map<string, Entry>();
  private bytes = 0;
  private wanted = new Set<string>();
  private queue: Request[] = [];
  private inflight = new Map<string, AbortController>();
  private uploads: { req: Request; bitmap: ImageBitmap }[] = [];
  private matrix = new Float32Array(16);
  private moveTimer: number | undefined;
  private onVisibility = () => {
    if (document.visibilityState === "visible") this.schedule();
  };

  constructor(
    private palette: PaletteId,
    private opacity: number,
    /** Smooth colour ramps (default) or the server's stepped bands; see FRAGMENT. */
    private smooth = true,
  ) {}

  // ---------- public API ----------

  /** Reads `layers.<layer>.packed` from a manifest; unusable metadata is ignored. */
  setManifest(manifest: { layers: Record<string, { packed?: unknown }> } | null) {
    const metas: Record<string, PackedMeta> = {};
    for (const [layer, entry] of Object.entries(manifest?.layers ?? {})) {
      const meta = parsePackedMeta(entry.packed);
      if (meta) metas[layer] = meta;
    }
    this.metas = metas;
    this.index = new Map();
    this.schedule();
    this.repaint();
  }

  setServerPalettes(server: ServerPalettes | null) {
    this.server = server;
    this.dropLuts();
    this.repaint();
  }

  /** True when this layer can draw the frame: packed metadata, a slot for it, and a color table. */
  covers(layer: string, timestamp: string): boolean {
    const meta = this.metas[layer];
    return !this.failed && Boolean(meta && colorTable(this.server, this.palette, meta.color_key) && this.locate(layer, timestamp));
  }

  /** The playback order of the packed frames; prefetch follows it from the current frame. */
  setSequence(refs: PackedFrameRef[]) {
    this.sequence = refs;
    this.schedule();
  }

  setFrame(ref: PackedFrameRef | null) {
    if (ref?.layer === this.frame?.layer && ref?.timestamp === this.frame?.timestamp) return;
    this.frame = ref;
    this.schedule();
    this.repaint();
  }

  setOpacity(opacity: number) {
    this.opacity = opacity;
    this.repaint();
  }

  setPalette(palette: PaletteId) {
    this.palette = palette;
    this.repaint();
  }

  /** Smooth ramps or stepped bands. Only the table and a uniform change: no tile is refetched. */
  setSmooth(smooth: boolean) {
    if (smooth === this.smooth) return;
    this.smooth = smooth;
    this.repaint();
  }

  /** Every tile in view for the frame's bucket is settled (drawn, empty, or failed). */
  isFrameReady(ref: PackedFrameRef): boolean {
    const meta = this.metas[ref.layer];
    const loc = this.locate(ref.layer, ref.timestamp);
    if (!meta || !loc || !this.map) return true;
    for (const t of this.cover(meta)) {
      const e = this.entries.get(tileKey(ref.layer, loc.bucket, t));
      // A failed tile counts as settled so playback does not stall on it.
      if (!e || (e.slots <= loc.slot && e.retryAt === undefined)) return false;
    }
    return true;
  }

  destroy() {
    for (const ctrl of this.inflight.values()) ctrl.abort();
    this.inflight.clear();
    this.queue = [];
    for (const u of this.uploads) u.bitmap.close();
    this.uploads = [];
    if (this.map?.getLayer(this.id)) this.map.removeLayer(this.id);
    const gl = this.gl;
    if (gl) for (const e of this.entries.values()) if (e.tex) gl.deleteTexture(e.tex);
    this.entries.clear();
    this.bytes = 0;
    this.dropLuts();
    this.gl = null;
  }

  // ---------- CustomLayerInterface ----------

  onAdd(map: MLMap, gl: WebGL2RenderingContext) {
    this.map = map;
    this.gl = gl;
    try {
      this.program = linkProgram(gl, VERTEX, FRAGMENT);
    } catch (err) {
      console.error("packed radar: WebGL setup failed, using raster tiles", err);
      this.failed = true;
      return;
    }
    for (const name of ["u_matrix", "u_uv", "u_atlas", "u_lut", "u_origin", "u_channel", "u_size", "u_stride", "u_smooth", "u_opacity"] as Uniform[]) {
      this.uniforms[name] = gl.getUniformLocation(this.program, name);
    }
    this.buffer = gl.createBuffer();
    this.vao = gl.createVertexArray();
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);
    const loc = gl.getAttribLocation(this.program, "a_pos");
    gl.enableVertexAttribArray(loc);
    gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
    gl.bindVertexArray(null);
    map.on("move", this.onMove);
    document.addEventListener("visibilitychange", this.onVisibility);
    // After the caller's setFrame in the same task, so the current bucket is fetched first.
    queueMicrotask(() => this.schedule());
  }

  onRemove(map: MLMap, gl: WebGL2RenderingContext) {
    map.off("move", this.onMove);
    document.removeEventListener("visibilitychange", this.onVisibility);
    window.clearTimeout(this.moveTimer);
    this.moveTimer = undefined;
    if (this.program) gl.deleteProgram(this.program);
    if (this.vao) gl.deleteVertexArray(this.vao);
    if (this.buffer) gl.deleteBuffer(this.buffer);
    this.program = this.vao = this.buffer = null;
    // Atlases and tables stay: a style switch re-adds the layer on the same GL context.
  }

  render(gl: WebGL2RenderingContext, options: CustomRenderMethodInput) {
    if (!this.program || !this.vao) return;
    this.uploadPending(gl);
    const ref = this.frame;
    if (!ref || this.map?.getProjection()?.type === "globe") return;
    const meta = this.metas[ref.layer];
    const loc = this.locate(ref.layer, ref.timestamp);
    if (!meta || !loc) return;
    const lut = this.lut(gl, meta);
    if (!lut) return;

    const { channel, x0, y0 } = slotAddress(loc.slot, meta.cols, meta.tile_size);
    gl.useProgram(this.program);
    gl.bindVertexArray(this.vao);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, lut);
    gl.uniform1i(this.uniforms.u_lut, 1);
    gl.activeTexture(gl.TEXTURE0);
    gl.uniform1i(this.uniforms.u_atlas, 0);
    gl.uniform2i(this.uniforms.u_origin, x0, y0);
    gl.uniform1i(this.uniforms.u_channel, channel);
    gl.uniform1i(this.uniforms.u_size, meta.tile_size);
    gl.uniform1i(this.uniforms.u_stride, meta.types?.stride ?? 0);
    gl.uniform1i(this.uniforms.u_smooth, this.smooth ? 1 : 0);
    gl.uniform1f(this.uniforms.u_opacity, this.opacity);

    const main = options.defaultProjectionData.mainMatrix;
    for (const t of this.cover(meta)) {
      const hit = this.drawable(ref.layer, loc, meta, t);
      if (!hit) continue;
      const d = 2 ** (t.z - hit.tile.z);
      gl.bindTexture(gl.TEXTURE_2D, hit.tex);
      gl.uniformMatrix4fv(this.uniforms.u_matrix, false, tileMatrix(main, t, this.matrix));
      gl.uniform4f(this.uniforms.u_uv, (t.x - hit.tile.x * d) / d, (t.y - hit.tile.y * d) / d, 1 / d, 1 / d);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    }
    gl.bindVertexArray(null);
  }

  // ---------- drawing ----------

  /** The tile's own atlas, else the nearest loaded ancestor (drawn as a sub-rectangle). */
  private drawable(layer: string, loc: FrameLocation, meta: PackedMeta, t: TileId): { tex: WebGLTexture; tile: TileId } | null {
    for (let z = t.z; z >= meta.min_zoom; z--) {
      const d = 2 ** (t.z - z);
      const tile = { z, x: Math.floor(t.x / d), y: Math.floor(t.y / d) };
      const key = tileKey(layer, loc.bucket, tile);
      const e = this.entries.get(key);
      if (!e || e.slots <= loc.slot) continue;
      // A 204 means no data anywhere under that tile; a failure lets an ancestor stand in.
      if (!e.tex) {
        if (e.retryAt === undefined) return null;
        continue;
      }
      this.entries.delete(key);
      this.entries.set(key, e);
      return { tex: e.tex, tile };
    }
    return null;
  }

  private lut(gl: WebGL2RenderingContext, meta: PackedMeta): WebGLTexture | null {
    const key = `${this.smooth ? "smooth" : "stepped"}|${this.palette}|${meta.color_key}|${meta.scale}|${meta.offset}|${meta.types?.stride ?? 0}|${meta.types?.classes.join(",") ?? ""}`;
    const existing = this.luts.get(key);
    if (existing) return existing;
    const table = colorTable(this.server, this.palette, meta.color_key);
    if (!table) return null;
    const tex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 256, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, buildRampLut(table, meta.scale, meta.offset, meta.types, this.smooth));
    setNearest(gl);
    this.luts.set(key, tex);
    return tex;
  }

  private dropLuts() {
    if (this.gl) for (const tex of this.luts.values()) this.gl.deleteTexture(tex);
    this.luts.clear();
  }

  private cover(meta: PackedMeta): TileId[] {
    const map = this.map;
    if (!map) return [];
    const b = map.getBounds();
    const tiles = tileCover({ west: b.getWest(), south: b.getSouth(), east: b.getEast(), north: b.getNorth() }, map.getZoom(), meta.min_zoom, meta.max_zoom, MAX_COVER_TILES);
    if (tiles.length > 1) {
      let cx = 0;
      let cy = 0;
      for (const t of tiles) { cx += t.x; cy += t.y; }
      cx /= tiles.length;
      cy /= tiles.length;
      tiles.sort((a, b) => ((a.x - cx) ** 2 + (a.y - cy) ** 2) - ((b.x - cx) ** 2 + (b.y - cy) ** 2));
    }
    return tiles;
  }

  private locate(layer: string, timestamp: string): FrameLocation | null {
    let byTime = this.index.get(layer);
    if (!byTime) this.index.set(layer, (byTime = new Map()));
    let loc = byTime.get(timestamp);
    if (loc === undefined) byTime.set(timestamp, (loc = locateFrame(this.metas[layer], timestamp)));
    return loc;
  }

  private repaint() {
    this.map?.triggerRepaint();
  }

  private onMove = () => {
    if (this.moveTimer !== undefined) return;
    this.moveTimer = window.setTimeout(() => {
      this.moveTimer = undefined;
      this.schedule();
    }, MOVE_THROTTLE_MS);
  };

  // ---------- fetching ----------

  /** Buckets in playback order from the current frame, each once. */
  private bucketOrder(): { layer: string; loc: FrameLocation }[] {
    const seq = this.sequence;
    const cur = this.frame;
    const i = cur ? seq.findIndex((r) => r.layer === cur.layer && r.timestamp === cur.timestamp) : -1;
    const refs = i >= 0 ? [...seq.slice(i), ...seq.slice(0, i)] : cur ? [cur, ...seq] : seq;
    const seen = new Set<string>();
    const out: { layer: string; loc: FrameLocation }[] = [];
    for (const r of refs) {
      const loc = this.locate(r.layer, r.timestamp);
      if (!loc || seen.has(`${r.layer}|${loc.bucket}`)) continue;
      seen.add(`${r.layer}|${loc.bucket}`);
      out.push({ layer: r.layer, loc });
    }
    return out;
  }

  /** Recomputes which atlases the view and loop need, aborts the rest, and starts fetches. */
  private schedule() {
    if (!this.map || this.failed || document.visibilityState === "hidden") return;
    const now = Date.now();
    this.wanted = new Set();
    this.queue = [];
    let budget = 0;
    for (const { layer, loc } of this.bucketOrder()) {
      if (budget > PREFETCH_BYTES) break;
      const meta = this.metas[layer];
      const tiles = this.cover(meta);
      const { width, height } = atlasSize(loc.slots, meta.cols, meta.tile_size);
      budget += width * height * 4 * tiles.length;
      for (const t of tiles) {
        const key = tileKey(layer, loc.bucket, t);
        this.wanted.add(key);
        const e = this.entries.get(key);
        if (e && (e.retryAt === undefined ? e.slots >= loc.slots : e.retryAt > now)) continue;
        if (this.inflight.has(key)) continue;
        if (this.uploads.some((u) => u.req.key === key && u.req.slots >= loc.slots)) continue;
        this.queue.push({ key, url: packedTileUrl(meta.url_template, layer, loc.bucket, t, loc.v), slots: loc.slots });
      }
    }
    for (const [key, ctrl] of this.inflight) {
      if (this.wanted.has(key)) continue;
      ctrl.abort();
      this.inflight.delete(key);
    }
    this.pump();
  }

  private pump() {
    while (this.inflight.size < CONCURRENCY && this.queue.length) {
      const req = this.queue.shift()!;
      if (this.wanted.has(req.key) && !this.inflight.has(req.key)) void this.fetchTile(req);
    }
  }

  private async fetchTile(req: Request) {
    const ctrl = new AbortController();
    this.inflight.set(req.key, ctrl);
    const started = performance.now();
    try {
      const res = await fetch(req.url, { signal: ctrl.signal });
      if (res.status === 204) this.store(req, null);
      else if (!res.ok) throw new Error(`${req.url}: ${res.status}`);
      else {
        const bitmap = await createImageBitmap(await res.blob(), { premultiplyAlpha: "none", colorSpaceConversion: "none" });
        if (ctrl.signal.aborted) bitmap.close();
        else this.uploads.push({ req, bitmap });
      }
      if (!ctrl.signal.aborted) timings.record("tile", performance.now() - started);
    } catch (err) {
      if (!ctrl.signal.aborted) {
        timings.record("tile", performance.now() - started, "error");
        console.warn("packed radar tile failed", err);
        this.store(req, null, Date.now() + RETRY_MS);
      }
    } finally {
      if (this.inflight.get(req.key) === ctrl) this.inflight.delete(req.key);
      this.pump();
      this.repaint();
    }
  }

  /** GL work happens only inside render, where MapLibre resets its cached GL state afterwards. */
  private uploadPending(gl: WebGL2RenderingContext) {
    let uploaded = 0;
    while (uploaded < UPLOADS_PER_FRAME && this.uploads.length) {
      const { req, bitmap } = this.uploads.shift()!;
      const cur = this.entries.get(req.key);
      if (!this.wanted.has(req.key) || (cur && cur.retryAt === undefined && cur.slots >= req.slots)) {
        bitmap.close();
        continue;
      }
      const tex = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, tex);
      // RGB8 keeps all three slots; ImageBitmap uploads ignore the UNPACK_* premultiply/flip flags.
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB8, gl.RGB, gl.UNSIGNED_BYTE, bitmap);
      setNearest(gl);
      this.store(req, tex, undefined, bitmap.width * bitmap.height * 4);
      bitmap.close();
      uploaded++;
    }
    if (this.uploads.length) this.repaint();
    if (uploaded) this.evict(gl);
  }

  private store(req: Request, tex: WebGLTexture | null, retryAt?: number, bytes = 0) {
    const old = this.entries.get(req.key);
    // A failed refetch keeps the older atlas, which still holds its slots.
    if (old?.tex && !tex) {
      if (retryAt !== undefined) {
        this.entries.delete(req.key);
        this.entries.set(req.key, { ...old, retryAt });
        return;
      }
    }
    if (old?.tex) {
      this.gl?.deleteTexture(old.tex);
      this.bytes -= old.bytes;
    }
    this.entries.delete(req.key);
    this.entries.set(req.key, { tex, slots: req.slots, bytes, retryAt });
    this.bytes += bytes;
  }

  private evict(gl: WebGL2RenderingContext) {
    for (const [key, e] of this.entries) {
      if (this.bytes <= MAX_BYTES && this.entries.size <= MAX_ENTRIES) break;
      if (this.wanted.has(key)) continue;
      if (e.tex) gl.deleteTexture(e.tex);
      this.bytes -= e.bytes;
      this.entries.delete(key);
    }
  }
}

function setNearest(gl: WebGL2RenderingContext) {
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
}

function linkProgram(gl: WebGL2RenderingContext, vs: string, fs: string): WebGLProgram {
  const compile = (type: number, src: string) => {
    const s = gl.createShader(type)!;
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? "shader compile failed");
    return s;
  };
  const p = gl.createProgram();
  const v = compile(gl.VERTEX_SHADER, vs);
  const f = compile(gl.FRAGMENT_SHADER, fs);
  gl.attachShader(p, v);
  gl.attachShader(p, f);
  gl.linkProgram(p);
  gl.deleteShader(v);
  gl.deleteShader(f);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? "program link failed");
  return p;
}
