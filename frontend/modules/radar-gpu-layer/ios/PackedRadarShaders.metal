#include <metal_stdlib>
using namespace metal;

struct RadarVertexIn {
  float2 pos [[attribute(0)]];
};

struct RadarVertexOut {
  float4 position [[position]];
  float2 vUv;
};

struct RadarUniforms {
  float4x4 matrix;
  float4 uvRect;
  int2 origin;
  int channel;
  int tileSize;
  int stride;
  int smoothMode;
  float opacity;
};

vertex RadarVertexOut packedRadarVertex(
    RadarVertexIn in [[stage_in]],
    constant RadarUniforms &u [[buffer(1)]]) {
  RadarVertexOut out;
  out.vUv = u.uvRect.xy + in.pos * u.uvRect.zw;
  out.position = u.matrix * float4(in.pos, 0.0, 1.0);
  return out;
}

static inline int readCode(texture2d<float> atlas, int2 p, int2 origin, int channel) {
  float3 t = atlas.read(uint2(origin + p), 0).rgb;
  float c = channel == 0 ? t.r : (channel == 1 ? t.g : t.b);
  return int(c * 255.0 + 0.5);
}

static inline float4 bspline(float t) {
  float s = 1.0 - t;
  float t2 = t * t;
  return float4(
    s * s * s,
    3.0 * t2 * t - 6.0 * t2 + 4.0,
    -3.0 * t2 * t + 3.0 * t2 + 3.0 * t + 1.0,
    t2 * t
  ) / 6.0;
}

fragment float4 packedRadarFragment(
    RadarVertexOut in [[stage_in]],
    texture2d<float> atlas [[texture(0)]],
    texture2d<float> lut [[texture(1)]],
    constant RadarUniforms &u [[buffer(1)]]) {
  int2 maxCoord = int2(u.tileSize - 1);
  if (u.smoothMode == 1) {
    float2 f = in.vUv * float(u.tileSize) - 0.5;
    float2 i = floor(f);
    float4 wx = bspline(f.x - i.x);
    float4 wy = bspline(f.y - i.y);
    float csum[8] = {0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0};
    float cw[8] = {0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0};
    float coverage = 0.0;
    for (int y = 0; y < 4; y++) {
      for (int x = 0; x < 4; x++) {
        int c = readCode(atlas, clamp(int2(i) + int2(x - 1, y - 1), int2(0), maxCoord), u.origin, u.channel);
        int k = u.stride > 0 ? min(c / u.stride, 7) : 0;
        int q = u.stride > 0 ? c - (c / u.stride) * u.stride : c;
        if (q == 0) continue;
        float w = wx[x] * wy[y];
        coverage += w;
        csum[k] += w * float(q);
        cw[k] += w;
      }
    }
    int best = 0;
    for (int k = 1; k < 8; k++) if (cw[k] > cw[best]) best = k;
    if (cw[best] <= 0.0) discard_fragment();
    int qmax = u.stride > 0 ? u.stride - 1 : 255;
    int lutBase = u.stride > 0 ? best * u.stride : 0;
    float m = clamp(csum[best] / cw[best], 1.0, float(qmax));
    int lo = int(floor(m));
    int hi = min(lo + 1, qmax);
    float4 c0 = lut.read(uint2(lutBase + lo, 0), 0);
    float4 c1 = lut.read(uint2(lutBase + hi, 0), 0);
    float4 p = mix(float4(c0.rgb * c0.a, c0.a), float4(c1.rgb * c1.a, c1.a), m - float(lo));
    float a = u.opacity * smoothstep(0.15, 0.65, coverage);
    if (p.a * a <= 0.0) discard_fragment();
    return p * a;
  }

  float2 f = in.vUv * float(u.tileSize) - 0.5;
  float2 i = floor(f);
  float2 w = f - i;
  int2 p0 = clamp(int2(i), int2(0), maxCoord);
  int2 p1 = clamp(int2(i) + 1, int2(0), maxCoord);
  int codes[4] = {
    readCode(atlas, p0, u.origin, u.channel),
    readCode(atlas, int2(p1.x, p0.y), u.origin, u.channel),
    readCode(atlas, int2(p0.x, p1.y), u.origin, u.channel),
    readCode(atlas, p1, u.origin, u.channel)
  };
  float weights[4] = {(1.0 - w.x) * (1.0 - w.y), w.x * (1.0 - w.y), (1.0 - w.x) * w.y, w.x * w.y};
  int cls[4];
  int qv[4];
  float coverage = 0.0;
  int best = -1;
  float bestW = -1.0;
  for (int k = 0; k < 4; k++) {
    cls[k] = u.stride > 0 ? codes[k] / u.stride : 0;
    qv[k] = u.stride > 0 ? codes[k] - cls[k] * u.stride : codes[k];
    if (qv[k] == 0) continue;
    coverage += weights[k];
    if (weights[k] > bestW) { bestW = weights[k]; best = k; }
  }
  if (best < 0) discard_fragment();
  float sum = 0.0;
  float wsum = 0.0;
  for (int k = 0; k < 4; k++) {
    if (qv[k] == 0 || cls[k] != cls[best]) continue;
    sum += weights[k] * float(qv[k]);
    wsum += weights[k];
  }
  float mean = wsum > 0.0 ? sum / wsum : float(qv[best]);
  int qmax = u.stride > 0 ? u.stride - 1 : 255;
  int qi = clamp(int(floor(mean + 0.5)), 1, qmax);
  int lutIndex = (u.stride > 0 ? cls[best] * u.stride : 0) + qi;
  float4 color = lut.read(uint2(lutIndex, 0), 0);
  float a = color.a * u.opacity * smoothstep(0.15, 0.65, coverage);
  if (a <= 0.0) discard_fragment();
  return float4(color.rgb * a, a);
}
