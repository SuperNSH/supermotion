import { Canvas, Image, View, type AnimatedNode, type CanvasRenderingContext2D, type JSX, type ViewStyle } from "nsh";

import { useBake } from "./bake";
import { Effects, Fx, type Effect } from "./effects";
import { ConfigContext, FrameContext, isAudioPass } from "./host";
import { hashSeed, mulberry32 } from "./math";
import type { GridSimOptions } from "./sim";
import { styleOf, type StyleProp } from "./style";
import {
  Extrude3D,
  Group3D,
  Lathe3D,
  Light,
  Mesh,
  Points3D,
  Ring3D,
  Tube3D,
  shaderMaterial,
  surfaceMaterial,
  type Material3D,
  type Vec2,
  type Vec3,
} from "./three";

const FILL: ViewStyle = { position: "absolute", left: 0, top: 0, right: 0, bottom: 0 };

const COLOR_RE = /^(#(?:[0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})|rgba?\([^()]*\)|transparent)$/i;

function checkRange(who: string, label: string, value: number, min: number, max: number): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value < min || value > max) {
    throw new Error(`${who}: ${label} must be a finite number from ${min} to ${max}, got ${String(value)}`);
  }
  return value;
}

function checkInt(who: string, label: string, value: number, min: number, max: number): number {
  if (!Number.isInteger(value) || value < min || value > max) {
    throw new Error(`${who}: ${label} must be an integer from ${min} to ${max}, got ${String(value)}`);
  }
  return value;
}

function checkColor(who: string, label: string, value: string): string {
  if (typeof value !== "string" || !COLOR_RE.test(value.trim())) {
    throw new Error(`${who}: ${label} must be a CSS color, got ${String(value)}`);
  }
  return value.trim();
}

function isAnimatedNode(value: unknown): value is AnimatedNode {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function checkScalar(who: string, label: string, value: number | AnimatedNode, min: number, max: number): number | AnimatedNode {
  if (isAnimatedNode(value)) return value;
  return checkRange(who, label, value, min, max);
}

function checkRadians(who: string, label: string, value: number | AnimatedNode, minDeg: number, maxDeg: number): number | AnimatedNode {
  if (isAnimatedNode(value)) return value.mul(Math.PI / 180);
  return checkRange(who, label, value, minDeg, maxDeg) * (Math.PI / 180);
}

function readVal<T>(value: T | (() => T)): T {
  return typeof value === "function" ? (value as () => T)() : value;
}

function shaderTime(explicit: number | AnimatedNode | undefined): number | AnimatedNode {
  if (explicit !== undefined) {
    if (isAnimatedNode(explicit)) return explicit;
    return checkRange("artistic", "time", explicit, -1e6, 1e6);
  }
  const frame = FrameContext();
  const fps = ConfigContext().fps || 30;
  return frame.animated !== undefined ? frame.animated.mul(1 / fps) : 0;
}

export type RippleSource = {
  readonly x: number | AnimatedNode;
  readonly y: number | AnimatedNode;
  readonly phase?: number | AnimatedNode;
  readonly frequency?: number | AnimatedNode;
  readonly amplitude?: number | AnimatedNode;
};

export type RippleFieldOptions = {
  sources?: readonly RippleSource[];
  rainRate?: number | AnimatedNode;
  seed?: number;
  amplitude?: number | AnimatedNode;
  wavelength?: number | AnimatedNode;
  speed?: number | AnimatedNode;
  damping?: number | AnimatedNode;
  refraction?: number | AnimatedNode;
  chromatic?: number | AnimatedNode;
  specular?: number | AnimatedNode;
  caustics?: number | AnimatedNode;
  highlightColor?: string;
  time?: number | AnimatedNode;
};

const MAX_RIPPLE_SOURCES = 4;

const RIPPLE_FIELD_WGSL = `
struct Uniforms {
  highlight: vec4f,
  src0_x: f32,
  src0_y: f32,
  src0_phase: f32,
  src0_freq: f32,
  src0_amp: f32,
  src1_x: f32,
  src1_y: f32,
  src1_phase: f32,
  src1_freq: f32,
  src1_amp: f32,
  src2_x: f32,
  src2_y: f32,
  src2_phase: f32,
  src2_freq: f32,
  src2_amp: f32,
  src3_x: f32,
  src3_y: f32,
  src3_phase: f32,
  src3_freq: f32,
  src3_amp: f32,
  src_count: f32,
  rain_rate: f32,
  seed: f32,
  amplitude: f32,
  wavelength: f32,
  speed: f32,
  damping: f32,
  refraction: f32,
  chromatic: f32,
  specular: f32,
  caustics: f32,
  time: f32,
}

fn r_hash(p: vec2f) -> f32 {
  var q = fract(p * vec2f(0.1031, 0.1030));
  q += dot(q, q.yx + vec2f(33.33));
  return fract((q.x + q.y) * q.x);
}

fn r_hash2(p: vec2f) -> vec2f {
  let h1 = r_hash(p + vec2f(1.37, 2.91));
  let h2 = r_hash(p * vec2f(1.23, 1.47) + vec2f(19.19, 7.13));
  return vec2f(h1, h2);
}

fn r_vnoise(p: vec2f) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(r_hash(i), r_hash(i + vec2f(1.0, 0.0)), u.x),
    mix(r_hash(i + vec2f(0.0, 1.0)), r_hash(i + vec2f(1.0, 1.0)), u.x),
    u.y,
  );
}

fn r_voronoi_caustic(p: vec2f, t: f32) -> f32 {
  let cell = floor(p);
  let frac = fract(p);
  var f1 = 8.0;
  var f2 = 8.0;
  for (var iy = -1; iy <= 1; iy++) {
    for (var ix = -1; ix <= 1; ix++) {
      let off = vec2f(f32(ix), f32(iy));
      let rnd = r_hash2(cell + off);
      let ang = rnd * 6.2831853 + vec2f(t * 0.68, -t * 0.54);
      let pt = off + vec2f(0.5) + 0.37 * vec2f(sin(ang.x), cos(ang.y));
      let d = length(pt - frac);
      if (d < f1) {
        f2 = f1;
        f1 = d;
      } else if (d < f2) {
        f2 = d;
      }
    }
  }
  let ridge = clamp(1.0 - smoothstep(0.0, 0.55, f2 - f1), 0.0, 1.0);
  return pow(max(ridge, 1e-4), 3.0);
}

fn r_wave_mode(dist: f32, dir: vec2f, k: f32, w: f32, phase: f32, alpha: f32, amp: f32, t: f32) -> vec4f {
  let arg = k * dist - w * t + phase;
  let env = exp(-dist * alpha) * smoothstep(0.0, 26.0, dist + 2.0);
  let sn = sin(arg);
  let cs = cos(arg);
  let h = amp * env * sn;
  let dh_dr = amp * env * (k * cs - alpha * sn);
  let d2h_dr2 = amp * env * ((-k * k + alpha * alpha) * sn - 2.0 * k * alpha * cs);
  let lap = d2h_dr2 + dh_dr / max(dist, 16.0);
  return vec4f(h, dir.x * dh_dr, dir.y * dh_dr, lap);
}

fn r_wave(pos: vec2f, center: vec2f, phase: f32, freq: f32, amp: f32, t: f32) -> vec4f {
  if (amp <= 0.0001) {
    return vec4f(0.0);
  }
  let delta = pos - center;
  let dist = length(delta);
  let dir = select(vec2f(0.0), delta / max(dist, 0.001), dist > 0.001);
  let k1 = 6.2831853 * freq / max(uniforms.wavelength, 8.0);
  let w1 = 6.2831853 * uniforms.speed * freq;
  let alpha1 = uniforms.damping * 0.0021;
  let primary = r_wave_mode(dist, dir, k1, w1, phase, alpha1, amp, t);
  let capillary = r_wave_mode(dist, dir, k1 * 2.18, w1 * 1.52, phase * 1.37 + 0.9, alpha1 * 1.85, amp * 0.28, t);
  return primary + capillary;
}

fn r_rain(pos: vec2f, size: vec2f, t: f32) -> vec4f {
  if (uniforms.rain_rate <= 0.001) {
    return vec4f(0.0);
  }
  var acc = vec4f(0.0);
  let drops = i32(clamp(round(uniforms.rain_rate), 1.0, 10.0));
  let wl = max(uniforms.wavelength, 8.0);
  let inv_band = 1.0 / max(wl * 0.88, 10.0);
  let k1 = 6.2831853 / max(wl * 0.68, 8.0);
  let k2 = k1 * 1.92;
  for (var i = 0; i < 10; i++) {
    if (i >= drops) {
      break;
    }
    let fi = f32(i);
    let cycle = 2.45 + r_hash(vec2f(fi * 3.17, uniforms.seed * 0.29 + 4.1)) * 1.65;
    let offset = r_hash(vec2f(fi + uniforms.seed * 0.13, 1.73));
    let shifted = t + offset * cycle;
    let gen = floor(shifted / cycle);
    let age = shifted - gen * cycle;
    let u = clamp(age / cycle, 0.0, 1.0);
    let fade_env = smoothstep(0.0, 0.07, u) * smoothstep(1.0, 0.68, u);
    if (fade_env <= 0.0001) {
      continue;
    }
    let cx = r_hash(vec2f(fi * 7.13 + gen * 19.3, uniforms.seed * 0.37));
    let cy = r_hash(vec2f(fi * 11.7 + gen * 29.1, uniforms.seed * 0.71));
    let center = vec2f(cx, cy) * size;
    let delta = pos - center;
    let dist = length(delta);
    let dir = select(vec2f(0.0), delta / max(dist, 0.001), dist > 0.001);
    let front = age * wl * abs(uniforms.speed) * 2.15;
    let rel = dist - front;
    let band_x = rel * inv_band;
    let band = exp(-band_x * band_x);
    let life = fade_env * exp(-age * (0.72 + uniforms.damping * 0.58));
    let amp = uniforms.amplitude * 0.78 * life * band;
    let arg1 = k1 * rel;
    let sn1 = sin(arg1);
    let cs1 = cos(arg1);
    let h1 = amp * sn1;
    let dh1 = amp * (k1 * cs1 - 2.0 * band_x * inv_band * sn1);
    let d2h1 = amp * (-k1 * k1 * sn1 - 4.0 * k1 * band_x * inv_band * cs1);
    let rel2 = dist - front * 1.18;
    let band2_x = rel2 * inv_band * 1.45;
    let amp2 = uniforms.amplitude * 0.24 * life * exp(-band2_x * band2_x);
    let arg2 = k2 * rel2 + 0.7;
    let h2 = amp2 * sin(arg2);
    let dh2 = amp2 * k2 * cos(arg2);
    let d2h2 = -amp2 * k2 * k2 * sin(arg2);
    let dh = dh1 + dh2;
    let lap = (d2h1 + d2h2) + dh / max(dist, 14.0);
    acc += vec4f(h1 + h2, dir.x * dh, dir.y * dh, lap);
  }
  return acc;
}

fn r_eval(pos: vec2f, size: vec2f, t: f32) -> vec4f {
  var acc = vec4f(0.0);
  let srcs = array<vec4f, 4>(
    vec4f(uniforms.src0_x, uniforms.src0_y, uniforms.src0_phase, uniforms.src0_freq),
    vec4f(uniforms.src1_x, uniforms.src1_y, uniforms.src1_phase, uniforms.src1_freq),
    vec4f(uniforms.src2_x, uniforms.src2_y, uniforms.src2_phase, uniforms.src2_freq),
    vec4f(uniforms.src3_x, uniforms.src3_y, uniforms.src3_phase, uniforms.src3_freq),
  );
  let amps = array<f32, 4>(uniforms.src0_amp, uniforms.src1_amp, uniforms.src2_amp, uniforms.src3_amp);
  let count = i32(uniforms.src_count);
  for (var i = 0; i < 4; i++) {
    if (i >= count) {
      break;
    }
    let s = srcs[i];
    acc += r_wave(pos, s.xy * size, s.z, s.w, uniforms.amplitude * amps[i], t);
  }
  acc += r_rain(pos, size, t);
  return acc;
}

fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.time;
  let size = nsh.size;
  let pos = uv * size;
  let field = r_eval(pos, size, t);
  let grad = field.yz;
  let slope = grad * (1.42 * uniforms.refraction);
  let normal = normalize(vec3f(-slope.x, -slope.y, 1.0));
  let shift = grad * (0.032 * uniforms.refraction);
  let disp = uniforms.chromatic * 0.16;
  let r_uv = clamp(uv + shift * (1.0 - disp), vec2f(0.0), vec2f(1.0));
  let g_uv = clamp(uv + shift, vec2f(0.0), vec2f(1.0));
  let b_uv = clamp(uv + shift * (1.0 + disp), vec2f(0.0), vec2f(1.0));
  let base = sample_content(g_uv);
  let refracted_raw = vec3f(sample_content(r_uv).r, base.g, sample_content(b_uv).b);
  let centered = uv - vec2f(0.5);
  let depth = clamp(0.12 + dot(centered, centered) * 0.42 - field.x * 0.06, 0.04, 0.72);
  let beer = exp(-vec3f(0.38, 0.13, 0.06) * depth);
  let refracted = refracted_raw * mix(vec3f(1.0), beer, 0.48);
  let key_dir = normalize(vec3f(-0.38, -0.56, 0.73));
  let view_dir = vec3f(0.0, 0.0, 1.0);
  let key_half = normalize(key_dir + view_dir);
  let key_spec = pow(max(dot(normal, key_half), 1e-4), 96.0) * 0.62 * uniforms.specular;
  let lantern_vec = vec2f(0.82, 0.18) - uv;
  let lantern_dist = length(lantern_vec * vec2f(size.x / max(size.y, 1.0), 1.0));
  let lantern_falloff = exp(-lantern_dist * 1.45);
  let lantern_dir = normalize(vec3f(lantern_vec.x * 1.1 + 0.25, lantern_vec.y * 1.1 - 0.18, 0.68));
  let lantern_half = normalize(lantern_dir + view_dir);
  let lantern_spec = (pow(max(dot(normal, lantern_half), 1e-4), 46.0) * 0.55 + pow(max(dot(normal, lantern_half), 1e-4), 11.0) * 0.14) * lantern_falloff * uniforms.specular;
  let ndv = clamp(normal.z, 0.0, 1.0);
  let fresnel = (0.02 + 0.98 * pow(max(1.0 - ndv, 1e-4), 4.2)) * 0.32 * uniforms.specular;
  let sky_tint = mix(uniforms.highlight.rgb, vec3f(0.56, 0.79, 0.94), 0.45);
  let inv_k2 = uniforms.wavelength * uniforms.wavelength * 0.02533;
  let conv = clamp(-field.w * inv_k2 * 0.55, 0.0, 1.0);
  let wave_caustic = pow(max(conv, 1e-4), 1.45);
  let cell_scale = max(uniforms.wavelength * 1.38, 28.0);
  let c_uv = pos / cell_scale;
  let nw = vec2f(
    r_vnoise(c_uv * 0.62 + vec2f(t * 0.14, -t * 0.11)),
    r_vnoise(c_uv * 0.62 + vec2f(17.3 - t * 0.12, 9.7 + t * 0.13)),
  ) - vec2f(0.5);
  let warped_a = c_uv + grad * 3.2 + nw * 0.55;
  let ca = r_voronoi_caustic(warped_a, t * 0.72);
  let warped_b = vec2f(warped_a.x * 0.8253356 - warped_a.y * 0.5646425, warped_a.x * 0.5646425 + warped_a.y * 0.8253356) * 0.618 + vec2f(11.7, 5.3);
  let cb = r_voronoi_caustic(warped_b, t * 0.56 + 2.1);
  let voronoi_net = 1.0 - (1.0 - ca * 0.68) * (1.0 - cb * 0.56);
  let caustic_total = (wave_caustic * 0.42 + voronoi_net * 0.78) * uniforms.caustics * (0.65 + 0.35 * beer.g);
  let warm_tint = vec3f(1.0, 0.82, 0.54);
  let lit = refracted
    + uniforms.highlight.rgb * (key_spec + caustic_total * 0.58)
    + sky_tint * fresnel
    + warm_tint * (lantern_spec + caustic_total * lantern_falloff * 0.22);
  return vec4f(clamp(lit, vec3f(0.0), vec3f(1.0)), base.a);
}
`;

export function rippleField(options: RippleFieldOptions = {}): Effect {
  const who = "rippleField";
  const sources = options.sources ?? [{ x: 0.5, y: 0.5, phase: 0, frequency: 1, amplitude: 1 }];
  if (sources.length > MAX_RIPPLE_SOURCES) {
    throw new Error(`${who}: sources accepts at most ${MAX_RIPPLE_SOURCES} entries, got ${sources.length}`);
  }
  const packed: [
    number | AnimatedNode,
    number | AnimatedNode,
    number | AnimatedNode,
    number | AnimatedNode,
    number | AnimatedNode,
  ][] = [
    [0.5, 0.5, 0, 1, 1],
    [0.5, 0.5, 0, 1, 1],
    [0.5, 0.5, 0, 1, 1],
    [0.5, 0.5, 0, 1, 1],
  ];
  for (let i = 0; i < sources.length; i++) {
    const s = sources[i];
    packed[i] = [
      checkScalar(who, `sources[${i}].x`, s.x, -1, 2),
      checkScalar(who, `sources[${i}].y`, s.y, -1, 2),
      checkScalar(who, `sources[${i}].phase`, s.phase ?? 0, -1000, 1000),
      checkScalar(who, `sources[${i}].frequency`, s.frequency ?? 1, 0.05, 20),
      checkScalar(who, `sources[${i}].amplitude`, s.amplitude ?? 1, 0, 10),
    ];
  }
  return Fx.custom({
    source: RIPPLE_FIELD_WGSL,
    uniforms: {
      highlight: checkColor(who, "highlightColor", options.highlightColor ?? "#d8f3ff"),
      src0_x: packed[0][0],
      src0_y: packed[0][1],
      src0_phase: packed[0][2],
      src0_freq: packed[0][3],
      src0_amp: packed[0][4],
      src1_x: packed[1][0],
      src1_y: packed[1][1],
      src1_phase: packed[1][2],
      src1_freq: packed[1][3],
      src1_amp: packed[1][4],
      src2_x: packed[2][0],
      src2_y: packed[2][1],
      src2_phase: packed[2][2],
      src2_freq: packed[2][3],
      src2_amp: packed[2][4],
      src3_x: packed[3][0],
      src3_y: packed[3][1],
      src3_phase: packed[3][2],
      src3_freq: packed[3][3],
      src3_amp: packed[3][4],
      src_count: sources.length,
      rain_rate: checkScalar(who, "rainRate", options.rainRate ?? 5, 0, 10),
      seed: checkInt(who, "seed", options.seed ?? 17, 0, 100000),
      amplitude: checkScalar(who, "amplitude", options.amplitude ?? 1.2, 0, 10),
      wavelength: checkScalar(who, "wavelength", options.wavelength ?? 92, 8, 1024),
      speed: checkScalar(who, "speed", options.speed ?? 1.15, -20, 20),
      damping: checkScalar(who, "damping", options.damping ?? 1.1, 0, 20),
      refraction: checkScalar(who, "refraction", options.refraction ?? 1, 0, 5),
      chromatic: checkScalar(who, "chromatic", options.chromatic ?? 0.65, 0, 5),
      specular: checkScalar(who, "specular", options.specular ?? 0.9, 0, 5),
      caustics: checkScalar(who, "caustics", options.caustics ?? 0.55, 0, 4),
      time: shaderTime(options.time),
    },
  });
}

export type RippleBakeOptions = {
  width?: number;
  height?: number;
  frames?: number;
  seed?: string | number;
  speed?: number;
  damping?: number;
  drops?: { rate: number; strength: number };
  circles?: [number, number, number][];
  stepsPerFrame?: number;
  colors?: [string, string];
};

export function rippleBakeSpec(options: RippleBakeOptions = {}): GridSimOptions & { kind: "gridSim" } {
  const width = checkInt("rippleBakeSpec", "width", options.width ?? 256, 16, 1024);
  const height = checkInt("rippleBakeSpec", "height", options.height ?? 144, 16, 1024);
  if (width * height > 262144) {
    throw new Error(`rippleBakeSpec: width x height must be at most 262144, got ${width * height}`);
  }
  return {
    kind: "gridSim",
    rule: "ripple",
    width,
    height,
    frames: options.frames,
    seed: options.seed ?? "artistic-ripple",
    speed: checkRange("rippleBakeSpec", "speed", options.speed ?? 0.42, 0, 0.7),
    damping: checkRange("rippleBakeSpec", "damping", options.damping ?? 0.014, 0, 1),
    stepsPerFrame: checkInt("rippleBakeSpec", "stepsPerFrame", options.stepsPerFrame ?? 2, 1, 64),
    drops: options.drops ?? { rate: 16, strength: 1.2 },
    start: options.circles !== undefined ? { circles: options.circles } : undefined,
    colors: options.colors ?? ["#000000", "#ffffff"],
  };
}

const GRID_RIPPLE_WGSL = `
struct Uniforms {
  highlight: vec4f,
  refraction: f32,
  chromatic: f32,
  specular: f32,
  caustics: f32,
}

fn h_at(uv: vec2f) -> f32 {
  return sample_map(clamp(uv, vec2f(0.0), vec2f(1.0))).r - 0.5;
}

fn shade(uv: vec2f) -> vec4f {
  let texel = 2.0 / max(nsh.size, vec2f(1.0));
  let hc = h_at(uv);
  let hr = h_at(uv + vec2f(texel.x, 0.0));
  let hl = h_at(uv - vec2f(texel.x, 0.0));
  let hd = h_at(uv + vec2f(0.0, texel.y));
  let hu = h_at(uv - vec2f(0.0, texel.y));
  let grad = vec2f(hr - hl, hd - hu) * (10.0 * uniforms.refraction);
  let normal = normalize(vec3f(-grad.x, -grad.y, 1.0));
  let shift = grad * 0.034;
  let disp = uniforms.chromatic * 0.16;
  let base = sample_content(clamp(uv + shift, vec2f(0.0), vec2f(1.0)));
  let r = sample_content(clamp(uv + shift * (1.0 - disp), vec2f(0.0), vec2f(1.0))).r;
  let b = sample_content(clamp(uv + shift * (1.0 + disp), vec2f(0.0), vec2f(1.0))).b;
  let refracted = vec3f(r, base.g, b);
  let light_dir = normalize(vec3f(-0.36, -0.55, 0.75));
  let half_vec = normalize(light_dir + vec3f(0.0, 0.0, 1.0));
  let spec = pow(max(dot(normal, half_vec), 1e-4), 72.0) * uniforms.specular;
  let fresnel = (0.02 + 0.98 * pow(max(1.0 - clamp(normal.z, 0.0, 1.0), 1e-4), 4.0)) * 0.25 * uniforms.specular;
  let dxx = hr + hl - 2.0 * hc;
  let dyy = hd + hu - 2.0 * hc;
  let jac_det = max((1.0 + dxx * 4.5) * (1.0 + dyy * 4.5), 0.28);
  let caustic = clamp(1.0 / jac_det - 1.0, 0.0, 1.4) * 0.65 * uniforms.caustics;
  let rgb = clamp(refracted + uniforms.highlight.rgb * (spec + fresnel + caustic * 0.62), vec3f(0.0), vec3f(1.0));
  return vec4f(rgb, base.a);
}
`;

export type RippleSurfaceMode = "shader" | "grid";

export type RippleSurfaceProps = {
  mode?: RippleSurfaceMode;
  bake?: string;
  sources?: readonly RippleSource[];
  rainRate?: number | AnimatedNode;
  seed?: number;
  amplitude?: number | AnimatedNode;
  wavelength?: number | AnimatedNode;
  speed?: number | AnimatedNode;
  damping?: number | AnimatedNode;
  refraction?: number | AnimatedNode;
  chromatic?: number | AnimatedNode;
  specular?: number | AnimatedNode;
  caustics?: number | AnimatedNode;
  highlightColor?: string;
  time?: number | AnimatedNode;
  style?: StyleProp<ViewStyle>;
  children?: JSX.Element;
};

export function RippleSurface(props: RippleSurfaceProps): JSX.Element {
  if (isAudioPass()) return <View style={{ ...FILL, ...styleOf(props.style) }}>{props.children}</View>;
  const mode = props.mode ?? "shader";
  if (mode !== "shader" && mode !== "grid") {
    throw new Error(`<RippleSurface>: mode must be "shader" or "grid", got ${String(mode)}`);
  }
  const frame = FrameContext().frame;
  const defaultBed = (
    <View
      style={{
        ...FILL,
        backgroundColor: "#061a26",
        backgroundImage: "radial-gradient(circle at 52% 44%, #104e64 0%, #072738 56%, #03111c 100%)",
      }}
    />
  );
  const content = props.children ?? defaultBed;
  if (mode === "grid") {
    const bake = useBake(props.bake ?? "ripples");
    const gridUrl = () => bake.image("grid", frame());
    const effect = Fx.custom({
      source: GRID_RIPPLE_WGSL,
      uniforms: {
        highlight: checkColor("<RippleSurface>", "highlightColor", props.highlightColor ?? "#d8f3ff"),
        refraction: checkScalar("<RippleSurface>", "refraction", props.refraction ?? 1, 0, 5),
        chromatic: checkScalar("<RippleSurface>", "chromatic", props.chromatic ?? 0.65, 0, 5),
        specular: checkScalar("<RippleSurface>", "specular", props.specular ?? 0.9, 0, 5),
        caustics: checkScalar("<RippleSurface>", "caustics", props.caustics ?? 0.55, 0, 4),
      },
      map: () => <Image src={gridUrl()} style={{ width: "100%", height: "100%", objectFit: "fill" }} />,
    });
    return (
      <Effects chain={[effect]} style={{ ...FILL, ...styleOf(props.style) }}>
        {content}
      </Effects>
    );
  }
  return (
    <Effects
      chain={[
        rippleField({
          sources: props.sources,
          rainRate: props.rainRate,
          seed: props.seed,
          amplitude: props.amplitude,
          wavelength: props.wavelength,
          speed: props.speed,
          damping: props.damping,
          refraction: props.refraction,
          chromatic: props.chromatic,
          specular: props.specular,
          caustics: props.caustics,
          highlightColor: props.highlightColor,
          time: props.time,
        }),
      ]}
      style={{ ...FILL, ...styleOf(props.style) }}
    >
      {content}
    </Effects>
  );
}

export type SakuraFallProps = {
  count?: number;
  seed?: number;
  speed?: number;
  wind?: number;
  turbulence?: number;
  flutter?: number;
  bokeh?: number;
  glow?: number;
  colors?: readonly string[];
  style?: StyleProp<ViewStyle>;
};

const SAKURA_COLORS = ["#ffd6e7", "#ffb7d5", "#ffeaf2", "#f9a8d4", "#fbcfe8"] as const;

type RgbColor = readonly [number, number, number];

function parseHexRgb(hex: string): RgbColor {
  const s = hex.trim();
  if (s.startsWith("#")) {
    if (s.length === 4 || s.length === 5) {
      return [
        Number.parseInt(s[1] + s[1], 16),
        Number.parseInt(s[2] + s[2], 16),
        Number.parseInt(s[3] + s[3], 16),
      ];
    }
    if (s.length === 7 || s.length === 9) {
      return [
        Number.parseInt(s.slice(1, 3), 16),
        Number.parseInt(s.slice(3, 5), 16),
        Number.parseInt(s.slice(5, 7), 16),
      ];
    }
  }
  return [255, 214, 231];
}

function mixCssRgb(a: RgbColor, b: RgbColor, t: number): string {
  const u = Math.max(0, Math.min(1, t));
  const r = Math.round(a[0] + (b[0] - a[0]) * u);
  const g = Math.round(a[1] + (b[1] - a[1]) * u);
  const bl = Math.round(a[2] + (b[2] - a[2]) * u);
  return `rgb(${r},${g},${bl})`;
}

type PeriodicCurlField = {
  readonly grid: number;
  readonly values: Float32Array;
};

function createPeriodicCurlField(seed: number, grid: number): PeriodicCurlField {
  const rand = mulberry32(hashSeed(seed ^ 0x5f3759df));
  const values = new Float32Array(grid * grid * grid);
  for (let i = 0; i < values.length; i++) {
    values[i] = rand() * 2 - 1;
  }
  return { grid, values };
}

function samplePeriodicCurl2D(field: PeriodicCurlField, x: number, y: number, z: number): [number, number] {
  const g = field.grid;
  const v = field.values;
  const sx = ((x % g) + g) % g;
  const sy = ((y % g) + g) % g;
  const sz = ((z % g) + g) % g;
  const x0 = Math.floor(sx);
  const y0 = Math.floor(sy);
  const z0 = Math.floor(sz);
  const x1 = (x0 + 1) % g;
  const y1 = (y0 + 1) % g;
  const z1 = (z0 + 1) % g;
  const fx = sx - x0;
  const fy = sy - y0;
  const fz = sz - z0;
  const ux = fx * fx * fx * (fx * (fx * 6 - 15) + 10);
  const uy = fy * fy * fy * (fy * (fy * 6 - 15) + 10);
  const uz = fz * fz * fz * (fz * (fz * 6 - 15) + 10);
  const dux = 30 * fx * fx * (fx - 1) * (fx - 1);
  const duy = 30 * fy * fy * (fy - 1) * (fy - 1);
  const idx = (ix: number, iy: number, iz: number) => (iz * g + iy) * g + ix;
  const c000 = v[idx(x0, y0, z0)];
  const c100 = v[idx(x1, y0, z0)];
  const c010 = v[idx(x0, y1, z0)];
  const c110 = v[idx(x1, y1, z0)];
  const c001 = v[idx(x0, y0, z1)];
  const c101 = v[idx(x1, y0, z1)];
  const c011 = v[idx(x0, y1, z1)];
  const c111 = v[idx(x1, y1, z1)];
  const a00 = c000 + (c001 - c000) * uz;
  const a10 = c100 + (c101 - c100) * uz;
  const a01 = c010 + (c011 - c010) * uz;
  const a11 = c110 + (c111 - c110) * uz;
  const dPsiDx = (a10 - a00) * (1 - uy) * dux + (a11 - a01) * uy * dux;
  const dPsiDy = ((a01 - a00) * (1 - ux) + (a11 - a10) * ux) * duy;
  return [dPsiDy, -dPsiDx];
}

function samplePeriodicCurl3D(
  fieldA: PeriodicCurlField,
  fieldB: PeriodicCurlField,
  x: number,
  y: number,
  z: number,
  t: number,
): [number, number, number] {
  const xy = samplePeriodicCurl2D(fieldA, x, y, z + t);
  const zy = samplePeriodicCurl2D(fieldB, z + 1.3, y + 0.7, x + t * 0.8);
  return [xy[0] + zy[1] * 0.35, xy[1] * 0.75 + zy[1] * 0.25, zy[0]];
}

type PetalSeed = {
  depth0: number;
  size: number;
  pitchFreq: number;
  rollFreq: number;
  yawSpeed: number;
  phase: number;
  cup: number;
  colorIndex: number;
};

type BakedSakura2D = {
  readonly petals: readonly PetalSeed[];
  readonly steps: number;
  readonly dt: number;
  readonly horizon: number;
  readonly coords: Float32Array;
  readonly vels: Float32Array;
};

function bakeSakura2D(
  count: number,
  seed: number,
  colorCount: number,
  wind: number,
  turbulence: number,
  horizonSec: number,
): BakedSakura2D {
  const rand = mulberry32(hashSeed(seed));
  const fieldA = createPeriodicCurlField(seed, 6);
  const fieldB = createPeriodicCurlField(seed + 97, 8);
  const petals: PetalSeed[] = new Array(count);
  const steps = Math.max(24, Math.min(360, Math.ceil(horizonSec * 24)));
  const dt = horizonSec / steps;
  const stride = steps + 1;
  const coords = new Float32Array(count * stride * 3);
  const vels = new Float32Array(count * stride * 2);
  const curlScale = turbulence * 0.42;
  const vel2 = (x: number, y: number, z: number, fallSpeed: number, swayFreq: number, swayAmp: number, phase: number, time: number): [number, number, number] => {
    const depthFactor = 0.52 + z * 0.82;
    const c1 = samplePeriodicCurl2D(fieldA, x * 3 + time * 0.18, y * 3 + z * 1.4, time * 0.42);
    const c2 = samplePeriodicCurl2D(fieldB, x * 6 - time * 0.22, y * 6 + z * 2.1, time * 0.65);
    const cx = c1[0] * 0.72 + c2[0] * 0.28;
    const cy = c1[1] * 0.72 + c2[1] * 0.28;
    const sway = Math.cos(time * swayFreq + phase) * swayAmp * swayFreq;
    const vx = wind * depthFactor + cx * curlScale * depthFactor + sway;
    const vy = fallSpeed * depthFactor + cy * curlScale * 0.65 * depthFactor;
    const vz = (c2[0] * 0.5 - c1[1] * 0.35) * turbulence * 0.32;
    return [vx, vy, vz];
  };
  for (let i = 0; i < count; i++) {
    let x = rand();
    let y = rand();
    let z = Math.pow(rand(), 1.12);
    const fallSpeed = 0.085 + rand() * 0.075;
    const swayFreq = 0.95 + rand() * 1.35;
    const swayAmp = 0.012 + rand() * 0.022;
    const phase = rand() * Math.PI * 2;
    petals[i] = {
      depth0: z,
      size: 0.72 + rand() * 0.78,
      pitchFreq: 1.9 + rand() * 2.4,
      rollFreq: 1.5 + rand() * 2.1,
      yawSpeed: (rand() - 0.5) * 2.8,
      phase,
      cup: 0.26 + rand() * 0.24,
      colorIndex: Math.floor(rand() * colorCount),
    };
    const base = i * stride;
    for (let s = 0; s <= steps; s++) {
      const time = s * dt;
      const v1 = vel2(x, y, z, fallSpeed, swayFreq, swayAmp, phase, time);
      const ci = (base + s) * 3;
      const vi = (base + s) * 2;
      coords[ci] = x;
      coords[ci + 1] = y;
      coords[ci + 2] = z;
      vels[vi] = v1[0];
      vels[vi + 1] = v1[1];
      if (s < steps) {
        const mx = x + v1[0] * dt * 0.5;
        const my = y + v1[1] * dt * 0.5;
        const mz = Math.max(0.02, Math.min(0.98, z + v1[2] * dt * 0.5));
        const v2 = vel2(mx, my, mz, fallSpeed, swayFreq, swayAmp, phase, time + dt * 0.5);
        x += v2[0] * dt;
        y += v2[1] * dt;
        z = Math.max(0.02, Math.min(0.98, z + v2[2] * dt));
      }
    }
  }
  return { petals, steps, dt, horizon: horizonSec, coords, vels };
}

const CUPPED_PETAL_VERTS: readonly (readonly [number, number, number])[] = [
  [0, 0.54, 0.06],
  [-0.56, 0.24, -0.14],
  [-0.78, -0.14, -0.22],
  [-0.36, -0.52, -0.05],
  [0, -0.34, 0.08],
  [0.36, -0.52, -0.05],
  [0.78, -0.14, -0.22],
  [0.56, 0.24, -0.14],
];

function drawCuppedPetal3D(
  cx: CanvasRenderingContext2D,
  px: number,
  py: number,
  len: number,
  wid: number,
  cup: number,
  yaw: number,
  pitch: number,
  roll: number,
  baseRgb: RgbColor,
  moonDot: number,
  lanternWeight: number,
  alpha: number,
  glow: number,
  unit: number,
): void {
  const cy = Math.cos(yaw);
  const sy = Math.sin(yaw);
  const cp = Math.cos(pitch);
  const sp = Math.sin(pitch);
  const cr = Math.cos(roll);
  const sr = Math.sin(roll);
  const r00 = cy * cp;
  const r01 = cy * sp * sr - sy * cr;
  const r02 = cy * sp * cr + sy * sr;
  const r10 = sy * cp;
  const r11 = sy * sp * sr + cy * cr;
  const r12 = sy * sp * cr - cy * sr;
  const r20 = -sp;
  const r21 = cp * sr;
  const r22 = cp * cr;
  const front = r22 >= 0;
  const nSign = front ? 1 : -1;
  const nx = r02 * nSign;
  const ny = r12 * nSign;
  const nz = r22 * nSign;
  const ptsX = new Float64Array(8);
  const ptsY = new Float64Array(8);
  for (let k = 0; k < 8; k++) {
    const v = CUPPED_PETAL_VERTS[k];
    const lx = v[0] * wid;
    const ly = v[1] * len;
    const lz = v[2] * cup * len;
    const rx = r00 * lx + r01 * ly + r02 * lz;
    const ry = r10 * lx + r11 * ly + r12 * lz;
    const rz = r20 * lx + r21 * ly + r22 * lz;
    const persp = 1 / (1 - (rz / Math.max(len * 2.2, 1)) * 0.24);
    ptsX[k] = px + rx * persp;
    ptsY[k] = py + ry * persp;
  }
  const moonFace = Math.max(0, nx * 0.44 - ny * 0.56 + nz * 0.7) * moonDot;
  const rim = Math.pow(Math.max(0, 1 - Math.abs(nz)), 2.2);
  const backShade: RgbColor = [baseRgb[0] * 0.82, baseRgb[1] * 0.64, baseRgb[2] * 0.78];
  const moonTint: RgbColor = [255, 245, 252];
  const lanternTint: RgbColor = [255, 218, 166];
  const tipTint: RgbColor = front ? [244, 114, 182] : [190, 62, 128];
  const litMid = mixCssRgb(front ? baseRgb : backShade, moonTint, Math.min(0.62, moonFace * 0.45 + rim * 0.28));
  const litBase = mixCssRgb(moonTint, lanternTint, lanternWeight * 0.55);
  const litTip = mixCssRgb(tipTint, lanternTint, lanternWeight * 0.38);
  const grad = cx.createLinearGradient(ptsX[4], ptsY[4], ptsX[0], ptsY[0]);
  grad.addColorStop(0, litBase);
  grad.addColorStop(0.5, litMid);
  grad.addColorStop(1, litTip);
  cx.beginPath();
  cx.moveTo(ptsX[0], ptsY[0]);
  cx.quadraticCurveTo(ptsX[1], ptsY[1], ptsX[2], ptsY[2]);
  cx.quadraticCurveTo(ptsX[3], ptsY[3], ptsX[4], ptsY[4]);
  cx.quadraticCurveTo(ptsX[5], ptsY[5], ptsX[6], ptsY[6]);
  cx.quadraticCurveTo(ptsX[7], ptsY[7], ptsX[0], ptsY[0]);
  cx.closePath();
  cx.globalAlpha = alpha;
  cx.fillStyle = grad;
  cx.fill();
  const rimColor = lanternWeight > 0.25 ? mixCssRgb([255, 244, 250], [254, 224, 162], lanternWeight * 0.75) : "#fff4fa";
  cx.globalAlpha = alpha * Math.min(0.95, 0.22 + rim * 0.62 + glow * 0.22);
  cx.strokeStyle = rimColor;
  cx.lineWidth = Math.max(0.65, (0.9 + rim * 0.7) * unit);
  cx.stroke();
  if (Math.abs(nz) > 0.28) {
    cx.globalAlpha = alpha * 0.24 * Math.abs(nz);
    cx.strokeStyle = front ? "#f9a8d4" : "#db2777";
    cx.lineWidth = Math.max(0.5, 0.75 * unit);
    cx.beginPath();
    cx.moveTo(ptsX[0], ptsY[0]);
    cx.lineTo(ptsX[4], ptsY[4]);
    cx.stroke();
  }
}

export function SakuraFall(props: SakuraFallProps): JSX.Element | null {
  if (isAudioPass()) return null;
  const who = "<SakuraFall>";
  const count = checkInt(who, "count", props.count ?? 140, 1, 2000);
  const seed = checkInt(who, "seed", props.seed ?? 2026, 0, 2147483647);
  const speed = checkRange(who, "speed", props.speed ?? 1, 0, 10);
  const wind = checkRange(who, "wind", props.wind ?? 0.09, -2, 2);
  const turbulence = checkRange(who, "turbulence", props.turbulence ?? 0.045, 0, 1);
  const flutter = checkRange(who, "flutter", props.flutter ?? 1, 0, 4);
  const bokeh = checkRange(who, "bokeh", props.bokeh ?? 1, 0, 3);
  const glow = checkRange(who, "glow", props.glow ?? 0.55, 0, 2);
  const colors = (props.colors ?? SAKURA_COLORS).map((c) => checkColor(who, "colors", c));
  if (colors.length < 1 || colors.length > 16) {
    throw new Error(`${who}: colors takes 1 to 16 entries, got ${colors.length}`);
  }
  const colorRgbs = colors.map(parseHexRgb);
  const cfg = ConfigContext();
  const fps = cfg.fps || 30;
  const durationSec = Math.max(cfg.durationInFrames > 0 ? cfg.durationInFrames / fps : 4, 1);
  const horizonSec = Math.min(Math.max(durationSec * Math.max(speed, 1) + 0.5, 4), 18);
  const baked = bakeSakura2D(count, seed, colors.length, wind, turbulence, horizonSec);
  const frame = FrameContext().frame;
  const stride = baked.steps + 1;
  return (
    <Canvas
      style={{ ...FILL, ...styleOf(props.style) }}
      draw={(cx, size) => {
        const w = size.width;
        const h = size.height;
        const unit = h / 1080;
        const tRaw = (frame() / fps) * speed;
        const tWrapped = ((tRaw % baked.horizon) + baked.horizon) % baked.horizon;
        const exact = tWrapped / baked.dt;
        const s0 = Math.min(baked.steps - 1, Math.floor(exact));
        const s1 = s0 + 1;
        const frac = exact - s0;
        const pad = 96 * unit;
        const order: { index: number; x: number; y: number; z: number; vx: number; vy: number }[] = new Array(count);
        for (let i = 0; i < count; i++) {
          const b0 = (i * stride + s0) * 3;
          const b1 = (i * stride + s1) * 3;
          const v0 = (i * stride + s0) * 2;
          const v1 = (i * stride + s1) * 2;
          const x = baked.coords[b0] + (baked.coords[b1] - baked.coords[b0]) * frac;
          const y = baked.coords[b0 + 1] + (baked.coords[b1 + 1] - baked.coords[b0 + 1]) * frac;
          const z = baked.coords[b0 + 2] + (baked.coords[b1 + 2] - baked.coords[b0 + 2]) * frac;
          const vx = baked.vels[v0] + (baked.vels[v1] - baked.vels[v0]) * frac;
          const vy = baked.vels[v0 + 1] + (baked.vels[v1 + 1] - baked.vels[v0 + 1]) * frac;
          order[i] = { index: i, x, y, z, vx, vy };
        }
        order.sort((a, b) => a.z - b.z);
        const lanternX = w * 0.545;
        const lanternY = h * 0.745;
        const lanternRadius = Math.max(w, h) * 0.28;
        for (let k = 0; k < count; k++) {
          const item = order[k];
          const p = baked.petals[item.index];
          const z = item.z;
          const wrappedX = ((item.x % 1) + 1) % 1;
          const wrappedY = ((item.y % 1) + 1) % 1;
          const px = wrappedX * (w + pad * 2) - pad;
          const py = wrappedY * (h + pad * 2) - pad;
          const depthScale = 0.4 + z * 1.24;
          const focalBand = Math.abs(z - 0.55);
          const coc = Math.max(0, focalBand - 0.13) * bokeh;
          const scale = p.size * depthScale * unit * (1 + coc * 0.72);
          const len = 25 * scale;
          const wid = 15 * scale;
          const swirlTurn = Math.atan2(item.vy, item.vx) * 0.35;
          const yaw = p.phase + tRaw * p.yawSpeed + swirlTurn;
          const pitch = p.phase * 1.3 + tRaw * p.pitchFreq * flutter + item.vx * 3.8;
          const roll = p.phase * 0.7 + tRaw * p.rollFreq * flutter + item.vy * 2.4;
          const dlx = px - lanternX;
          const dly = py - lanternY;
          const lanternDist = Math.hypot(dlx, dly);
          const lanternWeight = Math.max(0, 1 - lanternDist / lanternRadius) ** 2 * (0.35 + 0.65 * z);
          const alphaBase = (0.38 + z * 0.56) * Math.max(0.16, 1 - coc * 0.56);
          const baseRgb = colorRgbs[p.colorIndex];
          const color = colors[p.colorIndex];
          if (coc > 0.22 || glow > 0.05) {
            const haloRadius = Math.max(len, wid) * (0.88 + coc * 1.32);
            const haloGrad = cx.createRadialGradient(px, py, 0, px, py, haloRadius);
            haloGrad.addColorStop(0, lanternWeight > 0.25 ? mixCssRgb(baseRgb, [254, 232, 178], lanternWeight * 0.6) : color);
            haloGrad.addColorStop(0.55, lanternWeight > 0.25 ? "rgba(253, 210, 170, 0.22)" : "rgba(255, 206, 228, 0.18)");
            haloGrad.addColorStop(1, "rgba(255, 214, 231, 0)");
            cx.globalAlpha = alphaBase * (0.14 * glow + coc * 0.36);
            cx.fillStyle = haloGrad;
            cx.beginPath();
            cx.arc(px, py, haloRadius, 0, Math.PI * 2);
            cx.fill();
          }
          if (coc < 0.78) {
            const crispAlpha = alphaBase * (1 - Math.max(0, coc - 0.36) * 1.25);
            drawCuppedPetal3D(
              cx,
              px,
              py,
              len,
              wid,
              p.cup,
              yaw,
              pitch,
              roll,
              baseRgb,
              0.75 + 0.25 * z,
              lanternWeight,
              crispAlpha,
              glow,
              unit,
            );
          }
        }
        cx.globalAlpha = 1;
      }}
    />
  );
}

export type SakuraPoints3DProps = {
  count?: number;
  seed?: number;
  bounds?: readonly [number, number, number];
  center?: Vec3;
  speed?: number;
  wind?: number;
  turbulence?: number;
  size?: number;
  opacity?: number;
  colors?: readonly string[];
  time?: number | (() => number);
};

const SAKURA_POINT_WGSL = `
fn shade_point(input: PointInput) -> vec4f {
  let yaw = input.phase + input.time * input.spin;
  let pitch = input.tilt + sin(input.time * 2.1 + input.phase * 1.6) * 0.95;
  let roll = input.phase * 0.7 + cos(input.time * 1.7 + input.tilt * 1.4) * 0.75;
  let cy = cos(yaw);
  let sy = sin(yaw);
  let cp = cos(pitch);
  let sp = sin(pitch);
  let cr = cos(roll);
  let sr = sin(roll);
  let rot = vec2f(input.local.x * cy - input.local.y * sy, input.local.x * sy + input.local.y * cy);
  let sx = max(0.32 + 0.68 * abs(cp), 0.32);
  let sy_scale = max(0.38 + 0.62 * abs(cr), 0.38);
  let p = vec2f(rot.x / sx, rot.y / sy_scale);
  let y = p.y;
  let width_profile = mix(0.14, 0.64, smoothstep(-0.78, 0.26, y)) * smoothstep(0.9, 0.08, y);
  let notch = max(0.0, (y - 0.32) * 1.9);
  let dx = abs(p.x) - max(width_profile - notch * 0.34, 0.0);
  let dy = max(abs(y) - 0.8, 0.0);
  let d = length(vec2f(max(dx, 0.0), dy)) + min(max(dx, dy), 0.0);
  let soft = mix(0.14, 0.055, clamp(input.bokeh, 0.0, 1.0));
  let edge = smoothstep(soft, -0.04, d);
  if (edge <= 0.001) {
    discard;
  }
  let n_base = normalize(vec3f(sy * sp * cr - cy * sr, -cy * sp * cr - sy * sr, cp * cr));
  let front = select(-1.0, 1.0, n_base.z >= 0.0);
  let n_cup = normalize(n_base * front + vec3f(p.x * 0.42, p.y * 0.22, 0.0));
  let moon_dir = normalize(vec3f(0.42, 0.62, 0.66));
  let lantern_dir = normalize(vec3f(0.28, -0.58, 0.76));
  let moon_lit = max(dot(n_cup, moon_dir), 0.0);
  let warm_lit = max(dot(n_cup, lantern_dir), 0.0) * 0.32;
  let rim = pow(max(1.0 - abs(n_cup.z), 1e-4), 2.3);
  let tip_mix = smoothstep(-0.62, 0.78, y);
  let face_col = select(input.color.rgb * vec3f(0.84, 0.68, 0.82), input.color.rgb, n_base.z >= 0.0);
  let petal = mix(vec3f(1.0, 0.96, 0.98), face_col, tip_mix);
  let col = petal * (0.68 + 0.42 * moon_lit) + vec3f(0.95, 0.92, 1.0) * (rim * 0.34) + vec3f(1.0, 0.8, 0.52) * warm_lit;
  return vec4f(clamp(col, vec3f(0.0), vec3f(1.2)), edge * input.color.a * input.bokeh);
}
`;

type BakedSakura3D = {
  readonly steps: number;
  readonly dt: number;
  readonly horizon: number;
  readonly coords: Float32Array;
};

function bakeSakura3D(
  count: number,
  seed: number,
  wind: number,
  turbulence: number,
  horizonSec: number,
  init: readonly { x: number; y: number; z: number; vy: number }[],
): BakedSakura3D {
  const fieldA = createPeriodicCurlField(seed + 11, 6);
  const fieldB = createPeriodicCurlField(seed + 131, 6);
  const steps = Math.max(24, Math.min(360, Math.ceil(horizonSec * 24)));
  const dt = horizonSec / steps;
  const stride = steps + 1;
  const coords = new Float32Array(count * stride * 3);
  const curlScale = turbulence * 0.095;
  const vel3 = (x: number, y: number, z: number, vyBase: number, time: number): [number, number, number] => {
    const c = samplePeriodicCurl3D(fieldA, fieldB, x * 2.5, y * 2.5, z * 2.5, time * 0.35);
    return [wind * 0.08 + c[0] * curlScale, -vyBase + c[1] * curlScale * 0.55, c[2] * curlScale * 0.8];
  };
  for (let i = 0; i < count; i++) {
    let x = init[i].x;
    let y = init[i].y;
    let z = init[i].z;
    const vy = init[i].vy;
    const base = i * stride;
    for (let s = 0; s <= steps; s++) {
      const time = s * dt;
      const ci = (base + s) * 3;
      coords[ci] = x;
      coords[ci + 1] = y;
      coords[ci + 2] = z;
      if (s < steps) {
        const v1 = vel3(x, y, z, vy, time);
        const v2 = vel3(x + v1[0] * dt * 0.5, y + v1[1] * dt * 0.5, z + v1[2] * dt * 0.5, vy, time + dt * 0.5);
        x += v2[0] * dt;
        y += v2[1] * dt;
        z += v2[2] * dt;
      }
    }
  }
  return { steps, dt, horizon: horizonSec, coords };
}

export function SakuraPoints3D(props: SakuraPoints3DProps): JSX.Element {
  const who = "<SakuraPoints3D>";
  const count = checkInt(who, "count", props.count ?? 180, 1, 2000);
  const seed = checkInt(who, "seed", props.seed ?? 91, 0, 2147483647);
  const bounds = props.bounds ?? [12, 7, 8];
  const center = props.center ?? [0, 0, 0];
  const speed = checkRange(who, "speed", props.speed ?? 1, 0, 10);
  const wind = checkRange(who, "wind", props.wind ?? 0.9, -10, 10);
  const turbulence = checkRange(who, "turbulence", props.turbulence ?? 0.65, 0, 5);
  const size = checkRange(who, "size", props.size ?? 0.24, 0.01, 5);
  const opacity = checkRange(who, "opacity", props.opacity ?? 0.92, 0, 1);
  const palette = (props.colors ?? SAKURA_COLORS).map((c) => checkColor(who, "colors", c));
  const rand = mulberry32(hashSeed(seed));
  const seeds = Array.from({ length: count }, () => ({
    x: rand(),
    y: rand(),
    z: rand(),
    vy: 0.14 + rand() * 0.14,
    phase: rand() * Math.PI * 2,
    spin: (rand() - 0.5) * 3.4,
    tilt: (rand() - 0.5) * 2.2,
    scale: 0.65 + rand() * 0.85,
    color: palette[Math.floor(rand() * palette.length)],
  }));
  const cfg = ConfigContext();
  const fps = cfg.fps || 30;
  const durationSec = Math.max(cfg.durationInFrames > 0 ? cfg.durationInFrames / fps : 4, 1);
  const horizonSec = Math.min(Math.max(durationSec * Math.max(speed, 1) + 0.5, 4), 18);
  const baked = bakeSakura3D(count, seed, wind, turbulence, horizonSec, seeds);
  const stride = baked.steps + 1;
  const phases = seeds.map((s) => s.phase);
  const spins = seeds.map((s) => s.spin);
  const tilts = seeds.map((s) => s.tilt);
  const bokehs = seeds.map((s) => 0.62 + 0.38 * (1 - s.z));
  const sizes = seeds.map((s) => size * s.scale);
  const colors = seeds.map((s) => s.color);
  const frame = FrameContext().frame;
  const readTime = () => (props.time !== undefined ? readVal(props.time) : frame() / fps);
  const positions = (): Vec3[] => {
    const tRaw = readTime() * speed;
    const tWrapped = ((tRaw % baked.horizon) + baked.horizon) % baked.horizon;
    const exact = tWrapped / baked.dt;
    const s0 = Math.min(baked.steps - 1, Math.floor(exact));
    const s1 = s0 + 1;
    const frac = exact - s0;
    const out: Vec3[] = new Array(count);
    for (let i = 0; i < count; i++) {
      const b0 = (i * stride + s0) * 3;
      const b1 = (i * stride + s1) * 3;
      const x = baked.coords[b0] + (baked.coords[b1] - baked.coords[b0]) * frac;
      const y = baked.coords[b0 + 1] + (baked.coords[b1 + 1] - baked.coords[b0 + 1]) * frac;
      const z = baked.coords[b0 + 2] + (baked.coords[b1 + 2] - baked.coords[b0 + 2]) * frac;
      const xNorm = ((x % 1) + 1) % 1;
      const yNorm = ((y % 1) + 1) % 1;
      const zNorm = ((z % 1) + 1) % 1;
      out[i] = [
        center[0] + (xNorm - 0.5) * bounds[0],
        center[1] + (yNorm - 0.5) * bounds[1],
        center[2] + (zNorm - 0.5) * bounds[2],
      ];
    }
    return out;
  };
  return (
    <Points3D
      positions={positions}
      colors={colors}
      sizes={sizes}
      size={size}
      opacity={opacity}
      shader={SAKURA_POINT_WGSL}
      time={readTime}
      attributes={{ phase: phases, spin: spins, bokeh: bokehs, tilt: tilts }}
    />
  );
}

const TITANIUM_SURFACE_WGSL = `
fn armor_hash(p: vec2f) -> f32 {
  var q = fract(p * vec2f(0.1031, 0.1030));
  q += dot(q, q.yx + vec2f(33.33));
  return fract((q.x + q.y) * q.x);
}

fn armor_noise(p: vec2f) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(armor_hash(i), armor_hash(i + vec2f(1.0, 0.0)), u.x),
    mix(armor_hash(i + vec2f(0.0, 1.0)), armor_hash(i + vec2f(1.0, 1.0)), u.x),
    u.y,
  );
}

fn armor_tile_sdf(p: vec2f, scale: f32) -> vec3f {
  let g = p * scale;
  let f = fract(g) - vec2f(0.5);
  let half_box = vec2f(0.41, 0.41);
  let corner = 0.08;
  let q = abs(f) - half_box + vec2f(corner);
  let outside = max(q, vec2f(0.0));
  let out_len = length(outside);
  let sd = out_len + min(max(q.x, q.y), 0.0) - corner;
  let in_grad = select(vec2f(0.0, sign(f.y)), vec2f(sign(f.x), 0.0), q.x > q.y);
  let g_dir = select(in_grad, vec2f(sign(f.x), sign(f.y)) * (outside / max(out_len, 1e-4)), out_len > 1e-4);
  let band = 1.0 - smoothstep(0.0, 0.028, abs(sd));
  let bevel = smoothstep(0.0, 0.055, abs(sd)) * (1.0 - smoothstep(0.055, 0.11, abs(sd))) * sign(sd);
  return vec3f(band, g_dir.x * bevel, g_dir.y * bevel);
}

fn surface(input: CustomInput, s: Surface) -> Surface {
  var out = s;
  let n = normalize(input.normal);
  let an = abs(n);
  let an2 = an * an;
  let tw = an2 * an2;
  let w_sum = max(tw.x + tw.y + tw.z, 1e-4);
  let w = tw / w_sum;
  let p_xy = input.world.xy;
  let p_yz = input.world.zy;
  let p_xz = input.world.xz;
  let sc = params.u.panel_scale * 1.45;
  let s_xy = armor_tile_sdf(p_xy, sc);
  let s_yz = armor_tile_sdf(p_yz, sc);
  let s_xz = armor_tile_sdf(p_xz, sc);
  let groove = clamp(s_xy.x * w.z + s_yz.x * w.x + s_xz.x * w.y, 0.0, 1.0);
  let bump_w = vec3f(
    s_xy.y * w.z + s_xz.y * w.y,
    s_xy.z * w.z + s_yz.z * w.x,
    s_yz.y * w.x + s_xz.z * w.y,
  );
  let brush_xy = armor_noise(vec2f(p_xy.x * 16.0, p_xy.y * 190.0)) - 0.5;
  let brush_yz = armor_noise(vec2f(p_yz.x * 16.0, p_yz.y * 190.0)) - 0.5;
  let brush_xz = armor_noise(vec2f(p_xz.x * 190.0, p_xz.y * 16.0)) - 0.5;
  let brush = (brush_xy * w.z + brush_yz * w.x + brush_xz * w.y) * params.u.brush;
  let macro_var = (armor_noise(input.world.xy * 2.2 + input.world.zy * 1.5) - 0.5) * 0.045;
  let wear_noise = armor_noise(p_xy * 9.5 * w.z + p_yz * 9.5 * w.x + p_xz * 9.5 * w.y);
  let bevel_wear = smoothstep(0.06, 0.28, 1.0 - max(max(an.x, an.y), an.z));
  let seam_lip = clamp(length(bump_w) * 1.35, 0.0, 1.0);
  let edge_wear = clamp(max(bevel_wear, seam_lip * 0.72) * (0.45 + 0.55 * wear_noise), 0.0, 1.0);
  let base = params.u.tint.rgb * (1.0 + brush + macro_var);
  let worn = mix(base, mix(base, vec3f(0.92, 0.95, 1.0), 0.55), edge_wear * 0.26);
  out.albedo = mix(worn, base * 0.26, groove * 0.72);
  out.roughness = clamp(params.u.roughness + groove * 0.34 + abs(brush) * 0.45 - edge_wear * 0.1, 0.08, 0.92);
  out.metalness = clamp(params.u.metalness - groove * 0.3 + edge_wear * 0.08, 0.0, 1.0);
  let bump_t = bump_w - n * dot(bump_w, n);
  out.normal = normalize(n + bump_t * 0.16);
  let ndv = clamp(dot(out.normal, normalize(input.view_dir)), 0.0, 1.0);
  let rim = pow(max(1.0 - ndv, 1e-4), 3.8);
  out.emissive = params.u.accent.rgb * (rim * 0.038 + edge_wear * 0.014);
  return out;
}
`;

const VISOR_SURFACE_WGSL = `
fn surface(input: CustomInput, s: Surface) -> Surface {
  var out = s;
  let scan = 0.84 + 0.16 * sin(input.world.y * 88.0 + input.time * 5.2);
  let ndv = clamp(dot(normalize(input.normal), normalize(input.view_dir)), 0.0, 1.0);
  let fresnel = pow(max(1.0 - ndv, 1e-4), 2.1);
  let hot = mix(params.u.glow.rgb, vec3f(0.94, 0.99, 1.0), pow(max(ndv, 1e-4), 2.4) * 0.45);
  out.albedo = params.u.glow.rgb * 0.16;
  out.roughness = 0.08;
  out.metalness = 0.18;
  out.emissive = hot * params.u.intensity * scan * (0.92 + fresnel * 0.65);
  return out;
}
`;

const THRUSTER_SURFACE_WGSL = `
fn surface(input: CustomInput, s: Surface) -> Surface {
  var out = s;
  let axial = clamp(1.0 - abs(input.uv.y - 0.5) * 1.75, 1e-4, 1.0);
  let fresnel = clamp(dot(normalize(input.normal), normalize(input.view_dir)), 0.0, 1.0);
  let streak = 0.86 + 0.14 * sin(input.time * 26.0 + input.uv.y * 18.0 + input.world.y * 5.0);
  let core = pow(axial, 0.85) * (0.35 + 0.65 * fresnel) * params.u.intensity * streak;
  out.albedo = params.u.glow.rgb * 0.15;
  out.roughness = 0.2;
  out.metalness = 0.0;
  out.emissive = mix(params.u.glow.rgb, vec3f(0.92, 0.98, 1.0), clamp(core * 0.18, 0.0, 0.85)) * (core * 1.85);
  return out;
}
`;

const THRUSTER_PLUME_WGSL = `
fn plume_hash(p: vec2f) -> f32 {
  var q = fract(p * vec2f(0.1031, 0.1030));
  q += dot(q, q.yx + vec2f(33.33));
  return fract((q.x + q.y) * q.x);
}

fn plume_noise(p: vec2f) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(plume_hash(i), plume_hash(i + vec2f(1.0, 0.0)), u.x),
    mix(plume_hash(i + vec2f(0.0, 1.0)), plume_hash(i + vec2f(1.0, 1.0)), u.x),
    u.y,
  );
}

fn shade_custom(input: CustomInput) -> vec4f {
  let axial = clamp(1.0 - input.uv.y, 0.0, 1.0);
  let ndv = abs(dot(normalize(input.normal), normalize(input.view_dir)));
  let layer = params.u.layer;
  let soft_edge = pow(max(ndv, 1e-4), mix(1.65, 1.05, layer));
  let entry = smoothstep(0.0, 0.06, axial);
  let tail = pow(max(1.0 - axial, 1e-4), mix(1.75, 1.25, layer));
  let flow_t = input.time * 16.0;
  let n1 = plume_noise(vec2f(input.uv.x * 10.0, axial * 7.5 - flow_t));
  let n2 = plume_noise(vec2f(input.uv.x * 22.0 + 3.1, axial * 16.0 - flow_t * 1.45));
  let turbulence = 0.74 + 0.34 * (n1 * 0.65 + n2 * 0.35);
  let flicker = 0.94 + 0.06 * sin(input.time * 38.0 + axial * 11.0);
  let shock_wave = 0.5 + 0.5 * cos(axial * 24.0 - 0.85 - sin(input.time * 18.0) * 0.14);
  let shock_disk = pow(max(shock_wave, 1e-4), mix(3.2, 5.2, layer)) * exp(-axial * 2.15);
  let throat = exp(-axial * 6.5);
  let density = entry * tail * soft_edge * turbulence * flicker;
  let energy = (density * mix(0.55, 1.15, layer) + shock_disk * soft_edge * mix(0.42, 1.35, layer) + throat * soft_edge * 0.85) * params.u.intensity;
  let outer_col = params.u.glow.rgb * vec3f(0.48, 0.66, 1.28);
  let mid_col = mix(outer_col, params.u.glow.rgb, clamp(soft_edge * 0.85 + 0.25, 0.0, 1.0));
  let hot_mix = clamp(shock_disk * 0.78 + throat * 0.85 + layer * 0.35, 0.0, 1.0);
  let col = mix(mid_col, params.u.core.rgb, hot_mix);
  let alpha = clamp(density * mix(0.44, 0.88, layer) + shock_disk * soft_edge * 0.35, 0.0, 1.0);
  return vec4f(col * (0.45 + energy * 0.52), alpha);
}
`;

export function mechaTitaniumMaterial(
  options: {
    color?: string;
    accent?: string;
    panelScale?: number;
    brushStrength?: number;
    roughness?: number;
    metalness?: number;
  } = {},
): Material3D {
  const who = "mechaTitaniumMaterial";
  return surfaceMaterial(TITANIUM_SURFACE_WGSL, {
    uniforms: {
      tint: checkColor(who, "color", options.color ?? "#dce4ee"),
      accent: checkColor(who, "accent", options.accent ?? "#60a5fa"),
      panel_scale: checkRange(who, "panelScale", options.panelScale ?? 2.2, 0.2, 20),
      brush: checkRange(who, "brushStrength", options.brushStrength ?? 0.075, 0, 0.5),
      roughness: checkRange(who, "roughness", options.roughness ?? 0.24, 0.04, 1),
      metalness: checkRange(who, "metalness", options.metalness ?? 0.9, 0, 1),
    },
  });
}

export function mechaAnodizedMaterial(
  options: { color?: string; accent?: string; panelScale?: number; roughness?: number; metalness?: number } = {},
): Material3D {
  return mechaTitaniumMaterial({
    color: options.color ?? "#1f293d",
    accent: options.accent ?? "#38bdf8",
    panelScale: options.panelScale ?? 2.6,
    brushStrength: 0.045,
    roughness: options.roughness ?? 0.34,
    metalness: options.metalness ?? 0.78,
  });
}

export function mechaEmissiveMaterial(
  options: { color?: string; intensity?: number; time?: number; kind?: "visor" | "thruster" } = {},
): Material3D {
  const who = "mechaEmissiveMaterial";
  const kind = options.kind ?? "visor";
  return surfaceMaterial(kind === "thruster" ? THRUSTER_SURFACE_WGSL : VISOR_SURFACE_WGSL, {
    time: options.time ?? 0,
    uniforms: {
      glow: checkColor(who, "color", options.color ?? (kind === "thruster" ? "#38bdf8" : "#22d3ee")),
      intensity: checkRange(who, "intensity", options.intensity ?? 2.4, 0, 20),
    },
  });
}

function mechaPlumeMaterial(color: string, intensity: number, time: number, layer: number): Material3D {
  return {
    ...shaderMaterial(THRUSTER_PLUME_WGSL, {
      time,
      transparent: true,
      blending: "additive",
      doubleSided: true,
      uniforms: {
        glow: checkColor("mechaPlumeMaterial", "color", color),
        core: "#f0f9ff",
        intensity: checkRange("mechaPlumeMaterial", "intensity", intensity, 0, 20),
        layer: checkRange("mechaPlumeMaterial", "layer", layer, 0, 1),
      },
    }),
    depthWrite: false,
  };
}

export const mechaMaterials: {
  readonly titanium: Material3D;
  readonly anodized: Material3D;
  readonly crimson: Material3D;
  readonly cobalt: Material3D;
  readonly gold: Material3D;
  readonly frame: Material3D;
  readonly visor: Material3D;
  readonly thruster: Material3D;
} = {
  titanium: mechaTitaniumMaterial({ color: "#dbe3ed", accent: "#93c5fd", roughness: 0.24, metalness: 0.92 }),
  anodized: mechaAnodizedMaterial({ color: "#1a2234", accent: "#38bdf8", roughness: 0.34, metalness: 0.8 }),
  crimson: mechaTitaniumMaterial({ color: "#b91c1c", accent: "#fca5a5", roughness: 0.28, metalness: 0.65 }),
  cobalt: mechaTitaniumMaterial({ color: "#1d4ed8", accent: "#93c5fd", roughness: 0.26, metalness: 0.72 }),
  gold: mechaTitaniumMaterial({ color: "#e5b84b", accent: "#fef08a", roughness: 0.18, metalness: 0.96 }),
  frame: mechaAnodizedMaterial({ color: "#2d3748", accent: "#94a3b8", panelScale: 3.4, roughness: 0.48, metalness: 0.75 }),
  visor: mechaEmissiveMaterial({ color: "#22d3ee", intensity: 2.6, kind: "visor" }),
  thruster: mechaEmissiveMaterial({ color: "#38bdf8", intensity: 3.2, kind: "thruster" }),
};

export type MechaArmorPalette = {
  readonly primary?: string;
  readonly secondary?: string;
  readonly frame?: string;
  readonly accent?: string;
  readonly visor?: string;
  readonly thruster?: string;
};

export type MechaJointPose = {
  readonly position?: Vec3;
  readonly rotation?: Vec3;
  readonly scale?: number | Vec3;
};

export type MechaPoseMap = {
  readonly root?: MechaJointPose;
  readonly pelvis?: MechaJointPose;
  readonly torso?: MechaJointPose;
  readonly head?: MechaJointPose;
  readonly leftShoulder?: MechaJointPose;
  readonly leftUpperArm?: MechaJointPose;
  readonly leftForearm?: MechaJointPose;
  readonly rightShoulder?: MechaJointPose;
  readonly rightUpperArm?: MechaJointPose;
  readonly rightForearm?: MechaJointPose;
  readonly leftThigh?: MechaJointPose;
  readonly leftShin?: MechaJointPose;
  readonly rightThigh?: MechaJointPose;
  readonly rightShin?: MechaJointPose;
  readonly backpack?: MechaJointPose;
  readonly leftThruster?: MechaJointPose;
  readonly rightThruster?: MechaJointPose;
};

export type MechaPartProps = {
  position?: Vec3 | (() => Vec3);
  rotation?: Vec3 | (() => Vec3);
  scale?: number | Vec3 | (() => number | Vec3);
  pivot?: Vec3;
  children?: JSX.Element;
};

export function MechaPart(props: MechaPartProps): JSX.Element {
  const pivot = props.pivot;
  if (pivot === undefined) {
    return (
      <Group3D position={props.position} rotation={props.rotation} scale={props.scale}>
        {props.children}
      </Group3D>
    );
  }
  return (
    <Group3D position={props.position}>
      <Group3D position={pivot}>
        <Group3D rotation={props.rotation} scale={props.scale}>
          <Group3D position={[-pivot[0], -pivot[1], -pivot[2]]}>{props.children}</Group3D>
        </Group3D>
      </Group3D>
    </Group3D>
  );
}

export type MechaRigProps = {
  position?: Vec3 | (() => Vec3);
  rotation?: Vec3 | (() => Vec3);
  scale?: number | Vec3 | (() => number | Vec3);
  pose?: MechaPoseMap | (() => MechaPoseMap);
  palette?: MechaArmorPalette;
  time?: number | (() => number);
  thrusterIntensity?: number | (() => number);
  visorIntensity?: number | (() => number);
  panelScale?: number;
  children?: JSX.Element;
};

const CUIRASS_CONTOUR: Vec2[][] = [[
  [-0.3, -0.26],
  [0.3, -0.26],
  [0.52, 0.08],
  [0.44, 0.28],
  [0.18, 0.31],
  [0, 0.22],
  [-0.18, 0.31],
  [-0.44, 0.28],
  [-0.52, 0.08],
]];

const CHEST_PLATE_CONTOUR: Vec2[][] = [[
  [-0.2, -0.11],
  [0.2, -0.11],
  [0.24, 0.06],
  [0.12, 0.14],
  [-0.16, 0.12],
]];

const COLLAR_CONTOUR: Vec2[][] = [[
  [-0.28, -0.05],
  [0.28, -0.05],
  [0.34, 0.08],
  [0.2, 0.12],
  [0.14, 0.02],
  [-0.14, 0.02],
  [-0.2, 0.12],
  [-0.34, 0.08],
]];

const CODPIECE_CONTOUR: Vec2[][] = [[
  [-0.15, 0.18],
  [0.15, 0.18],
  [0.11, -0.12],
  [0, -0.22],
  [-0.11, -0.12],
]];

const TASSET_CONTOUR: Vec2[][] = [[
  [-0.14, 0.17],
  [0.14, 0.17],
  [0.17, -0.14],
  [0.06, -0.21],
  [-0.12, -0.17],
]];

const SIDE_SKIRT_CONTOUR: Vec2[][] = [[
  [-0.2, 0.18],
  [0.2, 0.14],
  [0.24, -0.18],
  [0.04, -0.24],
  [-0.18, -0.16],
]];

const HELMET_CONTOUR: Vec2[][] = [[
  [-0.17, -0.12],
  [0.17, -0.12],
  [0.21, 0.02],
  [0.16, 0.16],
  [0, 0.21],
  [-0.16, 0.16],
  [-0.21, 0.02],
]];

const CREST_CONTOUR: Vec2[][] = [[
  [-0.04, 0.0],
  [0.04, 0.0],
  [0.025, 0.16],
  [-0.025, 0.16],
]];

const VFIN_CONTOUR: Vec2[][] = [[
  [0.0, -0.02],
  [0.44, 0.16],
  [0.39, 0.21],
  [0.0, 0.045],
]];

const PAULDRON_CONTOUR: Vec2[][] = [[
  [-0.24, -0.22],
  [0.26, -0.18],
  [0.34, 0.06],
  [0.16, 0.26],
  [-0.2, 0.22],
  [-0.3, 0.02],
]];

const GAUNTLET_FIN_CONTOUR: Vec2[][] = [[
  [-0.09, 0.3],
  [0.11, 0.22],
  [0.14, -0.24],
  [-0.04, -0.34],
  [-0.11, -0.18],
]];

const THIGH_ARMOR_CONTOUR: Vec2[][] = [[
  [-0.14, 0.32],
  [0.14, 0.32],
  [0.18, 0.04],
  [0.13, -0.34],
  [-0.13, -0.34],
  [-0.18, 0.04],
]];

const KNEE_CAP_CONTOUR: Vec2[][] = [[
  [-0.12, -0.14],
  [0.12, -0.14],
  [0.15, 0.06],
  [0.0, 0.2],
  [-0.15, 0.06],
]];

const SHIN_GREAVE_CONTOUR: Vec2[][] = [[
  [-0.15, 0.38],
  [0.15, 0.38],
  [0.21, -0.08],
  [0.23, -0.4],
  [0.1, -0.45],
  [-0.1, -0.45],
  [-0.23, -0.4],
  [-0.21, -0.08],
]];

const CALF_FIN_CONTOUR: Vec2[][] = [[
  [-0.1, 0.3],
  [0.12, 0.2],
  [0.18, -0.26],
  [-0.04, -0.34],
  [-0.12, -0.12],
]];

const TOE_CAP_CONTOUR: Vec2[][] = [[
  [-0.14, -0.07],
  [0.14, -0.07],
  [0.11, 0.08],
  [0.0, 0.12],
  [-0.11, 0.08],
]];

const WING_PRIMARY_CONTOUR: Vec2[][] = [[
  [0.0, 0.16],
  [0.98, 0.44],
  [1.14, 0.34],
  [0.86, 0.08],
  [0.0, -0.08],
]];

const WING_SUB_CONTOUR: Vec2[][] = [[
  [0.0, 0.04],
  [0.74, -0.04],
  [0.82, -0.14],
  [0.54, -0.2],
  [0.0, -0.12],
]];

const WAIST_DRUM_PROFILE: Vec2[] = [
  [0.22, -0.18],
  [0.26, -0.12],
  [0.23, -0.04],
  [0.27, 0.02],
  [0.23, 0.09],
  [0.28, 0.16],
  [0.24, 0.22],
];

const JOINT_DRUM_PROFILE: Vec2[] = [
  [0.09, -0.13],
  [0.135, -0.1],
  [0.135, -0.03],
  [0.115, 0.0],
  [0.135, 0.03],
  [0.135, 0.1],
  [0.09, 0.13],
];

const NOZZLE_BELL_PROFILE: Vec2[] = [
  [0.17, -0.34],
  [0.205, -0.31],
  [0.175, -0.2],
  [0.115, -0.08],
  [0.145, 0.04],
  [0.165, 0.12],
  [0.13, 0.16],
];

const NOZZLE_LINER_PROFILE: Vec2[] = [
  [0.155, -0.33],
  [0.13, -0.22],
  [0.095, -0.09],
  [0.11, -0.02],
];

const PLUME_OUTER_PROFILE: Vec2[] = [
  [0.012, -1.16],
  [0.075, -0.88],
  [0.145, -0.54],
  [0.175, -0.22],
  [0.145, 0.0],
];

const PLUME_MID_PROFILE: Vec2[] = [
  [0.008, -0.92],
  [0.055, -0.68],
  [0.105, -0.38],
  [0.128, -0.15],
  [0.115, 0.0],
];

const PLUME_CORE_PROFILE: Vec2[] = [
  [0.005, -0.64],
  [0.036, -0.44],
  [0.068, -0.22],
  [0.082, -0.08],
  [0.078, 0.0],
];

function mirrorContour(contours: readonly (readonly Vec2[])[], flipX: number): Vec2[][] {
  if (flipX >= 0) return contours.map((ring) => ring.map(([x, y]): Vec2 => [x, y]));
  return contours.map((ring) => ring.map(([x, y]): Vec2 => [-x, y]).reverse());
}

export function MechaRig(props: MechaRigProps): JSX.Element {
  const frame = FrameContext().frame;
  const fps = ConfigContext().fps || 30;
  const pal = props.palette ?? {};
  const panelScale = props.panelScale ?? 1.0;
  const primaryMat = mechaTitaniumMaterial({ color: pal.primary ?? "#dce5f0", accent: pal.accent ?? "#60a5fa", panelScale });
  const secondaryMat = mechaAnodizedMaterial({ color: pal.secondary ?? "#1e293b", accent: pal.accent ?? "#38bdf8", panelScale: panelScale * 1.1 });
  const frameMat = mechaAnodizedMaterial({ color: pal.frame ?? "#334155", accent: "#94a3b8", panelScale: panelScale * 1.2, roughness: 0.44, metalness: 0.78 });
  const goldMat = mechaTitaniumMaterial({ color: pal.accent ?? "#e8bc50", accent: "#fef3c7", panelScale: panelScale * 0.8, roughness: 0.16, metalness: 0.96 });
  const goldRingMat: Material3D = { ...goldMat, doubleSided: true };
  const frameRingMat: Material3D = { ...frameMat, doubleSided: true };
  const cableMat = mechaAnodizedMaterial({ color: "#141c2b", accent: "#64748b", panelScale: 4.5, roughness: 0.52, metalness: 0.68 });
  const readTime = () => (props.time !== undefined ? readVal(props.time) : frame() / fps);
  const readThruster = () => (props.thrusterIntensity !== undefined ? readVal(props.thrusterIntensity) : 3.2);
  const readVisor = () => (props.visorIntensity !== undefined ? readVal(props.visorIntensity) : 2.8);
  const visorColor = pal.visor ?? "#22d3ee";
  const thrusterColor = pal.thruster ?? "#38bdf8";
  const visorMat = () =>
    mechaEmissiveMaterial({
      color: visorColor,
      intensity: readVisor(),
      time: readTime(),
      kind: "visor",
    });
  const nozzleGlowMat = (): Material3D => ({
    ...mechaEmissiveMaterial({
      color: thrusterColor,
      intensity: readThruster() * 1.15,
      time: readTime(),
      kind: "thruster",
    }),
    doubleSided: true,
  });
  const plumeOuterMat = () => mechaPlumeMaterial(thrusterColor, readThruster() * 0.75, readTime(), 0.0);
  const plumeMidMat = () => mechaPlumeMaterial(thrusterColor, readThruster() * 1.1, readTime(), 0.55);
  const plumeCoreMat = () => mechaPlumeMaterial(thrusterColor, readThruster() * 1.45, readTime(), 1.0);
  const joint = (name: keyof MechaPoseMap): MechaJointPose => {
    const p = props.pose !== undefined ? readVal(props.pose) : {};
    return p[name] ?? {};
  };
  const jPos = (name: keyof MechaPoseMap, base: Vec3): (() => Vec3) => () => {
    const o = joint(name).position ?? [0, 0, 0];
    return [base[0] + o[0], base[1] + o[1], base[2] + o[2]];
  };
  const jRot = (name: keyof MechaPoseMap, base: Vec3 = [0, 0, 0]): (() => Vec3) => () => {
    const o = joint(name).rotation ?? [0, 0, 0];
    return [base[0] + o[0], base[1] + o[1], base[2] + o[2]];
  };
  const jScale = (name: keyof MechaPoseMap): (() => number | Vec3) => () => joint(name).scale ?? 1;
  const renderLeg = (side: -1 | 1) => {
    const thighKey = side < 0 ? "leftThigh" : "rightThigh";
    const shinKey = side < 0 ? "leftShin" : "rightShin";
    return (
      <MechaPart position={jPos(thighKey, [side * 0.32, 0.14, 0])} rotation={jRot(thighKey)} scale={jScale(thighKey)}>
        <Lathe3D points={JOINT_DRUM_PROFILE} segments={24} position={[0, 0.04, 0]} rotation={[0, 0, 90]} material={frameMat} />
        <Ring3D innerRadius={0.1} outerRadius={0.15} segments={28} position={[side * 0.14, 0.04, 0]} rotation={[0, side * 90, 0]} material={goldRingMat} />
        <Mesh geometry="chamferBox" args={[0.26, 0.72, 0.28, 0.04, 1]} position={[0, -0.34, 0]} material={frameMat} />
        <Extrude3D contours={THIGH_ARMOR_CONTOUR} depth={0.12} bevelSize={0.024} bevelSegments={2} position={[0, -0.34, 0.08]} material={primaryMat} />
        <Extrude3D contours={THIGH_ARMOR_CONTOUR} depth={0.1} bevelSize={0.02} bevelSegments={1} position={[0, -0.34, -0.18]} material={secondaryMat} />
        <Mesh geometry="chamferBox" args={[0.12, 0.56, 0.22, 0.025, 1]} position={[side * 0.14, -0.32, 0.02]} material={primaryMat} />
        <Mesh geometry="chamferBox" args={[0.04, 0.44, 0.06, 0.01, 1]} position={[side * 0.2, -0.3, 0.08]} material={goldMat} />
        <Tube3D path={[[0, -0.06, -0.16], [side * 0.06, -0.38, -0.22], [0, -0.68, -0.15]]} radius={0.028} caps tubularSegments={14} radialSegments={10} material={cableMat} />
        <MechaPart position={jPos(shinKey, [0, -0.74, 0])} rotation={jRot(shinKey)} scale={jScale(shinKey)}>
          <Lathe3D points={JOINT_DRUM_PROFILE} segments={24} position={[0, 0.0, 0]} rotation={[0, 0, 90]} material={frameMat} />
          <Extrude3D contours={KNEE_CAP_CONTOUR} depth={0.12} bevelSize={0.024} bevelSegments={2} position={[0, 0.05, 0.12]} rotation={[10, 0, 0]} material={secondaryMat} />
          <Mesh geometry="chamferBox" args={[0.16, 0.06, 0.07, 0.014, 1]} position={[0, 0.13, 0.23]} rotation={[10, 0, 0]} material={goldMat} />
          <Mesh geometry="chamferBox" args={[0.24, 0.82, 0.28, 0.04, 1]} position={[0, -0.44, -0.02]} material={frameMat} />
          <Extrude3D contours={SHIN_GREAVE_CONTOUR} depth={0.18} bevelSize={0.028} bevelSegments={2} position={[0, -0.43, 0.02]} material={primaryMat} />
          <Mesh geometry="chamferBox" args={[0.1, 0.64, 0.08, 0.02, 1]} position={[0, -0.42, 0.19]} material={secondaryMat} />
          <Extrude3D contours={CALF_FIN_CONTOUR} depth={0.08} bevelSize={0.018} bevelSegments={1} position={[side * 0.18, -0.42, -0.04]} rotation={[0, side * 78, 0]} material={secondaryMat} />
          <Ring3D innerRadius={0.04} outerRadius={0.075} segments={20} position={[side * 0.22, -0.34, -0.02]} rotation={[0, side * 90, 0]} material={goldRingMat} />
          <Tube3D path={[[-0.08, -0.58, -0.15], [-0.09, -0.86, -0.12]]} radius={0.022} caps tubularSegments={8} radialSegments={10} material={goldMat} />
          <Tube3D path={[[0.08, -0.58, -0.15], [0.09, -0.86, -0.12]]} radius={0.022} caps tubularSegments={8} radialSegments={10} material={goldMat} />
          <Lathe3D points={JOINT_DRUM_PROFILE} segments={20} position={[0, -0.84, 0.0]} scale={[0.92, 0.72, 0.92]} material={frameMat} />
          <Mesh geometry="chamferBox" args={[0.34, 0.13, 0.44, 0.032, 1]} position={[0, -0.92, 0.06]} material={secondaryMat} />
          <Mesh geometry="chamferBox" args={[0.24, 0.12, 0.18, 0.025, 1]} position={[0, -0.91, -0.18]} material={frameMat} />
          <Extrude3D contours={TOE_CAP_CONTOUR} depth={0.18} bevelSize={0.022} bevelSegments={2} position={[0, -0.89, 0.22]} rotation={[16, 0, 0]} material={primaryMat} />
          <Mesh geometry="chamferBox" args={[0.22, 0.04, 0.08, 0.01, 1]} position={[0, -0.84, 0.19]} rotation={[12, 0, 0]} material={goldMat} />
        </MechaPart>
      </MechaPart>
    );
  };
  const renderArm = (side: -1 | 1) => {
    const shKey = side < 0 ? "leftShoulder" : "rightShoulder";
    const uaKey = side < 0 ? "leftUpperArm" : "rightUpperArm";
    const faKey = side < 0 ? "leftForearm" : "rightForearm";
    const pauldronContour = mirrorContour(PAULDRON_CONTOUR, side);
    const finContour = mirrorContour(GAUNTLET_FIN_CONTOUR, side);
    return (
      <MechaPart position={jPos(shKey, [side * 0.72, 0.56, 0])} rotation={jRot(shKey)} scale={jScale(shKey)}>
        <Lathe3D points={JOINT_DRUM_PROFILE} segments={24} rotation={[0, 0, 90]} scale={[1.18, 1.05, 1.18]} material={frameMat} />
        <Ring3D innerRadius={0.12} outerRadius={0.175} segments={28} position={[side * -0.1, 0, 0]} rotation={[0, side * 90, 0]} material={goldRingMat} />
        <Extrude3D contours={pauldronContour} depth={0.44} bevelSize={0.032} bevelSegments={2} position={[side * 0.14, 0.14, -0.22]} rotation={[0, 0, side * -14]} material={primaryMat} />
        <Mesh geometry="chamferBox" args={[0.46, 0.14, 0.44, 0.032, 1]} position={[side * 0.2, 0.34, 0]} rotation={[0, 0, side * -22]} material={secondaryMat} />
        <Mesh geometry="chamferBox" args={[0.07, 0.3, 0.48, 0.016, 1]} position={[side * 0.42, 0.12, 0]} rotation={[0, 0, side * -12]} material={goldMat} />
        <Mesh geometry="chamferBox" args={[0.16, 0.08, 0.38, 0.018, 1]} position={[side * 0.18, 0.41, 0]} rotation={[0, 0, side * -22]} material={goldMat} />
        <MechaPart position={jPos(uaKey, [side * 0.12, -0.14, 0])} rotation={jRot(uaKey)} scale={jScale(uaKey)}>
          <Lathe3D points={WAIST_DRUM_PROFILE} segments={22} position={[0, -0.24, 0]} scale={[0.45, 1.18, 0.45]} material={frameMat} />
          <Mesh geometry="chamferBox" args={[0.25, 0.38, 0.27, 0.036, 1]} position={[0, -0.22, 0]} material={primaryMat} />
          <Mesh geometry="chamferBox" args={[0.1, 0.32, 0.14, 0.02, 1]} position={[side * 0.12, -0.22, 0.02]} material={secondaryMat} />
          <Tube3D path={[[side * -0.09, -0.04, -0.08], [side * -0.11, -0.26, -0.12], [side * -0.07, -0.48, -0.08]]} radius={0.022} caps tubularSegments={12} radialSegments={10} material={cableMat} />
          <MechaPart position={jPos(faKey, [0, -0.54, 0])} rotation={jRot(faKey)} scale={jScale(faKey)}>
            <Lathe3D points={JOINT_DRUM_PROFILE} segments={22} rotation={[0, 0, 90]} scale={[0.88, 0.92, 0.88]} material={frameMat} />
            <Ring3D innerRadius={0.07} outerRadius={0.115} segments={24} position={[side * 0.12, 0, 0]} rotation={[0, side * 90, 0]} material={goldRingMat} />
            <Mesh geometry="chamferBox" args={[0.26, 0.56, 0.3, 0.042, 1]} position={[0, -0.3, 0.02]} material={primaryMat} />
            <Mesh geometry="chamferBox" args={[0.18, 0.44, 0.12, 0.022, 1]} position={[0, -0.28, 0.16]} material={secondaryMat} />
            <Extrude3D contours={finContour} depth={0.07} bevelSize={0.016} bevelSegments={1} position={[side * 0.16, -0.26, -0.035]} rotation={[0, side * 82, 0]} material={secondaryMat} />
            <Mesh geometry="chamferBox" args={[0.045, 0.56, 0.1, 0.012, 1]} position={[side * 0.21, -0.25, -0.01]} rotation={[6, 0, side * -5]} material={goldMat} />
            <Ring3D innerRadius={0.075} outerRadius={0.115} segments={24} position={[0, -0.58, 0.02]} rotation={[90, 0, 0]} material={frameRingMat} />
            <Mesh geometry="chamferBox" args={[0.16, 0.15, 0.19, 0.03, 1]} position={[0, -0.66, 0.02]} material={frameMat} />
            <Mesh geometry="chamferBox" args={[0.14, 0.09, 0.12, 0.02, 1]} position={[side * 0.04, -0.71, 0.06]} rotation={[16, 0, 0]} material={secondaryMat} />
          </MechaPart>
        </MechaPart>
      </MechaPart>
    );
  };
  const renderThruster = (side: -1 | 1) => {
    const key = side < 0 ? "leftThruster" : "rightThruster";
    return (
      <MechaPart position={jPos(key, [side * 0.68, 0.22, -0.22])} rotation={jRot(key, [22, side * 16, side * 34])} scale={jScale(key)}>
        <Mesh geometry="chamferBox" args={[0.26, 0.34, 0.3, 0.042, 1]} position={[0, 0.16, 0]} material={secondaryMat} />
        <Mesh geometry="chamferBox" args={[0.14, 0.22, 0.06, 0.014, 1]} position={[0, 0.18, 0.15]} material={goldMat} />
        <Ring3D innerRadius={0.14} outerRadius={0.2} segments={32} position={[0, 0.0, 0]} rotation={[90, 0, 0]} material={goldRingMat} />
        <Lathe3D points={NOZZLE_BELL_PROFILE} segments={32} position={[0, -0.02, 0]} material={frameMat} />
        <Lathe3D points={NOZZLE_LINER_PROFILE} segments={28} position={[0, -0.02, 0]} castShadow={false} receiveShadow={false} material={nozzleGlowMat} />
        <Lathe3D points={PLUME_OUTER_PROFILE} segments={28} position={[0, -0.28, 0]} castShadow={false} receiveShadow={false} material={plumeOuterMat} />
        <Lathe3D points={PLUME_MID_PROFILE} segments={28} position={[0, -0.26, 0]} castShadow={false} receiveShadow={false} material={plumeMidMat} />
        <Lathe3D points={PLUME_CORE_PROFILE} segments={24} position={[0, -0.24, 0]} castShadow={false} receiveShadow={false} material={plumeCoreMat} />
        <Light type="point" color={thrusterColor} intensity={() => readThruster() * 1.65} distance={5.2} position={[0, -0.48, 0]} castShadow={false} />
      </MechaPart>
    );
  };
  return (
    <MechaPart position={props.position} rotation={props.rotation} scale={props.scale}>
      <MechaPart position={jPos("root", [0, 0, 0])} rotation={jRot("root")} scale={jScale("root")}>
        <MechaPart position={jPos("pelvis", [0, 0.48, 0])} rotation={jRot("pelvis")} scale={jScale("pelvis")}>
          <Mesh geometry="chamferBox" args={[0.72, 0.3, 0.44, 0.045, 1]} material={secondaryMat} />
          <Extrude3D contours={CODPIECE_CONTOUR} depth={0.22} bevelSize={0.026} bevelSegments={2} position={[0, -0.02, 0.06]} material={primaryMat} />
          <Mesh geometry="chamferBox" args={[0.13, 0.16, 0.07, 0.018, 1]} position={[0, 0.03, 0.29]} material={goldMat} />
          <Extrude3D contours={mirrorContour(TASSET_CONTOUR, -1)} depth={0.07} bevelSize={0.018} bevelSegments={2} position={[-0.25, -0.08, 0.21]} rotation={[-12, -10, 0]} material={primaryMat} />
          <Extrude3D contours={TASSET_CONTOUR} depth={0.07} bevelSize={0.018} bevelSegments={2} position={[0.25, -0.08, 0.21]} rotation={[-12, 10, 0]} material={primaryMat} />
          <Extrude3D contours={SIDE_SKIRT_CONTOUR} depth={0.065} bevelSize={0.016} bevelSegments={1} position={[-0.43, -0.06, -0.01]} rotation={[0, -90, 14]} material={primaryMat} />
          <Extrude3D contours={SIDE_SKIRT_CONTOUR} depth={0.065} bevelSize={0.016} bevelSegments={1} position={[0.43, -0.06, -0.01]} rotation={[0, 90, -14]} material={primaryMat} />
          <Mesh geometry="chamferBox" args={[0.56, 0.26, 0.1, 0.025, 1]} position={[0, -0.06, -0.24]} rotation={[10, 0, 0]} material={primaryMat} />
          {renderLeg(-1)}
          {renderLeg(1)}
        </MechaPart>
        <MechaPart position={jPos("torso", [0, 0.72, 0])} rotation={jRot("torso")} scale={jScale("torso")}>
          <Lathe3D points={WAIST_DRUM_PROFILE} segments={28} position={[0, 0.16, 0]} material={frameMat} />
          <Tube3D path={[[-0.21, 0.02, 0.14], [-0.27, 0.22, 0.19], [-0.24, 0.36, 0.16]]} radius={0.026} caps tubularSegments={10} radialSegments={10} material={goldMat} />
          <Tube3D path={[[0.21, 0.02, 0.14], [0.27, 0.22, 0.19], [0.24, 0.36, 0.16]]} radius={0.026} caps tubularSegments={10} radialSegments={10} material={goldMat} />
          <Tube3D path={[[-0.16, 0.02, -0.17], [-0.18, 0.22, -0.2], [-0.14, 0.38, -0.16]]} radius={0.024} caps tubularSegments={10} radialSegments={10} material={cableMat} />
          <Tube3D path={[[0.16, 0.02, -0.17], [0.18, 0.22, -0.2], [0.14, 0.38, -0.16]]} radius={0.024} caps tubularSegments={10} radialSegments={10} material={cableMat} />
          <Extrude3D contours={CUIRASS_CONTOUR} depth={0.5} bevelSize={0.036} bevelSegments={2} position={[0, 0.54, -0.23]} material={primaryMat} />
          <Mesh geometry="chamferBox" args={[0.84, 0.28, 0.52, 0.04, 1]} position={[0, 0.54, 0.04]} material={secondaryMat} />
          <Extrude3D contours={mirrorContour(CHEST_PLATE_CONTOUR, -1)} depth={0.12} bevelSize={0.02} bevelSegments={2} position={[-0.26, 0.56, 0.24]} rotation={[-10, -14, 0]} material={primaryMat} />
          <Extrude3D contours={CHEST_PLATE_CONTOUR} depth={0.12} bevelSize={0.02} bevelSegments={2} position={[0.26, 0.56, 0.24]} rotation={[-10, 14, 0]} material={primaryMat} />
          <Mesh geometry="chamferBox" args={[0.24, 0.12, 0.09, 0.02, 1]} position={[-0.27, 0.52, 0.34]} rotation={[-14, -12, 0]} material={goldMat} />
          <Mesh geometry="chamferBox" args={[0.24, 0.12, 0.09, 0.02, 1]} position={[0.27, 0.52, 0.34]} rotation={[-14, 12, 0]} material={goldMat} />
          <Ring3D innerRadius={0.085} outerRadius={0.135} segments={32} position={[0, 0.54, 0.375]} material={goldRingMat} />
          <Mesh geometry="chamferBox" args={[0.14, 0.07, 0.06, 0.015, 1]} position={[0, 0.54, 0.355]} material={visorMat} />
          <Extrude3D contours={COLLAR_CONTOUR} depth={0.34} bevelSize={0.022} bevelSegments={2} position={[0, 0.84, -0.17]} material={secondaryMat} />
          <Lathe3D points={JOINT_DRUM_PROFILE} segments={20} position={[0, 0.9, 0.01]} scale={[0.78, 0.72, 0.78]} material={frameMat} />
          <MechaPart position={jPos("head", [0, 1.04, 0.02])} rotation={jRot("head")} scale={jScale("head")}>
            <Extrude3D contours={HELMET_CONTOUR} depth={0.34} bevelSize={0.028} bevelSegments={2} position={[0, 0.0, -0.17]} material={primaryMat} />
            <Mesh geometry="chamferBox" args={[0.32, 0.08, 0.22, 0.018, 1]} position={[0, 0.06, 0.1]} rotation={[8, 0, 0]} material={primaryMat} />
            <Mesh geometry="chamferBox" args={[0.25, 0.065, 0.12, 0.014, 1]} position={[0, -0.015, 0.145]} material={visorMat} />
            <Mesh geometry="chamferBox" args={[0.16, 0.11, 0.14, 0.022, 1]} position={[0, -0.11, 0.15]} material={secondaryMat} />
            <Mesh geometry="chamferBox" args={[0.07, 0.05, 0.06, 0.01, 1]} position={[0, -0.13, 0.2]} material={goldMat} />
            <Extrude3D contours={CREST_CONTOUR} depth={0.42} bevelSize={0.016} bevelSegments={1} position={[0, 0.14, -0.21]} material={secondaryMat} />
            <Extrude3D contours={mirrorContour(VFIN_CONTOUR, -1)} depth={0.03} bevelSize={0.008} bevelSegments={1} position={[0, 0.12, 0.19]} rotation={[0, 14, 0]} material={goldMat} />
            <Extrude3D contours={VFIN_CONTOUR} depth={0.03} bevelSize={0.008} bevelSegments={1} position={[0, 0.12, 0.19]} rotation={[0, -14, 0]} material={goldMat} />
            <Mesh geometry="chamferBox" args={[0.07, 0.09, 0.06, 0.012, 1]} position={[0, 0.15, 0.2]} material={goldMat} />
            <Ring3D innerRadius={0.04} outerRadius={0.072} segments={24} position={[-0.205, 0.01, 0.0]} rotation={[0, -90, 0]} material={goldRingMat} />
            <Ring3D innerRadius={0.04} outerRadius={0.072} segments={24} position={[0.205, 0.01, 0.0]} rotation={[0, 90, 0]} material={goldRingMat} />
            <Light type="point" color={visorColor} intensity={() => readVisor() * 0.45} distance={2.5} position={[0, 0, 0.35]} castShadow={false} />
          </MechaPart>
          <MechaPart position={jPos("backpack", [0, 0.56, -0.34])} rotation={jRot("backpack")} scale={jScale("backpack")}>
            <Mesh geometry="chamferBox" args={[0.66, 0.5, 0.26, 0.042, 1]} material={secondaryMat} />
            <Mesh geometry="chamferBox" args={[0.42, 0.36, 0.12, 0.024, 1]} position={[0, 0.04, -0.14]} material={primaryMat} />
            <Ring3D innerRadius={0.06} outerRadius={0.105} segments={24} position={[-0.17, 0.08, -0.21]} rotation={[0, 180, 0]} material={goldRingMat} />
            <Ring3D innerRadius={0.06} outerRadius={0.105} segments={24} position={[0.17, 0.08, -0.21]} rotation={[0, 180, 0]} material={goldRingMat} />
            <Tube3D path={[[-0.28, 0.18, -0.04], [-0.48, 0.28, -0.14], [-0.64, 0.22, -0.2]]} radius={0.032} caps tubularSegments={12} radialSegments={10} material={cableMat} />
            <Tube3D path={[[0.28, 0.18, -0.04], [0.48, 0.28, -0.14], [0.64, 0.22, -0.2]]} radius={0.032} caps tubularSegments={12} radialSegments={10} material={cableMat} />
            <Extrude3D contours={mirrorContour(WING_PRIMARY_CONTOUR, -1)} depth={0.055} bevelSize={0.015} bevelSegments={2} position={[-0.22, 0.12, -0.08]} rotation={[-12, 18, 6]} material={primaryMat} />
            <Extrude3D contours={WING_PRIMARY_CONTOUR} depth={0.055} bevelSize={0.015} bevelSegments={2} position={[0.22, 0.12, -0.08]} rotation={[-12, -18, -6]} material={primaryMat} />
            <Extrude3D contours={mirrorContour(WING_SUB_CONTOUR, -1)} depth={0.04} bevelSize={0.012} bevelSegments={1} position={[-0.24, 0.0, -0.1]} rotation={[-8, 22, 4]} material={goldMat} />
            <Extrude3D contours={WING_SUB_CONTOUR} depth={0.04} bevelSize={0.012} bevelSegments={1} position={[0.24, 0.0, -0.1]} rotation={[-8, -22, -4]} material={goldMat} />
            {renderThruster(-1)}
            {renderThruster(1)}
          </MechaPart>
          {renderArm(-1)}
          {renderArm(1)}
        </MechaPart>
        {props.children}
      </MechaPart>
    </MechaPart>
  );
}

export type OilPaintOptions = {
  radius?: number;
  brushScale?: number | AnimatedNode;
  impasto?: number | AnimatedNode;
  canvasGrain?: number | AnimatedNode;
  anisotropy?: number | AnimatedNode;
  lightAngle?: number | AnimatedNode;
  time?: number | AnimatedNode;
};

// why: intermediate ShaderEffect targets are Rgba8Unorm, so pass 1 outputs smoothed RGB color and pass 2 computes impasto and weave from it.
const OIL_KUWAHARA_WGSL = `
struct Uniforms {
  radius: f32,
  brush_scale: f32,
  anisotropy: f32,
}

fn oil_luma(c: vec3f) -> f32 {
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn oil_hash(p: vec2f) -> f32 {
  var q = fract(p * vec2f(0.1031, 0.1030));
  q += dot(q, q.yx + vec2f(33.33));
  return fract((q.x + q.y) * q.x);
}

fn oil_vnoise(p: vec2f) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(oil_hash(i), oil_hash(i + vec2f(1.0, 0.0)), u.x),
    mix(oil_hash(i + vec2f(0.0, 1.0)), oil_hash(i + vec2f(1.0, 1.0)), u.x),
    u.y,
  );
}

fn oil_luma_at(uv: vec2f) -> f32 {
  return oil_luma(sample_content(clamp(uv, vec2f(0.0), vec2f(1.0))).rgb);
}

fn oil_block_tensor(a: f32, b: f32, c: f32, d: f32) -> vec3f {
  let gx = (b + d) - (a + c);
  let gy = (c + d) - (a + b);
  return vec3f(gx * gx, gy * gy, gx * gy);
}

fn shade(uv: vec2f) -> vec4f {
  let inv = 1.0 / max(nsh.size, vec2f(1.0));
  let step_px = max(uniforms.brush_scale, 0.5);
  let t_step = inv * step_px * 1.15;
  let s00 = oil_luma_at(uv + vec2f(-t_step.x, -t_step.y));
  let s10 = oil_luma_at(uv + vec2f(0.0, -t_step.y));
  let s20 = oil_luma_at(uv + vec2f(t_step.x, -t_step.y));
  let s01 = oil_luma_at(uv + vec2f(-t_step.x, 0.0));
  let center = sample_content(clamp(uv, vec2f(0.0), vec2f(1.0)));
  let s11 = oil_luma(center.rgb);
  let s21 = oil_luma_at(uv + vec2f(t_step.x, 0.0));
  let s02 = oil_luma_at(uv + vec2f(-t_step.x, t_step.y));
  let s12 = oil_luma_at(uv + vec2f(0.0, t_step.y));
  let s22 = oil_luma_at(uv + vec2f(t_step.x, t_step.y));
  let tensor = (
    oil_block_tensor(s00, s10, s01, s11)
    + oil_block_tensor(s10, s20, s11, s21)
    + oil_block_tensor(s01, s11, s02, s12)
    + oil_block_tensor(s11, s21, s12, s22)
  ) * 0.25;
  let jxx = tensor.x;
  let jyy = tensor.y;
  let jxy = tensor.z;
  let trace = jxx + jyy;
  let diff = jxx - jyy;
  let disc = sqrt(max(diff * diff + 4.0 * jxy * jxy, 0.0));
  let flow_w = smoothstep(0.0025, 0.036, trace);
  let px = uv * nsh.size;
  let fallback_ang = (oil_vnoise(px * 0.0085 + vec2f(1.7, 3.1)) - 0.5) * 0.85 - 0.22;
  let fallback_vec = vec2f(cos(2.0 * fallback_ang), sin(2.0 * fallback_ang));
  let tensor_vec = vec2f(-diff, -2.0 * jxy) / max(disc, 1e-4);
  let dir_vec = mix(fallback_vec, tensor_vec, flow_w);
  let dir_len = max(length(dir_vec), 1e-4);
  let angle = 0.5 * atan2(dir_vec.y / dir_len, dir_vec.x / dir_len);
  let co = cos(angle);
  let si = sin(angle);
  let coherence = mix(0.38, disc / max(trace + 1e-4, 1e-4), flow_w);
  let stretch = 1.0 + coherence * uniforms.anisotropy;
  let squeeze = 1.0 / stretch;
  let radius_scale = step_px * (uniforms.radius * 0.52);
  var s0 = vec3f(0.0); var q0 = vec3f(0.0); var w0 = 0.0;
  var s1 = vec3f(0.0); var q1 = vec3f(0.0); var w1 = 0.0;
  var s2 = vec3f(0.0); var q2 = vec3f(0.0); var w2 = 0.0;
  var s3 = vec3f(0.0); var q3 = vec3f(0.0); var w3 = 0.0;
  for (var iy = -2; iy <= 2; iy++) {
    for (var ix = -3; ix <= 3; ix++) {
      if (abs(ix) == 3 && abs(iy) == 2) {
        continue;
      }
      let fx = f32(ix);
      let fy = f32(iy);
      let local = vec2f(fx * stretch * 0.68, fy * squeeze * 0.92) * radius_scale;
      let offset = vec2f(local.x * co - local.y * si, local.x * si + local.y * co) * inv;
      let c = sample_content(clamp(uv + offset, vec2f(0.0), vec2f(1.0))).rgb;
      let gw = exp(-0.14 * (fx * fx * 0.55 + fy * fy));
      let c2 = c * c;
      if (iy <= 0 && ix <= 0) { s0 += c * gw; q0 += c2 * gw; w0 += gw; }
      if (iy <= 0 && ix >= 0) { s1 += c * gw; q1 += c2 * gw; w1 += gw; }
      if (iy >= 0 && ix <= 0) { s2 += c * gw; q2 += c2 * gw; w2 += gw; }
      if (iy >= 0 && ix >= 0) { s3 += c * gw; q3 += c2 * gw; w3 += gw; }
    }
  }
  let m0 = s0 / max(w0, 1e-4);
  let m1 = s1 / max(w1, 1e-4);
  let m2 = s2 / max(w2, 1e-4);
  let m3 = s3 / max(w3, 1e-4);
  let luma_w = vec3f(0.299, 0.587, 0.114);
  let v0 = dot(max(q0 / max(w0, 1e-4) - m0 * m0, vec3f(0.0)), luma_w);
  let v1 = dot(max(q1 / max(w1, 1e-4) - m1 * m1, vec3f(0.0)), luma_w);
  let v2 = dot(max(q2 / max(w2, 1e-4) - m2 * m2, vec3f(0.0)), luma_w);
  let v3 = dot(max(q3 / max(w3, 1e-4) - m3 * m3, vec3f(0.0)), luma_w);
  let vmin = min(min(v0, v1), min(v2, v3));
  let sigma = 0.032;
  let k0 = exp(-(v0 - vmin) / sigma);
  let k1 = exp(-(v1 - vmin) / sigma);
  let k2 = exp(-(v2 - vmin) / sigma);
  let k3 = exp(-(v3 - vmin) / sigma);
  let painted = (m0 * k0 + m1 * k1 + m2 * k2 + m3 * k3) / max(k0 + k1 + k2 + k3, 1e-4);
  return vec4f(clamp(painted, vec3f(0.0), vec3f(1.0)), center.a);
}
`;

const OIL_IMPASTO_WGSL = `
struct Uniforms {
  brush_scale: f32,
  impasto: f32,
  canvas_grain: f32,
  anisotropy: f32,
  light_angle: f32,
  time: f32,
}

fn oil_luma(c: vec3f) -> f32 {
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn oil_hash(p: vec2f) -> f32 {
  var q = fract(p * vec2f(0.1031, 0.1030));
  q += dot(q, q.yx + vec2f(33.33));
  return fract((q.x + q.y) * q.x);
}

fn oil_vnoise(p: vec2f) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(oil_hash(i), oil_hash(i + vec2f(1.0, 0.0)), u.x),
    mix(oil_hash(i + vec2f(0.0, 1.0)), oil_hash(i + vec2f(1.0, 1.0)), u.x),
    u.y,
  );
}

fn oil_bristle_height(aligned: vec2f, step_px: f32) -> f32 {
  let s = max(step_px, 0.75);
  let coarse = oil_vnoise(aligned * vec2f(0.042 / s, 0.38 / s));
  let medium = oil_vnoise(aligned * vec2f(0.095 / s, 0.86 / s) + vec2f(13.7, 5.2));
  let load = oil_vnoise(aligned * vec2f(0.022 / s, 0.12 / s) + vec2f(3.9, 19.1));
  return coarse * 0.52 + medium * 0.28 + load * 0.2;
}

fn oil_nearest_thread(g: f32, salt: f32) -> vec2f {
  let base = floor(g);
  var best_d = 10.0;
  var best_s = 0.0;
  var best_id = base;
  for (var k = -1; k <= 1; k++) {
    let id = base + f32(k);
    let jit = (oil_hash(vec2f(id * 1.13 + salt, salt * 3.7)) - 0.5) * 0.28;
    let delta = g - (id + 0.5 + jit);
    let ad = abs(delta);
    if (ad < best_d) {
      best_d = ad;
      best_s = delta;
      best_id = id;
    }
  }
  return vec2f(best_s, best_id);
}

fn oil_linen_weave(px: vec2f) -> vec3f {
  let pitch = 3.7;
  let gx = px.x / pitch;
  let gy = px.y / pitch;
  let warp = oil_nearest_thread(gx, 11.3);
  let weft = oil_nearest_thread(gy, 17.9);
  let fx = warp.x;
  let fy = weft.x;
  let wx = warp.y;
  let wy = weft.y;
  let slub_x = 0.74 + 0.52 * oil_vnoise(vec2f(wx * 0.37, px.y * 0.024));
  let slub_y = 0.74 + 0.52 * oil_vnoise(vec2f(px.x * 0.024, wy * 0.37));
  let tx = clamp(1.0 - 4.0 * fx * fx, 0.0, 1.0) * slub_x;
  let ty = clamp(1.0 - 4.0 * fy * fy, 0.0, 1.0) * slub_y;
  let parity = fract((wx + wy) * 0.5) * 2.0;
  let warp_over = parity < 0.5;
  let weave = select(max(ty, tx * 0.52), max(tx, ty * 0.52), warp_over);
  let nx = select(-fx * 1.35, -fx * 2.7, warp_over) * slub_x;
  let ny = select(-fy * 2.7, -fy * 1.35, warp_over) * slub_y;
  let tooth = (oil_vnoise(px * 0.19 + vec2f(7.1, 2.3)) - 0.5) * 0.28;
  return vec3f(weave - 0.52 + tooth, nx, ny);
}

fn shade(uv: vec2f) -> vec4f {
  let inv = 1.0 / max(nsh.size, vec2f(1.0));
  let step_px = max(uniforms.brush_scale, 0.5);
  let d = inv * step_px * 1.2;
  let center = sample_content(clamp(uv, vec2f(0.0), vec2f(1.0)));
  let l_r = oil_luma(sample_content(clamp(uv + vec2f(d.x, 0.0), vec2f(0.0), vec2f(1.0))).rgb);
  let l_l = oil_luma(sample_content(clamp(uv - vec2f(d.x, 0.0), vec2f(0.0), vec2f(1.0))).rgb);
  let l_d = oil_luma(sample_content(clamp(uv + vec2f(0.0, d.y), vec2f(0.0), vec2f(1.0))).rgb);
  let l_u = oil_luma(sample_content(clamp(uv - vec2f(0.0, d.y), vec2f(0.0), vec2f(1.0))).rgb);
  let gx = l_r - l_l;
  let gy = l_d - l_u;
  let g2 = gx * gx + gy * gy;
  let flow_w = smoothstep(0.0008, 0.018, g2);
  let px = uv * nsh.size;
  let fallback_ang = (oil_vnoise(px * 0.0085 + vec2f(1.7, 3.1)) - 0.5) * 0.85 - 0.22;
  let fallback_vec = vec2f(cos(2.0 * fallback_ang), sin(2.0 * fallback_ang));
  let g_diff = gx * gx - gy * gy;
  let g_xy = gx * gy;
  let g_disc = sqrt(max(g_diff * g_diff + 4.0 * g_xy * g_xy, 0.0));
  let tensor_vec = vec2f(-g_diff, -2.0 * g_xy) / max(g_disc, 1e-4);
  let dir_vec = mix(fallback_vec, tensor_vec, flow_w);
  let dir_len = max(length(dir_vec), 1e-4);
  let angle = 0.5 * atan2(dir_vec.y / dir_len, dir_vec.x / dir_len);
  let co = cos(angle);
  let si = sin(angle);
  let aniso_stretch = 1.0 + 0.35 * uniforms.anisotropy;
  let aligned = vec2f((px.x * co + px.y * si) / aniso_stretch, -px.x * si + px.y * co);
  let eps = 1.25;
  let hx = (oil_bristle_height(aligned + vec2f(eps, 0.0), step_px) - oil_bristle_height(aligned - vec2f(eps, 0.0), step_px)) * 0.42;
  let hy = (oil_bristle_height(aligned + vec2f(0.0, eps), step_px) - oil_bristle_height(aligned - vec2f(0.0, eps), step_px)) * 0.92;
  let ridge_grad = vec2f(hx * co - hy * si, hx * si + hy * co);
  let linen = oil_linen_weave(px);
  let aa_weave = smoothstep(0.3, 0.95, nsh.scale);
  let paint_cover = clamp(1.0 - uniforms.impasto * 0.22 * (0.5 + 0.5 * oil_luma(center.rgb)), 0.45, 1.0);
  let weave_strength = uniforms.canvas_grain * aa_weave * paint_cover;
  let nx_total = (gx * 0.72 + ridge_grad.x) * uniforms.impasto + linen.y * weave_strength * 0.14;
  let ny_total = (gy * 0.72 + ridge_grad.y) * uniforms.impasto + linen.z * weave_strength * 0.14;
  let paint_n = normalize(vec3f(-nx_total, -ny_total, 1.0));
  let light_ang = uniforms.light_angle + sin(uniforms.time * 0.9) * 0.14;
  let l_dir = normalize(vec3f(cos(light_ang), sin(light_ang), 0.72));
  let half_v = normalize(l_dir + vec3f(0.0, 0.0, 1.0));
  let ndl = dot(paint_n, l_dir);
  let diff_light = 0.93 + 0.14 * ndl;
  let spec_light = pow(max(dot(paint_n, half_v), 1e-4), 24.0) * 0.2 * uniforms.impasto;
  let grain_relief = linen.x * weave_strength * 0.065;
  let rgb = center.rgb * diff_light + vec3f(1.0, 0.97, 0.92) * spec_light + vec3f(grain_relief);
  return vec4f(clamp(rgb, vec3f(0.0), vec3f(1.0)), center.a);
}
`;

export function oilPaint(options: OilPaintOptions = {}): Effect {
  const who = "oilPaint";
  const radius = checkInt(who, "radius", options.radius ?? 4, 1, 4);
  const brushScale = checkScalar(who, "brushScale", options.brushScale ?? 3.6, 0.5, 12);
  const impasto = checkScalar(who, "impasto", options.impasto ?? 1.25, 0, 3);
  const canvasGrain = checkScalar(who, "canvasGrain", options.canvasGrain ?? 0.45, 0, 2);
  const anisotropy = checkScalar(who, "anisotropy", options.anisotropy ?? 1.4, 0, 3);
  const lightAngle = checkRadians(who, "lightAngle", options.lightAngle ?? 135, -3600, 3600);
  const time = shaderTime(options.time);
  const pass1 = Fx.custom({
    source: OIL_KUWAHARA_WGSL,
    uniforms: {
      radius,
      brush_scale: brushScale,
      anisotropy,
    },
  });
  const pass2 = Fx.custom({
    source: OIL_IMPASTO_WGSL,
    uniforms: {
      brush_scale: brushScale,
      impasto,
      canvas_grain: canvasGrain,
      anisotropy,
      light_angle: lightAngle,
      time,
    },
  });
  return { steps: [...pass1.steps, ...pass2.steps] };
}

export type InkWashOptions = {
  edgeStrength?: number | AnimatedNode;
  bleed?: number | AnimatedNode;
  granulate?: number | AnimatedNode;
  paperColor?: string;
  inkColor?: string;
  time?: number | AnimatedNode;
};

const INK_WASH_WGSL = `
struct Uniforms {
  paper: vec4f,
  ink: vec4f,
  edge_strength: f32,
  bleed: f32,
  granulate: f32,
  time: f32,
}

fn ink_luma(c: vec3f) -> f32 {
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn ink_hash(p: vec2f) -> f32 {
  var q = fract(p * vec2f(0.1031, 0.1030));
  q += dot(q, q.yx + vec2f(33.33));
  return fract((q.x + q.y) * q.x);
}

fn ink_vnoise(p: vec2f) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(ink_hash(i), ink_hash(i + vec2f(1.0, 0.0)), u.x),
    mix(ink_hash(i + vec2f(0.0, 1.0)), ink_hash(i + vec2f(1.0, 1.0)), u.x),
    u.y,
  );
}

fn ink_fbm(p: vec2f) -> f32 {
  return ink_vnoise(p) * 0.55 + ink_vnoise(p * 2.13 + vec2f(13.7, 7.1)) * 0.3 + ink_vnoise(p * 4.41 + vec2f(3.3, 19.4)) * 0.15;
}

fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.time;
  let px = uv * nsh.size;
  let inv = 1.0 / max(nsh.size, vec2f(1.0));
  let n1 = ink_fbm(px * 0.018 + vec2f(t * 0.08, -t * 0.05));
  let n2 = ink_fbm(px * 0.018 + vec2f(31.4, 17.9) - vec2f(t * 0.05, t * 0.07));
  let warp = (vec2f(n1, n2) - vec2f(0.5)) * (uniforms.bleed * 14.0) * inv;
  let center = sample_content(clamp(uv + warp, vec2f(0.0), vec2f(1.0)));
  let r1 = sample_content(clamp(uv + warp + vec2f(inv.x * 2.5, 0.0), vec2f(0.0), vec2f(1.0)));
  let l1 = sample_content(clamp(uv + warp - vec2f(inv.x * 2.5, 0.0), vec2f(0.0), vec2f(1.0)));
  let d1 = sample_content(clamp(uv + warp + vec2f(0.0, inv.y * 2.5), vec2f(0.0), vec2f(1.0)));
  let u1 = sample_content(clamp(uv + warp - vec2f(0.0, inv.y * 2.5), vec2f(0.0), vec2f(1.0)));
  let blurred = (center * 2.0 + r1 + l1 + d1 + u1) / 6.0;
  let edge = length(vec2f(ink_luma(r1.rgb) - ink_luma(l1.rgb), ink_luma(d1.rgb) - ink_luma(u1.rgb)));
  let pool = clamp(edge * 3.4 * uniforms.edge_strength, 0.0, 1.0);
  let fiber = ink_fbm(px * 0.14);
  let dark_pool = mix(blurred.rgb, uniforms.ink.rgb, pool * 0.82);
  let density = clamp((1.0 - ink_luma(dark_pool)) * (0.85 + (fiber - 0.5) * 0.38 * uniforms.granulate), 0.0, 1.0);
  let tinted = mix(uniforms.paper.rgb, dark_pool * uniforms.paper.rgb, 1.0 - pow(max(1.0 - density, 1e-4), 1.35));
  let paper_tex = uniforms.paper.rgb * (0.97 + 0.06 * fiber);
  let final_rgb = mix(paper_tex, tinted, clamp(center.a * (0.7 + density * 0.3), 0.0, 1.0));
  return vec4f(clamp(final_rgb, vec3f(0.0), vec3f(1.0)), center.a);
}
`;

export function inkWash(options: InkWashOptions = {}): Effect {
  const who = "inkWash";
  return Fx.custom({
    source: INK_WASH_WGSL,
    uniforms: {
      paper: checkColor(who, "paperColor", options.paperColor ?? "#f4efe4"),
      ink: checkColor(who, "inkColor", options.inkColor ?? "#161b26"),
      edge_strength: checkScalar(who, "edgeStrength", options.edgeStrength ?? 1.0, 0, 4),
      bleed: checkScalar(who, "bleed", options.bleed ?? 0.85, 0, 4),
      granulate: checkScalar(who, "granulate", options.granulate ?? 0.9, 0, 3),
      time: shaderTime(options.time),
    },
  });
}

export type RisographOptions = {
  dotSize?: number | AnimatedNode;
  angleA?: number | AnimatedNode;
  angleB?: number | AnimatedNode;
  misregister?: number | AnimatedNode;
  grain?: number | AnimatedNode;
  paperColor?: string;
  inkA?: string;
  inkB?: string;
};

const RISOGRAPH_WGSL = `
struct Uniforms {
  paper: vec4f,
  ink_a: vec4f,
  ink_b: vec4f,
  dot_size: f32,
  angle_a: f32,
  angle_b: f32,
  misregister: f32,
  grain: f32,
}

fn riso_hash(p: vec2f) -> f32 {
  var q = fract(p * vec2f(0.1031, 0.1030));
  q += dot(q, q.yx + vec2f(33.33));
  return fract((q.x + q.y) * q.x);
}

fn riso_screen(px: vec2f, angle: f32, pitch: f32, density: f32) -> f32 {
  let c = cos(angle);
  let s = sin(angle);
  let g = vec2f(c * px.x + s * px.y, -s * px.x + c * px.y) / max(pitch, 1.0);
  let f = fract(g) - vec2f(0.5);
  let radius = 0.62 * sqrt(clamp(density, 0.0, 1.0));
  let aa = 1.0 / max(pitch * nsh.scale, 1.0);
  return 1.0 - smoothstep(radius - aa, radius + aa, length(f));
}

fn shade(uv: vec2f) -> vec4f {
  let px = uv * nsh.size;
  let shift = vec2f(uniforms.misregister, -uniforms.misregister * 0.6) / max(nsh.size, vec2f(1.0));
  let ca = sample_content(clamp(uv + shift, vec2f(0.0), vec2f(1.0)));
  let cb = sample_content(clamp(uv - shift, vec2f(0.0), vec2f(1.0)));
  let da = clamp(1.0 - ca.r * 0.6 - ca.g * 0.4, 0.0, 1.0) * ca.a;
  let db = clamp(1.0 - cb.b * 0.65 - cb.g * 0.35, 0.0, 1.0) * cb.a;
  let mask_a = riso_screen(px, uniforms.angle_a, uniforms.dot_size, da);
  let mask_b = riso_screen(px, uniforms.angle_b, uniforms.dot_size, db);
  let fiber = (riso_hash(floor(px * 0.5)) - 0.5) * uniforms.grain * 0.14;
  var out = uniforms.paper.rgb + vec3f(fiber);
  out *= mix(vec3f(1.0), uniforms.ink_a.rgb, mask_a * 0.92);
  out *= mix(vec3f(1.0), uniforms.ink_b.rgb, mask_b * 0.92);
  let base = sample_content(uv);
  return vec4f(clamp(out, vec3f(0.0), vec3f(1.0)), base.a);
}
`;

export function risograph(options: RisographOptions = {}): Effect {
  const who = "risograph";
  return Fx.custom({
    source: RISOGRAPH_WGSL,
    uniforms: {
      paper: checkColor(who, "paperColor", options.paperColor ?? "#f6f1e6"),
      ink_a: checkColor(who, "inkA", options.inkA ?? "#e11d48"),
      ink_b: checkColor(who, "inkB", options.inkB ?? "#1d4ed8"),
      dot_size: checkScalar(who, "dotSize", options.dotSize ?? 6.5, 2, 64),
      angle_a: checkRadians(who, "angleA", options.angleA ?? 18, -3600, 3600),
      angle_b: checkRadians(who, "angleB", options.angleB ?? 72, -3600, 3600),
      misregister: checkScalar(who, "misregister", options.misregister ?? 3.5, 0, 40),
      grain: checkScalar(who, "grain", options.grain ?? 0.65, 0, 2),
    },
  });
}

export const ArtisticFx: {
  readonly rippleField: typeof rippleField;
  readonly oilPaint: typeof oilPaint;
  readonly inkWash: typeof inkWash;
  readonly risograph: typeof risograph;
} = {
  rippleField,
  oilPaint,
  inkWash,
  risograph,
};
