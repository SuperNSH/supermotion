import { context, Image, ShaderEffect, View, type ImageAsset, type JSX, type ViewStyle } from "nsh";

import { ConfigContext, FrameContext, type FrameInfo, narrowLoop } from "./host";
import { measureSpring, spring, type SpringConfig } from "./math";
import { isGradientString, stackedProgram, Stacked } from "./stack";
import { checkShaderValue, checkWgsl, leakWgsl, smearWgsl, type ShaderParam } from "./wgsl";

export type TransitionDirection =
  | "left"
  | "right"
  | "top"
  | "bottom"
  | "top-left"
  | "top-right"
  | "bottom-left"
  | "bottom-right";

export type TransitionType =
  | "fade"
  | "slide"
  | "wipe"
  | "zoom"
  | "push"
  | "slide-fade"
  | "blur"
  | "blur-slide"
  | "iris"
  | "circle-reveal"
  | "clock-wipe"
  | "diagonal-wipe"
  | "blinds"
  | "barn-door"
  | "flip"
  | "cube"
  | "none"
  | "dip-to-color"
  | "glitch"
  | "dissolve"
  | "ripple"
  | "swirl"
  | "burn"
  | "pixelate"
  | "whip"
  | "light-leak"
  | "matte";

export type TransitionStyle = (progress: number, entering: boolean) => ViewStyle;

export type LinearTiming = {
  readonly kind: "linear";
  readonly durationInFrames: number;
  readonly easing?: (progress: number) => number;
};

export type SpringTiming = {
  readonly kind: "spring";
  readonly config?: SpringConfig;
};

export type TransitionTiming = LinearTiming | SpringTiming;

export type TransitionShader = {
  readonly name: string;
  readonly source: string;
  readonly params?: Readonly<Record<string, ShaderParam>>;
  readonly author?: string;
  readonly licence?: string;
};

export type Transition = {
  type: TransitionType | TransitionStyle | TransitionShader;
  direction?: TransitionDirection;
  timing?: TransitionTiming;
  durationInFrames?: number;
  easing?: (progress: number) => number;
  color?: string;
  seed?: number;
  feather?: number;
  matte?: string | ImageAsset | (() => JSX.Element);
  softness?: number;
  overlay?: () => JSX.Element;
};

export type TransitionItem = {
  durationInFrames: number;
  component: () => JSX.Element;
  transition?: Transition;
};

type Vector = [number, number];

const DIRECTIONS: Record<TransitionDirection, Vector> = {
  left: [-1, 0],
  right: [1, 0],
  top: [0, -1],
  bottom: [0, 1],
  "top-left": [-1, -1],
  "top-right": [1, -1],
  "bottom-left": [-1, 1],
  "bottom-right": [1, 1],
};

const TYPES: readonly string[] = [
  "fade",
  "slide",
  "wipe",
  "zoom",
  "push",
  "slide-fade",
  "blur",
  "blur-slide",
  "iris",
  "circle-reveal",
  "clock-wipe",
  "diagonal-wipe",
  "blinds",
  "barn-door",
  "flip",
  "cube",
  "none",
  "dip-to-color",
  "glitch",
  "dissolve",
  "ripple",
  "swirl",
  "burn",
  "pixelate",
  "whip",
  "light-leak",
  "matte",
];

const FEATHERED: readonly string[] = ["wipe", "clock-wipe", "blinds", "barn-door"];

const AXIS_ONLY: readonly string[] = ["flip", "cube", "barn-door", "blinds"];

const DIRECTIONLESS: readonly string[] = [
  "iris",
  "blur",
  "none",
  "dip-to-color",
  "glitch",
  "dissolve",
  "ripple",
  "swirl",
  "burn",
  "pixelate",
  "light-leak",
  "matte",
];

const COLOR =
  /^(#([0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})|rgba?\(\s*\d+(\.\d+)?\s*,\s*\d+(\.\d+)?\s*,\s*\d+(\.\d+)?\s*(,\s*\d+(\.\d+)?\s*)?\))$/i;

const BLINDS = 10;

const BLUR_REACH = 3;

const OUTGOING = `fn sm_outgoing(uv: vec2f) -> vec4f {
  return sample_backdrop(uv);
}`;

const HASH_SHARED = `struct Uniforms {
  leaving: f32,
  seed: f32,
  frame: f32,
}
fn hash(p: vec2f) -> f32 {
  return fract(sin(dot(p, vec2f(12.9898, 78.233))) * 43758.5453);
}`;

const HASH = `${HASH_SHARED}
fn crossed(outgoing: vec4f, incoming: vec4f, t: f32) -> vec4f {
  if (outgoing.a > 0.999 && incoming.a > 0.999) {
    return mix(outgoing, incoming, t);
  }
  return vec4f(incoming.rgb, incoming.a * t);
}
${OUTGOING}`;

const SHADER_SOURCES = {
  dissolve: `${HASH}
fn shade(uv: vec2f) -> vec4f {
  let grain = hash(floor(uv * nsh.size / 3.0));
  let t = clamp((nsh.progress * 1.3 - 0.15 - 0.6 * grain) / 0.3, 0.0, 1.0);
  if (uniforms.leaving > 0.5) {
    return select(sample_content(uv), vec4f(0.0), t >= 1.0);
  }
  return crossed(sm_outgoing(uv), sample_content(uv), t);
}`,
  ripple: `${HASH}
fn shade(uv: vec2f) -> vec4f {
  let centre = uv - vec2f(0.5, 0.5);
  let radius = length(centre * nsh.size) / length(nsh.size);
  let wave = sin(radius * 90.0 - nsh.progress * 24.0) * sin(3.14159265 * nsh.progress) * 0.02;
  let warped = clamp(uv + centre * wave, vec2f(0.0, 0.0), vec2f(1.0, 1.0));
  let t = smoothstep(0.0, 1.0, nsh.progress);
  if (uniforms.leaving > 0.5) {
    return select(sample_content(warped), vec4f(0.0), t >= 1.0);
  }
  return crossed(sm_outgoing(uv), sample_content(warped), t);
}`,
  swirl: `${HASH}
fn rotate(v: vec2f, angle: f32) -> vec2f {
  let c = cos(angle);
  let s = sin(angle);
  return vec2f(v.x * c - v.y * s, v.x * s + v.y * c);
}
fn shade(uv: vec2f) -> vec4f {
  let centre = (uv - vec2f(0.5, 0.5)) * nsh.size;
  let reach = 0.5 * length(nsh.size);
  let falloff = max(0.0, 1.0 - length(centre) / reach);
  if (uniforms.leaving > 0.5) {
    let outgoing = rotate(centre, 3.0 * falloff * nsh.progress) / nsh.size + vec2f(0.5, 0.5);
    let leaving = clamp(outgoing, vec2f(0.0, 0.0), vec2f(1.0, 1.0));
    return select(sample_content(leaving), vec4f(0.0), nsh.progress >= 1.0);
  }
  let incoming = rotate(centre, 3.0 * falloff * (nsh.progress - 1.0)) / nsh.size + vec2f(0.5, 0.5);
  let arriving = clamp(incoming, vec2f(0.0, 0.0), vec2f(1.0, 1.0));
  return crossed(sm_outgoing(uv), sample_content(arriving), nsh.progress);
}`,
  burn: `${HASH}
fn shade(uv: vec2f) -> vec4f {
  let p = nsh.progress;
  let grain = hash(floor(uv * nsh.size / 3.0));
  let v = 0.7 * grain + 0.3 * uv.y;
  let front = p * 1.15;
  let burnt = select(0.0, 1.0, v < front);
  if (uniforms.leaving > 0.5) {
    return select(sample_content(uv), vec4f(0.0), burnt > 0.5);
  }
  let ember = (1.0 - smoothstep(0.0, 0.05, abs(v - front))) * sin(3.14159265 * p);
  if (ember <= 0.0) {
    return crossed(sm_outgoing(uv), sample_content(uv), burnt);
  }
  let base = mix(sm_outgoing(uv), sample_content(uv), burnt);
  let fire = vec3f(1.0, 0.45, 0.1) * ember * base.a;
  return vec4f(min(base.rgb + fire, vec3f(base.a)), base.a);
}`,
  pixelate: `${HASH}
fn shade(uv: vec2f) -> vec4f {
  let p = nsh.progress;
  let block = mix(1.0, 40.0, sin(3.14159265 * p));
  let cell = clamp(
    (floor(uv * nsh.size / block) + vec2f(0.5, 0.5)) * block / nsh.size,
    vec2f(0.0, 0.0),
    vec2f(1.0, 1.0),
  );
  if (uniforms.leaving > 0.5) {
    return select(sample_content(cell), vec4f(0.0), p >= 0.5);
  }
  return crossed(sm_outgoing(uv), sample_content(cell), step(0.5, p));
}`,
  glitch: `${HASH}
fn glitched(uv: vec2f, shift: f32, split: f32) -> vec4f {
  let x = fract(uv.x + shift);
  let r = sample_content(vec2f(fract(x + split), uv.y)).r;
  let g = sample_content(vec2f(x, uv.y));
  let b = sample_content(vec2f(fract(x - split), uv.y)).b;
  return vec4f(r, g.g, b, g.a);
}
fn shade(uv: vec2f) -> vec4f {
  let p = nsh.progress;
  let amount = sin(3.14159265 * p);
  let band = floor(uv.y * 12.0);
  let key = vec2f(band + uniforms.seed * 17.0, uniforms.frame);
  let live = step(1.0 - 0.8 * amount, hash(key));
  let shift = (hash(key + vec2f(5.3, 1.7)) * 2.0 - 1.0) * 0.04 * amount * live;
  let split = 0.015 * amount * live;
  let switched = p >= 0.2 + 0.6 * hash(vec2f(band, uniforms.seed + 3.1));
  if (uniforms.leaving > 0.5) {
    return select(glitched(uv, shift, split), vec4f(0.0), switched);
  }
  return crossed(sm_outgoing(uv), glitched(uv, shift, split), select(0.0, 1.0, switched));
}`,
  whip: `struct Uniforms {
  direction: vec2f,
}
${smearWgsl("smear")}
fn shade(uv: vec2f) -> vec4f {
  let reach = sin(3.14159265 * nsh.progress) * 0.12 * max(nsh.size.x, nsh.size.y);
  if (reach <= 0.001) {
    return sample_content(uv);
  }
  return smear(uv, uniforms.direction * reach / nsh.size);
}`,
  "light-leak": `struct Uniforms {
  leaving: f32,
  color: vec4f,
}
${leakWgsl("leak")}
${OUTGOING}
fn both(outgoing: vec4f, incoming: vec4f, t: f32) -> vec4f {
  if (outgoing.a > 0.999 && incoming.a > 0.999) {
    return mix(outgoing, incoming, t);
  }
  let shown = incoming.a * t;
  let kept = outgoing.a * (1.0 - shown);
  return vec4f((incoming.rgb * shown + outgoing.rgb * kept) / max(shown + kept, 0.0001), shown + kept);
}
fn shade(uv: vec2f) -> vec4f {
  let t = smoothstep(0.35, 0.65, nsh.progress);
  if (uniforms.leaving > 0.5) {
    return select(sample_content(uv), vec4f(0.0), t >= 1.0);
  }
  let base = both(sm_outgoing(uv), sample_content(uv), t);
  let strength = sin(3.14159265 * nsh.progress);
  if (strength <= 0.001) {
    return base;
  }
  let origin = vec2f(0.2 + 0.6 * nsh.progress, 0.3);
  return vec4f(leak(base.rgb, uv, origin, uniforms.color.rgb, 1.6 * strength, 1.5), base.a);
}`,
} as const;

const LEAVING_SHADER_SOURCES: Readonly<Record<Exclude<ShaderType, "whip">, string>> = {
  dissolve: `${HASH_SHARED}
fn shade(uv: vec2f) -> vec4f {
  let grain = hash(floor(uv * nsh.size / 3.0));
  let t = clamp((nsh.progress * 1.3 - 0.15 - 0.6 * grain) / 0.3, 0.0, 1.0);
  return select(sample_content(uv), vec4f(0.0), t >= 1.0);
}`,
  ripple: `${HASH_SHARED}
fn shade(uv: vec2f) -> vec4f {
  let centre = uv - vec2f(0.5, 0.5);
  let radius = length(centre * nsh.size) / length(nsh.size);
  let wave = sin(radius * 90.0 - nsh.progress * 24.0) * sin(3.14159265 * nsh.progress) * 0.02;
  let warped = clamp(uv + centre * wave, vec2f(0.0, 0.0), vec2f(1.0, 1.0));
  let t = smoothstep(0.0, 1.0, nsh.progress);
  return select(sample_content(warped), vec4f(0.0), t >= 1.0);
}`,
  swirl: `${HASH_SHARED}
fn rotate(v: vec2f, angle: f32) -> vec2f {
  let c = cos(angle);
  let s = sin(angle);
  return vec2f(v.x * c - v.y * s, v.x * s + v.y * c);
}
fn shade(uv: vec2f) -> vec4f {
  let centre = (uv - vec2f(0.5, 0.5)) * nsh.size;
  let reach = 0.5 * length(nsh.size);
  let falloff = max(0.0, 1.0 - length(centre) / reach);
  let outgoing = rotate(centre, 3.0 * falloff * nsh.progress) / nsh.size + vec2f(0.5, 0.5);
  let leaving = clamp(outgoing, vec2f(0.0, 0.0), vec2f(1.0, 1.0));
  return select(sample_content(leaving), vec4f(0.0), nsh.progress >= 1.0);
}`,
  burn: `${HASH_SHARED}
fn shade(uv: vec2f) -> vec4f {
  let p = nsh.progress;
  let grain = hash(floor(uv * nsh.size / 3.0));
  let v = 0.7 * grain + 0.3 * uv.y;
  let front = p * 1.15;
  let burnt = select(0.0, 1.0, v < front);
  return select(sample_content(uv), vec4f(0.0), burnt > 0.5);
}`,
  pixelate: `${HASH_SHARED}
fn shade(uv: vec2f) -> vec4f {
  let p = nsh.progress;
  let block = mix(1.0, 40.0, sin(3.14159265 * p));
  let cell = clamp(
    (floor(uv * nsh.size / block) + vec2f(0.5, 0.5)) * block / nsh.size,
    vec2f(0.0, 0.0),
    vec2f(1.0, 1.0),
  );
  return select(sample_content(cell), vec4f(0.0), p >= 0.5);
}`,
  glitch: `${HASH_SHARED}
fn glitched(uv: vec2f, shift: f32, split: f32) -> vec4f {
  let x = fract(uv.x + shift);
  let r = sample_content(vec2f(fract(x + split), uv.y)).r;
  let g = sample_content(vec2f(x, uv.y));
  let b = sample_content(vec2f(fract(x - split), uv.y)).b;
  return vec4f(r, g.g, b, g.a);
}
fn shade(uv: vec2f) -> vec4f {
  let p = nsh.progress;
  let amount = sin(3.14159265 * p);
  let band = floor(uv.y * 12.0);
  let key = vec2f(band + uniforms.seed * 17.0, uniforms.frame);
  let live = step(1.0 - 0.8 * amount, hash(key));
  let shift = (hash(key + vec2f(5.3, 1.7)) * 2.0 - 1.0) * 0.04 * amount * live;
  let split = 0.015 * amount * live;
  let switched = p >= 0.2 + 0.6 * hash(vec2f(band, uniforms.seed + 3.1));
  return select(glitched(uv, shift, split), vec4f(0.0), switched);
}`,
  "light-leak": `struct Uniforms {
  leaving: f32,
  color: vec4f,
}
fn shade(uv: vec2f) -> vec4f {
  let t = smoothstep(0.35, 0.65, nsh.progress);
  return select(sample_content(uv), vec4f(0.0), t >= 1.0);
}`,
};

const MATTE_WIPE = stackedProgram(`struct Uniforms {
  softness: f32,
}
fn shade(uv: vec2f) -> vec4f {
  let scene = sample_content(uv);
  let map = sample_map(uv);
  let luma = dot(map.rgb, vec3f(0.2126, 0.7152, 0.0722)) * map.a;
  let soft = max(uniforms.softness, 0.001);
  let shown = clamp((nsh.progress * (1.0 + soft) - luma) / soft, 0.0, 1.0);
  return vec4f(scene.rgb, scene.a * shown);
}`);

type ShaderType = keyof typeof SHADER_SOURCES;

type Program = {
  source: string;
  uniforms: (phase: Phase | undefined, leaving: boolean) => Readonly<Record<string, ShaderParam>>;
  picture?: () => JSX.Element;
};

const ProgressContext = context<{ progress: () => number }>({ progress: () => 1 });

export function linearTiming(options: {
  durationInFrames: number;
  easing?: (progress: number) => number;
}): LinearTiming {
  const { durationInFrames } = options;
  if (!Number.isInteger(durationInFrames) || durationInFrames < 1) {
    throw new Error(`linearTiming: durationInFrames must be a positive integer, not ${durationInFrames}`);
  }
  return { kind: "linear", durationInFrames, easing: options.easing };
}

export function springTiming(options: { config?: SpringConfig } = {}): SpringTiming {
  return { kind: "spring", config: options.config };
}

export function useTransitionProgress(): () => number {
  return ProgressContext().progress;
}

type Resolved = {
  transition: Transition;
  frames: number;
  curve: (local: number) => number;
};

type Placed = {
  start: number;
  length: number;
  enter?: Resolved;
  leave?: Resolved;
};

type Phase = {
  transition: Transition;
  progress: number;
  entering: boolean;
  frame: number;
};

function isDirection(value: unknown): value is TransitionDirection {
  return typeof value === "string" && Object.prototype.hasOwnProperty.call(DIRECTIONS, value);
}

function isShaderType(value: unknown): value is ShaderType {
  return typeof value === "string" && Object.prototype.hasOwnProperty.call(SHADER_SOURCES, value);
}

function isCustom(value: unknown): value is TransitionShader {
  return typeof value === "object" && value !== null;
}

function checkCustom(label: string, shader: TransitionShader): void {
  if (typeof shader.name !== "string" || shader.name === "" || typeof shader.source !== "string") {
    throw new Error(`${label}: a shader transition needs a name and a WGSL source`);
  }
  for (const [name, value] of Object.entries(shader.params ?? {})) {
    checkShaderValue(`${label}: param "${name}"`, value);
  }
}

const CUSTOM_PROGRAM_CAP = 64;
const customProgramCache = new Map<string, string>();

function customProgramSource(source: string): string {
  const cached = customProgramCache.get(source);
  if (cached !== undefined) return cached;
  const body = source.replace(/\bsample_from\b/g, "sm_outgoing").replace(/\bsample_to\b/g, "sample_content");
  const built = `${body}\n${OUTGOING}\n`;
  if (customProgramCache.size >= CUSTOM_PROGRAM_CAP) {
    const oldest = customProgramCache.keys().next().value;
    if (oldest !== undefined) customProgramCache.delete(oldest);
  }
  customProgramCache.set(source, built);
  return built;
}

function programOf(transition: Transition | undefined, leaving: boolean): Program | undefined {
  const type = transition?.type;
  if (type === "whip") return { source: SHADER_SOURCES.whip, uniforms: () => ({ direction: unitOf(transition as Transition) }) };
  if (type === "light-leak") {
    const color = transition?.color ?? "#ff9a3c";
    const source = leaving ? LEAVING_SHADER_SOURCES["light-leak"] : SHADER_SOURCES["light-leak"];
    return { source, uniforms: (_phase, isLeaving) => ({ leaving: isLeaving ? 1 : 0, color }) };
  }
  if (type === "matte") {
    if (leaving) return undefined;
    const { matte, softness = 0.1 } = transition as Transition;
    return { source: MATTE_WIPE, uniforms: () => ({ softness }), picture: () => <MattePicture matte={matte!} /> };
  }
  if (isShaderType(type)) {
    const source = leaving ? LEAVING_SHADER_SOURCES[type] : SHADER_SOURCES[type];
    return { source, uniforms: shaderUniforms };
  }
  if (leaving || !isCustom(type)) return undefined;
  return { source: customProgramSource(type.source), uniforms: () => type.params ?? {} };
}

function MattePicture(props: { matte: NonNullable<Transition["matte"]> }) {
  const matte = props.matte;
  if (typeof matte === "function") {
    const Matte = matte;
    return <Matte />;
  }
  if (typeof matte === "string" && isGradientString(matte)) {
    return <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, backgroundImage: matte }} />;
  }
  return <Image src={typeof matte === "string" ? matte : matte.url} style={{ width: "100%", height: "100%", objectFit: "fill" }} />;
}

function checkMatte(label: string, transition: Transition): void {
  const { type, matte, softness } = transition;
  if (type !== "matte") {
    if (matte !== undefined) throw new Error(`${label}: only "matte" takes a matte`);
    if (softness !== undefined) throw new Error(`${label}: only "matte" takes a softness`);
    return;
  }
  const picture = typeof matte === "object" && matte !== null ? matte.url : matte;
  if (typeof matte !== "function" && (typeof picture !== "string" || picture === "")) {
    throw new Error(`${label}: "matte" needs a matte: an image, a CSS gradient or a component function`);
  }
  if (softness !== undefined && !(typeof softness === "number" && softness >= 0 && softness <= 1)) {
    throw new Error(`${label}: softness must be a number from 0 to 1, not ${softness}`);
  }
}

function unitOf(transition: Transition): Vector {
  const [fx, fy] = vectorOf(transition);
  const length = Math.hypot(fx, fy);
  return [fx / length, fy / length];
}

function clamp01(value: number): number {
  return Math.min(1, Math.max(0, value));
}

function vectorOf(transition: Transition): Vector {
  const fallback = transition.type === "diagonal-wipe" ? "top-left" : "left";
  return DIRECTIONS[transition.direction ?? fallback];
}

function resolve(transition: Transition, index: number, rate: () => number): Resolved {
  const label = `transitionSeries: item ${index}'s transition`;
  const custom = isCustom(transition.type) ? transition.type : undefined;
  if (custom !== undefined) checkCustom(label, custom);
  else if (typeof transition.type !== "function" && !TYPES.includes(transition.type as string)) {
    throw new Error(`${label} has the unknown type "${String(transition.type)}"`);
  }
  if (custom !== undefined && transition.direction !== undefined) {
    throw new Error(`${label}: "${custom.name}" takes no direction`);
  }
  if (transition.direction !== undefined && !isDirection(transition.direction)) {
    const known = Object.keys(DIRECTIONS).join(", ");
    throw new Error(`${label} has the unknown direction "${transition.direction}"; use ${known}`);
  }
  const named = typeof transition.type === "string" ? transition.type : undefined;
  if (named !== undefined && transition.direction !== undefined && DIRECTIONLESS.includes(named)) {
    throw new Error(`${label}: "${named}" takes no direction`);
  }
  if (named !== undefined && transition.direction !== undefined && AXIS_ONLY.includes(named)) {
    const [fx, fy] = vectorOf(transition);
    if (fx !== 0 && fy !== 0) {
      throw new Error(`${label}: "${named}" takes left, right, top or bottom, not "${transition.direction}"`);
    }
  }
  if (transition.color !== undefined) {
    if (transition.type !== "dip-to-color" && transition.type !== "light-leak") {
      throw new Error(`${label}: only "dip-to-color" takes a color (and "light-leak")`);
    }
    if (!COLOR.test(transition.color)) throw new Error(`${label} has the unsupported color "${transition.color}"`);
  }
  if (transition.seed !== undefined) {
    if (transition.type !== "glitch") throw new Error(`${label}: only "glitch" takes a seed`);
    if (!Number.isInteger(transition.seed)) {
      throw new Error(`${label}: seed must be an integer, not ${transition.seed}`);
    }
  }
  if (transition.feather !== undefined) {
    if (named === undefined || !FEATHERED.includes(named)) {
      const shown = custom?.name ?? String(transition.type);
      throw new Error(`${label}: "${shown}" takes no feather; only ${FEATHERED.join(", ")} do`);
    }
    if (typeof transition.feather !== "number" || !(transition.feather >= 0 && transition.feather <= 1)) {
      throw new Error(`${label}: feather must be a number from 0 to 1, not ${transition.feather}`);
    }
    if (named === "wipe" && transition.feather > 0) {
      const [fx, fy] = vectorOf(transition);
      if (fx !== 0 && fy !== 0) throw new Error(`${label}: a feathered "wipe" takes left, right, top or bottom`);
    }
  }
  checkMatte(label, transition);
  if (transition.overlay !== undefined && typeof transition.overlay !== "function") {
    throw new Error(`${label}: overlay must be a component function`);
  }
  const timing = transition.timing;
  if (timing !== undefined && (transition.durationInFrames !== undefined || transition.easing !== undefined)) {
    throw new Error(`${label} takes either timing or durationInFrames and easing, not both`);
  }
  if (timing?.kind === "spring") {
    const fps = rate();
    const frames = Math.max(1, measureSpring({ fps, config: timing.config }));
    return {
      transition,
      frames,
      curve: (local) => (local >= frames ? 1 : spring({ frame: local, fps, config: timing.config })),
    };
  }
  const frames = timing !== undefined ? timing.durationInFrames : transition.durationInFrames;
  const easing = timing !== undefined ? timing.easing : transition.easing;
  if (frames === undefined || !Number.isInteger(frames) || frames < 1) {
    throw new Error(`${label} needs a positive integer durationInFrames`);
  }
  return {
    transition,
    frames,
    curve: (local) => progressOf(easing, local / frames),
  };
}

function progressOf(easing: ((progress: number) => number) | undefined, linear: number): number {
  const clamped = clamp01(linear);
  return easing ? easing(clamped) : clamped;
}

function layOut(items: TransitionItem[], rate: () => number): Placed[] {
  const placed: Placed[] = [];
  let cursor = 0;
  items.forEach((item, index) => {
    const length = item.durationInFrames;
    if (!Number.isInteger(length) || length < 1) {
      throw new Error(`transitionSeries: item ${index} needs a positive integer durationInFrames`);
    }
    const enter = item.transition;
    let resolved: Resolved | undefined;
    let overlap = 0;
    if (enter) {
      if (index === 0) throw new Error("transitionSeries: the first item has no earlier item to transition from");
      resolved = resolve(enter, index, rate);
      const previous = items[index - 1].durationInFrames;
      if (resolved.frames > previous || resolved.frames > length) {
        throw new Error(
          `transitionSeries: item ${index}'s transition (${resolved.frames} frames) is longer than a neighbour`,
        );
      }
      overlap = resolved.frames;
    }
    const start = cursor - overlap;
    cursor = start + length;
    placed.push({ start, length, enter: resolved });
  });
  placed.forEach((slot, index) => {
    slot.leave = placed[index + 1]?.enter;
    const incoming = slot.enter?.frames ?? 0;
    const outgoing = slot.leave?.frames ?? 0;
    if (incoming + outgoing > slot.length) {
      throw new Error(
        `transitionSeries: item ${index}'s two transitions take ${incoming + outgoing} frames of its ${slot.length}`,
      );
    }
  });
  return placed;
}

function rateOf(fps: number | undefined): () => number {
  return () => {
    if (fps === undefined) throw new Error("transitionSeries: a springTiming needs the composition's fps");
    return fps;
  };
}

export function transitionSeriesDuration(items: TransitionItem[], fps?: number): number {
  const placed = layOut(items, rateOf(fps));
  if (placed.length === 0) return 0;
  const last = placed[placed.length - 1];
  return last.start + last.length;
}

let seriesCount = 0;

export function transitionSeries(items: TransitionItem[]): JSX.Element[] {
  const series = seriesCount++;
  const composition = ConfigContext().fps;
  const placed = layOut(items, () => composition);
  return items.map((item, index) => {
    const Item = item.component;
    const slot = placed[index];
    return (
      <Window series={series} index={index} start={slot.start} length={slot.length} enter={slot.enter} leave={slot.leave} item={Item} />
    );
  });
}

function samePhase(a: Phase | undefined, b: Phase | undefined): boolean {
  if (a === undefined || b === undefined) return a === b;
  return (
    a.transition === b.transition &&
    a.progress === b.progress &&
    a.entering === b.entering &&
    a.frame === b.frame
  );
}

type WindowProps = Placed & { series: number; index: number; item: () => JSX.Element };

function Window(props: WindowProps) {
  const parent = FrameContext();
  const config = ConfigContext();
  const start = props.start;
  const local = () => parent.frame() - start;
  const info: FrameInfo = {
    frame: local,
    start: parent.toAbsolute(start),
    end: Math.min(parent.end, parent.toAbsolute(start + props.length)),
    rate: parent.rate,
    trimBefore: 0,
    toAbsolute: (localFrame: number) => parent.toAbsolute(localFrame + start),
    animated: parent.animated?.sub(start),
    looped: parent.looped,
    loop: narrowLoop(parent, parent.toAbsolute(start), props.length),
    visibleFrom: Math.max(parent.visibleFrom ?? 0, parent.toAbsolute(start)),
    nonAffine: parent.nonAffine,
  };
  const shown = () => parent.frame() >= start && parent.toAbsolute(parent.frame()) < info.end;
  const progress = { progress: () => phaseAt(props, local())?.progress ?? 1 };
  const enterShader = programOf(props.enter?.transition, false);
  const leaveShader = programOf(props.leave?.transition, true);
  const running = (): "idle" | "enter" | "leave" => {
    const phase = phaseAt(props, local());
    if (phase === undefined || (phase.entering ? enterShader : leaveShader) === undefined) return "idle";
    return phase.entering ? "enter" : "leave";
  };
  if (props.enter !== undefined && isCustom(props.enter.transition.type) && enterShader !== undefined) {
    const params = enterShader.uniforms(undefined, false);
    checkWgsl(`transitionSeries: item ${props.index}'s transition`, enterShader.source, params);
  }
  const Item = props.item;
  const leaveDip = props.leave?.transition.type === "dip-to-color" ? props.leave.transition : undefined;
  const overlay = props.enter?.transition.overlay;
  const width = config.width;
  const height = config.height;
  const fill = boxOf(width, height);
  let hasOuter = false;
  let lastOuterPhase: Phase | undefined;
  let lastOuter: ViewStyle | undefined;
  const cachedOuter = (): ViewStyle => {
    const phase = phaseAt(props, local());
    if (hasOuter && samePhase(lastOuterPhase, phase)) return lastOuter!;
    hasOuter = true;
    lastOuterPhase = phase;
    lastOuter = phase === undefined ? fill : outerStyle(phase, width, height);
    return lastOuter;
  };
  let hasInner = false;
  let lastInnerPhase: Phase | undefined;
  let lastInner: ViewStyle | undefined;
  const cachedInner = (): ViewStyle => {
    const phase = phaseAt(props, local());
    if (hasInner && samePhase(lastInnerPhase, phase)) return lastInner!;
    hasInner = true;
    lastInnerPhase = phase;
    lastInner = phase === undefined ? fill : innerStyle(phase, width, height);
    return lastInner;
  };
  const shaded = (program: Program, leaving: boolean) => {
    const Picture = program.picture;
    if (Picture !== undefined) {
      return (
        <Stacked
          source={program.source}
          progress={clamp01(phaseAt(props, local())?.progress ?? 1)}
          uniforms={program.uniforms(phaseAt(props, local()), leaving)}
          style={fill}
          content={<Copy item={Item} />}
          picture={<Picture />}
        />
      );
    }
    return (
      <ShaderEffect
        source={program.source}
        progress={clamp01(phaseAt(props, local())?.progress ?? 1)}
        uniforms={program.uniforms(phaseAt(props, local()), leaving)}
        style={fill}
      >
        <Copy item={Item} />
      </ShaderEffect>
    );
  };
  return (
    <FrameContext.Provider value={info}>
      <ProgressContext.Provider value={progress}>
        {leaveDip !== undefined ? (
          <If when={phaseAt(props, local())?.entering === false}>
            {() => <View style={fillView(width, height, plateColor(leaveDip))} />}
          </If>
        ) : null}
        <If when={shown()}>
          {() => (
            <View nativeID={`supermotion:scene:${props.series}`} style={cachedOuter()}>
              <View style={cachedInner()}>
                <If when={running() === "idle"}>{() => <Copy item={Item} />}</If>
                {enterShader !== undefined ? (
                  <If when={running() === "enter"}>{() => shaded(enterShader, false)}</If>
                ) : null}
                {leaveShader !== undefined ? (
                  <If when={running() === "leave"}>{() => shaded(leaveShader, true)}</If>
                ) : null}
              </View>
            </View>
          )}
        </If>
        {overlay !== undefined ? (
          <If when={phaseAt(props, local())?.entering === true}>
            {() => <TransitionOverlay render={overlay} width={width} height={height} />}
          </If>
        ) : null}
      </ProgressContext.Provider>
    </FrameContext.Provider>
  );
}

function shaderUniforms(phase: Phase | undefined, leaving: boolean): { leaving: number; seed: number; frame: number } {
  return { leaving: leaving ? 1 : 0, seed: phase?.transition.seed ?? 0, frame: Math.floor(phase?.frame ?? 0) };
}

function Copy(props: { item: () => JSX.Element }) {
  const Item = props.item;
  return <Item />;
}

function TransitionOverlay(props: { render: () => JSX.Element; width: number; height: number }) {
  let lastWidth = NaN;
  let lastHeight = NaN;
  let lastStyle: ViewStyle | undefined;
  const style = (): ViewStyle => {
    const width = props.width;
    const height = props.height;
    if (lastStyle !== undefined && lastWidth === width && lastHeight === height) return lastStyle;
    lastWidth = width;
    lastHeight = height;
    lastStyle = boxOf(width, height);
    return lastStyle;
  };
  return <View style={style()}>{props.render()}</View>;
}

function plateColor(transition: Transition): string {
  return transition.color ?? "#000000";
}

function boxOf(width: number, height: number): ViewStyle {
  return { position: "absolute", left: 0, top: 0, width, height };
}

function fillView(width: number, height: number, backgroundColor: string): ViewStyle {
  return { ...boxOf(width, height), backgroundColor };
}

function phaseAt(placed: Placed, local: number): Phase | undefined {
  if (local < 0 || local >= placed.length) return undefined;
  const enter = placed.enter;
  if (enter && local < enter.frames) {
    return { transition: enter.transition, progress: enter.curve(local), entering: true, frame: local };
  }
  const leave = placed.leave;
  if (leave) {
    const leaveStart = placed.length - leave.frames;
    if (local >= leaveStart) {
      const within = local - leaveStart;
      return { transition: leave.transition, progress: leave.curve(within), entering: false, frame: within };
    }
  }
  return undefined;
}


function slideOffset(
  vector: Vector,
  progress: number,
  entering: boolean,
  width: number,
  height: number,
): [number, number] {
  const [fx, fy] = vector;
  const travel = entering ? 1 - progress : progress;
  return [(entering ? fx : -fx) * travel * width, (entering ? fy : -fy) * travel * height];
}

function blurUnit(width: number, height: number): number {
  return Math.max(width, height) / 90;
}

function blurScale(sigma: number, width: number, height: number): string {
  return `scale(${1 + (2 * BLUR_REACH * sigma) / Math.min(width, height)})`;
}

function outerStyle(phase: Phase | undefined, width: number, height: number): ViewStyle {
  const fill: ViewStyle = { position: "absolute", left: 0, top: 0, width, height };
  if (phase === undefined) return fill;
  const { transition, progress, entering } = phase;
  if (typeof transition.type === "function") return { ...fill, ...transition.type(progress, entering) };
  const vector = vectorOf(transition);
  const [fx, fy] = vector;
  const q = clamp01(progress);
  const unit = blurUnit(width, height);
  switch (transition.type) {
    case "fade":
      return { ...fill, opacity: entering ? progress : 1 - progress };
    case "zoom":
      return entering
        ? { ...fill, opacity: progress, transform: `scale(${0.5 + 0.5 * progress})` }
        : { ...fill, opacity: 1 - progress, transform: `scale(${1 + 0.5 * progress})` };
    case "slide":
    case "whip":
      return { ...fill, translate: slideOffset(vector, progress, entering, width, height) };
    case "push":
      return entering
        ? { ...fill, translate: slideOffset(vector, progress, true, width, height) }
        : {
            ...fill,
            translate: slideOffset(vector, progress, false, width, height),
            filter: `brightness(${1 - 0.45 * q})`,
          };
    case "slide-fade":
      return {
        ...fill,
        translate: slideOffset(vector, progress, entering, width, height),
        opacity: entering ? q : 1,
      };
    case "wipe":
      if (!entering) return fill;
      return featherOf(transition) > 0
        ? { ...fill, maskImage: wipeMask(vector, q, featherOf(transition), width, height) }
        : clipBox(vector, progress, width, height);
    case "blur": {
      const sigma = (entering ? 1 - q : q) * unit;
      return {
        ...fill,
        opacity: entering ? q : 1,
        filter: `blur(${sigma}px)`,
        transform: blurScale(sigma, width, height),
      };
    }
    case "blur-slide": {
      const sigma = Math.sin(Math.PI * q) * unit;
      return {
        ...fill,
        translate: slideOffset(vector, progress, entering, width, height),
        filter: `blur(${sigma}px)`,
        transform: blurScale(sigma, width, height),
      };
    }
    case "iris":
      return entering ? { ...fill, maskImage: irisMask(q, width, height) } : fill;
    case "circle-reveal":
      return entering ? { ...fill, maskImage: circleMask(q, vector, width, height) } : fill;
    case "clock-wipe":
      return entering ? { ...fill, maskImage: clockMask(q, vector, featherOf(transition)) } : fill;
    case "diagonal-wipe":
      return entering ? { ...fill, maskImage: diagonalMask(q, vector, width, height) } : fill;
    case "blinds":
      return entering ? { ...fill, maskImage: blindsMask(q, vector, featherOf(transition), width, height) } : fill;
    case "barn-door": {
      const horizontal = fy === 0;
      return { ...fill, maskImage: doorMask(q, horizontal, width, height, entering, featherOf(transition)) };
    }
    case "flip": {
      const visible = entering ? q >= 0.5 : q < 0.5;
      return {
        ...fill,
        opacity: visible ? 1 : 0,
        transformOrigin: "50% 50%",
        transform: flipTransform(vector, q, entering, width, height),
      };
    }
    case "cube":
      return {
        ...fill,
        transformOrigin: "50% 50%",
        transform: cubeTransform(vector, q, entering, width, height),
        zIndex: !entering && q < 0.5 ? 1 : 0,
      };
    case "none":
      return entering ? fill : { ...fill, opacity: 0 };
    case "dip-to-color":
      return { ...fill, opacity: entering ? clamp01(2 * q - 1) : clamp01(1 - 2 * q) };
    default:
      return fill;
  }
}

function clipBox(vector: Vector, progress: number, width: number, height: number): ViewStyle {
  const [fx, fy] = vector;
  const box: ViewStyle = {
    position: "absolute",
    width: fx === 0 ? width : width * progress,
    height: fy === 0 ? height : height * progress,
    overflow: "hidden",
  };
  if (fx > 0) box.right = 0;
  else box.left = 0;
  if (fy > 0) box.bottom = 0;
  else box.top = 0;
  return box;
}

function innerStyle(phase: Phase | undefined, width: number, height: number): ViewStyle {
  if (phase === undefined || !phase.entering || phase.transition.type !== "wipe" || featherOf(phase.transition) > 0) {
    return { position: "absolute", width, height, left: 0, top: 0 };
  }
  const pinned: ViewStyle = { position: "absolute", width, height };
  const [fx, fy] = vectorOf(phase.transition);
  if (fx > 0) pinned.right = 0;
  else pinned.left = 0;
  if (fy > 0) pinned.bottom = 0;
  else pinned.top = 0;
  return pinned;
}

function irisMask(q: number, width: number, height: number): string {
  const feather = Math.max(width, height) * 0.03;
  const reach = Math.hypot(width, height) / 2 + feather;
  const inner = q * (reach + feather) - feather;
  return `radial-gradient(circle at 50% 50%, black ${inner}px, transparent ${inner + feather}px)`;
}

function circleMask(q: number, vector: Vector, width: number, height: number): string {
  const [fx, fy] = vector;
  const originX = (width * (1 + fx)) / 2;
  const originY = (height * (1 + fy)) / 2;
  const reach = Math.hypot(Math.max(originX, width - originX), Math.max(originY, height - originY));
  const feather = Math.max(width, height) * 0.05;
  const inner = q * (reach + feather) - feather;
  const origin = `circle at ${(1 + fx) * 50}% ${(1 + fy) * 50}%`;
  return `radial-gradient(${origin}, black ${inner}px, transparent ${inner + feather}px)`;
}

function normalizedAngle(degrees: number): number {
  return ((degrees % 360) + 360) % 360;
}

function featherOf(transition: Transition): number {
  return transition.feather ?? 0;
}

type Stop = readonly [position: number, alpha: number];

function stopList(stops: readonly Stop[], unit: string): string {
  return stops.map(([position, alpha]) => `rgba(0, 0, 0, ${clamp01(alpha).toFixed(4)}) ${position}${unit}`).join(", ");
}

function ramp(from: number, to: number, points: readonly number[], alpha: (x: number) => number): Stop[] {
  const inside = points.map((point) => Math.min(to, Math.max(from, point)));
  return [...new Set([from, to, ...inside])].sort((a, b) => a - b).map((x): Stop => [x, alpha(x)]);
}

function wipeMask(vector: Vector, q: number, feather: number, width: number, height: number): string {
  const [fx, fy] = vector;
  const length = fy === 0 ? width : height;
  const angle = fy === 0 ? (fx < 0 ? 90 : 270) : fy < 0 ? 180 : 0;
  const soft = feather * length;
  const lead = q * (length + soft);
  const stops = ramp(0, length, [lead - soft, lead], (x) => (lead - x) / soft);
  return `linear-gradient(${angle}deg, ${stopList(stops, "px")})`;
}

function clockMask(q: number, vector: Vector, feather: number): string {
  const [fx, fy] = vector;
  const start = normalizedAngle((Math.atan2(fx, -fy) * 180) / Math.PI);
  if (feather === 0) {
    const sweep = q * 360;
    return `conic-gradient(from ${start}deg, black 0deg, black ${sweep}deg, transparent ${sweep}deg)`;
  }
  const soft = feather * 360;
  const lead = q * (360 + soft);
  const stops = ramp(0, 360, [lead - soft, lead], (x) => (lead - x) / soft);
  return `conic-gradient(from ${start}deg, ${stopList(stops, "deg")})`;
}

function diagonalMask(q: number, vector: Vector, width: number, height: number): string {
  const [fx, fy] = vector;
  const angle = normalizedAngle((Math.atan2(-fx, fy) * 180) / Math.PI);
  const radians = (angle * Math.PI) / 180;
  const length = Math.abs(width * Math.sin(radians)) + Math.abs(height * Math.cos(radians));
  const feather = length * 0.06;
  const front = q * (length + feather) - feather;
  return `linear-gradient(${angle}deg, black ${Math.max(0, front)}px, transparent ${Math.max(0, front + feather)}px)`;
}

function blindsMask(q: number, vector: Vector, feather: number, width: number, height: number): string {
  const [fx, fy] = vector;
  const horizontal = fx !== 0;
  const anchoredLow = horizontal ? fx < 0 : fy < 0;
  const angle = horizontal ? 90 : 180;
  if (feather === 0) {
    const slat = 100 / BLINDS;
    const open = q * slat;
    const stops: string[] = [];
    for (let i = 0; i < BLINDS; i++) {
      const from = i * slat;
      const to = from + slat;
      if (anchoredLow) {
        stops.push(`black ${from}%`, `black ${from + open}%`, `transparent ${from + open}%`, `transparent ${to}%`);
      } else {
        stops.push(`transparent ${from}%`, `transparent ${to - open}%`, `black ${to - open}%`, `black ${to}%`);
      }
    }
    return `linear-gradient(${angle}deg, ${stops.join(", ")})`;
  }
  const slat = (horizontal ? width : height) / BLINDS;
  const soft = feather * slat;
  const lead = q * (slat + soft);
  const stops: Stop[] = [];
  for (let i = 0; i < BLINDS; i++) {
    const from = i * slat;
    const to = from + slat;
    const edge = anchoredLow ? from + lead : to - lead;
    const alpha = anchoredLow ? (x: number) => (edge - x) / soft : (x: number) => (x - edge) / soft;
    const inner = anchoredLow ? edge - soft : edge + soft;
    stops.push(...ramp(from, to, [inner, edge], alpha));
  }
  return `linear-gradient(${angle}deg, ${stopList(stops, "px")})`;
}

function doorMask(q: number, horizontal: boolean, width: number, height: number, inside: boolean, feather: number): string {
  const centre = (horizontal ? width : height) / 2;
  const angle = horizontal ? 90 : 180;
  const soft = feather * centre;
  const lead = q * (centre + soft);
  const half = Math.max(0, lead - soft);
  const from = centre - half;
  const to = centre + half;
  if (!inside) {
    return `linear-gradient(${angle}deg, black ${from}px, transparent ${from}px, transparent ${to}px, black ${to}px)`;
  }
  if (feather === 0) {
    return `linear-gradient(${angle}deg, transparent ${from}px, black ${from}px, black ${to}px, transparent ${to}px)`;
  }
  const stops = ramp(0, 2 * centre, [centre - lead, from, centre, to, centre + lead], (x) => (lead - Math.abs(x - centre)) / soft);
  return `linear-gradient(${angle}deg, ${stopList(stops, "px")})`;
}

function flipTurn(vector: Vector, q: number, entering: boolean): number {
  const [fx, fy] = vector;
  const axis = fy === 0 ? fx : fy;
  return entering ? axis * 90 * (1 - Math.max(0, 2 * q - 1)) : -axis * 180 * Math.min(q, 0.5);
}

function flipTransform(vector: Vector, q: number, entering: boolean, width: number, height: number): string {
  const horizontal = vector[1] === 0;
  const perspective = 2 * Math.max(width, height);
  return `perspective(${perspective}px) ${horizontal ? "rotateY" : "rotateX"}(${flipTurn(vector, q, entering)}deg)`;
}

function cubeTurn(vector: Vector, q: number, entering: boolean): number {
  const [fx, fy] = vector;
  const axis = fy === 0 ? fx : fy;
  return entering ? axis * 90 * (1 - q) : -axis * 90 * q;
}

function cubeTransform(vector: Vector, q: number, entering: boolean, width: number, height: number): string {
  const horizontal = vector[1] === 0;
  const perspective = 2.5 * Math.max(width, height);
  const depth = (horizontal ? width : height) / 2;
  const angle = (cubeTurn(vector, q, entering) * Math.PI) / 180;
  const scale = perspective / (perspective + depth * (1 - Math.cos(angle)));
  const shift = depth * Math.sin(angle);
  const offset = horizontal ? `translateX(${shift}px)` : `translateY(${shift}px)`;
  const rotation = horizontal ? "rotateY" : "rotateX";
  return `scale(${scale}) perspective(${perspective}px) ${offset} ${rotation}(${(angle * 180) / Math.PI}deg)`;
}
