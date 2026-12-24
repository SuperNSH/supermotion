import type { EasingFunction } from "./easing";
import type { Vec3 } from "./three";
import { shownNumber } from "./math";
import { createRandom, type Field, type Random, type Seed } from "./noise";
import { parsePath, pathLength, pointAtLength, tangentAtLength, type PathData, type PathInput } from "./path";
import { lineCurve } from "./path-grammar";

export type { Seed };

export type XY = { readonly x: number; readonly y: number };

export type Place = XY & { readonly angle: number; readonly index: number; readonly t: number };

export type Box = { readonly width: number; readonly height: number; readonly x?: number; readonly y?: number };

export type Origin = "first" | "last" | "center" | "edges" | "random" | number | XY;

const MAX_PLACES = 5000;
const MAX_STREAMLINE_STEPS = 5000;
const SCATTER_TRIES = 30;
const MAX_SCATTER_CELLS = 40000;
const GOLDEN_ANGLE = 180 * (3 - Math.sqrt(5));

function requireFinite(name: string, argument: string, value: number): void {
  if (!Number.isFinite(value)) throw new Error(`${name}: ${argument} must be a finite number, got ${shownNumber(value)}`);
}

function requirePositive(name: string, argument: string, value: number): void {
  if (!Number.isFinite(value) || value <= 0) {
    throw new Error(`${name}: ${argument} must be a positive number, got ${shownNumber(value)}`);
  }
}

function requireCount(name: string, argument: string, value: number): void {
  if (!Number.isInteger(value) || value < 1 || value > MAX_PLACES) {
    throw new Error(`${name}: ${argument} must be a whole number from 1 to ${MAX_PLACES}, got ${shownNumber(value)}`);
  }
}

function requirePoint(name: string, argument: string, point: XY): void {
  requireFinite(name, `${argument}.x`, point.x);
  requireFinite(name, `${argument}.y`, point.y);
}

function requireBox(name: string, box: Box): void {
  requirePositive(name, "box.width", box.width);
  requirePositive(name, "box.height", box.height);
  requireFinite(name, "box.x", box.x ?? 0);
  requireFinite(name, "box.y", box.y ?? 0);
}

function placesOf(count: number, at: (index: number) => XY & { angle: number }): Place[] {
  return Array.from({ length: count }, (_, index) => ({ ...at(index), index, t: count === 1 ? 0 : index / (count - 1) }));
}

export function gridPlaces(columns: number, rows: number, box: Box): Place[] {
  for (const [argument, value] of [["columns", columns], ["rows", rows]] as const) {
    if (!Number.isInteger(value) || value < 1) {
      throw new Error(`gridPlaces: ${argument} must be a positive whole number, got ${shownNumber(value)}`);
    }
  }
  if (columns * rows > MAX_PLACES) {
    throw new Error(`gridPlaces: columns x rows must be at most ${MAX_PLACES}, got ${columns * rows}`);
  }
  requireBox("gridPlaces", box);
  const { width, height, x = 0, y = 0 } = box;
  return placesOf(columns * rows, (index) => ({
    x: x + (((index % columns) + 0.5) * width) / columns,
    y: y + ((Math.floor(index / columns) + 0.5) * height) / rows,
    angle: 0,
  }));
}

export function circlePlaces(
  count: number,
  options: { radius: number; x?: number; y?: number; start?: number; sweep?: number },
): Place[] {
  const { radius, x = 0, y = 0, start = 0, sweep = 360 } = options;
  requireCount("circlePlaces", "count", count);
  for (const [argument, value] of Object.entries({ radius, x, y, start, sweep })) {
    requireFinite("circlePlaces", argument, value);
  }
  const gaps = Math.abs(sweep) >= 360 ? count : Math.max(1, count - 1);
  return placesOf(count, (index) => {
    const degrees = start + (sweep * index) / gaps;
    const radians = (degrees * Math.PI) / 180;
    return {
      x: x + radius * Math.cos(radians),
      y: y + radius * Math.sin(radians),
      angle: degrees + (sweep < 0 ? -90 : 90),
    };
  });
}

export function pathPlaces(
  path: PathInput,
  count: number,
  options: { from?: number; to?: number; offset?: number } = {},
): Place[] {
  const { from = 0, to = 1, offset = 0 } = options;
  requireCount("pathPlaces", "count", count);
  if (!(from >= 0 && from <= to && to <= 1)) {
    throw new Error(`pathPlaces: from and to must run from 0 to 1, got ${shownNumber(from)} and ${shownNumber(to)}`);
  }
  requireFinite("pathPlaces", "offset", offset);
  const data = typeof path === "string" ? parsePath(path) : path;
  const total = pathLength(data);
  const whole = from === 0 && to === 1 && data.length === 1 && data[0].closed;
  const gaps = whole ? count : Math.max(1, count - 1);
  return placesOf(count, (index) => {
    let along = from + ((to - from) * index) / gaps;
    if (offset !== 0) along = (along + offset) - Math.floor(along + offset);
    const point = pointAtLength(data, along * total);
    return { x: point.x, y: point.y, angle: tangentAtLength(data, along * total).angle };
  });
}

export function phyllotaxisPlaces(count: number, options: { spacing: number; x?: number; y?: number }): Place[] {
  const { spacing, x = 0, y = 0 } = options;
  requireCount("phyllotaxisPlaces", "count", count);
  requirePositive("phyllotaxisPlaces", "spacing", spacing);
  requireFinite("phyllotaxisPlaces", "x", x);
  requireFinite("phyllotaxisPlaces", "y", y);
  return placesOf(count, (index) => {
    const angle = index * GOLDEN_ANGLE;
    const radians = (angle * Math.PI) / 180;
    const radius = spacing * Math.sqrt(index);
    return { x: x + radius * Math.cos(radians), y: y + radius * Math.sin(radians), angle };
  });
}

function bridson(width: number, height: number, distance: number, random: Random): XY[] {
  const tooMany = `scatterPlaces: the box must hold at most ${MAX_PLACES} places, distance ${distance} is too small`;
  const cell = distance / Math.SQRT2;
  const columns = Math.ceil(width / cell);
  const rows = Math.ceil(height / cell);
  if (columns * rows > MAX_SCATTER_CELLS) throw new Error(tooMany);
  const grid = new Array<XY | undefined>(columns * rows);
  const points: XY[] = [];
  const active: XY[] = [];
  const add = (point: XY) => {
    if (points.length === MAX_PLACES) throw new Error(tooMany);
    grid[Math.floor(point.y / cell) * columns + Math.floor(point.x / cell)] = point;
    points.push(point);
    active.push(point);
  };
  const free = (x: number, y: number) => {
    const column = Math.floor(x / cell);
    const row = Math.floor(y / cell);
    for (let r = Math.max(0, row - 2); r <= Math.min(rows - 1, row + 2); r++) {
      for (let c = Math.max(0, column - 2); c <= Math.min(columns - 1, column + 2); c++) {
        const other = grid[r * columns + c];
        if (other && (other.x - x) * (other.x - x) + (other.y - y) * (other.y - y) < distance * distance) return false;
      }
    }
    return true;
  };
  add({ x: random.next() * width, y: random.next() * height });
  while (active.length > 0) {
    const chosen = random.int(0, active.length - 1);
    const from = active[chosen];
    let placed = false;
    for (let tries = 0; tries < SCATTER_TRIES && !placed; ) {
      const dx = (random.next() * 4 - 2) * distance;
      const dy = (random.next() * 4 - 2) * distance;
      const square = dx * dx + dy * dy;
      if (square < distance * distance || square > 4 * distance * distance) continue;
      tries++;
      const x = from.x + dx;
      const y = from.y + dy;
      if (x < 0 || y < 0 || x >= width || y >= height || !free(x, y)) continue;
      add({ x, y });
      placed = true;
    }
    if (!placed) {
      active[chosen] = active[active.length - 1];
      active.pop();
    }
  }
  return points;
}

export function scatterPlaces(box: Box, options: { distance: number; seed?: Seed; count?: number }): Place[] {
  const { distance, seed = 0, count } = options;
  requireBox("scatterPlaces", box);
  requirePositive("scatterPlaces", "distance", distance);
  if (count !== undefined) requireCount("scatterPlaces", "count", count);
  const random = createRandom(seed);
  const filled = bridson(box.width, box.height, distance, random);
  const kept = count === undefined ? filled : random.shuffle(filled).slice(0, count);
  const { x = 0, y = 0 } = box;
  return placesOf(kept.length, (index) => ({ x: x + kept[index].x, y: y + kept[index].y, angle: 0 }));
}

export function nearPairs(points: readonly XY[], maxDistance: number): { a: number; b: number; distance: number }[] {
  requirePositive("nearPairs", "maxDistance", maxDistance);
  if (points.length > MAX_PLACES) {
    throw new Error(`nearPairs: points must be at most ${MAX_PLACES}, got ${points.length}`);
  }
  points.forEach((point, index) => requirePoint("nearPairs", `points[${index}]`, point));
  const order = points.map((_, index) => index).sort((a, b) => points[a].x - points[b].x || a - b);
  const pairs: { a: number; b: number; distance: number }[] = [];
  order.forEach((first, at) => {
    for (let next = at + 1; next < order.length; next++) {
      const second = order[next];
      const dx = points[second].x - points[first].x;
      if (dx > maxDistance) break;
      const dy = points[second].y - points[first].y;
      const distance = Math.sqrt(dx * dx + dy * dy);
      if (distance <= maxDistance) pairs.push({ a: Math.min(first, second), b: Math.max(first, second), distance });
    }
  });
  return pairs.sort((p, q) => p.a - q.a || p.b - q.b);
}

type StaggerOptions = {
  each?: number;
  total?: number;
  from?: Origin;
  axis?: "x" | "y";
  ease?: EasingFunction;
  jitter?: number;
  seed?: Seed;
};

function requireNotNegative(name: string, argument: string, value: number): void {
  if (!Number.isFinite(value) || value < 0) {
    throw new Error(`${name}: ${argument} must be a finite number not below 0, got ${shownNumber(value)}`);
  }
}

function originIndex(from: "first" | "last" | number, count: number): number {
  if (from === "first") return 0;
  if (from === "last") return count - 1;
  if (!Number.isInteger(from) || from < 0 || from >= count) {
    throw new Error(`staggerDelays: from must be an index from 0 to ${count - 1}, got ${shownNumber(from)}`);
  }
  return from;
}

function staggerDistances(
  count: number,
  points: readonly XY[] | undefined,
  from: Exclude<Origin, "random">,
  axis: "x" | "y" | undefined,
): number[] {
  const indices = Array.from({ length: count }, (_, index) => index);
  const between = (a: XY, b: XY) => Math.hypot(axis === "y" ? 0 : a.x - b.x, axis === "x" ? 0 : a.y - b.y);
  if (typeof from === "object") {
    if (points === undefined) throw new Error("staggerDelays: a point needs items with positions");
    requirePoint("staggerDelays", "from", from);
    return points.map((point) => between(point, from));
  }
  if (from !== "center" && from !== "edges") {
    const origin = originIndex(from, count);
    return points === undefined ? indices.map((i) => Math.abs(i - origin)) : points.map((p) => between(p, points[origin]));
  }
  if (points === undefined) {
    return indices.map((i) => (from === "center" ? Math.abs(i - (count - 1) / 2) : Math.min(i, count - 1 - i)));
  }
  const sides = (["x", "y"] as const).map((key) => {
    const values = points.map((point) => point[key]);
    return { key, low: values.reduce((a, b) => Math.min(a, b)), high: values.reduce((a, b) => Math.max(a, b)) };
  });
  if (from === "center") {
    const centre = { x: (sides[0].low + sides[0].high) / 2, y: (sides[1].low + sides[1].high) / 2 };
    return points.map((point) => between(point, centre));
  }
  const live = sides.filter((side) => (axis === undefined ? side.high > side.low : side.key === axis));
  return points.map((point) =>
    live.length === 0 ? 0 : Math.min(...live.map(({ key, low, high }) => Math.min(point[key] - low, high - point[key]))),
  );
}

export function staggerDelays(items: number | readonly XY[], options: StaggerOptions): number[] {
  const { each, total, from = "first", axis, ease, jitter = 0, seed = 0 } = options;
  if ((each === undefined) === (total === undefined)) {
    throw new Error("staggerDelays: exactly one of each and total must be given");
  }
  if (each !== undefined) requireNotNegative("staggerDelays", "each", each);
  if (total !== undefined) requireNotNegative("staggerDelays", "total", total);
  requireNotNegative("staggerDelays", "jitter", jitter);
  const points = typeof items === "number" ? undefined : items;
  const count = typeof items === "number" ? items : items.length;
  if (!Number.isInteger(count) || count < 0) {
    throw new Error(`staggerDelays: items must be a whole number not below 0, got ${shownNumber(count)}`);
  }
  if (axis !== undefined && points === undefined) throw new Error("staggerDelays: axis needs items with positions");
  points?.forEach((point, index) => requirePoint("staggerDelays", `items[${index}]`, point));
  if (count === 0) return [];
  const span = total ?? (each as number) * (count - 1);
  const random = createRandom(seed);
  let distances: number[];
  if (from === "random") {
    distances = random.shuffle(Array.from({ length: count }, (_, index) => index));
  } else {
    distances = staggerDistances(count, points, from, axis);
  }
  const low = distances.reduce((a, b) => Math.min(a, b));
  const range = distances.reduce((a, b) => Math.max(a, b)) - low;
  return distances.map((distance) => {
    const u = range === 0 ? 0 : (distance - low) / range;
    return (ease === undefined ? u : ease(u)) * span + (jitter === 0 ? 0 : jitter * random.next());
  });
}

export function falloff(
  point: XY,
  options: { x: number; y: number; radius: number; inner?: number; ease?: EasingFunction },
): number {
  const { x, y, radius, inner = 0, ease } = options;
  requirePoint("falloff", "point", point);
  requireFinite("falloff", "x", x);
  requireFinite("falloff", "y", y);
  requirePositive("falloff", "radius", radius);
  if (!(inner >= 0 && inner <= radius)) {
    throw new Error(`falloff: inner must be from 0 to the radius, got ${shownNumber(inner)}`);
  }
  const distance = Math.hypot(point.x - x, point.y - y);
  if (distance <= inner) return 1;
  if (distance >= radius) return 0;
  const near = (radius - distance) / (radius - inner);
  return ease === undefined ? near : ease(near);
}

export function streamline(
  field: Field,
  start: XY,
  options: { steps: number; step: number; time?: number },
): PathData {
  const { steps, step, time = 0 } = options;
  requirePoint("streamline", "start", start);
  if (!Number.isInteger(steps) || steps < 1 || steps > MAX_STREAMLINE_STEPS) {
    throw new Error(
      `streamline: steps must be a whole number from 1 to ${MAX_STREAMLINE_STEPS}, got ${shownNumber(steps)}`,
    );
  }
  requirePositive("streamline", "step", step);
  requireFinite("streamline", "time", time);
  const heading = (x: number, y: number): XY | undefined => {
    const at = field(x, y, 0, time);
    const size = Math.hypot(at.x, at.y);
    return size > 0 && Number.isFinite(size) ? { x: at.x / size, y: at.y / size } : undefined;
  };
  let { x, y } = start;
  const curves = [];
  for (let taken = 0; taken < steps; taken++) {
    const here = heading(x, y);
    const middle = here && heading(x + (here.x * step) / 2, y + (here.y * step) / 2);
    if (middle === undefined) break;
    const nextX = x + middle.x * step;
    const nextY = y + middle.y * step;
    curves.push(lineCurve(x, y, nextX, nextY));
    x = nextX;
    y = nextY;
  }
  return [{ x: start.x, y: start.y, curves, closed: false }];
}

export function drift(velocity: number, acceleration: number, damping: number, age: number): number {
  if (damping < 1e-6) return velocity * age + (acceleration * age * age) / 2;
  const settle = (1 - Math.exp(-damping * age)) / damping;
  return (acceleration / damping) * age + (velocity - acceleration / damping) * settle;
}

export function ballistic(age: number, options: { from?: Vec3; velocity: Vec3; gravity?: number; drag?: number }): Vec3 {
  const { from = [0, 0, 0], velocity, gravity = 0, drag = 0 } = options;
  requireNotNegative("ballistic", "age", age);
  requireNotNegative("ballistic", "drag", drag);
  requireFinite("ballistic", "gravity", gravity);
  for (let axis = 0; axis < 3; axis++) {
    requireFinite("ballistic", `from[${axis}]`, from[axis]);
    requireFinite("ballistic", `velocity[${axis}]`, velocity[axis]);
  }
  return [
    from[0] + drift(velocity[0], 0, drag, age),
    from[1] + drift(velocity[1], -gravity, drag, age),
    from[2] + drift(velocity[2], 0, drag, age),
  ];
}
