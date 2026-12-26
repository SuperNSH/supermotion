import { shownNumber } from "./math";
import { createRandom } from "./noise";
import type { Vec2 } from "./three";

export type ShatterOptions = { width: number; height: number; pieces: number; seed: number | string; impact?: Vec2 };

export type ShatterPiece = { center: Vec2; points: Vec2[]; outline: Vec2[]; clipPath: string };

const PIECE_LIMIT = 1000;
const SPACING = 0.15;
const CROWDING = 0.98;
const TRIES = 32;
const SAME = 1e-9;

function side(name: string, value: number): number {
  if (!(Number.isFinite(value) && value > 0)) {
    throw new Error(`shatter: ${name} must be above 0, got ${shownNumber(value)}`);
  }
  return value;
}

function seeds({ width, height, pieces, seed, impact }: ShatterOptions): Vec2[] {
  const random = createRandom(seed);
  const spacing = Math.sqrt((width * height) / pieces) * SPACING;
  const found: Vec2[] = [];
  for (let tries = 1; found.length < pieces; tries++) {
    let x = random.next() * width;
    let y = random.next() * height;
    let gap = spacing;
    if (impact !== undefined) {
      const reach = 1 - CROWDING + CROWDING * random.next();
      x = impact[0] + (x - impact[0]) * reach;
      y = impact[1] + (y - impact[1]) * reach;
      gap *= reach;
    }
    const least = tries < TRIES ? gap : Math.max(width, height) * SAME;
    if (found.every(([px, py]) => (px - x) * (px - x) + (py - y) * (py - y) > least * least)) {
      found.push([x, y]);
      tries = 0;
    }
  }
  return found;
}

function cut(ring: Vec2[], [ax, ay]: Vec2, [bx, by]: Vec2, near: number): Vec2[] {
  const mx = (ax + bx) / 2;
  const my = (ay + by) / 2;
  const nx = bx - ax;
  const ny = by - ay;
  const kept: Vec2[] = [];
  const len = ring.length;
  for (let index = 0; index < len; index++) {
    const from = ring[index];
    const to = ring[(index + 1) % len];
    const start = (from[0] - mx) * nx + (from[1] - my) * ny;
    const end = (to[0] - mx) * nx + (to[1] - my) * ny;
    if (start <= 0) {
      const last = kept[kept.length - 1];
      if (last === undefined || Math.abs(last[0] - from[0]) > near || Math.abs(last[1] - from[1]) > near) {
        kept.push(from);
      }
    }
    if (start < 0 !== end < 0 && start !== 0 && end !== 0) {
      const part = start / (start - end);
      const px = from[0] + (to[0] - from[0]) * part;
      const py = from[1] + (to[1] - from[1]) * part;
      const last = kept[kept.length - 1];
      if (last === undefined || Math.abs(last[0] - px) > near || Math.abs(last[1] - py) > near) {
        kept.push([px, py]);
      }
    }
  }
  const first = kept[0];
  const last = kept[kept.length - 1];
  if (kept.length > 1 && Math.abs(first[0] - last[0]) <= near && Math.abs(first[1] - last[1]) <= near) kept.pop();
  return kept;
}

function centroid(ring: Vec2[]): Vec2 {
  const [ox, oy] = ring[0];
  let area = 0;
  let x = 0;
  let y = 0;
  for (let index = 1; index + 1 < ring.length; index++) {
    const [ax, ay] = ring[index];
    const [bx, by] = ring[index + 1];
    const part = (ax - ox) * (by - oy) - (ay - oy) * (bx - ox);
    area += part;
    x += part * (ox + ax + bx);
    y += part * (oy + ay + by);
  }
  return [x / (3 * area), y / (3 * area)];
}

const pixels = (value: number) => `${+value.toFixed(4)}px`;

export function shatter(options: ShatterOptions): ShatterPiece[] {
  const width = side("width", options.width);
  const height = side("height", options.height);
  const { pieces, impact } = options;
  if (!Number.isInteger(pieces) || pieces < 1 || pieces > PIECE_LIMIT) {
    throw new Error(`shatter: pieces must be a whole number from 1 to ${PIECE_LIMIT}, got ${shownNumber(pieces)}`);
  }
  if (impact !== undefined && !(impact[0] >= 0 && impact[0] <= width && impact[1] >= 0 && impact[1] <= height)) {
    throw new Error(`shatter: impact must be a point on the card, got [${impact.join(", ")}]`);
  }
  const near = Math.max(width, height) * SAME;
  const all = seeds(options);
  return all.map((seed) => {
    let points: Vec2[] = [
      [0, 0],
      [0, height],
      [width, height],
      [width, 0],
    ];
    for (const other of all) {
      if (other !== seed) points = cut(points, seed, other, near);
    }
    const center = centroid(points);
    return {
      center,
      points,
      outline: points.map(([x, y]): Vec2 => [x - center[0], center[1] - y]),
      clipPath: `polygon(${points.map(([x, y]) => `${pixels(x)} ${pixels(y)}`).join(", ")})`,
    };
  });
}
