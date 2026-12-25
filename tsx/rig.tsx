import type { JSX, ViewStyle } from "nsh";

import { Path, type ShapePoint } from "./shapes";

export type LimbBend = 1 | -1;
export type TwoBone = { joint: ShapePoint; end: ShapePoint; angles: [number, number] };

export type LimbProps = {
  root: ShapePoint | (() => ShapePoint);
  target: ShapePoint | (() => ShapePoint);
  lengths: readonly [number, number];
  bend?: LimbBend;
  width?: number;
  taper?: number;
  color?: string;
  style?: ViewStyle;
};

const HOSE_STEPS = 24;

function point(component: string, name: string, value: ShapePoint): ShapePoint {
  if (!Array.isArray(value) || value.length !== 2 || !value.every(Number.isFinite)) {
    throw new Error(`${component}: ${name} must be [x, y], got ${JSON.stringify(value)}`);
  }
  return value;
}

function above(component: string, name: string, value: number): number {
  if (!(Number.isFinite(value) && value > 0)) throw new Error(`${component}: ${name} must be above 0, got ${value}`);
  return value;
}

function side(component: string, bend: LimbBend): LimbBend {
  if (bend !== 1 && bend !== -1) throw new Error(`${component}: bend must be 1 or -1, got ${bend}`);
  return bend;
}

export function twoBone(root: ShapePoint, target: ShapePoint, upper: number, lower: number, bend: LimbBend = 1): TwoBone {
  const [x, y] = point("twoBone", "root", root);
  const [tx, ty] = point("twoBone", "target", target);
  const a = above("twoBone", "upper", upper);
  const b = above("twoBone", "lower", lower);
  const turn = side("twoBone", bend);
  const far = Math.sqrt((tx - x) ** 2 + (ty - y) ** 2);
  const ux = far === 0 ? 1 : (tx - x) / far;
  const uy = far === 0 ? 0 : (ty - y) / far;
  const reach = Math.min(a + b, Math.max(Math.abs(a - b), far));
  const along = reach === 0 ? 0 : (a * a - b * b + reach * reach) / (2 * reach);
  const across = turn * Math.sqrt(Math.max(0, a * a - along * along));
  const jx = x + ux * along - uy * across;
  const jy = y + uy * along + ux * across;
  const end: ShapePoint = [x + ux * reach, y + uy * reach];
  const degrees = (dx: number, dy: number) => (Math.atan2(dy, dx) * 180) / Math.PI;
  return { joint: [jx, jy], end, angles: [degrees(jx - x, jy - y), degrees(end[0] - jx, end[1] - jy)] };
}

function hose(root: ShapePoint, joint: ShapePoint, end: ShapePoint, width: number, taper: number): string {
  const control = [2 * joint[0] - (root[0] + end[0]) / 2, 2 * joint[1] - (root[1] + end[1]) / 2];
  const samples = Array.from({ length: HOSE_STEPS + 1 }, (_, index) => {
    const t = index / HOSE_STEPS;
    const at = (axis: 0 | 1) => (1 - t) ** 2 * root[axis] + 2 * t * (1 - t) * control[axis]! + t * t * end[axis];
    return { x: at(0), y: at(1), r: (width / 2) * (1 - taper * t) };
  });
  const parts: string[] = [];
  samples.forEach(({ x, y, r }, index) => {
    if (r > 0) parts.push(`M${x + r} ${y}A${r} ${r} 0 1 0 ${x - r} ${y}A${r} ${r} 0 1 0 ${x + r} ${y}Z`);
    const next = samples[index + 1];
    if (next === undefined) return;
    const length = Math.sqrt((next.x - x) ** 2 + (next.y - y) ** 2);
    if (length === 0) return;
    const nx = -(next.y - y) / length;
    const ny = (next.x - x) / length;
    parts.push(
      `M${x + nx * r} ${y + ny * r}L${next.x + nx * next.r} ${next.y + ny * next.r}` +
        `L${next.x - nx * next.r} ${next.y - ny * next.r}L${x - nx * r} ${y - ny * r}Z`,
    );
  });
  return parts.join("");
}

export function Limb(props: LimbProps): JSX.Element {
  const shape = (): string => {
    const taper = props.taper ?? 0;
    if (!(taper >= 0 && taper <= 1)) throw new Error(`Limb: taper must be within 0..1, got ${taper}`);
    const width = above("Limb", "width", props.width ?? 24);
    const root = point("Limb", "root", typeof props.root === "function" ? props.root() : props.root);
    const target = point("Limb", "target", typeof props.target === "function" ? props.target() : props.target);
    const [upper, lower] = props.lengths;
    const { joint, end } = twoBone(
      root,
      target,
      above("Limb", "lengths[0]", upper),
      above("Limb", "lengths[1]", lower),
      side("Limb", props.bend ?? 1),
    );
    return hose(root, joint, end, width, taper);
  };
  shape();
  return <Path d={shape} fill={props.color ?? "#ffffff"} style={props.style} />;
}
