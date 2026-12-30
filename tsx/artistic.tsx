import { Canvas, Image, View, type AnimatedNode, type CanvasRenderingContext2D, type JSX, type ViewStyle } from "nsh";

import { useBake } from "./bake";
import { Effects, Fx, type Effect } from "./effects";
import { ConfigContext, FrameContext, isAudioPass } from "./host";
import { hashSeed, mulberry32 } from "./math";
import { curlNoise2D } from "./noise";
import type { GridSimOptions } from "./sim";
import { styleOf, type StyleProp } from "./style";
import { Group3D, Light, Mesh, Points3D, surfaceMaterial, type Material3D, type Vec3 } from "./three";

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
  readonly amplitude?: number;
};

export type RippleFieldOptions = {
  sources?: readonly RippleSource[];
  rainRate?: number | AnimatedNode;
  seed?: number;
  amplitude?: number | AnimatedNode;
  wavelength?: number | AnimatedNode;
  speed?: number | AnimatedNode;
  damping?: number | AnimatedNode;
  chromatic?: number | AnimatedNode;
  specular?: number | AnimatedNode;
  caustics?: number | AnimatedNode;
  highlightColor?: string;
  time?: number | AnimatedNode;
};

const MAX_RIPPLE_SOURCES = 4;

const RIPPLE_FIELD_WGSL = `
struct Uniforms {
  src0_x: f32,
  src0_y: f32,
  src0_phase: f32,
  src0_freq: f32,
  src1_x: f32,
  src1_y: f32,
  src1_phase: f32,
  src1_freq: f32,
  src2_x: f32,
  src2_y: f32,
  src2_phase: f32,
  src2_freq: f32,
  src3_x: f32,
  src3_y: f32,
  src3_phase: f32,
  src3_freq: f32,
  src_count: f32,
  rain_rate: f32,
  seed: f32,
  amplitude: f32,
  wavelength: f32,
  speed: f32,
  damping: f32,
  chromatic: f32,
  specular: f32,
  caustics: f32,
  time: f32,
  highlight: vec4f,
}

fn r_hash(p: vec2f) -> f32 {
  var q = fract(p * vec2f(0.1031, 0.1030));
  q += dot(q, q.yx + vec2f(33.33));
  return fract((q.x + q.y) * q.x);
}

fn r_wave(pos: vec2f, center: vec2f, phase: f32, freq: f32, amp: f32, t: f32) -> vec3f {
  let delta = pos - center;
  let dist = length(delta);
  let dir = select(vec2f(0.0), delta / max(dist, 0.001), dist > 0.001);
  let k = 6.2831853 * freq / max(uniforms.wavelength, 4.0);
  let w = 6.2831853 * uniforms.speed * freq;
  let arg = k * dist - w * t + phase;
  let env = exp(-dist * uniforms.damping * 0.0022) * smoothstep(0.0, 24.0, dist + 2.0);
  let h = amp * sin(arg) * env;
  let dh_dr = amp * env * (k * cos(arg) - uniforms.damping * 0.0022 * sin(arg));
  return vec3f(h, dir * dh_dr);
}

fn r_rain(pos: vec2f, size: vec2f, t: f32) -> vec3f {
  if (uniforms.rain_rate <= 0.001) {
    return vec3f(0.0);
  }
  var acc = vec3f(0.0);
  let cycle = 2.2;
  let drops = i32(clamp(round(uniforms.rain_rate), 1.0, 10.0));
  for (var i = 0; i < 10; i++) {
    if (i >= drops) {
      break;
    }
    let fi = f32(i);
    let offset = r_hash(vec2f(fi + uniforms.seed * 0.13, 1.73));
    let shifted = t + offset * cycle;
    let gen = floor(shifted / cycle);
    let age = shifted - gen * cycle;
    let cx = r_hash(vec2f(fi * 7.13 + gen * 19.3, uniforms.seed * 0.37));
    let cy = r_hash(vec2f(fi * 11.7 + gen * 29.1, uniforms.seed * 0.71));
    let center = vec2f(cx, cy) * size;
    let delta = pos - center;
    let dist = length(delta);
    let dir = select(vec2f(0.0), delta / max(dist, 0.001), dist > 0.001);
    let front = age * uniforms.wavelength * uniforms.speed * 2.4;
    let band = exp(-pow((dist - front) / max(uniforms.wavelength * 0.85, 8.0), 2.0));
    let life = exp(-age * (0.9 + uniforms.damping * 0.7)) * smoothstep(0.0, 0.08, age);
    let k = 6.2831853 / max(uniforms.wavelength * 0.65, 6.0);
    let arg = k * (dist - front);
    let amp = uniforms.amplitude * 0.85 * life * band;
    let h = amp * sin(arg);
    let dh_dr = amp * k * cos(arg);
    acc += vec3f(h, dir * dh_dr);
  }
  return acc;
}

fn r_eval(pos: vec2f, size: vec2f, t: f32) -> vec3f {
  var acc = vec3f(0.0);
  let srcs = array<vec4f, 4>(
    vec4f(uniforms.src0_x, uniforms.src0_y, uniforms.src0_phase, uniforms.src0_freq),
    vec4f(uniforms.src1_x, uniforms.src1_y, uniforms.src1_phase, uniforms.src1_freq),
    vec4f(uniforms.src2_x, uniforms.src2_y, uniforms.src2_phase, uniforms.src2_freq),
    vec4f(uniforms.src3_x, uniforms.src3_y, uniforms.src3_phase, uniforms.src3_freq),
  );
  let count = i32(uniforms.src_count);
  for (var i = 0; i < 4; i++) {
    if (i >= count) {
      break;
    }
    let s = srcs[i];
    acc += r_wave(pos, s.xy * size, s.z, s.w, uniforms.amplitude, t);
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
  let normal = normalize(vec3f(-grad.x * 1.45, -grad.y * 1.45, 1.0));
  let shift = grad * (0.036 * uniforms.amplitude);
  let disp = uniforms.chromatic * 0.0014 * (1.0 + length(grad) * 0.6);
  let r_uv = clamp(uv + shift + vec2f(disp, disp * 0.3), vec2f(0.0), vec2f(1.0));
  let g_uv = clamp(uv + shift, vec2f(0.0), vec2f(1.0));
  let b_uv = clamp(uv + shift - vec2f(disp, disp * 0.3), vec2f(0.0), vec2f(1.0));
  let base = sample_content(g_uv);
  let refracted = vec3f(sample_content(r_uv).r, base.g, sample_content(b_uv).b);
  let light_dir = normalize(vec3f(-0.42, -0.58, 0.7));
  let view_dir = vec3f(0.0, 0.0, 1.0);
  let half_vec = normalize(light_dir + view_dir);
  let spec = pow(max(dot(normal, half_vec), 0.0), 84.0) * 0.65 * uniforms.specular;
  let fresnel = pow(1.0 - clamp(normal.z, 0.0, 1.0), 3.0) * 0.24 * uniforms.specular;
  let f_dx = r_eval(pos + vec2f(4.0, 0.0), size, t).yz;
  let f_dy = r_eval(pos + vec2f(0.0, 4.0), size, t).yz;
  let conv = max(-(f_dx.x - grad.x + f_dy.y - grad.y) * 0.5, 0.0);
  let wave_caustic = pow(clamp(conv * 24.0, 0.0, 1.0), 1.65);
  let floor_web = pow(clamp(1.0 - abs(sin(pos.x * 0.022 + grad.x * 2.6 + t * 0.9) + cos(pos.y * 0.024 + grad.y * 2.6 - t * 0.7)) * 0.9, 0.0, 1.0), 3.5) * 0.28;
  let caustic_light = (wave_caustic * 0.7 + floor_web) * uniforms.caustics;
  let rgb = clamp(
    refracted + uniforms.highlight.rgb * (spec + fresnel + caustic_light * 0.75),
    vec3f(0.0),
    vec3f(1.0),
  );
  return vec4f(rgb, base.a);
}
`;

export function rippleField(options: RippleFieldOptions = {}): Effect {
  const who = "rippleField";
  const sources = options.sources ?? [{ x: 0.5, y: 0.5, phase: 0, frequency: 1 }];
  if (sources.length > MAX_RIPPLE_SOURCES) {
    throw new Error(`${who}: sources accepts at most ${MAX_RIPPLE_SOURCES} entries, got ${sources.length}`);
  }
  const packed: [number | AnimatedNode, number | AnimatedNode, number | AnimatedNode, number | AnimatedNode][] = [
    [0.5, 0.5, 0, 1],
    [0.5, 0.5, 0, 1],
    [0.5, 0.5, 0, 1],
    [0.5, 0.5, 0, 1],
  ];
  for (let i = 0; i < sources.length; i++) {
    const s = sources[i];
    packed[i] = [
      checkScalar(who, `sources[${i}].x`, s.x, -1, 2),
      checkScalar(who, `sources[${i}].y`, s.y, -1, 2),
      checkScalar(who, `sources[${i}].phase`, s.phase ?? 0, -1000, 1000),
      checkScalar(who, `sources[${i}].frequency`, s.frequency ?? 1, 0.05, 20),
    ];
  }
  return Fx.custom({
    source: RIPPLE_FIELD_WGSL,
    uniforms: {
      src0_x: packed[0][0],
      src0_y: packed[0][1],
      src0_phase: packed[0][2],
      src0_freq: packed[0][3],
      src1_x: packed[1][0],
      src1_y: packed[1][1],
      src1_phase: packed[1][2],
      src1_freq: packed[1][3],
      src2_x: packed[2][0],
      src2_y: packed[2][1],
      src2_phase: packed[2][2],
      src2_freq: packed[2][3],
      src3_x: packed[3][0],
      src3_y: packed[3][1],
      src3_phase: packed[3][2],
      src3_freq: packed[3][3],
      src_count: sources.length,
      rain_rate: checkScalar(who, "rainRate", options.rainRate ?? 5, 0, 10),
      seed: checkInt(who, "seed", options.seed ?? 17, 0, 100000),
      amplitude: checkScalar(who, "amplitude", options.amplitude ?? 1.2, 0, 10),
      wavelength: checkScalar(who, "wavelength", options.wavelength ?? 92, 8, 1024),
      speed: checkScalar(who, "speed", options.speed ?? 1.15, -20, 20),
      damping: checkScalar(who, "damping", options.damping ?? 1.1, 0, 20),
      chromatic: checkScalar(who, "chromatic", options.chromatic ?? 0.65, 0, 5),
      specular: checkScalar(who, "specular", options.specular ?? 0.9, 0, 5),
      caustics: checkScalar(who, "caustics", options.caustics ?? 0.55, 0, 4),
      time: shaderTime(options.time),
      highlight: checkColor(who, "highlightColor", options.highlightColor ?? "#d8f3ff"),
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
  refraction: f32,
  chromatic: f32,
  specular: f32,
  caustics: f32,
  highlight: vec4f,
}

fn h_at(uv: vec2f) -> f32 {
  return sample_map(clamp(uv, vec2f(0.0), vec2f(1.0))).r - 0.5;
}

fn shade(uv: vec2f) -> vec4f {
  let step = 2.0 / nsh.size;
  let hx = h_at(uv + vec2f(step.x, 0.0)) - h_at(uv - vec2f(step.x, 0.0));
  let hy = h_at(uv + vec2f(0.0, step.y)) - h_at(uv - vec2f(0.0, step.y));
  let grad = vec2f(hx, hy) * (10.0 * uniforms.refraction);
  let normal = normalize(vec3f(-grad.x, -grad.y, 1.0));
  let shift = grad * 0.035;
  let disp = uniforms.chromatic * 0.004 * (1.0 + length(grad));
  let base = sample_content(clamp(uv + shift, vec2f(0.0), vec2f(1.0)));
  let r = sample_content(clamp(uv + shift + vec2f(disp, disp * 0.25), vec2f(0.0), vec2f(1.0))).r;
  let b = sample_content(clamp(uv + shift - vec2f(disp, disp * 0.25), vec2f(0.0), vec2f(1.0))).b;
  let refracted = vec3f(r, base.g, b);
  let light_dir = normalize(vec3f(-0.35, -0.55, 0.75));
  let half_vec = normalize(light_dir + vec3f(0.0, 0.0, 1.0));
  let spec = pow(max(dot(normal, half_vec), 0.0), 64.0) * uniforms.specular;
  let lap = abs(h_at(uv + vec2f(step.x, 0.0)) + h_at(uv - vec2f(step.x, 0.0)) + h_at(uv + vec2f(0.0, step.y)) + h_at(uv - vec2f(0.0, step.y)) - 4.0 * h_at(uv));
  let caustic = clamp(lap * 16.0, 0.0, 1.0) * uniforms.caustics;
  return vec4f(clamp(refracted + uniforms.highlight.rgb * (spec + caustic * 0.6), vec3f(0.0), vec3f(1.0)), base.a);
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
        refraction: checkScalar("<RippleSurface>", "refraction", props.refraction ?? 1, 0, 5),
        chromatic: checkScalar("<RippleSurface>", "chromatic", props.chromatic ?? 0.65, 0, 5),
        specular: checkScalar("<RippleSurface>", "specular", props.specular ?? 0.9, 0, 5),
        caustics: checkScalar("<RippleSurface>", "caustics", props.caustics ?? 0.55, 0, 4),
        highlight: checkColor("<RippleSurface>", "highlightColor", props.highlightColor ?? "#d8f3ff"),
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

type PetalSeed = {
  x0: number;
  y0: number;
  depth: number;
  size: number;
  fallSpeed: number;
  swayFreq: number;
  swayAmp: number;
  pitchFreq: number;
  rollFreq: number;
  yawSpeed: number;
  phase: number;
  colorIndex: number;
};

function createPetals(count: number, seed: number, colorCount: number): PetalSeed[] {
  const rand = mulberry32(hashSeed(seed));
  const out: PetalSeed[] = new Array(count);
  for (let i = 0; i < count; i++) {
    const depth = Math.pow(rand(), 1.15);
    out[i] = {
      x0: rand(),
      y0: rand(),
      depth,
      size: 0.7 + rand() * 0.75,
      fallSpeed: 0.08 + rand() * 0.08,
      swayFreq: 0.9 + rand() * 1.4,
      swayAmp: 0.015 + rand() * 0.03,
      pitchFreq: 2.1 + rand() * 2.4,
      rollFreq: 1.7 + rand() * 2.0,
      yawSpeed: (rand() - 0.5) * 2.6,
      phase: rand() * Math.PI * 2,
      colorIndex: Math.floor(rand() * colorCount),
    };
  }
  out.sort((a, b) => a.depth - b.depth);
  return out;
}

function drawPetalPath(cx: CanvasRenderingContext2D, len: number, wid: number): void {
  cx.beginPath();
  cx.moveTo(0, len * 0.52);
  cx.bezierCurveTo(-wid * 0.95, len * 0.2, -wid * 0.85, -len * 0.36, -wid * 0.22, -len * 0.48);
  cx.lineTo(0, -len * 0.34);
  cx.lineTo(wid * 0.22, -len * 0.48);
  cx.bezierCurveTo(wid * 0.85, -len * 0.36, wid * 0.95, len * 0.2, 0, len * 0.52);
  cx.closePath();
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
  const petals = createPetals(count, seed, colors.length);
  const frame = FrameContext().frame;
  const fps = ConfigContext().fps || 30;
  return (
    <Canvas
      style={{ ...FILL, ...styleOf(props.style) }}
      draw={(cx, size) => {
        const w = size.width;
        const h = size.height;
        const unit = h / 1080;
        const t = (frame() / fps) * speed;
        const pad = 90 * unit;
        for (let i = 0; i < petals.length; i++) {
          const p = petals[i];
          const depthScale = 0.42 + p.depth * 1.18;
          const vy = p.fallSpeed * (0.55 + p.depth * 0.85);
          const rawY = (p.y0 + t * vy) % 1;
          const py = rawY * (h + pad * 2) - pad;
          const curl = curlNoise2D(p.x0 * 3.1 + t * 0.25, rawY * 2.7 + p.depth * 1.9, { z: t * 0.35, seed });
          const driftX = p.x0 + t * wind * (0.55 + p.depth * 0.7) + curl.x * turbulence;
          const sway = Math.sin(t * p.swayFreq + p.phase) * p.swayAmp;
          const wrappedX = (((driftX + sway) % 1) + 1) % 1;
          const px = wrappedX * (w + pad * 2) - pad;
          const pitch = Math.sin(t * p.pitchFreq * flutter + p.phase) * 0.85;
          const roll = Math.cos(t * p.rollFreq * flutter + p.phase * 1.3) * 0.65;
          const yaw = p.phase + t * p.yawSpeed + curl.y * 0.6;
          const focalBand = Math.abs(p.depth - 0.56);
          const dofBlur = Math.max(0, focalBand - 0.14) * bokeh;
          const scale = p.size * depthScale * unit * (1 + dofBlur * 0.85);
          const len = 24 * scale;
          const wid = 14 * scale;
          const squashX = 0.35 + 0.65 * Math.abs(Math.cos(pitch));
          const squashY = 0.45 + 0.55 * Math.abs(Math.cos(roll));
          const alphaBase = (0.42 + p.depth * 0.5) * Math.max(0.18, 1 - dofBlur * 0.62);
          const color = colors[p.colorIndex];
          cx.save();
          cx.translate(px, py);
          cx.rotate(yaw);
          cx.scale(squashX, squashY);
          if (dofBlur > 0.28 || glow > 0.05) {
            const haloRadius = Math.max(len, wid) * (0.85 + dofBlur * 1.15);
            const haloGrad = cx.createRadialGradient(0, 0, 0, 0, 0, haloRadius);
            haloGrad.addColorStop(0, color);
            haloGrad.addColorStop(1, "rgba(255, 214, 231, 0)");
            cx.globalAlpha = alphaBase * (0.16 * glow + dofBlur * 0.28);
            cx.fillStyle = haloGrad;
            cx.beginPath();
            cx.arc(0, 0, haloRadius, 0, Math.PI * 2);
            cx.fill();
          }
          if (dofBlur < 0.72) {
            const grad = cx.createLinearGradient(0, -len * 0.5, 0, len * 0.5);
            grad.addColorStop(0, "#fff8fb");
            grad.addColorStop(0.45, color);
            grad.addColorStop(1, "#f472b6");
            cx.globalAlpha = alphaBase;
            cx.fillStyle = grad;
            drawPetalPath(cx, len, wid);
            cx.fill();
            cx.globalAlpha = alphaBase * (0.35 + 0.35 * glow);
            cx.strokeStyle = "#fff5fa";
            cx.lineWidth = Math.max(0.7, 1.1 * unit);
            cx.stroke();
            cx.globalAlpha = alphaBase * 0.28;
            cx.beginPath();
            cx.moveTo(0, len * 0.44);
            cx.quadraticCurveTo(wid * 0.08, 0, 0, -len * 0.28);
            cx.stroke();
          }
          cx.restore();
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
  let spin = input.phase + input.time * input.spin;
  let cs = cos(spin);
  let sn = sin(spin);
  let flutter = 0.42 + 0.58 * abs(sin(input.phase * 1.7 + input.time * 2.6));
  let rot = vec2f(input.local.x * cs - input.local.y * sn, input.local.x * sn + input.local.y * cs);
  let p = vec2f(rot.x / max(flutter, 0.3), rot.y);
  let y = p.y;
  let width_profile = mix(0.14, 0.62, smoothstep(-0.78, 0.28, y)) * smoothstep(0.88, 0.1, y);
  let notch = max(0.0, (y - 0.34) * 1.85);
  let dx = abs(p.x) - max(width_profile - notch * 0.32, 0.0);
  let dy = max(abs(y) - 0.78, 0.0);
  let d = length(vec2f(max(dx, 0.0), dy)) + min(max(dx, dy), 0.0);
  let edge = smoothstep(0.07, -0.05, d);
  if (edge <= 0.001) {
    discard;
  }
  let tip_mix = smoothstep(-0.6, 0.75, y);
  let rim = smoothstep(-0.08, 0.04, d) * 0.45;
  let col = mix(vec3f(1.0, 0.96, 0.98), input.color.rgb, tip_mix) + vec3f(0.25, 0.15, 0.2) * rim;
  return vec4f(col, edge * input.color.a * input.bokeh);
}
`;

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
    scale: 0.65 + rand() * 0.85,
    color: palette[Math.floor(rand() * palette.length)],
  }));
  const phases = seeds.map((s) => s.phase);
  const spins = seeds.map((s) => s.spin);
  const bokehs = seeds.map((s) => 0.65 + 0.35 * (1 - s.z));
  const sizes = seeds.map((s) => size * s.scale);
  const colors = seeds.map((s) => s.color);
  const frame = FrameContext().frame;
  const fps = ConfigContext().fps || 30;
  const readTime = () => (props.time !== undefined ? readVal(props.time) : frame() / fps);
  const positions = (): Vec3[] => {
    const t = readTime() * speed;
    return seeds.map((s) => {
      const yNorm = 1 - ((s.y + t * s.vy) % 1);
      const curl = curlNoise2D(s.x * 2.5 + t * 0.2, yNorm * 2.5 + s.z * 1.3, { z: t * 0.3, seed });
      const xNorm = (((s.x + t * wind * 0.08 + curl.x * turbulence * 0.08) % 1) + 1) % 1;
      const zNorm = (((s.z + curl.y * turbulence * 0.06) % 1) + 1) % 1;
      return [
        center[0] + (xNorm - 0.5) * bounds[0],
        center[1] + (yNorm - 0.5) * bounds[1],
        center[2] + (zNorm - 0.5) * bounds[2],
      ];
    });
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
      attributes={{ phase: phases, spin: spins, bokeh: bokehs }}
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

fn surface(input: CustomInput, s: Surface) -> Surface {
  var out = s;
  let edge_dist = min(min(input.uv.x, 1.0 - input.uv.x), min(input.uv.y, 1.0 - input.uv.y));
  let perimeter_groove = 1.0 - smoothstep(0.02, 0.045, edge_dist);
  let panel_seam = smoothstep(0.492, 0.498, abs(fract(input.uv.y * params.u.panel_scale * 0.5 + 0.25) - 0.5));
  let groove = clamp(max(perimeter_groove * 0.65, panel_seam * 0.55), 0.0, 1.0);
  let brush = (armor_noise(vec2f(input.uv.x * 18.0, input.uv.y * 220.0)) - 0.5) * params.u.brush;
  let sheen = (armor_noise(input.world.xy * 1.4 + input.world.zy * 0.9) - 0.5) * 0.04;
  let base = params.u.tint.rgb * (1.0 + brush + sheen);
  out.albedo = mix(base, base * 0.32, groove);
  out.roughness = clamp(params.u.roughness + groove * 0.3 + abs(brush) * 0.4, 0.12, 0.92);
  out.metalness = clamp(params.u.metalness - groove * 0.28, 0.0, 1.0);
  let rim = pow(max(1.0 - clamp(dot(normalize(input.normal), normalize(input.view_dir)), 0.0, 1.0), 1e-4), 3.6);
  out.emissive = params.u.accent.rgb * (rim * 0.03);
  return out;
}
`;

const VISOR_SURFACE_WGSL = `
fn surface(input: CustomInput, s: Surface) -> Surface {
  var out = s;
  let scan = 0.82 + 0.18 * sin(input.uv.y * 36.0 + input.time * 4.5);
  let fresnel = pow(max(1.0 - clamp(dot(normalize(input.normal), normalize(input.view_dir)), 0.0, 1.0), 1e-4), 2.2);
  let core = params.u.glow.rgb * params.u.intensity * scan;
  out.albedo = params.u.glow.rgb * 0.2;
  out.roughness = 0.1;
  out.metalness = 0.2;
  out.emissive = core * (0.9 + fresnel * 0.7);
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
  out.emissive = mix(params.u.glow.rgb, vec3f(0.92, 0.98, 1.0), core * 0.18) * (core * 1.85);
  return out;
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

export function MechaRig(props: MechaRigProps): JSX.Element {
  const frame = FrameContext().frame;
  const fps = ConfigContext().fps || 30;
  const pal = props.palette ?? {};
  const panelScale = props.panelScale ?? 1.0;
  const primaryMat = mechaTitaniumMaterial({ color: pal.primary ?? "#dce5f0", accent: pal.accent ?? "#60a5fa", panelScale });
  const secondaryMat = mechaAnodizedMaterial({ color: pal.secondary ?? "#1e293b", accent: pal.accent ?? "#38bdf8", panelScale: panelScale * 1.1 });
  const frameMat = mechaAnodizedMaterial({ color: pal.frame ?? "#334155", accent: "#94a3b8", panelScale: panelScale * 1.2, roughness: 0.46, metalness: 0.72 });
  const goldMat = mechaTitaniumMaterial({ color: pal.accent ?? "#e8bc50", accent: "#fef3c7", panelScale: panelScale * 0.8, roughness: 0.18, metalness: 0.96 });
  const readTime = () => (props.time !== undefined ? readVal(props.time) : frame() / fps);
  const visorColor = pal.visor ?? "#22d3ee";
  const thrusterColor = pal.thruster ?? "#38bdf8";
  const visorMat = () =>
    mechaEmissiveMaterial({
      color: visorColor,
      intensity: props.visorIntensity !== undefined ? readVal(props.visorIntensity) : 2.8,
      time: readTime(),
      kind: "visor",
    });
  const thrusterMat = () =>
    mechaEmissiveMaterial({
      color: thrusterColor,
      intensity: props.thrusterIntensity !== undefined ? readVal(props.thrusterIntensity) : 3.2,
      time: readTime(),
      kind: "thruster",
    });
  const thrusterCoreMat = () =>
    mechaEmissiveMaterial({
      color: "#bae6fd",
      intensity: (props.thrusterIntensity !== undefined ? readVal(props.thrusterIntensity) : 3.2) * 1.35,
      time: readTime(),
      kind: "thruster",
    });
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
        <Mesh geometry="cylinder" args={[0.14, 0.24]} position={[0, 0.04, 0]} rotation={[0, 0, 90]} material={frameMat} />
        <Mesh geometry="roundedBox" args={[0.3, 0.72, 0.34, 0.05]} position={[0, -0.34, 0]} material={primaryMat} />
        <Mesh geometry="roundedBox" args={[0.24, 0.56, 0.12, 0.03]} position={[0, -0.32, 0.16]} material={secondaryMat} />
        <MechaPart position={jPos(shinKey, [0, -0.74, 0])} rotation={jRot(shinKey)} scale={jScale(shinKey)}>
          <Mesh geometry="roundedBox" args={[0.28, 0.28, 0.24, 0.04]} position={[0, 0.04, 0.16]} rotation={[12, 0, 0]} material={secondaryMat} />
          <Mesh geometry="roundedBox" args={[0.22, 0.1, 0.08, 0.02]} position={[0, 0.12, 0.24]} material={goldMat} />
          <Mesh geometry="roundedBox" args={[0.32, 0.86, 0.38, 0.05]} position={[0, -0.44, -0.02]} material={primaryMat} />
          <Mesh geometry="roundedBox" args={[0.14, 0.62, 0.22, 0.03]} position={[side * 0.15, -0.42, -0.04]} material={secondaryMat} />
          <Mesh geometry="roundedBox" args={[0.34, 0.14, 0.54, 0.04]} position={[0, -0.92, 0.09]} material={secondaryMat} />
          <Mesh geometry="roundedBox" args={[0.26, 0.12, 0.18, 0.03]} position={[0, -0.88, 0.32]} rotation={[18, 0, 0]} material={primaryMat} />
        </MechaPart>
      </MechaPart>
    );
  };
  const renderArm = (side: -1 | 1) => {
    const shKey = side < 0 ? "leftShoulder" : "rightShoulder";
    const uaKey = side < 0 ? "leftUpperArm" : "rightUpperArm";
    const faKey = side < 0 ? "leftForearm" : "rightForearm";
    return (
      <MechaPart position={jPos(shKey, [side * 0.72, 0.56, 0])} rotation={jRot(shKey)} scale={jScale(shKey)}>
        <Mesh geometry="sphere" args={[0.16]} material={frameMat} />
        <Mesh geometry="roundedBox" args={[0.56, 0.42, 0.58, 0.06]} position={[side * 0.14, 0.14, 0]} rotation={[0, 0, side * -16]} material={primaryMat} />
        <Mesh geometry="roundedBox" args={[0.48, 0.18, 0.46, 0.04]} position={[side * 0.22, 0.32, 0]} rotation={[0, 0, side * -24]} material={secondaryMat} />
        <Mesh geometry="roundedBox" args={[0.1, 0.28, 0.48, 0.02]} position={[side * 0.38, 0.12, 0]} rotation={[0, 0, side * -14]} material={goldMat} />
        <MechaPart position={jPos(uaKey, [side * 0.12, -0.14, 0])} rotation={jRot(uaKey)} scale={jScale(uaKey)}>
          <Mesh geometry="roundedBox" args={[0.24, 0.52, 0.24, 0.04]} position={[0, -0.24, 0]} material={frameMat} />
          <Mesh geometry="roundedBox" args={[0.26, 0.36, 0.28, 0.04]} position={[0, -0.22, 0]} material={primaryMat} />
          <MechaPart position={jPos(faKey, [0, -0.54, 0])} rotation={jRot(faKey)} scale={jScale(faKey)}>
            <Mesh geometry="cylinder" args={[0.11, 0.22]} rotation={[0, 0, 90]} material={frameMat} />
            <Mesh geometry="roundedBox" args={[0.28, 0.58, 0.32, 0.05]} position={[0, -0.3, 0.02]} material={primaryMat} />
            <Mesh geometry="roundedBox" args={[0.12, 0.46, 0.26, 0.03]} position={[side * 0.14, -0.28, 0.02]} material={secondaryMat} />
            <Mesh geometry="roundedBox" args={[0.06, 0.62, 0.16, 0.02]} position={[side * 0.2, -0.24, -0.02]} rotation={[8, 0, side * -6]} material={goldMat} />
            <Mesh geometry="roundedBox" args={[0.18, 0.16, 0.2, 0.03]} position={[0, -0.66, 0.02]} material={frameMat} />
          </MechaPart>
        </MechaPart>
      </MechaPart>
    );
  };
  const renderThruster = (side: -1 | 1) => {
    const key = side < 0 ? "leftThruster" : "rightThruster";
    return (
      <MechaPart position={jPos(key, [side * 0.68, 0.22, -0.22])} rotation={jRot(key, [22, side * 16, side * 34])} scale={jScale(key)}>
        <Mesh geometry="roundedBox" args={[0.26, 0.36, 0.32, 0.04]} position={[0, 0.14, 0]} material={secondaryMat} />
        <Mesh geometry="frustum" args={[0.14, 0.2, 0.32]} position={[0, -0.08, 0]} rotation={[180, 0, 0]} material={frameMat} />
        <Mesh geometry="cylinder" args={[0.13, 0.1]} position={[0, -0.22, 0]} material={thrusterCoreMat} />
        <Mesh geometry="cone" args={[0.14, 0.92]} position={[0, -0.72, 0]} rotation={[180, 0, 0]} material={thrusterMat} />
        <Mesh geometry="cone" args={[0.075, 0.56]} position={[0, -0.52, 0]} rotation={[180, 0, 0]} material={thrusterCoreMat} />
        <Light type="point" color={thrusterColor} intensity={() => (props.thrusterIntensity !== undefined ? readVal(props.thrusterIntensity) : 3.2) * 1.5} distance={4.5} position={[0, -0.42, 0]} castShadow={false} />
      </MechaPart>
    );
  };
  return (
    <MechaPart position={props.position} rotation={props.rotation} scale={props.scale}>
      <MechaPart position={jPos("root", [0, 0, 0])} rotation={jRot("root")} scale={jScale("root")}>
        <MechaPart position={jPos("pelvis", [0, 0.48, 0])} rotation={jRot("pelvis")} scale={jScale("pelvis")}>
          <Mesh geometry="roundedBox" args={[0.74, 0.32, 0.46, 0.05]} material={secondaryMat} />
          <Mesh geometry="roundedBox" args={[0.26, 0.36, 0.28, 0.04]} position={[0, -0.04, 0.14]} material={primaryMat} />
          <Mesh geometry="roundedBox" args={[0.14, 0.16, 0.08, 0.02]} position={[0, 0.02, 0.28]} material={goldMat} />
          <Mesh geometry="roundedBox" args={[0.3, 0.36, 0.1, 0.03]} position={[-0.24, -0.08, 0.23]} rotation={[-10, -8, 0]} material={primaryMat} />
          <Mesh geometry="roundedBox" args={[0.3, 0.36, 0.1, 0.03]} position={[0.24, -0.08, 0.23]} rotation={[-10, 8, 0]} material={primaryMat} />
          <Mesh geometry="roundedBox" args={[0.1, 0.38, 0.42, 0.03]} position={[-0.44, -0.06, 0]} rotation={[0, 0, 14]} material={primaryMat} />
          <Mesh geometry="roundedBox" args={[0.1, 0.38, 0.42, 0.03]} position={[0.44, -0.06, 0]} rotation={[0, 0, -14]} material={primaryMat} />
          {renderLeg(-1)}
          {renderLeg(1)}
        </MechaPart>
        <MechaPart position={jPos("torso", [0, 0.72, 0])} rotation={jRot("torso")} scale={jScale("torso")}>
          <Mesh geometry="roundedBox" args={[0.56, 0.36, 0.4, 0.05]} position={[0, 0.16, 0]} material={frameMat} />
          <Mesh geometry="roundedBox" args={[0.98, 0.56, 0.62, 0.08]} position={[0, 0.52, 0.02]} material={primaryMat} />
          <Mesh geometry="roundedBox" args={[0.88, 0.32, 0.58, 0.05]} position={[0, 0.54, 0.08]} material={secondaryMat} />
          <Mesh geometry="roundedBox" args={[0.28, 0.18, 0.14, 0.03]} position={[-0.28, 0.54, 0.33]} rotation={[-12, -10, 0]} material={goldMat} />
          <Mesh geometry="roundedBox" args={[0.28, 0.18, 0.14, 0.03]} position={[0.28, 0.54, 0.33]} rotation={[-12, 10, 0]} material={goldMat} />
          <Mesh geometry="cylinder" args={[0.11, 0.08]} position={[0, 0.54, 0.36]} rotation={[90, 0, 0]} material={visorMat} />
          <Mesh geometry="roundedBox" args={[0.52, 0.14, 0.48, 0.03]} position={[0, 0.84, 0]} material={secondaryMat} />
          <MechaPart position={jPos("head", [0, 1.04, 0.02])} rotation={jRot("head")} scale={jScale("head")}>
            <Mesh geometry="roundedBox" args={[0.36, 0.34, 0.38, 0.07]} material={primaryMat} />
            <Mesh geometry="roundedBox" args={[0.28, 0.1, 0.16, 0.02]} position={[0, -0.02, 0.14]} material={visorMat} />
            <Mesh geometry="roundedBox" args={[0.14, 0.12, 0.16, 0.02]} position={[0, -0.11, 0.16]} material={secondaryMat} />
            <Mesh geometry="roundedBox" args={[0.12, 0.14, 0.42, 0.03]} position={[0, 0.18, 0]} material={secondaryMat} />
            <Mesh geometry="roundedBox" args={[0.38, 0.05, 0.05, 0.015]} position={[-0.2, 0.24, 0.19]} rotation={[0, 14, -26]} material={goldMat} />
            <Mesh geometry="roundedBox" args={[0.38, 0.05, 0.05, 0.015]} position={[0.2, 0.24, 0.19]} rotation={[0, -14, 26]} material={goldMat} />
            <Light type="point" color={visorColor} intensity={() => (props.visorIntensity !== undefined ? readVal(props.visorIntensity) : 2.8) * 0.45} distance={2.5} position={[0, 0, 0.35]} castShadow={false} />
          </MechaPart>
          <MechaPart position={jPos("backpack", [0, 0.56, -0.34])} rotation={jRot("backpack")} scale={jScale("backpack")}>
            <Mesh geometry="roundedBox" args={[0.66, 0.52, 0.28, 0.05]} material={secondaryMat} />
            <Mesh geometry="roundedBox" args={[0.92, 0.14, 0.08, 0.02]} position={[-0.64, 0.24, -0.08]} rotation={[-12, 16, 22]} material={primaryMat} />
            <Mesh geometry="roundedBox" args={[0.92, 0.14, 0.08, 0.02]} position={[0.64, 0.24, -0.08]} rotation={[-12, -16, -22]} material={primaryMat} />
            <Mesh geometry="roundedBox" args={[0.68, 0.08, 0.06, 0.015]} position={[-0.58, 0.04, -0.1]} rotation={[-10, 18, 8]} material={goldMat} />
            <Mesh geometry="roundedBox" args={[0.68, 0.08, 0.06, 0.015]} position={[0.58, 0.04, -0.1]} rotation={[-10, -18, -8]} material={goldMat} />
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

const OIL_PAINT_WGSL = `
struct Uniforms {
  radius: f32,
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

fn oil_luma_at(uv: vec2f) -> f32 {
  return oil_luma(sample_content(clamp(uv, vec2f(0.0), vec2f(1.0))).rgb);
}

fn oil_tensor(uv: vec2f, inv: vec2f) -> vec3f {
  let tl = oil_luma_at(uv + vec2f(-inv.x, -inv.y));
  let tc = oil_luma_at(uv + vec2f(0.0, -inv.y));
  let tr = oil_luma_at(uv + vec2f(inv.x, -inv.y));
  let cl = oil_luma_at(uv + vec2f(-inv.x, 0.0));
  let cr = oil_luma_at(uv + vec2f(inv.x, 0.0));
  let bl = oil_luma_at(uv + vec2f(-inv.x, inv.y));
  let bc = oil_luma_at(uv + vec2f(0.0, inv.y));
  let br = oil_luma_at(uv + vec2f(inv.x, inv.y));
  let gx = (tr + 2.0 * cr + br) - (tl + 2.0 * cl + bl);
  let gy = (bl + 2.0 * bc + br) - (tl + 2.0 * tc + tr);
  return vec3f(gx * gx, gy * gy, gx * gy);
}

fn oil_kuwahara(uv: vec2f, inv: vec2f, step_px: f32, r: i32, co: f32, si: f32, stretch: f32, squeeze: f32) -> vec4f {
  var s0 = vec4f(0.0); var q0 = vec4f(0.0); var w0 = 0.0;
  var s1 = vec4f(0.0); var q1 = vec4f(0.0); var w1 = 0.0;
  var s2 = vec4f(0.0); var q2 = vec4f(0.0); var w2 = 0.0;
  var s3 = vec4f(0.0); var q3 = vec4f(0.0); var w3 = 0.0;
  for (var iy = -4; iy <= 4; iy++) {
    if (abs(iy) > r) { continue; }
    for (var ix = -4; ix <= 4; ix++) {
      if (abs(ix) > r) { continue; }
      let local = vec2f(f32(ix) * stretch, f32(iy) * squeeze) * step_px;
      let offset = vec2f(local.x * co - local.y * si, local.x * si + local.y * co) * inv;
      let c = sample_content(clamp(uv + offset, vec2f(0.0), vec2f(1.0)));
      let c2 = c * c;
      if (iy <= 0 && ix <= 0) { s0 += c; q0 += c2; w0 += 1.0; }
      if (iy <= 0 && ix >= 0) { s1 += c; q1 += c2; w1 += 1.0; }
      if (iy >= 0 && ix <= 0) { s2 += c; q2 += c2; w2 += 1.0; }
      if (iy >= 0 && ix >= 0) { s3 += c; q3 += c2; w3 += 1.0; }
    }
  }
  let m0 = s0 / max(w0, 1.0); let v0 = dot(max(q0.rgb / max(w0, 1.0) - m0.rgb * m0.rgb, vec3f(0.0)), vec3f(1.0));
  let m1 = s1 / max(w1, 1.0); let v1 = dot(max(q1.rgb / max(w1, 1.0) - m1.rgb * m1.rgb, vec3f(0.0)), vec3f(1.0));
  let m2 = s2 / max(w2, 1.0); let v2 = dot(max(q2.rgb / max(w2, 1.0) - m2.rgb * m2.rgb, vec3f(0.0)), vec3f(1.0));
  let m3 = s3 / max(w3, 1.0); let v3 = dot(max(q3.rgb / max(w3, 1.0) - m3.rgb * m3.rgb, vec3f(0.0)), vec3f(1.0));
  let vmin = min(min(v0, v1), min(v2, v3));
  let sigma = 0.018;
  let k0 = exp(-(v0 - vmin) / sigma);
  let k1 = exp(-(v1 - vmin) / sigma);
  let k2 = exp(-(v2 - vmin) / sigma);
  let k3 = exp(-(v3 - vmin) / sigma);
  return (m0 * k0 + m1 * k1 + m2 * k2 + m3 * k3) / max(k0 + k1 + k2 + k3, 1.0);
}

fn oil_soft_luma(uv: vec2f, inv: vec2f, step_px: f32) -> f32 {
  let d = inv * step_px * 1.2;
  let c = oil_luma(sample_content(clamp(uv, vec2f(0.0), vec2f(1.0))).rgb);
  let x1 = oil_luma(sample_content(clamp(uv + vec2f(d.x, 0.0), vec2f(0.0), vec2f(1.0))).rgb);
  let x2 = oil_luma(sample_content(clamp(uv - vec2f(d.x, 0.0), vec2f(0.0), vec2f(1.0))).rgb);
  let y1 = oil_luma(sample_content(clamp(uv + vec2f(0.0, d.y), vec2f(0.0), vec2f(1.0))).rgb);
  let y2 = oil_luma(sample_content(clamp(uv - vec2f(0.0, d.y), vec2f(0.0), vec2f(1.0))).rgb);
  return (c * 2.0 + x1 + x2 + y1 + y2) / 6.0;
}

fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.time;
  let inv = 1.0 / nsh.size;
  let step_px = max(uniforms.brush_scale, 0.5);
  var tensor = vec3f(0.0);
  for (var ty = -1; ty <= 1; ty++) {
    for (var tx = -1; tx <= 1; tx++) {
      tensor += oil_tensor(uv + vec2f(f32(tx), f32(ty)) * inv * step_px, inv);
    }
  }
  tensor /= 9.0;
  let jxx = tensor.x;
  let jyy = tensor.y;
  let jxy = tensor.z;
  let trace = jxx + jyy;
  let diff = jxx - jyy;
  let disc = sqrt(max(diff * diff + 4.0 * jxy * jxy, 0.0));
  let flow_w = smoothstep(0.0005, 0.015, trace);
  let px = uv * nsh.size;
  let noise_ang = (oil_vnoise(px * 0.012 + vec2f(1.7, 3.1)) - 0.5) * 0.9;
  let safe_diff = select(diff, 1e-6, abs(diff) < 1e-6 && abs(jxy) < 1e-6);
  let angle = mix(noise_ang - 0.25, 0.5 * atan2(2.0 * jxy, safe_diff) + 1.5707963, flow_w);
  let co = cos(angle);
  let si = sin(angle);
  let coherence = mix(0.45, disc / max(trace + 1e-4, 1e-4), flow_w);
  let stretch = 1.0 + coherence * uniforms.anisotropy;
  let squeeze = 1.0 / stretch;
  let r = i32(uniforms.radius);
  let base_sample = sample_content(clamp(uv, vec2f(0.0), vec2f(1.0)));
  let painted = oil_kuwahara(uv, inv, step_px, r, co, si, stretch, squeeze);
  let n_dx = oil_soft_luma(uv + vec2f(inv.x * step_px * 1.4, 0.0), inv, step_px)
           - oil_soft_luma(uv - vec2f(inv.x * step_px * 1.4, 0.0), inv, step_px);
  let n_dy = oil_soft_luma(uv + vec2f(0.0, inv.y * step_px * 1.4), inv, step_px)
           - oil_soft_luma(uv - vec2f(0.0, inv.y * step_px * 1.4), inv, step_px);
  let aligned = vec2f(px.x * co + px.y * si, -px.x * si + px.y * co);
  let bristle_h = oil_vnoise(aligned * vec2f(0.045 / step_px, 0.42 / step_px)) * 0.65
                + oil_vnoise(aligned * vec2f(0.11 / step_px, 0.95 / step_px)) * 0.35;
  let bristle_next = oil_vnoise((aligned + vec2f(0.0, 1.5)) * vec2f(0.045 / step_px, 0.42 / step_px)) * 0.65
                   + oil_vnoise((aligned + vec2f(0.0, 1.5)) * vec2f(0.11 / step_px, 0.95 / step_px)) * 0.35;
  let ridge_grad = vec2f(-si, co) * (bristle_next - bristle_h) * 0.85;
  let paint_n = normalize(vec3f(-(n_dx * 0.65 + ridge_grad.x) * uniforms.impasto, -(n_dy * 0.65 + ridge_grad.y) * uniforms.impasto, 1.0));
  let l_dir = normalize(vec3f(cos(uniforms.light_angle), sin(uniforms.light_angle), 0.72));
  let half_v = normalize(l_dir + vec3f(0.0, 0.0, 1.0));
  let diff_light = 0.94 + 0.12 * dot(paint_n, l_dir);
  let spec_light = pow(max(dot(paint_n, half_v), 1e-4), 28.0) * 0.18 * uniforms.impasto;
  let warp = sin(px.x * 1.55) * 0.5 + 0.5;
  let weft = sin(px.y * 1.55) * 0.5 + 0.5;
  let linen = ((warp + weft) * 0.5 - 0.5 + (oil_vnoise(px * 0.28 + vec2f(t * 0.01)) - 0.5) * 0.3) * uniforms.canvas_grain;
  let rgb = clamp(painted.rgb * diff_light + vec3f(spec_light + linen * 0.055), vec3f(0.0), vec3f(1.0));
  return vec4f(rgb, base_sample.a);
}
`;

export function oilPaint(options: OilPaintOptions = {}): Effect {
  const who = "oilPaint";
  return Fx.custom({
    source: OIL_PAINT_WGSL,
    uniforms: {
      radius: checkInt(who, "radius", options.radius ?? 4, 1, 4),
      brush_scale: checkScalar(who, "brushScale", options.brushScale ?? 3.6, 0.5, 12),
      impasto: checkScalar(who, "impasto", options.impasto ?? 1.25, 0, 3),
      canvas_grain: checkScalar(who, "canvasGrain", options.canvasGrain ?? 0.45, 0, 2),
      anisotropy: checkScalar(who, "anisotropy", options.anisotropy ?? 1.4, 0, 3),
      light_angle: checkRadians(who, "lightAngle", options.lightAngle ?? 135, -3600, 3600),
      time: shaderTime(options.time),
    },
  });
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
  edge_strength: f32,
  bleed: f32,
  granulate: f32,
  time: f32,
  paper: vec4f,
  ink: vec4f,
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
  let inv = 1.0 / nsh.size;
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
  let tinted = mix(uniforms.paper.rgb, dark_pool * uniforms.paper.rgb, 1.0 - pow(1.0 - density, 1.35));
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
      edge_strength: checkScalar(who, "edgeStrength", options.edgeStrength ?? 1.0, 0, 4),
      bleed: checkScalar(who, "bleed", options.bleed ?? 0.85, 0, 4),
      granulate: checkScalar(who, "granulate", options.granulate ?? 0.9, 0, 3),
      time: shaderTime(options.time),
      paper: checkColor(who, "paperColor", options.paperColor ?? "#f4efe4"),
      ink: checkColor(who, "inkColor", options.inkColor ?? "#161b26"),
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
  dot_size: f32,
  angle_a: f32,
  angle_b: f32,
  misregister: f32,
  grain: f32,
  paper: vec4f,
  ink_a: vec4f,
  ink_b: vec4f,
}

fn riso_hash(p: vec2f) -> f32 {
  var q = fract(p * vec2f(0.1031, 0.1030));
  q += dot(q, q.yx + vec2f(33.33));
  return fract((q.x + q.y) * q.x);
}

fn riso_screen(px: vec2f, angle: f32, pitch: f32, density: f32) -> f32 {
  let c = cos(angle);
  let s = sin(angle);
  let g = vec2f(c * px.x + s * px.y, -s * px.x + c * px.y) / pitch;
  let f = fract(g) - vec2f(0.5);
  let radius = 0.62 * sqrt(clamp(density, 0.0, 1.0));
  let aa = 1.0 / max(pitch * nsh.scale, 1.0);
  return 1.0 - smoothstep(radius - aa, radius + aa, length(f));
}

fn shade(uv: vec2f) -> vec4f {
  let px = uv * nsh.size;
  let shift = vec2f(uniforms.misregister, -uniforms.misregister * 0.6) / nsh.size;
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
      dot_size: checkScalar(who, "dotSize", options.dotSize ?? 6.5, 2, 64),
      angle_a: checkRadians(who, "angleA", options.angleA ?? 18, -3600, 3600),
      angle_b: checkRadians(who, "angleB", options.angleB ?? 72, -3600, 3600),
      misregister: checkScalar(who, "misregister", options.misregister ?? 3.5, 0, 40),
      grain: checkScalar(who, "grain", options.grain ?? 0.65, 0, 2),
      paper: checkColor(who, "paperColor", options.paperColor ?? "#f6f1e6"),
      ink_a: checkColor(who, "inkA", options.inkA ?? "#e11d48"),
      ink_b: checkColor(who, "inkB", options.inkB ?? "#1d4ed8"),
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
