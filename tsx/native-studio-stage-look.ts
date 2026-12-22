import type { ShaderUniform } from "nsh";

import { DEFAULT_FILTERS, type StudioLayer, type StudioMask } from "./native-studio-state";

export type Area = { left: number; top: number; right: number; bottom: number };

const GROUP_SPILL = 256;
const TEXT_SPILL = 24;
const BLUR_REACH = 3;

export const LOOK_SOURCE = `
struct Uniforms {
  area: vec4f,
  mask: vec4f,
  tone: vec4f,
  tint: vec4f,
}

fn gaussian(x: f32, sigma: f32) -> f32 {
  return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.5066282746 * sigma);
}

fn integral(x: f32) -> f32 {
  let s = sign(x);
  let a = abs(x);
  let d = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
  return s - s / (d * d * d * d);
}

fn half_width(y: f32, corner: f32, half_size: vec2f) -> f32 {
  if (corner < 0.0) {
    let t = y / half_size.y;
    return half_size.x * sqrt(max(0.0, 1.0 - t * t));
  }
  let delta = min(half_size.y - corner - abs(y), 0.0);
  return half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
}

fn soft(p: vec2f, half_size: vec2f, corner: f32, sigma: f32) -> f32 {
  let low = max(p.y - half_size.y, -3.0 * sigma);
  let high = min(p.y + half_size.y, 3.0 * sigma);
  if (low >= high) { return 0.0; }
  let step = (high - low) / 20.0;
  let k = 0.70710678 / sigma;
  var total = 0.0;
  for (var i = 0; i < 20; i++) {
    let y = low + step * (f32(i) + 0.5);
    let reach = half_width(p.y - y, corner, half_size);
    total += 0.5 * (integral((p.x + reach) * k) - integral((p.x - reach) * k)) * gaussian(y, sigma) * step;
  }
  return total;
}

fn hard(p: vec2f, half_size: vec2f, corner: f32) -> f32 {
  if (corner < 0.0) {
    let unit = length(p / half_size);
    let slope = length(p / (half_size * half_size)) / max(unit, 0.0001);
    return clamp(0.5 - (unit - 1.0) / max(slope, 0.0001) * nsh.scale, 0.0, 1.0);
  }
  let q = abs(p) - half_size + vec2f(corner);
  let distance = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - corner;
  return clamp(0.5 - distance * nsh.scale, 0.0, 1.0);
}

fn saturated(c: vec3f, s: f32) -> vec3f {
  return mix(vec3f(dot(c, vec3f(0.213, 0.715, 0.072))), c, s);
}

fn turned(c: vec3f, angle: f32) -> vec3f {
  let k = cos(angle);
  let s = sin(angle);
  return vec3f(
    dot(c, vec3f(0.213 + k * 0.787 - s * 0.213, 0.715 - k * 0.715 - s * 0.715, 0.072 - k * 0.072 + s * 0.928)),
    dot(c, vec3f(0.213 - k * 0.213 + s * 0.143, 0.715 + k * 0.285 + s * 0.140, 0.072 - k * 0.072 - s * 0.283)),
    dot(c, vec3f(0.213 - k * 0.213 - s * 0.787, 0.715 - k * 0.715 + s * 0.715, 0.072 + k * 0.928 + s * 0.072)),
  );
}

fn browned(c: vec3f) -> vec3f {
  return vec3f(dot(c, vec3f(0.393, 0.769, 0.189)), dot(c, vec3f(0.349, 0.686, 0.168)), dot(c, vec3f(0.272, 0.534, 0.131)));
}

fn colored(source: vec3f) -> vec3f {
  let tone = uniforms.tone;
  let tint = uniforms.tint;
  var c = saturate(source * tone.x);
  c = saturate((c - 0.5) * tone.y + 0.5);
  c = saturate(saturated(c, tone.z));
  c = saturate(turned(c, tone.w));
  c = saturate(mix(c, vec3f(dot(c, vec3f(0.2126, 0.7152, 0.0722))), tint.x));
  c = saturate(mix(c, browned(c), tint.y));
  return mix(c, vec3f(1.0) - c, tint.z);
}

fn shade(uv: vec2f) -> vec4f {
  let content = sample_content(uv);
  var coverage = 1.0;
  if (uniforms.tint.w > 0.5) {
    let p = uv * nsh.size - uniforms.area.xy;
    if (uniforms.mask.y > 0.0) {
      coverage = soft(p, uniforms.area.zw, uniforms.mask.x, uniforms.mask.y);
    } else {
      coverage = hard(p, uniforms.area.zw, uniforms.mask.x);
    }
    if (uniforms.mask.z > 0.5) { coverage = 1.0 - coverage; }
  }
  return vec4f(colored(content.rgb), content.a * clamp(coverage, 0.0, 1.0));
}
`;

export const BLUR_SOURCE = `
struct Uniforms {
  along: vec4f,
}

fn shade(uv: vec2f) -> vec4f {
  var total = vec4f(0.0);
  var weight = 0.0;
  for (var i = -16; i <= 16; i++) {
    let t = f32(i) * 3.0 / 16.0;
    let w = exp(-0.5 * t * t);
    let c = sample_content(uv + uniforms.along.xy * t / nsh.size);
    total += vec4f(c.rgb * c.a, c.a) * w;
    weight += w;
  }
  total = total / weight;
  return vec4f(total.rgb / max(total.a, 0.0001), total.a);
}
`;

export const SHADOW_SOURCE = `
struct Uniforms {
  drop: vec4f,
  color: vec4f,
}

fn shade(uv: vec2f) -> vec4f {
  let content = sample_content(uv);
  let sigma = uniforms.drop.z;
  var total = 0.0;
  var weight = 0.0;
  for (var j = -6; j <= 6; j++) {
    for (var i = -6; i <= 6; i++) {
      let t = vec2f(f32(i), f32(j)) * 0.5;
      let w = exp(-0.5 * dot(t, t));
      total += sample_content(uv - (uniforms.drop.xy + t * sigma) / nsh.size).a * w;
      weight += w;
    }
  }
  let under = uniforms.color.a * total / weight * (1.0 - content.a);
  let alpha = content.a + under;
  return vec4f((content.rgb * content.a + uniforms.color.rgb * under) / max(alpha, 0.0001), alpha);
}
`;

export function hasColorFilters(layer: StudioLayer): boolean {
  return layer.filters !== null && (Object.keys(DEFAULT_FILTERS) as (keyof typeof DEFAULT_FILTERS)[]).some((key) => layer.filters?.[key] !== DEFAULT_FILTERS[key]);
}

export function maskArea(mask: StudioMask, width: number, height: number): Area {
  return { left: mask.x * width, top: mask.y * height, right: (mask.x + mask.width) * width, bottom: (mask.y + mask.height) * height };
}

export function spillOf(layer: StudioLayer, blur: number): number {
  const shadow = layer.shadow === null ? 0 : Math.max(Math.abs(layer.shadow.x), Math.abs(layer.shadow.y)) + layer.shadow.blur * 2;
  const stroke = layer.box?.strokeWidth ?? 0;
  const base = layer.kind === "group" ? GROUP_SPILL : layer.text === null || layer.text === undefined ? 0 : TEXT_SPILL + layer.text.fontSize;
  return Math.ceil(base + shadow + stroke + blur * BLUR_REACH) + 1;
}

export function shadowUniforms(shadow: NonNullable<StudioLayer["shadow"]>): Record<string, ShaderUniform> {
  return { drop: [shadow.x, shadow.y, shadow.blur / 2, 0], color: shadow.color };
}

export function lookUniforms(layer: StudioLayer, width: number, height: number, pad: number): Record<string, ShaderUniform> {
  const { brightness, contrast, saturate, hue, grayscale, sepia, invert } = layer.filters ?? DEFAULT_FILTERS;
  const { mask } = layer;
  const area = mask === null ? { left: 0, top: 0, right: width, bottom: height } : maskArea(mask, width, height);
  const half = [Math.max((area.right - area.left) / 2, 0.01), Math.max((area.bottom - area.top) / 2, 0.01)] as const;
  const corner = mask === null ? 0 : mask.shape === "ellipse" ? -1 : Math.min(mask.radius, half[0], half[1]);
  return {
    area: [(area.left + area.right) / 2 + pad, (area.top + area.bottom) / 2 + pad, half[0], half[1]],
    mask: [corner, (mask?.feather ?? 0) / 2, mask?.invert === true ? 1 : 0, 0],
    tone: [brightness, contrast, saturate, (hue * Math.PI) / 180],
    tint: [grayscale, sepia, invert, mask === null ? 0 : 1],
  };
}
