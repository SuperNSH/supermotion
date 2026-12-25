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
const ARC_STEP = Math.PI / 12;

function fan(out: Point[], center: StrokeSample, start: number, sweep: number): void {
  const steps = Math.max(1, Math.ceil(Math.abs(sweep) / ARC_STEP));
  for (let i = 0; i <= steps; i++) {
    const angle = start + (sweep * i) / steps;
    out.push([center.x + center.half * Math.cos(angle), center.y + center.half * Math.sin(angle)]);
  }
}

function capOf(out: Point[], end: StrokeSample, heading: number, cap: Cap): void {
  if (cap === "round") fan(out, end, heading + Math.PI / 2, -Math.PI);
  if (cap !== "square") return;
  const dx = Math.cos(heading) * end.half;
  const dy = Math.sin(heading) * end.half;
  out.push([end.x + dx - dy, end.y + dy + dx], [end.x + dx + dy, end.y + dy - dx]);
}

function sideOf(points: readonly StrokeSample[], headings: readonly number[], side: 1 | -1): Point[] {
  const out: Point[] = [];
  const offset = (point: StrokeSample, heading: number) =>
    out.push([point.x - Math.sin(heading) * point.half * side, point.y + Math.cos(heading) * point.half * side]);
  offset(points[0], headings[0]);
  for (let i = 1; i < headings.length; i++) {
    const point = points[i];
    const turn = Math.atan2(Math.sin(headings[i] - headings[i - 1]), Math.cos(headings[i] - headings[i - 1]));
    if (Math.abs(turn) <= SHARP) {
      offset(point, headings[i - 1] + turn / 2);
    } else if (side * turn < 0) {
      fan(out, point, headings[i - 1] + (side * Math.PI) / 2, turn);
    } else {
      offset(point, headings[i - 1]);
      out.push([point.x, point.y]);
      offset(point, headings[i]);
    }
  }
  offset(points[points.length - 1], headings[headings.length - 1]);
  return out;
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
    const headings = points.slice(1).map((point, i) => Math.atan2(point.y - points[i].y, point.x - points[i].x));
    const outline = sideOf(points, headings, 1);
    capOf(outline, points[points.length - 1], headings[headings.length - 1], ends);
    outline.push(...sideOf(points, headings, -1).reverse());
    capOf(outline, points[0], headings[0] + Math.PI, ends);
    outline.forEach(([x, y], i) => (i === 0 ? cx.moveTo(x, y) : cx.lineTo(x, y)));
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
