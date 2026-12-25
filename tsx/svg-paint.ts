import type { CanvasRenderingContext2D } from "nsh";

import { inverse, keepsCircles, mapped, multiply } from "./affine";
import { fadedColor } from "./color-parse";
import { pathBounds, pathLength, subpath, transformPath, type AffineMatrix, type PathData, type PathPoint } from "./path";
import type { SvgGradient, SvgShape, SvgStop } from "./svg";

type Gradient = ReturnType<CanvasRenderingContext2D["createLinearGradient"]>;

const FILL_FROM = 0.75;
const MAX_REPEATS = 64;
const REACHED = 1e-9;

export function fadeIn(progress: number, from: number): number {
  return Math.min(1, Math.max(0, (progress - from) / (1 - from)));
}

export function fillAlpha(progress: number, stroke: string): number {
  return fadeIn(progress, stroke === "none" ? 0 : FILL_FROM);
}

export function emitPath(cx: CanvasRenderingContext2D, data: PathData): void {
  for (const sub of data) {
    cx.moveTo(sub.x, sub.y);
    for (const curve of sub.curves) cx.bezierCurveTo(curve[0], curve[1], curve[2], curve[3], curve[4], curve[5]);
    if (sub.closed) cx.closePath();
  }
}

export function mapShape(shape: SvgShape, matrix: AffineMatrix, scale: number): SvgShape {
  const mapGradient = (gradient: SvgGradient): SvgGradient => ({ ...gradient, matrix: multiply(matrix, gradient.matrix) });
  return {
    ...shape,
    data: transformPath(shape.data, matrix),
    ...(shape.fillGradient === undefined ? {} : { fillGradient: mapGradient(shape.fillGradient) }),
    ...(shape.strokeGradient === undefined ? {} : { strokeGradient: mapGradient(shape.strokeGradient) }),
    strokeWidth: shape.strokeWidth * scale,
    dash: shape.dash.map((length) => length * scale),
    dashOffset: shape.dashOffset * scale,
    clips: shape.clips.map((clip) => ({ data: transformPath(clip.data, matrix), rule: clip.rule })),
    ...(shape.markers === undefined
      ? {}
      : { markers: shape.markers.map(({ at, shapes }) => ({ at, shapes: shapes.map((own) => mapShape(own, matrix, scale)) })) }),
  };
}

export function paintShape(cx: CanvasRenderingContext2D, shape: SvgShape, progress: number): void {
  if (progress <= 0) return;
  cx.save();
  for (const clip of shape.clips) {
    cx.beginPath();
    emitPath(cx, clip.data);
    cx.clip(clip.rule);
  }
  const alpha = fillAlpha(progress, shape.stroke) * shape.fillOpacity;
  if (shape.fill !== "none" && alpha > 0) {
    cx.save();
    cx.globalAlpha = alpha;
    cx.beginPath();
    emitPath(cx, shape.data);
    const gradient = shape.fillGradient;
    if (gradient !== undefined && gradient.kind === "radial" && !keepsCircles(gradient.matrix)) {
      const [a, b, c, d, e, f] = gradient.matrix;
      cx.transform(a, b, c, d, e, f);
      cx.fillStyle = radialInk(cx, spreadOut(gradient, shape.data), [1, 0, 0, 1, 0, 0]);
    } else {
      cx.fillStyle = gradient === undefined ? shape.fill : inkOf(cx, gradient, shape.data);
    }
    cx.fill(shape.fillRule);
    cx.restore();
  }
  if (shape.stroke !== "none" && shape.strokeWidth > 0 && shape.strokeOpacity > 0) {
    const drawn = progress >= 1 ? shape.data : subpath(shape.data, 0, progress * pathLength(shape.data));
    cx.globalAlpha = shape.strokeOpacity;
    cx.strokeStyle = shape.strokeGradient === undefined ? shape.stroke : inkOf(cx, shape.strokeGradient, shape.data);
    cx.lineWidth = shape.strokeWidth;
    cx.lineCap = shape.cap;
    cx.lineJoin = shape.join;
    cx.miterLimit = shape.miterLimit;
    cx.setLineDash([...shape.dash]);
    cx.lineDashOffset = shape.dashOffset;
    cx.beginPath();
    emitPath(cx, drawn);
    cx.stroke();
  }
  cx.restore();
  for (const marker of shape.markers ?? []) {
    if (progress >= marker.at - REACHED) for (const own of marker.shapes) paintShape(cx, own, 1);
  }
}

function inkOf(cx: CanvasRenderingContext2D, gradient: SvgGradient, data: PathData): Gradient {
  const spread = spreadOut(gradient, data);
  return spread.kind === "linear" ? linearInk(cx, spread) : radialInk(cx, spread, spread.matrix);
}

function withStops(ink: Gradient, stops: readonly SvgStop[]): Gradient {
  for (const stop of stops) ink.addColorStop(stop.offset, fadedColor(stop.color, stop.opacity));
  return ink;
}

function linearInk(cx: CanvasRenderingContext2D, { from, to, matrix, stops }: SvgGradient): Gradient {
  const start = mapped(matrix, from.x, from.y);
  const end = mapped(matrix, to.x, to.y);
  const beside = mapped(matrix, from.x - (to.y - from.y), from.y + (to.x - from.x));
  const normal = { x: beside.y - start.y, y: start.x - beside.x };
  const size = normal.x * normal.x + normal.y * normal.y;
  const reach = size === 0 ? 0 : ((end.x - start.x) * normal.x + (end.y - start.y) * normal.y) / size;
  return withStops(cx.createLinearGradient(start.x, start.y, start.x + normal.x * reach, start.y + normal.y * reach), stops);
}

function radialInk(cx: CanvasRenderingContext2D, { from, to, stops }: SvgGradient, matrix: AffineMatrix): Gradient {
  const scale = Math.hypot(matrix[0], matrix[1]);
  const inner = mapped(matrix, from.x, from.y);
  const outer = mapped(matrix, to.x, to.y);
  return withStops(cx.createRadialGradient(inner.x, inner.y, from.r * scale, outer.x, outer.y, to.r * scale), stops);
}

function spreadOut(gradient: SvgGradient, data: PathData): SvgGradient {
  const back = inverse(gradient.matrix);
  if (gradient.spread === "pad" || back === null) return gradient;
  const box = pathBounds(data);
  const corners = [
    mapped(back, box.x, box.y),
    mapped(back, box.x + box.width, box.y),
    mapped(back, box.x, box.y + box.height),
    mapped(back, box.x + box.width, box.y + box.height),
  ];
  const [first, last] = gradient.kind === "linear" ? linearPeriods(gradient, corners) : [0, radialPeriods(gradient, corners)];
  const { from, to } = gradient;
  const at = (period: number) => ({
    x: from.x + (to.x - from.x) * period,
    y: from.y + (to.y - from.y) * period,
    r: from.r + (to.r - from.r) * period,
  });
  const stops: SvgStop[] = [];
  for (let period = first; period < last; period++) {
    const mirrored = gradient.spread === "reflect" && period % 2 !== 0;
    const ordered = mirrored
      ? [...gradient.stops].reverse().map((stop) => ({ ...stop, offset: 1 - stop.offset }))
      : padded(gradient.stops);
    for (const stop of mirrored ? padded(ordered) : ordered) {
      stops.push({ ...stop, offset: (period - first + stop.offset) / (last - first) });
    }
  }
  return { ...gradient, from: at(first), to: at(last), stops, spread: "pad" };
}

function padded(stops: readonly SvgStop[]): SvgStop[] {
  return [{ ...stops[0], offset: 0 }, ...stops, { ...stops[stops.length - 1], offset: 1 }];
}

function linearPeriods({ from, to }: SvgGradient, corners: readonly PathPoint[]): [number, number] {
  const [dx, dy] = [to.x - from.x, to.y - from.y];
  const along = corners.map((corner) => ((corner.x - from.x) * dx + (corner.y - from.y) * dy) / (dx * dx + dy * dy));
  const first = Math.floor(Math.min(...along));
  return [first, Math.min(first + MAX_REPEATS, Math.max(first + 1, Math.ceil(Math.max(...along))))];
}

function radialPeriods({ from, to }: SvgGradient, corners: readonly PathPoint[]): number {
  for (let count = 1; count < MAX_REPEATS; count++) {
    const x = from.x + (to.x - from.x) * count;
    const y = from.y + (to.y - from.y) * count;
    const radius = from.r + (to.r - from.r) * count;
    if (corners.every((corner) => Math.hypot(corner.x - x, corner.y - y) <= radius)) return count;
  }
  return MAX_REPEATS;
}
