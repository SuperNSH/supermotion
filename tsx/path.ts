import { shownNumber } from "./math";
import { lineCurve, walkPath } from "./path-grammar";

export type PathPoint = { readonly x: number; readonly y: number };

export type PathCurve = readonly [number, number, number, number, number, number];

export type PathSubpath = {
  readonly x: number;
  readonly y: number;
  readonly curves: readonly PathCurve[];
  readonly closed: boolean;
};

export type PathData = readonly PathSubpath[];

export type PathInput = string | PathData;

export type AffineMatrix = readonly [number, number, number, number, number, number];

export type PathBounds = { readonly x: number; readonly y: number; readonly width: number; readonly height: number };

export type PathTangent = { readonly dx: number; readonly dy: number; readonly angle: number };

export type CatmullRomOptions = { readonly closed?: boolean; readonly tension?: number };

type MutableSubpath = { x: number; y: number; curves: PathCurve[]; closed: boolean };

type Span = {
  readonly points: readonly number[];
  readonly start: number;
  readonly length: number;
  readonly table: readonly number[];
  readonly subStart: number;
  subEnd: number;
  readonly sub: number;
  readonly closed: boolean;
};

type Measure = { readonly total: number; readonly spans: readonly Span[] };

type Contour = { readonly sub: PathSubpath; readonly samples: readonly PathPoint[]; readonly area: number };

type Pair =
  | { readonly kind: "curves"; readonly from: PathSubpath; readonly to: PathSubpath }
  | { readonly kind: "samples"; readonly from: readonly PathPoint[]; readonly to: readonly PathPoint[]; readonly closed: boolean };

const SAMPLES = 64;
const CACHE_LIMIT = 256;
const CACHE_CHARACTERS = 1 << 20;
const DEFAULT_TENSION = 0.5;
const IDENTITY: AffineMatrix = [1, 0, 0, 1, 0, 0];
const parsedCache = new Map<string, PathData>();
let parsedCharacters = 0;
const measureCache = new WeakMap<object, Measure>();
const boundsCache = new WeakMap<object, PathBounds>();

function rememberParsed(d: string, data: PathData): PathData {
  parsedCharacters += d.length;
  if (parsedCache.size >= CACHE_LIMIT || parsedCharacters > CACHE_CHARACTERS) {
    parsedCache.clear();
    parsedCharacters = d.length;
  }
  parsedCache.set(d, data);
  return data;
}

function resolve(path: PathInput): PathData {
  if (typeof path === "string") return parsePath(path);
  if (!Array.isArray(path)) throw new Error(`path: expected SVG path data or a path, got ${String(path)}`);
  return path;
}

export function parsePath(d: string): PathData {
  if (typeof d !== "string") throw new Error(`parsePath: d must be a string, got ${String(d)}`);
  const hit = parsedCache.get(d);
  if (hit !== undefined) return hit;
  return rememberParsed(d, readCommands(d));
}

function readCommands(text: string): PathData {
  const out: MutableSubpath[] = [];
  const add = (curve: PathCurve): void => {
    out[out.length - 1].curves.push(curve);
  };
  walkPath("parsePath", text, {
    move: (x, y) => {
      out.push({ x, y, curves: [], closed: false });
    },
    line: (x0, y0, x, y) => add(lineCurve(x0, y0, x, y)),
    quad: (x0, y0, cx, cy, x, y) => {
      add([x0 + (2 / 3) * (cx - x0), y0 + (2 / 3) * (cy - y0), x + (2 / 3) * (cx - x), y + (2 / 3) * (cy - y), x, y]);
    },
    cubic: (_x0, _y0, curve) => add(curve),
    close: (x0, y0, x, y) => {
      if (x0 !== x || y0 !== y) add(lineCurve(x0, y0, x, y));
      out[out.length - 1].closed = true;
    },
  });
  return out.filter((sub) => sub.curves.length > 0);
}

function cubicPoint(p: readonly number[], t: number): PathPoint {
  const u = 1 - t;
  const a = u * u * u;
  const b = 3 * u * u * t;
  const c = 3 * u * t * t;
  const d = t * t * t;
  return {
    x: a * p[0] + b * p[2] + c * p[4] + d * p[6],
    y: a * p[1] + b * p[3] + c * p[5] + d * p[7],
  };
}

function cubicDerivative(p: readonly number[], t: number): PathPoint {
  const u = 1 - t;
  const ax = p[2] - p[0];
  const ay = p[3] - p[1];
  const bx = p[4] - p[2];
  const by = p[5] - p[3];
  const cx = p[6] - p[4];
  const cy = p[7] - p[5];
  return {
    x: 3 * (u * u * ax + 2 * u * t * bx + t * t * cx),
    y: 3 * (u * u * ay + 2 * u * t * by + t * t * cy),
  };
}

function splitCubic(p: readonly number[], t: number): { left: number[]; right: number[] } {
  const mix = (a: number, b: number) => a + (b - a) * t;
  const x01 = mix(p[0], p[2]);
  const y01 = mix(p[1], p[3]);
  const x12 = mix(p[2], p[4]);
  const y12 = mix(p[3], p[5]);
  const x23 = mix(p[4], p[6]);
  const y23 = mix(p[5], p[7]);
  const x012 = mix(x01, x12);
  const y012 = mix(y01, y12);
  const x123 = mix(x12, x23);
  const y123 = mix(y12, y23);
  const mx = mix(x012, x123);
  const my = mix(y012, y123);
  return {
    left: [p[0], p[1], x01, y01, x012, y012, mx, my],
    right: [mx, my, x123, y123, x23, y23, p[6], p[7]],
  };
}

function curveRange(p: readonly number[], t0: number, t1: number): number[] {
  const upToEnd = t1 >= 1 ? p : splitCubic(p, t1).left;
  if (t0 <= 0) return [...upToEnd];
  return splitCubic(upToEnd, t0 / t1).right;
}

const SAMPLE_WEIGHTS: readonly (readonly [number, number, number, number])[] = Array.from({ length: SAMPLES + 1 }, (_, i) => {
  const t = i / SAMPLES;
  const u = 1 - t;
  return [u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t];
});

function measureData(data: PathData): Measure {
  const spans: Span[] = [];
  let total = 0;
  data.forEach((sub, index) => {
    const first = spans.length;
    const subStart = total;
    let px = sub.x;
    let py = sub.y;
    for (const curve of sub.curves) {
      const points = [px, py, curve[0], curve[1], curve[2], curve[3], curve[4], curve[5]];
      const table = [0];
      let length = 0;
      let lx = px;
      let ly = py;
      for (let i = 1; i <= SAMPLES; i++) {
        const [a, b, c, d] = SAMPLE_WEIGHTS[i];
        const x = a * px + b * curve[0] + c * curve[2] + d * curve[4];
        const y = a * py + b * curve[1] + c * curve[3] + d * curve[5];
        length += Math.hypot(x - lx, y - ly);
        table.push(length);
        lx = x;
        ly = y;
      }
      spans.push({ points, start: total, length, table, subStart, subEnd: 0, sub: index, closed: sub.closed });
      total += length;
      px = curve[4];
      py = curve[5];
    }
    for (let k = first; k < spans.length; k++) spans[k].subEnd = total;
  });
  return { total, spans };
}

function measured(path: PathInput): Measure {
  const data = resolve(path);
  const hit = measureCache.get(data);
  if (hit !== undefined) return hit;
  const measure = measureData(data);
  measureCache.set(data, measure);
  return measure;
}

function parameterAt(span: Span, local: number): number {
  if (span.length === 0) return 0;
  const table = span.table;
  let low = 0;
  let high = SAMPLES;
  while (high - low > 1) {
    const mid = (low + high) >> 1;
    if (table[mid] <= local) low = mid;
    else high = mid;
  }
  const step = table[high] - table[low];
  const fraction = step > 0 ? (local - table[low]) / step : 0;
  return (low + fraction) / SAMPLES;
}

function locate(measure: Measure, distance: number): { span: Span; t: number } {
  const spans = measure.spans;
  let low = 0;
  let high = spans.length - 1;
  while (low < high) {
    const mid = (low + high + 1) >> 1;
    if (spans[mid].start < distance) low = mid;
    else high = mid - 1;
  }
  const span = spans[low];
  const local = Math.min(Math.max(distance - span.start, 0), span.length);
  return { span, t: parameterAt(span, local) };
}

function distanceWithin(name: string, distance: number, total: number): number {
  if (!Number.isFinite(distance)) throw new Error(`${name}: distance must be a finite number, got ${distance}`);
  return Math.min(Math.max(distance, 0), total);
}

function measuredSegments(path: PathInput, name: string): Measure {
  const measure = measured(path);
  if (measure.spans.length === 0) throw new Error(`${name}: the path has no segments`);
  return measure;
}

export function pathLength(path: PathInput): number {
  return measured(path).total;
}

export function pointAtLength(path: PathInput, distance: number): PathPoint {
  const measure = measuredSegments(path, "pointAtLength");
  const { span, t } = locate(measure, distanceWithin("pointAtLength", distance, measure.total));
  return cubicPoint(span.points, t);
}

export function tangentAtLength(path: PathInput, distance: number): PathTangent {
  const measure = measuredSegments(path, "tangentAtLength");
  const { span, t } = locate(measure, distanceWithin("tangentAtLength", distance, measure.total));
  const epsilon = 1e-9 * Math.max(1, ...span.points.map(Math.abs));
  let delta = cubicDerivative(span.points, t);
  let size = Math.hypot(delta.x, delta.y);
  if (size <= epsilon) {
    const step = 1e-6;
    const before = cubicPoint(span.points, Math.max(0, t - step));
    const after = cubicPoint(span.points, Math.min(1, t + step));
    delta = { x: after.x - before.x, y: after.y - before.y };
    size = Math.hypot(delta.x, delta.y);
  }
  if (size <= epsilon) return { dx: 1, dy: 0, angle: 0 };
  return {
    dx: delta.x / size,
    dy: delta.y / size,
    angle: (Math.atan2(delta.y, delta.x) * 180) / Math.PI,
  };
}

export function subpath(path: PathInput, from: number, to: number): PathData {
  if (!Number.isFinite(from) || !Number.isFinite(to)) {
    throw new Error(`subpath: from and to must be finite numbers, got ${from} and ${to}`);
  }
  if (from > to) throw new Error(`subpath: from (${from}) must not be after to (${to})`);
  const measure = measured(path);
  const a = distanceWithin("subpath", from, measure.total);
  const b = distanceWithin("subpath", to, measure.total);
  const out: MutableSubpath[] = [];
  let current: MutableSubpath | null = null;
  let sub = -1;
  for (const span of measure.spans) {
    const end = span.start + span.length;
    const lo = Math.max(a, span.start);
    const hi = Math.min(b, end);
    if (hi <= lo || span.length === 0) continue;
    const piece = curveRange(span.points, parameterAt(span, lo - span.start), parameterAt(span, hi - span.start));
    if (current === null || span.sub !== sub) {
      current = { x: piece[0], y: piece[1], curves: [], closed: false };
      out.push(current);
      sub = span.sub;
    }
    current.curves.push([piece[2], piece[3], piece[4], piece[5], piece[6], piece[7]]);
    current.closed = span.closed && a <= span.subStart && b >= span.subEnd;
  }
  return out;
}

function cubicExtremes(p: readonly number[]): PathPoint[] {
  const found: PathPoint[] = [];
  for (const offset of [0, 1]) {
    const v0 = p[offset];
    const v1 = p[offset + 2];
    const v2 = p[offset + 4];
    const v3 = p[offset + 6];
    const first = v1 - v0;
    const second = v2 - v1;
    const third = v3 - v2;
    const qa = first - 2 * second + third;
    const qb = 2 * (second - first);
    const qc = first;
    const roots: number[] = [];
    if (Math.abs(qa) < 1e-12) {
      if (Math.abs(qb) > 1e-12) roots.push(-qc / qb);
    } else {
      const disc = qb * qb - 4 * qa * qc;
      if (disc >= 0) {
        const root = Math.sqrt(disc);
        roots.push((-qb + root) / (2 * qa), (-qb - root) / (2 * qa));
      }
    }
    for (const t of roots) {
      if (t > 0 && t < 1) found.push(cubicPoint(p, t));
    }
  }
  return found;
}

export function pathBounds(path: PathInput): PathBounds {
  const data = resolve(path);
  const hit = boundsCache.get(data);
  if (hit !== undefined) return hit;
  const bounds = boundsOf(data);
  boundsCache.set(data, bounds);
  return bounds;
}

function boundsOf(data: PathData): PathBounds {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  const include = (x: number, y: number) => {
    minX = Math.min(minX, x);
    minY = Math.min(minY, y);
    maxX = Math.max(maxX, x);
    maxY = Math.max(maxY, y);
  };
  for (const sub of data) {
    include(sub.x, sub.y);
    let px = sub.x;
    let py = sub.y;
    for (const curve of sub.curves) {
      const points = [px, py, curve[0], curve[1], curve[2], curve[3], curve[4], curve[5]];
      for (const point of cubicExtremes(points)) include(point.x, point.y);
      include(curve[4], curve[5]);
      px = curve[4];
      py = curve[5];
    }
  }
  if (minX > maxX) return { x: 0, y: 0, width: 0, height: 0 };
  return { x: minX, y: minY, width: maxX - minX, height: maxY - minY };
}

export function reversePath(path: PathInput): PathData {
  return resolve(path).map((sub) => {
    const starts: PathPoint[] = [];
    let px = sub.x;
    let py = sub.y;
    for (const curve of sub.curves) {
      starts.push({ x: px, y: py });
      px = curve[4];
      py = curve[5];
    }
    const curves: PathCurve[] = [];
    for (let i = sub.curves.length - 1; i >= 0; i--) {
      const curve = sub.curves[i];
      curves.push([curve[2], curve[3], curve[0], curve[1], starts[i].x, starts[i].y]);
    }
    return { x: px, y: py, curves, closed: sub.closed };
  });
}

export function transformPath(path: PathInput, matrix: AffineMatrix): PathData {
  if (matrix.length !== 6 || !matrix.every((value) => Number.isFinite(value))) {
    throw new Error(`transformPath: matrix must be six finite numbers, got [${matrix.join(", ")}]`);
  }
  const [a, b, c, d, e, f] = matrix;
  const map = (x: number, y: number): [number, number] => [a * x + c * y + e, b * x + d * y + f];
  return resolve(path).map((sub) => {
    const [x, y] = map(sub.x, sub.y);
    const curves = sub.curves.map((curve): PathCurve => {
      const [c1x, c1y] = map(curve[0], curve[1]);
      const [c2x, c2y] = map(curve[2], curve[3]);
      const [ex, ey] = map(curve[4], curve[5]);
      return [c1x, c1y, c2x, c2y, ex, ey];
    });
    return { x, y, curves, closed: sub.closed };
  });
}

export function catmullRom(points: readonly PathPoint[], options: CatmullRomOptions = {}): PathData {
  const closed = options.closed ?? false;
  const tension = options.tension ?? DEFAULT_TENSION;
  if (!Number.isFinite(tension) || tension < 0 || tension > 1) {
    throw new Error(`catmullRom: tension must be between 0 and 1, got ${tension}`);
  }
  for (const point of points) {
    if (!Number.isFinite(point.x) || !Number.isFinite(point.y)) {
      throw new Error(`catmullRom: points must be finite, got (${point.x}, ${point.y})`);
    }
  }
  const distinct = distinctPoints(points, closed);
  if (distinct.length < (closed ? 3 : 2)) {
    throw new Error(`catmullRom: needs ${closed ? 3 : 2} or more distinct points, got ${distinct.length}`);
  }
  return [catmullSubpath(distinct, closed, tension)];
}

function samePoint(a: PathPoint | undefined, b: PathPoint | undefined): boolean {
  return a !== undefined && b !== undefined && a.x === b.x && a.y === b.y;
}

function distinctPoints(points: readonly PathPoint[], closed: boolean): PathPoint[] {
  const kept: PathPoint[] = [];
  for (const point of points) {
    if (!samePoint(kept[kept.length - 1], point)) kept.push(point);
  }
  if (closed && kept.length > 1 && samePoint(kept[0], kept[kept.length - 1])) kept.pop();
  return kept;
}

function catmullSubpath(points: readonly PathPoint[], closed: boolean, tension: number): PathSubpath {
  const n = points.length;
  const at = (i: number): PathPoint => (closed ? points[(((i % n) + n) % n)] : points[Math.min(Math.max(i, 0), n - 1)]);
  const k = tension / 3;
  const curves: PathCurve[] = [];
  const segments = closed ? n : n - 1;
  for (let i = 0; i < segments; i++) {
    const p0 = at(i - 1);
    const p1 = at(i);
    const p2 = at(i + 1);
    const p3 = at(i + 2);
    curves.push([
      p1.x + (p2.x - p0.x) * k,
      p1.y + (p2.y - p0.y) * k,
      p2.x - (p3.x - p1.x) * k,
      p2.y - (p3.y - p1.y) * k,
      p2.x,
      p2.y,
    ]);
  }
  return { x: points[0].x, y: points[0].y, curves, closed };
}

function sampleSubpath(sub: PathSubpath, count: number): PathPoint[] {
  const measure = measureData([sub]);
  const denominator = sub.closed ? count : count - 1;
  const points: PathPoint[] = [];
  for (let i = 0; i < count; i++) {
    if (measure.spans.length === 0 || measure.total === 0) {
      points.push({ x: sub.x, y: sub.y });
      continue;
    }
    const { span, t } = locate(measure, (i / denominator) * measure.total);
    points.push(cubicPoint(span.points, t));
  }
  return points;
}

function contoursOf(data: PathData): Contour[] {
  return data.map((sub) => {
    const samples = sampleSubpath(sub, SAMPLES);
    let twice = 0;
    if (sub.closed) {
      samples.forEach((point, i) => {
        const next = samples[(i + 1) % samples.length];
        twice += point.x * next.y - next.x * point.y;
      });
    }
    return { sub, samples, area: Math.abs(twice) / 2 };
  });
}

function centroidOf(samples: readonly PathPoint[]): PathPoint {
  let x = 0;
  let y = 0;
  for (const point of samples) {
    x += point.x;
    y += point.y;
  }
  return { x: x / samples.length, y: y / samples.length };
}

function alignClosed(from: readonly PathPoint[], to: readonly PathPoint[]): PathPoint[] {
  const n = from.length;
  const reversed = [...to].reverse();
  let best: PathPoint[] = [...to];
  let bestCost = Infinity;
  for (const candidate of [to, reversed]) {
    for (let shift = 0; shift < n; shift++) {
      let cost = 0;
      for (let i = 0; i < n; i++) {
        const q = candidate[(i + shift) % n];
        cost += (from[i].x - q.x) ** 2 + (from[i].y - q.y) ** 2;
      }
      if (cost < bestCost) {
        bestCost = cost;
        best = Array.from({ length: n }, (_, i) => candidate[(i + shift) % n]);
      }
    }
  }
  return best;
}

function rotatedClosed(sub: PathSubpath, shift: number): PathSubpath {
  const n = sub.curves.length;
  const before = sub.curves[(shift + n - 1) % n];
  return { x: before[4], y: before[5], curves: Array.from({ length: n }, (_, i) => sub.curves[(i + shift) % n]), closed: true };
}

function alignedCurves(from: PathSubpath, to: PathSubpath): PathSubpath {
  const n = from.curves.length;
  if (!from.closed || n === 0) return to;
  let best = to;
  let bestCost = Infinity;
  for (const candidate of [to, reversePath([to])[0]]) {
    for (let shift = 0; shift < n; shift++) {
      let cost = 0;
      for (let i = 0; i < n; i++) {
        const a = from.curves[i];
        const b = candidate.curves[(i + shift) % n];
        cost += (a[4] - b[4]) ** 2 + (a[5] - b[5]) ** 2;
      }
      if (cost < bestCost) {
        bestCost = cost;
        best = rotatedClosed(candidate, shift);
      }
    }
  }
  return best;
}

function pairOf(x: Contour, y: Contour): Pair {
  if (x.sub.closed === y.sub.closed && x.sub.curves.length === y.sub.curves.length) {
    return { kind: "curves", from: x.sub, to: alignedCurves(x.sub, y.sub) };
  }
  const closed = x.sub.closed && y.sub.closed;
  return { kind: "samples", from: x.samples, to: closed ? alignClosed(x.samples, y.samples) : y.samples, closed };
}

function pairContours(a: PathData, b: PathData): Pair[] {
  const ca = contoursOf(a);
  const cb = contoursOf(b);
  const byArea = (list: Contour[]) => list.map((_, index) => index).sort((i, j) => list[j].area - list[i].area || i - j);
  const oa = byArea(ca);
  const ob = byArea(cb);
  const pairs: Pair[] = [];
  for (let k = 0; k < Math.max(ca.length, cb.length); k++) {
    const x = k < ca.length ? ca[oa[k]] : null;
    const y = k < cb.length ? cb[ob[k]] : null;
    if (x !== null && y !== null) {
      pairs.push(pairOf(x, y));
    } else if (x !== null) {
      const point = centroidOf(x.samples);
      pairs.push({ kind: "samples", from: x.samples, to: x.samples.map(() => point), closed: x.sub.closed });
    } else if (y !== null) {
      const point = centroidOf(y.samples);
      pairs.push({ kind: "samples", from: y.samples.map(() => point), to: y.samples, closed: y.sub.closed });
    }
  }
  return pairs;
}

function blendCurves(from: PathSubpath, to: PathSubpath, progress: number): PathSubpath {
  const mix = (a: number, b: number): number => a + (b - a) * progress;
  return {
    x: mix(from.x, to.x),
    y: mix(from.y, to.y),
    curves: from.curves.map((curve, i): PathCurve => {
      const other = to.curves[i];
      return [
        mix(curve[0], other[0]),
        mix(curve[1], other[1]),
        mix(curve[2], other[2]),
        mix(curve[3], other[3]),
        mix(curve[4], other[4]),
        mix(curve[5], other[5]),
      ];
    }),
    closed: from.closed,
  };
}

function blendSamples(from: readonly PathPoint[], to: readonly PathPoint[], closed: boolean, progress: number): PathSubpath {
  const points = from.map((p, i) => ({ x: p.x + (to[i].x - p.x) * progress, y: p.y + (to[i].y - p.y) * progress }));
  const segments = closed ? points.length : points.length - 1;
  const curves = Array.from({ length: segments }, (_, i): PathCurve => {
    const next = points[(i + 1) % points.length];
    return lineCurve(points[i].x, points[i].y, next.x, next.y);
  });
  return { x: points[0].x, y: points[0].y, curves, closed };
}

export function morphPath(from: PathInput, to: PathInput): (progress: number) => PathData {
  const start = resolve(from);
  const end = resolve(to);
  const pairs = pairContours(start, end);
  return (progress: number): PathData => {
    if (!Number.isFinite(progress)) throw new Error(`morphPath: progress must be a finite number, got ${progress}`);
    if (progress <= 0) return start;
    if (progress >= 1) return end;
    return pairs.map((pair) =>
      pair.kind === "curves"
        ? blendCurves(pair.from, pair.to, progress)
        : blendSamples(pair.from, pair.to, pair.closed, progress),
    );
  };
}

export function cutPath(path: PathInput, length: number): PathData {
  if (!Number.isFinite(length)) throw new Error(`cutPath: length must be a finite number, got ${length}`);
  const total = pathLength(path);
  return subpath(path, 0, Math.min(total, Math.max(0, length)));
}

export function evolvePath(progress: number, path: PathInput): PathData {
  if (!Number.isFinite(progress)) throw new Error(`evolvePath: progress must be a finite number, got ${progress}`);
  return cutPath(path, pathLength(path) * Math.min(1, Math.max(0, progress)));
}

export function getSubpaths(path: PathInput): PathData[] {
  return resolve(path).map((sub) => [sub]);
}

export function centerPath(path: PathInput, width: number, height: number): PathData {
  if (!Number.isFinite(width) || !Number.isFinite(height)) {
    throw new Error(`centerPath: width and height must be finite numbers, got ${width} and ${height}`);
  }
  const bounds = pathBounds(path);
  const dx = (width - bounds.width) / 2 - bounds.x;
  const dy = (height - bounds.height) / 2 - bounds.y;
  return transformPath(path, [1, 0, 0, 1, dx, dy]);
}

export type WarpPoint = (point: PathPoint) => PathPoint;

export type WarpOptions = { readonly step?: number };

const WARP_PIECE_LIMIT = 256;

function polygonLength(p: readonly number[]): number {
  let length = 0;
  for (let i = 0; i < 6; i += 2) length += Math.hypot(p[i + 2] - p[i], p[i + 3] - p[i + 1]);
  return length;
}

export function warpPath(path: PathInput, warp: WarpPoint, options: WarpOptions = {}): PathData {
  const step = options.step ?? 4;
  if (!Number.isFinite(step) || step <= 0) throw new Error(`warpPath: step must be a positive number, got ${step}`);
  const moved = (x: number, y: number): PathPoint => {
    const point = warp({ x, y });
    if (!Number.isFinite(point.x) || !Number.isFinite(point.y)) {
      throw new Error(`warpPath: the warp of (${x}, ${y}) is (${point.x}, ${point.y}), not a finite point`);
    }
    return point;
  };
  return resolve(path).map((sub): PathSubpath => {
    const start = moved(sub.x, sub.y);
    const curves: PathCurve[] = [];
    let x = sub.x;
    let y = sub.y;
    for (const curve of sub.curves) {
      const p = [x, y, ...curve];
      const pieces = Math.min(WARP_PIECE_LIMIT, Math.max(1, Math.ceil(polygonLength(p) / step)));
      for (let piece = 0; piece < pieces; piece++) {
        const part = curveRange(p, piece / pieces, (piece + 1) / pieces);
        const a = moved(part[2], part[3]);
        const b = moved(part[4], part[5]);
        const c = moved(part[6], part[7]);
        curves.push([a.x, a.y, b.x, b.y, c.x, c.y]);
      }
      x = curve[4];
      y = curve[5];
    }
    return { x: start.x, y: start.y, curves, closed: sub.closed };
  });
}

const morphCache = new WeakMap<PathData, WeakMap<PathData, (progress: number) => PathData>>();

function morphBetween(from: PathData, to: PathData): (progress: number) => PathData {
  let targets = morphCache.get(from);
  if (targets === undefined) {
    targets = new WeakMap();
    morphCache.set(from, targets);
  }
  let morph = targets.get(to);
  if (morph === undefined) {
    morph = morphPath(from, to);
    targets.set(to, morph);
  }
  return morph;
}

export function interpolatePaths(input: number, inputRange: readonly number[], paths: readonly PathInput[]): PathData {
  if (!Number.isFinite(input)) throw new Error(`interpolatePaths: input must be a finite number, got ${shownNumber(input)}`);
  if (inputRange.length < 2 || inputRange.length !== paths.length) {
    throw new Error("interpolatePaths: inputRange and paths need the same length, at least two");
  }
  if (!inputRange.every(Number.isFinite)) throw new Error("interpolatePaths: inputRange values must be finite");
  for (let i = 1; i < inputRange.length; i++) {
    if (!(inputRange[i] > inputRange[i - 1])) throw new Error("interpolatePaths: inputRange must be strictly increasing");
  }
  const resolved = paths.map(resolve);
  if (input <= inputRange[0]) return resolved[0];
  if (input >= inputRange[inputRange.length - 1]) return resolved[resolved.length - 1];
  let i = 0;
  while (input >= inputRange[i + 1]) i++;
  const progress = (input - inputRange[i]) / (inputRange[i + 1] - inputRange[i]);
  return morphBetween(resolved[i], resolved[i + 1])(progress);
}
