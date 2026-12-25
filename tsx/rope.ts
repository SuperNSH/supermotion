import { shownNumber } from "./math";
import type { Vec2, Vec3 } from "./three";

export type RopeSwing = { amplitude: number; frequency: number; time: number; decay?: number };

export type CatenaryOptions = { length: number; segments: number; swing?: RopeSwing };

const SEGMENT_LIMIT = 10000;
const BISECTIONS = 64;
const SHAPE_LIMIT = 32;
const UPRIGHT = 1e-9;

function finite(name: string, value: number): number {
  if (!Number.isFinite(value)) throw new Error(`catenary: ${name} must be a finite number, got ${shownNumber(value)}`);
  return value;
}

function end(name: string, point: readonly number[]): void {
  if (!Array.isArray(point) || point.length < 2 || point.length > 3 || !point.every(Number.isFinite)) {
    const shown = Array.isArray(point) ? `[${point.join(", ")}]` : String(point);
    throw new Error(`catenary: ${name} must be 2 or 3 finite numbers, got ${shown}`);
  }
}

function shape(ratio: number): number {
  let low = 0;
  let high = SHAPE_LIMIT;
  for (let step = 0; step < BISECTIONS; step++) {
    const middle = (low + high) / 2;
    if (Math.sinh(middle) / middle < ratio) low = middle;
    else high = middle;
  }
  return (low + high) / 2;
}

function hang(span: number, rise: number, length: number): (distance: number) => [number, number] {
  if (span <= length * UPRIGHT) {
    const drop = (length - rise) / 2;
    return (distance) => [distance / length, distance <= drop ? -distance : distance - 2 * drop];
  }
  const half = shape(Math.sqrt((length - rise) * (length + rise)) / span);
  const scale = span / (2 * half);
  const lowest = span / 2 - scale * Math.atanh(rise / length);
  const startSlope = Math.sinh(-lowest / scale);
  const startHeight = Math.cosh(-lowest / scale);
  return (distance) => {
    const along = lowest + scale * Math.asinh(distance / scale + startSlope);
    return [along / span, scale * (Math.cosh((along - lowest) / scale) - startHeight)];
  };
}

export function catenary(a: Vec2, b: Vec2, options: CatenaryOptions): Vec2[];
export function catenary(a: Vec3, b: Vec3, options: CatenaryOptions): Vec3[];
export function catenary(a: number[], b: number[], options: CatenaryOptions): number[][] {
  end("a", a);
  end("b", b);
  if (a.length !== b.length) throw new Error(`catenary: a has ${a.length} numbers and b has ${b.length}`);
  const { length, segments, swing } = options;
  if (!(finite("length", length) > 0)) throw new Error(`catenary: length must be above 0, got ${length}`);
  if (!Number.isInteger(segments) || segments < 1 || segments > SEGMENT_LIMIT) {
    throw new Error(`catenary: segments must be a whole number from 1 to ${SEGMENT_LIMIT}, got ${shownNumber(segments)}`);
  }
  const solid = a.length === 3;
  const up = solid ? 1 : -1;
  const delta = b.map((value, axis) => value - a[axis]);
  const span = solid ? Math.hypot(delta[0], delta[2]) : Math.abs(delta[0]);
  const curve = length > Math.hypot(...delta) ? hang(span, up * delta[1], length) : null;

  let sway = 0;
  if (swing !== undefined) {
    const time = Math.max(0, finite("swing.time", swing.time));
    const decay = finite("swing.decay", swing.decay ?? 0);
    const turns = finite("swing.frequency", swing.frequency) * time;
    sway = finite("swing.amplitude", swing.amplitude) * Math.exp(-decay * time) * Math.sin(2 * Math.PI * turns);
  }
  const across = !solid ? [1, 0] : span > length * UPRIGHT ? [-delta[2] / span, 0, delta[0] / span] : [0, 0, 1];

  return Array.from({ length: segments + 1 }, (_, index) => {
    if (index === 0) return a.slice();
    if (index === segments) return b.slice();
    const part = index / segments;
    let point: number[];
    if (curve === null) {
      point = a.map((value, axis) => value + delta[axis] * part);
    } else {
      const [along, rise] = curve(length * part);
      point = a.map((value, axis) => value + (axis === 1 ? up * rise : delta[axis] * along));
    }
    const offset = sway * Math.sin(Math.PI * part);
    return point.map((value, axis) => value + across[axis] * offset);
  });
}

export function ropePath(points: readonly Vec2[]): string {
  if (points.length < 2) throw new Error(`ropePath: needs 2 or more points, got ${points.length}`);
  return points.map(([x, y], index) => `${index === 0 ? "M" : "L"} ${x} ${y}`).join(" ");
}
