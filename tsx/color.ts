import { clamp01, fromSpace, parseColor, toSpace, type PerceptualSpace, type Rgba, type Triple } from "./color-parse";
import { interpolate, shownNumber, type InterpolateOptions } from "./math";

export type ColorSpace = "rgb" | PerceptualSpace;

export type InterpolateColorOptions = InterpolateOptions & { space?: ColorSpace };

const COLOR_SPACES: readonly ColorSpace[] = ["rgb", "oklab", "oklch", "hsl"];

function fail(message: string): never {
  throw new Error(message);
}

const STOP_CACHE_LIMIT = 512;
type ParsedStops = { colors: Rgba[]; alphas: number[]; allOpaque: boolean };
const parsedStops = new Map<string, ParsedStops>();
const spacedStops = new Map<string, Triple[]>();

function colorsKey(colors: readonly string[]): string {
  const len = colors.length;
  if (len === 2) return `${colors[0]}\0${colors[1]}`;
  if (len === 3) return `${colors[0]}\0${colors[1]}\0${colors[2]}`;
  return colors.join("\0");
}

function remembered<T>(cache: Map<string, T>, key: string, make: () => T): T {
  const hit = cache.get(key);
  if (hit !== undefined) return hit;
  const made = make();
  if (cache.size >= STOP_CACHE_LIMIT) cache.clear();
  cache.set(key, made);
  return made;
}

function interpolatePremultiplied(
  input: number,
  inputRange: number[],
  parsed: ParsedStops,
  options: InterpolateOptions,
): string {
  const colors = parsed.colors;
  const alpha = parsed.allOpaque ? 1 : clamp01(interpolate(input, inputRange, parsed.alphas, options));
  if (alpha === 0) return "rgba(0, 0, 0, 0)";
  const len = colors.length;
  const rs = new Array<number>(len);
  const gs = new Array<number>(len);
  const bs = new Array<number>(len);
  for (let i = 0; i < len; i++) {
    const c = colors[i];
    const a = c[3];
    rs[i] = c[0] * a;
    gs[i] = c[1] * a;
    bs[i] = c[2] * a;
  }
  const r = Math.round(Math.min(255, Math.max(0, interpolate(input, inputRange, rs, options) / alpha)));
  const g = Math.round(Math.min(255, Math.max(0, interpolate(input, inputRange, gs, options) / alpha)));
  const b = Math.round(Math.min(255, Math.max(0, interpolate(input, inputRange, bs, options) / alpha)));
  return `rgba(${r}, ${g}, ${b}, ${Math.round(alpha * 10000) / 10000})`;
}

function fillTransparent(colors: Rgba[]): Rgba[] {
  return colors.map((color, index) => {
    if (color[3] > 0) return color;
    for (let distance = 1; distance < colors.length; distance++) {
      const donor = [colors[index - distance], colors[index + distance]].find(
        (candidate) => candidate !== undefined && candidate[3] > 0,
      );
      if (donor !== undefined) return [donor[0], donor[1], donor[2], 0];
    }
    return color;
  });
}

function segmentOf(input: number, inputRange: number[]): number {
  let segment = 0;
  while (segment < inputRange.length - 2 && input >= inputRange[segment + 1]) segment++;
  return segment;
}

function hueSweep(from: Triple, to: Triple, index: number): [number, number] {
  const start = Number.isNaN(from[index]) ? to[index] : from[index];
  if (Number.isNaN(start)) return [0, 0];
  const end = Number.isNaN(to[index]) ? start : to[index];
  let sweep = end - start;
  while (sweep > 180) sweep -= 360;
  while (sweep <= -180) sweep += 360;
  return [start, sweep];
}

function interpolateInSpace(
  input: number,
  inputRange: number[],
  parsed: ParsedStops,
  points: Triple[],
  space: PerceptualSpace,
  options: InterpolateOptions,
): string {
  const rangeLen = inputRange.length;
  if (!Number.isFinite(input)) fail(`interpolate: input must be a finite number, got ${shownNumber(input)}`);
  if (rangeLen < 2) fail("interpolate: inputRange needs at least two values");
  if (rangeLen !== parsed.colors.length) fail("interpolate: inputRange and outputRange differ in length");
  for (let i = 0; i < rangeLen; i++) {
    if (!Number.isFinite(inputRange[i])) fail("interpolate: inputRange values must be finite");
  }
  for (let i = 1; i < rangeLen; i++) {
    if (!(inputRange[i] > inputRange[i - 1])) fail("interpolate: inputRange must be strictly increasing");
  }
  const steps = options.posterize;
  if (steps !== undefined && !(Number.isInteger(steps) && steps >= 1)) {
    fail(`interpolate: posterize must be a whole number of steps from 1, not ${steps}`);
  }
  const easing = options.easing;
  if (easing !== undefined && typeof easing !== "function" && easing.length !== rangeLen - 1) {
    fail(`interpolate: easing needs one function per segment, ${rangeLen - 1}, not ${easing.length}`);
  }

  const alpha = parsed.allOpaque ? 1 : clamp01(interpolate(input, inputRange, parsed.alphas, options));
  const first = inputRange[0];
  const last = inputRange[rangeLen - 1];
  const left = options.extrapolateLeft ?? "extend";
  const right = options.extrapolateRight ?? "extend";
  let at = input;
  let segment = 0;
  let progress: number;
  if (at < first && left === "clamp") {
    segment = 0;
    progress = 0;
  } else if (at > last && right === "clamp") {
    segment = rangeLen - 2;
    progress = 1;
  } else {
    if (at < first && left === "wrap") {
      const span = last - first;
      at = first + ((((at - first) % span) + span) % span);
    } else if (at > last && right === "wrap") {
      const span = last - first;
      at = first + ((((at - first) % span) + span) % span);
    }
    if (at >= first && at <= last) {
      segment = segmentOf(at, inputRange);
    } else if (at > last) {
      segment = rangeLen - 2;
    }
    const a = inputRange[segment];
    const b = inputRange[segment + 1];
    let p = (at - a) / (b - a);
    if (easing !== undefined) {
      const ease = typeof easing === "function" ? easing : easing[segment];
      if (ease !== undefined) p = ease(p);
    }
    if (steps !== undefined) p = Math.floor(p * steps + 1e-9) / steps;
    progress = p;
  }
  const from = points[segment];
  const to = points[segment + 1];
  let v0: number;
  let v1: number;
  let v2: number;
  if (space === "oklab") {
    v0 = from[0] + (to[0] - from[0]) * progress;
    v1 = from[1] + (to[1] - from[1]) * progress;
    v2 = from[2] + (to[2] - from[2]) * progress;
  } else if (space === "hsl") {
    const hue = hueSweep(from, to, 0);
    v0 = hue[0] + hue[1] * progress;
    v1 = from[1] + (to[1] - from[1]) * progress;
    v2 = from[2] + (to[2] - from[2]) * progress;
  } else {
    const hue = hueSweep(from, to, 2);
    v0 = from[0] + (to[0] - from[0]) * progress;
    v1 = from[1] + (to[1] - from[1]) * progress;
    v2 = hue[0] + hue[1] * progress;
  }
  const rgb = fromSpace([v0, v1, v2], space);
  const r = Math.round(rgb[0] * 255);
  const g = Math.round(rgb[1] * 255);
  const b = Math.round(rgb[2] * 255);
  return `rgba(${r}, ${g}, ${b}, ${Math.round(alpha * 10000) / 10000})`;
}

export function interpolateColors(
  input: number,
  inputRange: number[],
  colors: string[],
  options: InterpolateColorOptions = {},
): string {
  if (options.extrapolateLeft === "identity" || options.extrapolateRight === "identity") {
    fail('interpolateColors: extrapolate "identity" is not supported: it would return the input as a color channel');
  }
  const space = options.space ?? "rgb";
  if (!COLOR_SPACES.includes(space)) {
    fail(`interpolateColors: unknown space "${space}"; supported: rgb, oklab, oklch, hsl`);
  }
  const key = colorsKey(colors);
  const parsed = remembered(parsedStops, key, () => {
    const list = colors.map((text) => parseColor(text, "interpolateColors"));
    const alphas = list.map((color) => color[3]);
    const allOpaque = alphas.every((a) => a === 1);
    return { colors: list, alphas, allOpaque };
  });
  if (space === "rgb") return interpolatePremultiplied(input, inputRange, parsed, options);
  const points = remembered(spacedStops, space + "\0" + key, () =>
    fillTransparent(parsed.colors).map((color) => toSpace(color, space)),
  );
  return interpolateInSpace(input, inputRange, parsed, points, space, options);
}

const OKLAB_STEPS = 8;
const OKLAB_CACHE_LIMIT = 64;
const oklabStopsCache = new Map<string, string[]>();

export function oklabStops(colors: readonly string[]): string[] {
  if (colors.length < 2) fail(`oklabStops: colors needs 2 or more colours, got ${colors.length}`);
  const key = colorsKey(colors);
  const cached = oklabStopsCache.get(key);
  if (cached !== undefined) return cached;
  const copy = [...colors];
  const inputs = copy.map((_, index) => index);
  const result = Array.from({ length: (copy.length - 1) * OKLAB_STEPS + 1 }, (_, step) =>
    interpolateColors(step / OKLAB_STEPS, inputs, copy, { space: "oklab" }),
  );
  Object.freeze(result);
  if (oklabStopsCache.size >= OKLAB_CACHE_LIMIT) oklabStopsCache.clear();
  oklabStopsCache.set(key, result);
  return result;
}

export function blendColors(from: string, to: string, t: number, space: ColorSpace = "rgb"): string {
  if (!Number.isFinite(t)) fail(`blendColors: t must be a finite number, got ${t}`);
  return interpolateColors(t, [0, 1], [from, to], { space, extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}
