import { noise2D } from "./noise";
import { parsePath, pathBounds, pathLength, pointAtLength, tangentAtLength, type PathData, type PathInput, type PathPoint } from "./path";
import { lineCurve } from "./path-grammar";

export type HatchOptions = { angle?: number; spacing?: number; seed?: number };

export type StampOptions = { spacing?: number };

export type PathStamp = { readonly x: number; readonly y: number; readonly angle: number };

export type RoughenOptions = { amount?: number; seed?: number };

type Crossing = { readonly x: number; readonly turn: number };

const DEFAULT_SPACING = 8;
const DEFAULT_STAMP_SPACING = 24;
const DEFAULT_AMOUNT = 3;
const MAX_LINES = 5000;
const MAX_CURVES = 20000;
const FLAT_STEP = 2;
const ROUGH_STEP = 8;
const WOBBLE_LENGTH = 12;
const JITTER = 0.25;

function positive(name: string, label: string, value: number): number {
  if (!(value > 0 && Number.isFinite(value))) throw new Error(`${name}: ${label} must be above 0, got ${value}`);
  return value;
}

function seedOf(name: string, seed: number): number {
  if (!Number.isInteger(seed) || seed < 0 || seed > 0xffffffff) {
    throw new Error(`${name}: seed must be an integer from 0 to 4294967295, got ${seed}`);
  }
  return seed;
}

function dataOf(path: PathInput): PathData {
  return typeof path === "string" ? parsePath(path) : path;
}

function pieces(p: readonly number[], step: number): PathPoint[] {
  let reach = 0;
  for (let i = 0; i < 6; i += 2) reach += Math.hypot(p[i + 2] - p[i], p[i + 3] - p[i + 1]);
  const count = Math.max(1, Math.ceil(reach / step));
  if (count > MAX_CURVES) throw new Error(`path: one curve is longer than ${MAX_CURVES * step} px`);
  return Array.from({ length: count }, (_, index) => {
    const t = (index + 1) / count;
    const u = 1 - t;
    const [a, b, c, d] = [u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t];
    return { x: a * p[0] + b * p[2] + c * p[4] + d * p[6], y: a * p[1] + b * p[3] + c * p[5] + d * p[7] };
  });
}

function polylines(data: PathData, step: number): PathPoint[][] {
  return data.map((sub) => {
    const points: PathPoint[] = [{ x: sub.x, y: sub.y }];
    for (const curve of sub.curves) {
      const from = points[points.length - 1];
      for (const point of pieces([from.x, from.y, ...curve], step)) points.push(point);
    }
    return points;
  });
}

function segment(x0: number, y0: number, x1: number, y1: number) {
  return { x: x0, y: y0, curves: [lineCurve(x0, y0, x1, y1)], closed: false };
}

export function hatchPath(shape: PathInput, options: HatchOptions = {}): PathData {
  const spacing = positive("hatchPath", "spacing", options.spacing ?? DEFAULT_SPACING);
  const angle = options.angle ?? 45;
  if (!Number.isFinite(angle)) throw new Error(`hatchPath: angle must be a finite number, got ${angle}`);
  const seed = options.seed === undefined ? undefined : seedOf("hatchPath", options.seed);
  const radians = (angle * Math.PI) / 180;
  const cos = Math.cos(radians);
  const sin = Math.sin(radians);
  const rings = polylines(dataOf(shape), FLAT_STEP).map((ring) =>
    ring.map(({ x, y }) => ({ x: x * cos + y * sin, y: y * cos - x * sin })),
  );
  let low = Infinity;
  let high = -Infinity;
  for (const ring of rings) {
    for (const { y } of ring) {
      low = Math.min(low, y);
      high = Math.max(high, y);
    }
  }
  const tooMany = () => new Error(`hatchPath: spacing ${spacing} makes more than ${MAX_LINES} lines on this shape`);
  if ((high - low) / spacing > MAX_LINES) throw tooMany();
  const segments: Array<{ ax: number; ay: number; dx: number; dy: number; minY: number; maxY: number; turn: number }> = [];
  for (let r = 0; r < rings.length; r++) {
    const ring = rings[r];
    const len = ring.length;
    for (let index = 0; index < len; index++) {
      const a = ring[index];
      const b = ring[(index + 1) % len];
      if (a.y === b.y) continue;
      const minY = a.y < b.y ? a.y : b.y;
      const maxY = a.y < b.y ? b.y : a.y;
      segments.push({ ax: a.x, ay: a.y, dx: b.x - a.x, dy: b.y - a.y, minY, maxY, turn: b.y > a.y ? 1 : -1 });
    }
  }
  const out = [];
  for (let row = Math.floor(low / spacing) - 1; row * spacing < high; row++) {
    const shift = seed === undefined ? 0 : JITTER * noise2D(row * 0.7 + 0.31, 0.5, seed);
    const at = (row + 0.5 + shift) * spacing;
    const crossings: Crossing[] = [];
    for (let i = 0; i < segments.length; i++) {
      const seg = segments[i];
      if (at < seg.minY || at >= seg.maxY) continue;
      crossings.push({ x: seg.ax + ((at - seg.ay) / seg.dy) * seg.dx, turn: seg.turn });
    }
    crossings.sort((a, b) => a.x - b.x);
    let winding = 0;
    let start = 0;
    for (const { x, turn } of crossings) {
      if (winding === 0) start = x;
      winding += turn;
      if (winding !== 0 || x <= start) continue;
      if (out.length === MAX_LINES) throw tooMany();
      out.push(segment(start * cos - at * sin, start * sin + at * cos, x * cos - at * sin, x * sin + at * cos));
    }
  }
  return out;
}

export function stampsAlong(path: PathInput, options: StampOptions = {}): PathStamp[] {
  const spacing = positive("stampsAlong", "spacing", options.spacing ?? DEFAULT_STAMP_SPACING);
  const stamps: PathStamp[] = [];
  for (const sub of dataOf(path)) {
    const contour = [sub];
    const length = pathLength(contour);
    if (length === 0) continue;
    const steps = length / spacing;
    if (stamps.length + steps > MAX_LINES) {
      throw new Error(`stampsAlong: spacing ${spacing} makes more than ${MAX_LINES} stamps on this path`);
    }
    const count = sub.closed ? Math.ceil(steps - 1e-6) : Math.floor(steps + 1e-6) + 1;
    for (let index = 0; index < count; index++) {
      const distance = Math.min(length, index * spacing);
      stamps.push({ ...pointAtLength(contour, distance), angle: tangentAtLength(contour, distance).angle });
    }
  }
  return stamps;
}

export function roughenPath(path: PathInput, options: RoughenOptions = {}): PathData {
  const amount = options.amount ?? DEFAULT_AMOUNT;
  if (!(amount >= 0 && Number.isFinite(amount))) throw new Error(`roughenPath: amount must be at least 0, got ${amount}`);
  const seed = seedOf("roughenPath", options.seed ?? 0);
  const data = dataOf(path);
  let total = 0;
  return polylines(data, ROUGH_STEP).map((points, index) => {
    const closed = data[index].closed;
    let travelled = 0;
    const moved = points.map((point, at) => {
      if (at > 0) travelled += Math.hypot(point.x - points[at - 1].x, point.y - points[at - 1].y);
      const along = travelled / WOBBLE_LENGTH + 0.31;
      return {
        x: point.x + amount * noise2D(along, index * 7 + 0.5, seed),
        y: point.y + amount * noise2D(along, index * 7 + 3.5, seed),
      };
    });
    if (closed) moved[moved.length - 1] = moved[0];
    total += moved.length - 1;
    if (total > MAX_CURVES) throw new Error(`roughenPath: the path needs more than ${MAX_CURVES} curves`);
    const curves = moved.slice(1).map((point, at) => lineCurve(moved[at].x, moved[at].y, point.x, point.y));
    return { x: moved[0].x, y: moved[0].y, curves, closed };
  });
}
