import { CURVE_PRESETS } from "./native-studio-curve";
import { clamp, ease, parseBezier, type BezierPoints, type Keyframe, type StudioEasing } from "./native-studio-model";

export type GraphView = { low: number; high: number };
export type Range = { from: number; to: number };
type Bend = BezierPoints;

const THIRD = 1 / 3;
const NAMED: Partial<Record<string, Bend>> = {
  linear: [THIRD, THIRD, 2 * THIRD, 2 * THIRD],
  easeIn: [THIRD, 0, 2 * THIRD, 0],
  easeOut: [THIRD, 1, 2 * THIRD, 1],
  easeInOut: [0.65, 0, 0.35, 1],
};
const MAX_Y = 5;
const FLAT = 1e-6;
const MARGIN = 0.12;

const rounded = (value: number): number => {
  const short = Math.round(value * 1000) / 1000;
  return short === 0 ? 0 : short;
};

export function bendOf(easing: StudioEasing): Bend | null {
  return NAMED[easing] ?? parseBezier(easing);
}

function bendOrDefault(easing: StudioEasing): Bend {
  return bendOf(easing) ?? [0.65, 0, 0.35, 1];
}

export function easingOf([x1, y1, x2, y2]: Bend): StudioEasing {
  const points = [clamp(x1, 0, 1), clamp(y1, -MAX_Y, MAX_Y), clamp(x2, 0, 1), clamp(y2, -MAX_Y, MAX_Y)].map(rounded);
  return `cubic-bezier(${points.join(", ")})`;
}

const NAMED_PRESETS = ["linear", "ease-in", "ease-out", "ease-in-out"];

export const EASING_PRESETS: readonly { title: string; easing: StudioEasing }[] = CURVE_PRESETS.filter(({ id }) => !NAMED_PRESETS.includes(id)).map(({ title, value }) => ({ title, easing: easingOf([...value]) }));

export type Side = "out" | "in";
export type Handle = { frame: number; value: number };

export function handleOf(from: Keyframe, to: Keyframe, side: Side): Handle | null {
  const bend = bendOf(from.easing);
  if (bend === null) return null;
  const [x, y] = side === "out" ? [bend[0], bend[1]] : [bend[2], bend[3]];
  return { frame: from.frame + x * (to.frame - from.frame), value: from.value + y * (to.value - from.value) };
}

export function withHandle(from: Keyframe, to: Keyframe, side: Side, at: Handle): StudioEasing {
  const [x1, y1, x2, y2] = bendOrDefault(from.easing);
  const x = (at.frame - from.frame) / (to.frame - from.frame);
  const rise = to.value - from.value;
  const y = Math.abs(rise) < FLAT ? (side === "out" ? y1 : y2) : (at.value - from.value) / rise;
  return easingOf(side === "out" ? [x, y, x2, y2] : [x1, y1, x, y]);
}

export type Speed = { influence: number; speed: number };

export function speedAt(from: Keyframe, to: Keyframe, side: Side): Speed {
  const [x1, y1, x2, y2] = bendOrDefault(from.easing);
  const slope = (to.value - from.value) / (to.frame - from.frame);
  const [dx, dy] = side === "out" ? [x1, y1] : [1 - x2, 1 - y2];
  return { influence: dx, speed: dx < 0.01 ? 0 : (dy / dx) * slope };
}

export function withSpeed(from: Keyframe, to: Keyframe, side: Side, next: Speed): StudioEasing {
  const [x1, y1, x2, y2] = bendOrDefault(from.easing);
  const slope = (to.value - from.value) / (to.frame - from.frame);
  const reach = clamp(next.influence, 0.01, 1);
  const rise = Math.abs(slope) < FLAT ? 0 : (next.speed / slope) * reach;
  return easingOf(side === "out" ? [reach, rise, x2, y2] : [x1, y1, 1 - reach, 1 - rise]);
}

export function valueAtFrame(keys: readonly Keyframe[], frame: number): number {
  if (keys.length === 0) return 0;
  if (frame <= keys[0].frame) return keys[0].value;
  for (let index = 1; index < keys.length; index++) {
    const from = keys[index - 1];
    const to = keys[index];
    if (frame < to.frame) return from.value + (to.value - from.value) * ease(from.easing, (frame - from.frame) / (to.frame - from.frame));
  }
  return keys[keys.length - 1].value;
}

export function speedAtFrame(keys: readonly Keyframe[], frame: number): number {
  const half = 0.25;
  if (keys.length === 0 || frame < keys[0].frame || frame > keys[keys.length - 1].frame) return 0;
  const from = Math.max(keys[0].frame, frame - half);
  const to = Math.min(keys[keys.length - 1].frame, frame + half);
  return to <= from ? 0 : (valueAtFrame(keys, to) - valueAtFrame(keys, from)) / (to - from);
}

export function curvePoints(keys: readonly Keyframe[], from: number, to: number, step: number, speed: boolean): [frame: number, value: number][] {
  const frames = new Set<number>();
  for (let frame = from; frame < to; frame += Math.max(0.05, step)) frames.add(frame);
  frames.add(to);
  for (const { frame } of keys) if (frame >= from && frame <= to) for (const at of speed ? [frame - 0.01, frame + 0.01] : [frame]) frames.add(at);
  const read = speed ? speedAtFrame : valueAtFrame;
  return [...frames].sort((a, b) => a - b).map((frame) => [frame, read(keys, frame)]);
}

export function fitValues(values: readonly number[]): GraphView {
  if (values.length === 0) return { low: 0, high: 1 };
  const low = Math.min(...values);
  const high = Math.max(...values);
  const room = high - low < FLAT ? Math.max(1, Math.abs(high) * 0.5) : (high - low) * MARGIN;
  return { low: low - room, high: high + room };
}

export function valueTicks({ low, high }: GraphView, height: number, gap = 36): number[] {
  const span = high - low;
  if (!(span > 0) || height <= 0) return [];
  const rough = (span * gap) / height;
  const power = 10 ** Math.floor(Math.log10(rough));
  const step = [1, 2, 5, 10].map((times) => times * power).find((candidate) => candidate >= rough) ?? 10 * power;
  const ticks: number[] = [];
  for (let index = Math.ceil(low / step); index * step <= high && ticks.length < 60; index++) ticks.push(Math.round(index * step * 1e6) / 1e6);
  return ticks;
}

export function valueY(value: number, { low, high }: GraphView, height: number): number {
  return height - ((value - low) / (high - low)) * height;
}

export function valueAtY(y: number, { low, high }: GraphView, height: number): number {
  return low + ((height - y) / Math.max(1, height)) * (high - low);
}
