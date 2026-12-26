import type { CanvasRenderingContext2D } from "nsh";

import { pathLength, pointAtLength, tangentAtLength, type PathData, type PathPoint } from "./path";

export type StrokeSample = PathPoint & { readonly at: number; readonly half: number };

const SAMPLE_STEP = 2;
const SEAM = 1e-6;

export type StrokeLine = { readonly closed: boolean; readonly samples: readonly StrokeSample[] };

export function ribbonOf(data: PathData, halfAt: (distance: number, length: number) => number): StrokeLine[] {
  const lines: StrokeLine[] = [];
  let before = 0;
  for (const sub of data) {
    const length = pathLength([sub]);
    if (length === 0) continue;
    const line: StrokeSample[] = [];
    let start: PathPoint = sub;
    let walked = 0;
    const push = (point: PathPoint, distance: number) =>
      line.push({ x: point.x, y: point.y, at: before + distance, half: halfAt(distance, length) });
    for (const curve of sub.curves) {
      const piece: PathData = [{ x: start.x, y: start.y, curves: [curve], closed: false }];
      const size = pathLength(piece);
      const steps = Math.max(1, Math.ceil(size / SAMPLE_STEP));
      if (line.length === 0) push(start, 0);
      for (let i = 1; i <= steps; i++) push(pointAtLength(piece, (size * i) / steps), walked + (size * i) / steps);
      walked += size;
      start = { x: curve[4], y: curve[5] };
    }
    lines.push({ closed: sub.closed, samples: line });
    before += length;
  }
  return lines;
}

function between(a: StrokeSample, b: StrokeSample, at: number): StrokeSample {
  const t = b.at > a.at ? (at - a.at) / (b.at - a.at) : 0;
  return { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t, at, half: a.half + (b.half - a.half) * t };
}

type Point = readonly [number, number];
type Cap = "butt" | "round" | "square";

const SHARP = Math.PI / 9;
const COS_SHARP = Math.cos(SHARP);
const ARC_STEP = Math.PI / 12;

function fan(out: Point[], center: StrokeSample, start: number, sweep: number): void {
  const steps = Math.max(1, Math.ceil(Math.abs(sweep) / ARC_STEP));
  for (let i = 0; i <= steps; i++) {
    const angle = start + (sweep * i) / steps;
    out.push([center.x + center.half * Math.cos(angle), center.y + center.half * Math.sin(angle)]);
  }
}

function capOf(out: Point[], end: StrokeSample, tx: number, ty: number, cap: Cap): void {
  if (cap === "round") fan(out, end, Math.atan2(ty, tx) + Math.PI / 2, -Math.PI);
  if (cap !== "square") return;
  const dx = tx * end.half;
  const dy = ty * end.half;
  out.push([end.x + dx - dy, end.y + dy + dx], [end.x + dx + dy, end.y + dy - dx]);
}

function sideOf(
  points: readonly StrokeSample[],
  txs: readonly number[],
  tys: readonly number[],
  side: 1 | -1,
  out: Point[],
): void {
  const count = txs.length;
  const pushOffset = (point: StrokeSample, tx: number, ty: number) =>
    out.push([point.x - ty * point.half * side, point.y + tx * point.half * side]);
  pushOffset(points[0], txs[0], tys[0]);
  for (let i = 1; i < count; i++) {
    const point = points[i];
    const tx0 = txs[i - 1];
    const ty0 = tys[i - 1];
    const tx1 = txs[i];
    const ty1 = tys[i];
    const dot = tx0 * tx1 + ty0 * ty1;
    if (dot >= COS_SHARP) {
      const bx = tx0 + tx1;
      const by = ty0 + ty1;
      const inv = 1 / Math.hypot(bx, by);
      pushOffset(point, bx * inv, by * inv);
      continue;
    }
    const cross = tx0 * ty1 - ty0 * tx1;
    const turn = Math.atan2(cross, dot);
    if (side * turn < 0) {
      fan(out, point, Math.atan2(ty0, tx0) + (side * Math.PI) / 2, turn);
    } else {
      pushOffset(point, tx0, ty0);
      out.push([point.x, point.y]);
      pushOffset(point, tx1, ty1);
    }
  }
  pushOffset(points[count], txs[count - 1], tys[count - 1]);
}

function visible(line: readonly StrokeSample[], from: number, to: number): StrokeSample[] {
  const points: StrokeSample[] = [];
  const keep = (sample: StrokeSample) => {
    const last = points[points.length - 1];
    if (last === undefined || Math.hypot(sample.x - last.x, sample.y - last.y) > 1e-9) points.push(sample);
  };
  for (let i = 1; i < line.length; i++) {
    const a = line[i - 1];
    const b = line[i];
    const low = Math.max(from, a.at);
    const high = Math.min(to, b.at);
    if (high <= low) continue;
    keep(between(a, b, low));
    keep(between(a, b, high));
  }
  return points;
}

export function emitRibbon(
  cx: CanvasRenderingContext2D,
  lines: readonly StrokeLine[],
  from: number,
  to: number,
  cap: Cap,
): void {
  for (const { closed, samples } of lines) {
    const points = visible(samples, from, to);
    if (points.length < 2) continue;
    const loop = closed && from <= samples[0].at + SEAM && to >= samples[samples.length - 1].at - SEAM;
    if (loop) points.push(points[1]);
    const ends = loop ? "butt" : cap;
    const segCount = points.length - 1;
    const txs = new Array<number>(segCount);
    const tys = new Array<number>(segCount);
    for (let i = 0; i < segCount; i++) {
      const dx = points[i + 1].x - points[i].x;
      const dy = points[i + 1].y - points[i].y;
      const inv = 1 / Math.hypot(dx, dy);
      txs[i] = dx * inv;
      tys[i] = dy * inv;
    }
    const outline: Point[] = [];
    sideOf(points, txs, tys, 1, outline);
    capOf(outline, points[segCount], txs[segCount - 1], tys[segCount - 1], ends);
    const other: Point[] = [];
    sideOf(points, txs, tys, -1, other);
    for (let i = other.length - 1; i >= 0; i--) outline.push(other[i]);
    capOf(outline, points[0], -txs[0], -tys[0], ends);
    for (let i = 0; i < outline.length; i++) {
      const [x, y] = outline[i];
      if (i === 0) cx.moveTo(x, y);
      else cx.lineTo(x, y);
    }
    cx.closePath();
  }
}

export function headLength(strokeWidth: number): number {
  return Math.max(12, 4 * strokeWidth);
}

export function emitArrowHead(
  cx: CanvasRenderingContext2D,
  data: PathData,
  distance: number,
  facing: 1 | -1,
  length: number,
): void {
  const tip = pointAtLength(data, distance);
  const tangent = tangentAtLength(data, distance);
  const dx = tangent.dx * facing;
  const dy = tangent.dy * facing;
  const baseX = tip.x - dx * length;
  const baseY = tip.y - dy * length;
  cx.moveTo(tip.x, tip.y);
  cx.lineTo(baseX - (dy * length) / 2, baseY + (dx * length) / 2);
  cx.lineTo(baseX + (dy * length) / 2, baseY - (dx * length) / 2);
  cx.closePath();
}
