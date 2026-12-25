import type { EasingFunction } from "./easing";
import type { Vec3 } from "./three";
import { firstLevelAbove, shownNumber, sortedLevels } from "./math";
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

const MAX_CONTOUR_CELLS = 250000;
const MAX_CONTOUR_WORK = 5000000;
const MAX_SITES = 2000;
const MAX_ATTRACTOR_POINTS = 200000;

type Ball = XY & { readonly radius: number };

function contourGrid(name: string, value: (x: number, y: number) => number, box: Box, cell: number) {
  requireBox(name, box);
  requirePositive(name, "cell", cell);
  const columns = Math.ceil(box.width / cell);
  const rows = Math.ceil(box.height / cell);
  if (columns * rows > MAX_CONTOUR_CELLS) {
    throw new Error(`${name}: cells must be at most ${MAX_CONTOUR_CELLS}, got ${columns * rows}`);
  }
  const { width, height, x: left = 0, y: top = 0 } = box;
  const x = (column: number) => left + (width * column) / columns;
  const y = (row: number) => top + (height * row) / rows;
  const samples = new Float64Array((columns + 1) * (rows + 1));
  for (let row = 0; row <= rows; row++) {
    for (let column = 0; column <= columns; column++) {
      const found = value(x(column), y(row));
      if (!Number.isFinite(found)) {
        throw new Error(
          `${name}: value(${x(column)}, ${y(row)}) must be a finite number, got ${shownNumber(found)}`,
        );
      }
      samples[row * (columns + 1) + column] = found;
    }
  }
  return { columns, rows, x, y, samples };
}

function polygonPath(points: readonly XY[], closed: boolean): PathData[number] {
  const curves = points.slice(1).map((point, i) => lineCurve(points[i].x, points[i].y, point.x, point.y));
  const last = points[points.length - 1];
  if (closed) curves.push(lineCurve(last.x, last.y, points[0].x, points[0].y));
  return { x: points[0].x, y: points[0].y, curves, closed };
}

type ContourGrid = ReturnType<typeof contourGrid>;

function crossedCells({ columns, rows, samples }: ContourGrid, levels: readonly number[]): number[][] {
  const stride = columns + 1;
  const crossed: number[][] = levels.map(() => []);
  const sorted = sortedLevels(levels);
  for (let row = 0; row < rows; row++) {
    for (let at = row * stride; at < row * stride + columns; at++) {
      const low = Math.min(samples[at], samples[at + 1], samples[at + stride], samples[at + stride + 1]);
      const high = Math.max(samples[at], samples[at + 1], samples[at + stride], samples[at + stride + 1]);
      for (let rank = firstLevelAbove(sorted, low); sorted.values[rank] <= high; rank++) {
        crossed[sorted.order[rank]].push(at);
      }
    }
  }
  return crossed;
}

function marchingSquares({ columns, x, y, samples }: ContourGrid, level: number, cells: readonly number[]): PathData {
  const stride = columns + 1;
  const next = new Map<number, number>();
  const entered = new Set<number>();
  for (const at of cells) {
    const corners = [samples[at], samples[at + 1], samples[at + stride + 1], samples[at + stride]];
    const edges = [2 * at, 2 * (at + 1) + 1, 2 * (at + stride), 2 * at + 1];
    const exits: number[] = [];
    const entries: number[] = [];
    for (let side = 0; side < 4; side++) {
      const here = corners[side] >= level;
      if (here !== corners[(side + 1) % 4] >= level) (here ? exits : entries).push(side);
    }
    const joined = (corners[0] + corners[1] + corners[2] + corners[3]) / 4 >= level;
    for (const side of exits) {
      const to = exits.length === 1 ? entries[0] : (side + (joined ? 1 : 3)) % 4;
      next.set(edges[side], edges[to]);
      entered.add(edges[to]);
    }
  }
  const crossing = (edge: number): XY => {
    const at = edge >> 1;
    const down = edge & 1;
    const column = at % stride;
    const row = Math.floor(at / stride);
    const from = samples[at];
    const along = (level - from) / (samples[at + (down ? stride : 1)] - from);
    return down
      ? { x: x(column), y: y(row) + (y(row + 1) - y(row)) * along }
      : { x: x(column) + (x(column + 1) - x(column)) * along, y: y(row) };
  };
  const paths: PathData[number][] = [];
  const follow = (start: number) => {
    const points = [crossing(start)];
    let edge = start;
    while (next.has(edge)) {
      const to = next.get(edge) as number;
      next.delete(edge);
      edge = to;
      const point = crossing(edge);
      const last = points[points.length - 1];
      if (point.x !== last.x || point.y !== last.y) points.push(point);
    }
    const closed = edge === start;
    if (closed && points.length > 1) {
      const last = points[points.length - 1];
      if (last.x === points[0].x && last.y === points[0].y) points.pop();
    }
    if (points.length > (closed ? 2 : 1)) paths.push(polygonPath(points, closed));
  };
  for (const start of [...next.keys()]) if (!entered.has(start)) follow(start);
  for (const start of [...next.keys()]) if (next.has(start)) follow(start);
  return paths;
}

export function contourLines(
  value: (x: number, y: number) => number,
  box: Box,
  options: { levels: readonly number[]; cell?: number },
): PathData[] {
  const { levels, cell = 8 } = options;
  if (levels.length === 0) throw new Error("contourLines: levels must hold at least one number, got none");
  levels.forEach((level, index) => requireFinite("contourLines", `levels[${index}]`, level));
  const grid = contourGrid("contourLines", value, box, cell);
  const work = grid.columns * grid.rows * levels.length;
  if (work > MAX_CONTOUR_WORK) {
    throw new Error(`contourLines: cells x levels must be at most ${MAX_CONTOUR_WORK}, got ${work}`);
  }
  const crossed = crossedCells(grid, levels);
  return levels.map((level, index) => marchingSquares(grid, level, crossed[index]));
}

export function blobPaths(balls: readonly Ball[], box: Box, options: { cell?: number } = {}): PathData {
  balls.forEach((ball, index) => {
    requirePoint("blobPaths", `balls[${index}]`, ball);
    requirePositive("blobPaths", `balls[${index}].radius`, ball.radius);
  });
  const value = (x: number, y: number) =>
    balls.reduce((sum, ball) => {
      const square = (x - ball.x) * (x - ball.x) + (y - ball.y) * (y - ball.y);
      return sum + (ball.radius * ball.radius) / Math.max(square, 1e-9);
    }, 0);
  const grid = contourGrid("blobPaths", value, box, options.cell ?? 8);
  const { columns, rows, samples } = grid;
  for (let row = 0; row <= rows; row++) {
    for (let column = 0; column <= columns; column++) {
      if (row === 0 || column === 0 || row === rows || column === columns) samples[row * (columns + 1) + column] = 0;
    }
  }
  return marchingSquares(grid, 1, crossedCells(grid, [1])[0]);
}

type Corner = XY & { readonly neighbour: number };

const SITES_PER_BLOCK = 32;

type SiteBlock = {
  readonly from: number;
  readonly to: number;
  readonly left: number;
  readonly right: number;
  readonly top: number;
  readonly bottom: number;
  readonly middle: XY;
  readonly clear: number;
};

function siteBlocks(sorted: readonly XY[]): SiteBlock[] {
  const span = (values: readonly number[]) =>
    values.reduce(([low, high], v) => [Math.min(low, v), Math.max(high, v)], [Infinity, -Infinity]);
  const xs = span(sorted.map((p) => p.x));
  const ys = span(sorted.map((p) => p.y));
  const middle = { x: (xs[0] + xs[1]) / 2, y: (ys[0] + ys[1]) / 2 };
  return Array.from({ length: Math.ceil(sorted.length / SITES_PER_BLOCK) }, (_, index) => {
    const from = index * SITES_PER_BLOCK;
    const held = sorted.slice(from, from + SITES_PER_BLOCK);
    const [top, bottom] = span(held.map((p) => p.y));
    const clear = held.reduce((low, p) => Math.min(low, Math.hypot(p.x - middle.x, p.y - middle.y)), Infinity);
    return { from, to: from + held.length, left: held[0].x, right: held[held.length - 1].x, top, bottom, middle, clear };
  });
}

function mayCut(block: SiteBlock, cell: readonly Corner[], site: XY): boolean {
  const { left, right, top, bottom, middle, clear } = block;
  for (let i = 0; i < cell.length; i++) {
    const { x, y } = cell[i];
    const near = ((x - site.x) ** 2 + (y - site.y) ** 2) * (1 - 1e-9);
    const dx = Math.max(left - x, 0, x - right);
    const dy = Math.max(top - y, 0, y - bottom);
    if (dx * dx + dy * dy >= near) continue;
    const gap = clear - Math.hypot(x - middle.x, y - middle.y);
    if (gap <= 0 || gap * gap < near) return true;
  }
  return false;
}

function cuts(cell: readonly Corner[], site: XY, other: XY): boolean {
  const dx = other.x - site.x;
  const dy = other.y - site.y;
  const middle = (dx * (site.x + other.x) + dy * (site.y + other.y)) / 2;
  for (let i = 0; i < cell.length; i++) if (cell[i].x * dx + cell[i].y * dy > middle) return true;
  return false;
}

function clipCell(cell: readonly Corner[], site: XY, other: XY, neighbour: number): Corner[] {
  const dx = other.x - site.x;
  const dy = other.y - site.y;
  const middle = (dx * (site.x + other.x) + dy * (site.y + other.y)) / 2;
  const kept: Corner[] = [];
  cell.forEach((from, i) => {
    const to = cell[(i + 1) % cell.length];
    const a = from.x * dx + from.y * dy - middle;
    const b = to.x * dx + to.y * dy - middle;
    if (a <= 0) kept.push(from);
    if (a <= 0 !== b <= 0) {
      const along = a / (a - b);
      kept.push({
        x: from.x + (to.x - from.x) * along,
        y: from.y + (to.y - from.y) * along,
        neighbour: a <= 0 ? neighbour : from.neighbour,
      });
    }
  });
  return kept;
}

function cellsOf(name: string, points: readonly XY[], box: Box): Corner[][] {
  requireBox(name, box);
  if (points.length > MAX_SITES) throw new Error(`${name}: points must be at most ${MAX_SITES}, got ${points.length}`);
  points.forEach((point, index) => requirePoint(name, `points[${index}]`, point));
  const order = points.map((_, index) => index).sort((a, b) => points[a].x - points[b].x || points[a].y - points[b].y || a - b);
  for (let at = 1; at < order.length; at++) {
    const a = points[order[at - 1]];
    const b = points[order[at]];
    if (a.x === b.x && a.y === b.y) throw new Error(`${name}: points[${order[at]}] repeats points[${order[at - 1]}]`);
  }
  const { width, height, x = 0, y = 0 } = box;
  const whole: Corner[] = [
    { x, y, neighbour: -1 },
    { x: x + width, y, neighbour: -1 },
    { x: x + width, y: y + height, neighbour: -1 },
    { x, y: y + height, neighbour: -1 },
  ];
  const sorted = order.map((index) => points[index]);
  const blocks = siteBlocks(sorted);
  const cells = new Array<Corner[]>(points.length);
  sorted.forEach((site, at) => {
    let cell = whole;
    let reach = 0;
    const measure = () => {
      let far = 0;
      for (let i = 0; i < cell.length; i++) far = Math.max(far, (cell[i].x - site.x) ** 2 + (cell[i].y - site.y) ** 2);
      reach = 4 * far;
    };
    const meet = ({ from, to }: SiteBlock) => {
      for (let next = from; next < to; next++) {
        const other = sorted[next];
        const square = (other.x - site.x) ** 2 + (other.y - site.y) ** 2;
        if (next === at || square >= reach || !cuts(cell, site, other)) continue;
        cell = clipCell(cell, site, other, order[next]);
        measure();
      }
    };
    measure();
    const home = Math.floor(at / SITES_PER_BLOCK);
    meet(blocks[home]);
    for (let gap = 1, left = true, right = true; left || right; gap++) {
      const before = blocks[home - gap];
      const after = blocks[home + gap];
      left = left && before !== undefined && (site.x - before.right) ** 2 < reach;
      if (left && mayCut(before, cell, site)) meet(before);
      right = right && after !== undefined && (after.left - site.x) ** 2 < reach;
      if (right && mayCut(after, cell, site)) meet(after);
    }
    cells[order[at]] = cell;
  });
  return cells;
}

export function voronoiCells(points: readonly XY[], box: Box): PathData[] {
  return cellsOf("voronoiCells", points, box).map((cell) => (cell.length < 3 ? [] : [polygonPath(cell, true)]));
}

export function delaunayEdges(points: readonly XY[], box: Box): { a: number; b: number; distance: number }[] {
  const cells = cellsOf("delaunayEdges", points, box);
  const shortest = 1e-7 * Math.max(box.width, box.height);
  const seen = new Set<number>();
  const edges: { a: number; b: number; distance: number }[] = [];
  cells.forEach((cell, index) => {
    cell.forEach((from, i) => {
      const to = cell[(i + 1) % cell.length];
      const other = from.neighbour;
      if (other < 0 || Math.hypot(to.x - from.x, to.y - from.y) <= shortest) return;
      const a = Math.min(index, other);
      const b = Math.max(index, other);
      if (seen.has(a * points.length + b)) return;
      seen.add(a * points.length + b);
      edges.push({ a, b, distance: Math.hypot(points[a].x - points[b].x, points[a].y - points[b].y) });
    });
  });
  return edges.sort((p, q) => p.a - q.a || p.b - q.b);
}

export function lissajous(options: {
  a: number;
  b: number;
  phase?: number;
  width?: number;
  height?: number;
}): (t: number) => [number, number] {
  const { a, b, phase = 90, width = 1, height = 1 } = options;
  for (const [argument, value] of Object.entries({ a, b, phase, width, height })) {
    requireFinite("lissajous", argument, value);
  }
  const shift = (phase * Math.PI) / 180;
  return (t) => [width * Math.sin(a * t + shift), height * Math.sin(b * t)];
}

export function rose(options: { k: number; radius?: number }): (t: number) => [number, number] {
  const { k, radius = 1 } = options;
  requireFinite("rose", "k", k);
  requirePositive("rose", "radius", radius);
  return (t) => {
    const reach = radius * Math.cos(k * t);
    return [reach * Math.cos(t), reach * Math.sin(t)];
  };
}

export function hypotrochoid(options: { fixed: number; rolling: number; pen: number }): (t: number) => [number, number] {
  const { fixed, rolling, pen } = options;
  requirePositive("hypotrochoid", "fixed", fixed);
  requirePositive("hypotrochoid", "rolling", rolling);
  requireFinite("hypotrochoid", "pen", pen);
  const arm = fixed - rolling;
  const spin = arm / rolling;
  return (t) => [arm * Math.cos(t) + pen * Math.cos(spin * t), arm * Math.sin(t) - pen * Math.sin(spin * t)];
}

export function superformula(options: {
  m: number;
  n1?: number;
  n2?: number;
  n3?: number;
  a?: number;
  b?: number;
  radius?: number;
}): (t: number) => [number, number] {
  const { m, n1 = 1, n2 = 1, n3 = 1, a = 1, b = 1, radius = 1 } = options;
  requireFinite("superformula", "m", m);
  requireFinite("superformula", "n2", n2);
  requireFinite("superformula", "n3", n3);
  for (const [argument, value] of Object.entries({ n1, a, b, radius })) {
    requirePositive("superformula", argument, value);
  }
  return (t) => {
    const quarter = (m * t) / 4;
    const sum = Math.abs(Math.cos(quarter) / a) ** n2 + Math.abs(Math.sin(quarter) / b) ** n3;
    const reach = radius * sum ** (-1 / n1);
    return [reach * Math.cos(t), reach * Math.sin(t)];
  };
}

const ATTRACTORS = {
  clifford: { a: -1.4, b: 1.6, c: 1, d: 0.7 },
  dejong: { a: 1.4, b: -2.3, c: 2.4, d: -2.1 },
  lorenz: { sigma: 10, rho: 28, beta: 8 / 3, dt: 0.005 },
} as const;

type Point3 = { x: number; y: number; z: number };

function attractorStep(kind: keyof typeof ATTRACTORS, p: Record<string, number>): (at: Point3) => Point3 {
  if (kind === "clifford") {
    return ({ x, y }) => ({
      x: Math.sin(p.a * y) + p.c * Math.cos(p.a * x),
      y: Math.sin(p.b * x) + p.d * Math.cos(p.b * y),
      z: 0,
    });
  }
  if (kind === "dejong") {
    return ({ x, y }) => ({
      x: Math.sin(p.a * y) - Math.cos(p.b * x),
      y: Math.sin(p.c * x) - Math.cos(p.d * y),
      z: 0,
    });
  }
  const slope = ({ x, y, z }: Point3): Point3 => ({ x: p.sigma * (y - x), y: x * (p.rho - z) - y, z: x * y - p.beta * z });
  const moved = (from: Point3, by: Point3, time: number): Point3 => ({
    x: from.x + by.x * time,
    y: from.y + by.y * time,
    z: from.z + by.z * time,
  });
  return (at) => {
    const k1 = slope(at);
    const k2 = slope(moved(at, k1, p.dt / 2));
    const k3 = slope(moved(at, k2, p.dt / 2));
    const k4 = slope(moved(at, k3, p.dt));
    return {
      x: at.x + (p.dt / 6) * (k1.x + 2 * k2.x + 2 * k3.x + k4.x),
      y: at.y + (p.dt / 6) * (k1.y + 2 * k2.y + 2 * k3.y + k4.y),
      z: at.z + (p.dt / 6) * (k1.z + 2 * k2.z + 2 * k3.z + k4.z),
    };
  };
}

export function attractorPoints(options: {
  kind: "clifford" | "dejong" | "lorenz";
  count: number;
  params?: Readonly<Record<string, number>>;
}): { x: number; y: number; z: number }[] {
  const { kind, count, params = {} } = options;
  if (!Object.prototype.hasOwnProperty.call(ATTRACTORS, kind)) {
    throw new Error(`attractorPoints: kind must be "clifford", "dejong" or "lorenz", got ${kind}`);
  }
  if (!Number.isInteger(count) || count < 1 || count > MAX_ATTRACTOR_POINTS) {
    throw new Error(
      `attractorPoints: count must be a whole number from 1 to ${MAX_ATTRACTOR_POINTS}, got ${shownNumber(count)}`,
    );
  }
  const known = Object.keys(ATTRACTORS[kind]);
  for (const [argument, value] of Object.entries(params)) {
    if (!known.includes(argument)) {
      throw new Error(`attractorPoints: ${kind} takes ${known.join(", ")}, got ${argument}`);
    }
    requireFinite("attractorPoints", `params.${argument}`, value);
  }
  const step = attractorStep(kind, { ...ATTRACTORS[kind], ...params });
  let at: Point3 = { x: 0.1, y: 0.1, z: 0 };
  return Array.from({ length: count }, (_, index) => {
    at = step(at);
    if (!Number.isFinite(at.x + at.y + at.z)) {
      throw new Error(`attractorPoints: ${kind} with these params left the finite numbers at point ${index}`);
    }
    return at;
  });
}

const MAX_SEGMENTS = 100000;
const MAX_SYMBOLS = 500000;
const MAX_REWRITES = 100;

function requireWhole(name: string, argument: string, value: number, low: number, high: number): void {
  if (!Number.isInteger(value) || value < low || value > high) {
    throw new Error(`${name}: ${argument} must be a whole number from ${low} to ${high}, got ${shownNumber(value)}`);
  }
}

export function lSystem(options: {
  axiom: string;
  rules: Readonly<Record<string, string | readonly string[]>>;
  iterations: number;
  angle: number;
  step: number;
  seed?: Seed;
}): PathData {
  const { axiom, rules, iterations, angle, step, seed = 0 } = options;
  requireWhole("lSystem", "iterations", iterations, 0, MAX_REWRITES);
  requireFinite("lSystem", "angle", angle);
  requirePositive("lSystem", "step", step);
  const table = new Map(Object.entries(rules));
  for (const [symbol, rule] of table) {
    if (typeof rule !== "string" && rule.length === 0) {
      throw new Error(`lSystem: rules.${symbol} must hold at least one replacement, got none`);
    }
  }
  const random = createRandom(seed);
  let word = axiom;
  for (let round = 0; round < iterations; round++) {
    let next = "";
    for (const symbol of word) {
      const rule = table.get(symbol) ?? symbol;
      next += typeof rule === "string" ? rule : random.pick(rule);
      if (next.length > MAX_SYMBOLS) throw new Error(`lSystem: symbols must be at most ${MAX_SYMBOLS}, got more`);
    }
    word = next;
  }
  const lines: XY[][] = [];
  const saved: { x: number; y: number; heading: number }[] = [];
  let turtle = { x: 0, y: 0, heading: 0 };
  let line: XY[] | undefined;
  let segments = 0;
  for (const symbol of word) {
    if (symbol === "F" || symbol === "G" || symbol === "f") {
      const radians = (turtle.heading * Math.PI) / 180;
      const from = { x: turtle.x, y: turtle.y };
      turtle = { ...turtle, x: from.x + step * Math.cos(radians), y: from.y + step * Math.sin(radians) };
      if (symbol === "f") {
        line = undefined;
        continue;
      }
      if (++segments > MAX_SEGMENTS) throw new Error(`lSystem: segments must be at most ${MAX_SEGMENTS}, got more`);
      if (line === undefined) lines.push((line = [from]));
      line.push({ x: turtle.x, y: turtle.y });
    } else if (symbol === "+") turtle = { ...turtle, heading: turtle.heading + angle };
    else if (symbol === "-") turtle = { ...turtle, heading: turtle.heading - angle };
    else if (symbol === "|") turtle = { ...turtle, heading: turtle.heading + 180 };
    else if (symbol === "[") saved.push(turtle);
    else if (symbol === "]") {
      const back = saved.pop();
      if (back === undefined) throw new Error("lSystem: ] has no matching [");
      turtle = back;
      line = undefined;
    }
  }
  return lines.map((points) => polygonPath(points, false));
}

const BOLT_ROUGHNESS = 0.3;

function jagged(from: XY, to: XY, levels: number, random: Random): XY[] {
  let points: XY[] = [from, to];
  for (let level = 0; level < levels; level++) {
    const next: XY[] = [from];
    for (let i = 1; i < points.length; i++) {
      const a = points[i - 1];
      const b = points[i];
      const push = (random.next() - 0.5) * BOLT_ROUGHNESS;
      next.push({ x: (a.x + b.x) / 2 - (b.y - a.y) * push, y: (a.y + b.y) / 2 + (b.x - a.x) * push }, b);
    }
    points = next;
  }
  return points;
}

export function lightning(from: XY, to: XY, options: { seed?: Seed; detail?: number; branches?: number } = {}): PathData {
  const { seed = 0, detail = 6, branches = 3 } = options;
  requirePoint("lightning", "from", from);
  requirePoint("lightning", "to", to);
  requireWhole("lightning", "detail", detail, 1, 10);
  requireWhole("lightning", "branches", branches, 0, 64);
  const random = createRandom(seed);
  const main = jagged({ x: from.x, y: from.y }, { x: to.x, y: to.y }, detail, random);
  const forks = Array.from({ length: branches }, () => {
    const at = random.int(1, main.length - 2);
    const start = main[at];
    const turn = ((random.next() < 0.5 ? -1 : 1) * (20 + 30 * random.next()) * Math.PI) / 180;
    const reach = 0.3 + 0.4 * random.next();
    const dx = (to.x - start.x) * reach;
    const dy = (to.y - start.y) * reach;
    const end = {
      x: start.x + dx * Math.cos(turn) - dy * Math.sin(turn),
      y: start.y + dx * Math.sin(turn) + dy * Math.cos(turn),
    };
    return jagged(start, end, Math.max(1, detail - 2), random);
  });
  return [main, ...forks].map((points) => polygonPath(points, false));
}

const MAX_TARGETS = 2000;
const MAX_ROOTS = 100;
const MAX_GROWTH_ROUNDS = 2000;
const MAX_WOOD = 20000;

export function spaceColonization(options: {
  box: Box;
  attractors: number | readonly XY[];
  roots: readonly XY[];
  seed?: Seed;
}): PathData {
  const { box, attractors, roots, seed = 0 } = options;
  requireBox("spaceColonization", box);
  if (roots.length < 1 || roots.length > MAX_ROOTS) {
    throw new Error(`spaceColonization: roots must hold from 1 to ${MAX_ROOTS} points, got ${roots.length}`);
  }
  roots.forEach((root, index) => requirePoint("spaceColonization", `roots[${index}]`, root));
  let targets: readonly XY[];
  if (typeof attractors === "number") {
    requireWhole("spaceColonization", "attractors", attractors, 1, MAX_TARGETS);
    const random = createRandom(seed);
    const { width, height, x = 0, y = 0 } = box;
    targets = Array.from({ length: attractors }, () => ({ x: x + random.next() * width, y: y + random.next() * height }));
  } else {
    requireWhole("spaceColonization", "attractors.length", attractors.length, 1, MAX_TARGETS);
    attractors.forEach((point, index) => requirePoint("spaceColonization", `attractors[${index}]`, point));
    targets = attractors;
  }
  const step = Math.min(Math.sqrt((box.width * box.height) / targets.length) / 2, Math.min(box.width, box.height) / 40);
  const reach = 2 * step;
  const wood: XY[] = [];
  const children: number[][] = [];
  const branchOf: number[] = [];
  const branches: XY[][] = [];
  const targetX = Float64Array.from(targets, (target) => target.x);
  const targetY = Float64Array.from(targets, (target) => target.y);
  const nearest = new Int32Array(targets.length);
  const squared = new Float64Array(targets.length).fill(Infinity);
  const alive = Int32Array.from(targets, (_, index) => index);
  let living = alive.length;
  const reached = reach * reach;
  const add = (point: XY) => {
    const node = wood.push(point) - 1;
    children.push([]);
    let kept = 0;
    for (let i = 0; i < living; i++) {
      const target = alive[i];
      const dx = targetX[target] - point.x;
      const dy = targetY[target] - point.y;
      const square = dx * dx + dy * dy;
      if (square < squared[target]) {
        squared[target] = square;
        nearest[target] = node;
      }
      if (square > reached) alive[kept++] = target;
    }
    living = kept;
  };
  for (const root of roots) {
    add({ x: root.x, y: root.y });
    branchOf.push(-1);
  }
  const toward = (from: XY, x: number, y: number): XY | undefined => {
    const size = Math.hypot(x, y);
    return size > 1e-9 ? { x: from.x + (x / size) * step, y: from.y + (y / size) * step } : undefined;
  };
  for (let round = 0; round < MAX_GROWTH_ROUNDS && living > 0 && wood.length < MAX_WOOD; round++) {
    const pulls = new Map<number, { x: number; y: number; first: number }>();
    for (let i = 0; i < living; i++) {
      const target = alive[i];
      const node = nearest[target];
      const distance = Math.sqrt(squared[target]);
      const pull = pulls.get(node) ?? { x: 0, y: 0, first: target };
      pull.x += (targets[target].x - wood[node].x) / distance;
      pull.y += (targets[target].y - wood[node].y) / distance;
      pulls.set(node, pull);
    }
    const grown = wood.length;
    for (const node of [...pulls.keys()].sort((a, b) => a - b)) {
      const { x, y, first } = pulls.get(node)!;
      const from = wood[node];
      const taken = (point: XY) =>
        children[node].some((child) => Math.hypot(wood[child].x - point.x, wood[child].y - point.y) < step / 4);
      let tip = toward(from, x, y);
      if (tip === undefined || taken(tip)) tip = toward(from, targets[first].x - from.x, targets[first].y - from.y);
      if (tip === undefined || taken(tip)) continue;
      if (children[node].length === 0 && branchOf[node] >= 0) {
        branches[branchOf[node]].push(tip);
        branchOf.push(branchOf[node]);
      } else {
        branchOf.push(branches.push([from, tip]) - 1);
      }
      children[node].push(wood.length);
      add(tip);
    }
    if (wood.length === grown) break;
  }
  return branches.map((points) => polygonPath(points, false));
}

const MAX_SNAPSHOTS = 100;
const MAX_FRONT = 1000;
const MAX_ITERATIONS = 600;
const EDGE_SHARE = 60;

function relax(points: readonly XY[], closed: boolean, edge: number): XY[] {
  const radius = 2 * edge;
  const count = points.length;
  const xs = new Float64Array(count);
  const ys = new Float64Array(count);
  let left = Infinity;
  let top = Infinity;
  let right = -Infinity;
  let bottom = -Infinity;
  for (let i = 0; i < count; i++) {
    const { x, y } = points[i];
    xs[i] = x;
    ys[i] = y;
    if (x < left) left = x;
    if (x > right) right = x;
    if (y < top) top = y;
    if (y > bottom) bottom = y;
  }
  const columns = Math.floor((right - left) / radius) + 3;
  const rows = Math.floor((bottom - top) / radius) + 3;
  const first = new Int32Array(columns * rows).fill(-1);
  const after = new Int32Array(count);
  const cellOf = new Int32Array(count);
  for (let i = 0; i < count; i++) {
    const cell = (Math.floor((ys[i] - top) / radius) + 1) * columns + Math.floor((xs[i] - left) / radius) + 1;
    cellOf[i] = cell;
    after[i] = first[cell];
    first[cell] = i;
  }
  const around = [-columns - 1, -columns, -columns + 1, -1, 0, 1, columns - 1, columns, columns + 1];
  const limit = radius * radius;
  const fastest = edge / 4;
  return points.map((point, index) => {
    if (!closed && (index === 0 || index === count - 1)) return point;
    const px = xs[index];
    const py = ys[index];
    const before = (index + count - 1) % count;
    const next = (index + 1) % count;
    let x = ((xs[before] + xs[next]) / 2 - px) * 0.4;
    let y = ((ys[before] + ys[next]) / 2 - py) * 0.4;
    for (let k = 0; k < 9; k++) {
      for (let other = first[cellOf[index] + around[k]]; other >= 0; other = after[other]) {
        const dx = px - xs[other];
        const dy = py - ys[other];
        const square = dx * dx + dy * dy;
        if (square >= limit || square === 0) continue;
        const distance = Math.sqrt(square);
        const push = ((radius - distance) / distance) * 0.15;
        x += dx * push;
        y += dy * push;
      }
    }
    const size = Math.sqrt(x * x + y * y);
    const slow = size > fastest ? fastest / size : 1;
    return { x: px + x * slow, y: py + y * slow };
  });
}

export function differentialGrowth(options: {
  start: PathInput;
  iterations: number;
  snapshots: number;
  seed?: Seed;
}): PathData[] {
  const { start, iterations, snapshots, seed = 0 } = options;
  requireWhole("differentialGrowth", "iterations", iterations, 0, MAX_ITERATIONS);
  requireWhole("differentialGrowth", "snapshots", snapshots, 1, MAX_SNAPSHOTS);
  const data = typeof start === "string" ? parsePath(start) : start;
  if (data.length !== 1 || !(pathLength(data) > 0)) {
    throw new Error("differentialGrowth: start must be one path with a length above 0");
  }
  const total = pathLength(data);
  const { closed } = data[0];
  const edge = total / EDGE_SHARE;
  let points: XY[] = Array.from({ length: closed ? EDGE_SHARE : EDGE_SHARE + 1 }, (_, index) => {
    const { x, y } = pointAtLength(data, (total * index) / EDGE_SHARE);
    return { x, y };
  });
  const random = createRandom(seed);
  const middle = (at: number): XY => {
    const a = points[at];
    const b = points[(at + 1) % points.length];
    const off = () => (random.next() - 0.5) * edge * 0.1;
    return { x: (a.x + b.x) / 2 + off(), y: (a.y + b.y) / 2 + off() };
  };
  const wanted = Array.from({ length: snapshots }, (_, index) =>
    snapshots === 1 ? iterations : Math.round((iterations * index) / (snapshots - 1)),
  );
  const shots: PathData[] = [];
  for (let round = 0; ; round++) {
    while (wanted[shots.length] === round) shots.push([polygonPath(points, closed)]);
    if (shots.length === snapshots) return shots;
    points = relax(points, closed, edge);
    const edges = closed ? points.length : points.length - 1;
    const chosen = random.int(0, edges - 1);
    const next: XY[] = [];
    let room = MAX_FRONT - points.length;
    points.forEach((point, at) => {
      next.push(point);
      if (at >= edges || room <= 0) return;
      const other = points[(at + 1) % points.length];
      if (at === chosen || Math.hypot(other.x - point.x, other.y - point.y) > 1.5 * edge) {
        next.push(middle(at));
        room--;
      }
    });
    points = next;
  }
}

function hilbertKey(x: number, y: number): number {
  let key = 0;
  for (let size = 32768; size >= 1; size /= 2) {
    const right = (x & size) === 0 ? 0 : 1;
    const up = (y & size) === 0 ? 0 : 1;
    key += size * size * ((3 * right) ^ up);
    if (up === 0) {
      if (right === 1) {
        x = 65535 - x;
        y = 65535 - y;
      }
      [x, y] = [y, x];
    }
  }
  return key;
}

function hilbertOrder(argument: string, points: readonly XY[]): number[] {
  points.forEach((point, index) => requirePoint("formation", `${argument}[${index}]`, point));
  const bounds = points.reduce(
    (b, { x, y }) => ({ left: Math.min(b.left, x), top: Math.min(b.top, y), right: Math.max(b.right, x), bottom: Math.max(b.bottom, y) }),
    { left: Infinity, top: Infinity, right: -Infinity, bottom: -Infinity },
  );
  const scale = 65535 / (Math.max(bounds.right - bounds.left, bounds.bottom - bounds.top) || 1);
  const keys = points.map(({ x, y }) => hilbertKey(Math.round((x - bounds.left) * scale), Math.round((y - bounds.top) * scale)));
  return points.map((_, index) => index).sort((a, b) => keys[a] - keys[b] || a - b);
}

export function formation(from: readonly XY[], to: readonly XY[]): number[] {
  if (from.length !== to.length) {
    throw new Error(`formation: from and to must have the same length, got ${from.length} and ${to.length}`);
  }
  if (from.length > MAX_PLACES) throw new Error(`formation: points must be at most ${MAX_PLACES}, got ${from.length}`);
  const targets = hilbertOrder("to", to);
  const result = new Array<number>(from.length);
  hilbertOrder("from", from).forEach((index, rank) => {
    result[index] = targets[rank];
  });
  return result;
}

const EASE_SAMPLES = 1024;
const EASE_CURVE_STEPS = 256;

export function easeFromPath(d: string): EasingFunction {
  const path = parsePath(d);
  if (path.length !== 1) throw new Error(`easeFromPath: d must be one unbroken line, got ${path.length}`);
  const points: XY[] = [{ x: path[0].x, y: path[0].y }];
  for (const [x1, y1, x2, y2, x, y] of path[0].curves) {
    const start = points[points.length - 1];
    for (let step = 1; step <= EASE_CURVE_STEPS; step++) {
      const t = step / EASE_CURVE_STEPS;
      const u = 1 - t;
      const [a, b, c, e] = [u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t];
      points.push({ x: a * start.x + b * x1 + c * x2 + e * x, y: a * start.y + b * y1 + c * y2 + e * y });
    }
  }
  const first = points[0];
  const last = points[points.length - 1];
  const width = last.x - first.x;
  const height = last.y - first.y;
  if (!(width > 0) || height === 0) {
    throw new Error("easeFromPath: d must end right of its start and at another height");
  }
  if (points.some((point, index) => index > 0 && point.x < points[index - 1].x - width * 1e-9)) {
    throw new Error("easeFromPath: d must not go back in x");
  }
  let after = 1;
  const table = Array.from({ length: EASE_SAMPLES }, (_, index) => {
    const x = first.x + (width * index) / (EASE_SAMPLES - 1);
    while (after < points.length - 1 && points[after].x < x) after++;
    const low = points[after - 1];
    const high = points[after];
    const share = high.x > low.x ? Math.min(1, Math.max(0, (x - low.x) / (high.x - low.x))) : 1;
    return (low.y + (high.y - low.y) * share - first.y) / height;
  });
  table[0] = 0;
  table[EASE_SAMPLES - 1] = 1;
  return (progress) => {
    const at = Math.min(1, Math.max(0, progress)) * (EASE_SAMPLES - 1);
    const index = Math.min(EASE_SAMPLES - 2, Math.floor(at));
    return table[index] + (table[index + 1] - table[index]) * (at - index);
  };
}

export function bounceEase(options: { bounces?: number; decay?: number } = {}): EasingFunction {
  const { bounces = 3, decay = 0.25 } = options;
  requireWhole("bounceEase", "bounces", bounces, 0, 20);
  if (!(decay > 0 && decay < 1)) {
    throw new Error(`bounceEase: decay must be above 0 and below 1, got ${shownNumber(decay)}`);
  }
  const hops = Array.from({ length: bounces }, (_, index) => {
    const height = decay ** (index + 1);
    return { height, length: 2 * Math.sqrt(height) };
  });
  const whole = hops.reduce((sum, hop) => sum + hop.length, 1);
  return (progress) => {
    if (progress >= 1) return 1;
    let at = Math.max(0, progress) * whole;
    if (at <= 1) return at * at;
    at -= 1;
    for (const { height, length } of hops) {
      if (at <= length) return 1 - height * (1 - ((2 * at) / length - 1) ** 2);
      at -= length;
    }
    return 1;
  };
}

export function inertia(options: { frame: number; fps: number; from?: number; velocity: number; friction?: number }): number {
  const { frame, fps, from = 0, velocity, friction = 4 } = options;
  requireFinite("inertia", "frame", frame);
  requirePositive("inertia", "fps", fps);
  requireFinite("inertia", "from", from);
  requireFinite("inertia", "velocity", velocity);
  requireNotNegative("inertia", "friction", friction);
  return from + drift(velocity, 0, friction, Math.max(0, frame) / fps);
}
