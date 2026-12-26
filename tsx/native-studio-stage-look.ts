import type { ShaderUniform } from "nsh";

import { castsAsAWhole, DEFAULT_FILTERS, FILTER_NAMES, MAX_SHADOWS, type StudioLayer, type StudioMask, type StudioShadow } from "./native-studio-state";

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
  first: vec4f,
  rest: vec4f,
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

fn filtered(c: vec3f, name: i32) -> vec3f {
  let tone = uniforms.tone;
  let tint = uniforms.tint;
  switch name {
    case 0: { return c * tone.x; }
    case 1: { return (c - 0.5) * tone.y + 0.5; }
    case 2: { return saturated(c, tone.z); }
    case 3: { return turned(c, tone.w); }
    case 4: { return mix(c, vec3f(dot(c, vec3f(0.2126, 0.7152, 0.0722))), tint.x); }
    case 5: { return mix(c, browned(c), tint.y); }
    default: { return mix(c, vec3f(1.0) - c, tint.z); }
  }
}

fn colored(source: vec3f) -> vec3f {
  var c = source;
  for (var i = 0; i < 4; i++) { c = saturate(filtered(c, i32(uniforms.first[i]))); }
  for (var i = 0; i < 3; i++) { c = saturate(filtered(c, i32(uniforms.rest[i]))); }
  return c;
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
  count: f32,
  drops: array<vec4f, ${MAX_SHADOWS}>,
  colors: array<vec4f, ${MAX_SHADOWS}>,
}

const SHADOW_GAUSS_W = array<f32, 7>(1.0, 0.882496903, 0.606530660, 0.324652467, 0.135335283, 0.043936934, 0.011108997);
const SHADOW_INV_SUM_SQ = 0.0398703562;

fn shadow_at(uv: vec2f, drop: vec4f, inv_size: vec2f) -> f32 {
  let base = uv - drop.xy * inv_size;
  if (drop.z <= 0.0001) {
    return sample_content(base).a;
  }
  let step = drop.z * 0.5 * inv_size;
  var total = 0.0;
  for (var j = -6; j <= 6; j++) {
    let wy = SHADOW_GAUSS_W[abs(j)];
    let row_y = base.y - f32(j) * step.y;
    var row = 0.0;
    for (var i = -6; i <= 6; i++) {
      row += sample_content(vec2f(base.x - f32(i) * step.x, row_y)).a * SHADOW_GAUSS_W[abs(i)];
    }
    total += row * wy;
  }
  return total * SHADOW_INV_SUM_SQ;
}

fn shade(uv: vec2f) -> vec4f {
  let content = sample_content(uv);
  var total = vec4f(content.rgb * content.a, content.a);
  if (total.a < 1.0) {
    let inv_size = 1.0 / nsh.size;
    let count = i32(uniforms.count);
    for (var i = 0; i < count; i++) {
      if (total.a >= 1.0) {
        break;
      }
      let color = uniforms.colors[i];
      if (color.a <= 0.0) {
        continue;
      }
      let under = color.a * shadow_at(uv, uniforms.drops[i], inv_size) * (1.0 - total.a);
      total += vec4f(color.rgb * under, under);
    }
  }
  return vec4f(total.rgb / max(total.a, 0.0001), total.a);
}
`;

export function hasColorFilters(layer: StudioLayer): boolean {
  return layer.filters !== null && (Object.keys(DEFAULT_FILTERS) as (keyof typeof DEFAULT_FILTERS)[]).some((key) => layer.filters?.[key] !== DEFAULT_FILTERS[key]);
}

export function maskArea(mask: StudioMask, width: number, height: number): Area {
  return { left: mask.x * width, top: mask.y * height, right: (mask.x + mask.width) * width, bottom: (mask.y + mask.height) * height };
}

export function spillOf(layer: StudioLayer, blur: number): number {
  const reaches = castShadows(layer).map(({ x, y, blur: soft }) => Math.max(Math.abs(x), Math.abs(y)) + soft * 2);
  const shadow = castsAsAWhole(layer) ? reaches.reduce((sum, reach) => sum + reach, 0) : Math.max(0, ...reaches);
  const stroke = layer.box?.strokeWidth ?? 0;
  const base = layer.kind === "group" ? GROUP_SPILL : layer.text === null || layer.text === undefined ? 0 : TEXT_SPILL + layer.text.fontSize;
  return Math.ceil(base + shadow + stroke + blur * BLUR_REACH) + 1;
}

export function castShadows(layer: StudioLayer): StudioShadow[] {
  return layer.shadows.filter(({ inset }) => !inset);
}

export function shadowPasses(layer: StudioLayer): StudioShadow[][] {
  const shadows = castShadows(layer);
  return castsAsAWhole(layer) ? shadows.map((shadow) => [shadow]) : shadows.length === 0 ? [] : [shadows];
}

export function shadowUniforms(shadows: readonly StudioShadow[]): Record<string, ShaderUniform> {
  const slots = Array.from({ length: MAX_SHADOWS }, (_, index) => shadows[index]);
  return {
    count: shadows.length,
    drops: slots.map((shadow) => (shadow === undefined ? [0, 0, 0, 0] : [shadow.x, shadow.y, shadow.blur / 2, 0])),
    colors: slots.map((shadow) => shadow?.color ?? "#00000000"),
  };
}

export function lookUniforms(layer: StudioLayer, width: number, height: number, pad: number): Record<string, ShaderUniform> {
  const { brightness, contrast, saturate, hue, grayscale, sepia, invert } = layer.filters ?? DEFAULT_FILTERS;
  const { mask } = layer;
  const area = mask === null ? { left: 0, top: 0, right: width, bottom: height } : maskArea(mask, width, height);
  const half = [Math.max((area.right - area.left) / 2, 0.01), Math.max((area.bottom - area.top) / 2, 0.01)] as const;
  const order = layer.filterOrder.map((name) => FILTER_NAMES.indexOf(name));
  const corner = mask === null ? 0 : mask.shape === "ellipse" ? -1 : Math.min(mask.radius, half[0], half[1]);
  return {
    area: [(area.left + area.right) / 2 + pad, (area.top + area.bottom) / 2 + pad, half[0], half[1]],
    mask: [corner, (mask?.feather ?? 0) / 2, mask?.invert === true ? 1 : 0, 0],
    tone: [brightness, contrast, saturate, (hue * Math.PI) / 180],
    tint: [grayscale, sepia, invert, mask === null ? 0 : 1],
    first: order.slice(0, 4),
    rest: [...order.slice(4), 0],
  };
}
