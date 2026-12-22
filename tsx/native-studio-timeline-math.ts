import { clamp } from "./native-studio-model";
import { timecode } from "./playback";

export type TimelineView = { start: number; span: number };
export type TimeFormat = "timecode" | "frames" | "seconds";
type RulerTicks = { labels: number[]; minors: number[]; step: number };

const SNAP_PX = 8;
const LABEL_GAP_PX = 76;
const MINOR_GAP_PX = 7;
const MAX_FRAME_PX = 48;
const MIN_SPAN = 4;
const MAX_TICKS = 600;

export function clipX(frame: number, laneWidth: number, view: TimelineView): number {
  return laneWidth > 0 && view.span > 0 ? ((frame - view.start) / view.span) * laneWidth : 0;
}

export function frameAtX(x: number, laneWidth: number, view: TimelineView): number {
  return laneWidth > 0 ? view.start + (x / laneWidth) * view.span : view.start;
}

export function framePx(laneWidth: number, view: TimelineView): number {
  return view.span > 0 ? laneWidth / view.span : 0;
}

export function fitView(duration: number): TimelineView {
  return { start: 0, span: Math.max(1, duration) };
}

function smallestSpan(duration: number, laneWidth: number): number {
  return Math.min(Math.max(1, duration), Math.max(MIN_SPAN, laneWidth / MAX_FRAME_PX));
}

export function heldView(view: TimelineView, duration: number, laneWidth: number): TimelineView {
  const total = Math.max(1, duration);
  const span = clamp(view.span, smallestSpan(total, laneWidth), total);
  return { start: clamp(view.start, 0, total - span), span };
}

export function zoomValue(view: TimelineView, duration: number, laneWidth: number): number {
  const total = Math.max(1, duration);
  const least = smallestSpan(total, laneWidth);
  return view.span >= total || least >= total ? 0 : clamp(Math.log(view.span / total) / Math.log(least / total), 0, 1);
}

export function spanAt(value: number, duration: number, laneWidth: number): number {
  const total = Math.max(1, duration);
  return total * (smallestSpan(total, laneWidth) / total) ** clamp(value, 0, 1);
}

export function zoomAround(view: TimelineView, span: number, frame: number, duration: number, laneWidth: number): TimelineView {
  const held = clamp(span, smallestSpan(duration, laneWidth), Math.max(1, duration));
  const at = clamp((frame - view.start) / view.span, 0, 1);
  return heldView({ start: frame - at * held, span: held }, duration, laneWidth);
}

export function rangeView(from: number, to: number, duration: number, laneWidth: number): TimelineView {
  const margin = Math.max(1, (to - from) * 0.05);
  return heldView({ start: from - margin, span: to - from + margin * 2 }, duration, laneWidth);
}

export function pageTo(frame: number, view: TimelineView, duration: number): TimelineView {
  const total = Math.max(1, duration);
  const at = (start: number): TimelineView => ({ start: clamp(start, 0, Math.max(0, total - view.span)), span: view.span });
  if (frame > view.start + view.span) return at(frame - view.span / 8);
  return frame < view.start ? at(frame - (view.span * 7) / 8) : view;
}

export function centreOn(frame: number, view: TimelineView, duration: number): TimelineView {
  const start = clamp(frame - view.span / 2, 0, Math.max(0, duration - view.span));
  return start === view.start ? view : { start, span: view.span };
}

function tickSteps(fps: number, format: TimeFormat): number[] {
  const second = Math.max(1, Math.round(fps));
  const decades = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10_000, 20_000, 50_000, 100_000, 200_000, 500_000, 1_000_000];
  if (format === "frames") return decades;
  const within = [1, 2, 5, 10, 15, 20, 30, 60].filter((step) => step < second && second % step === 0);
  return [...within, ...[1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 18_000, 36_000].map((seconds) => seconds * second)];
}

export function rulerTicks(view: TimelineView, laneWidth: number, fps: number, format: TimeFormat): RulerTicks {
  const px = framePx(laneWidth, view);
  if (px <= 0) return { labels: [], minors: [], step: 1 };
  const steps = tickSteps(fps, format);
  const step = steps.find((candidate) => candidate * px >= LABEL_GAP_PX) ?? steps[steps.length - 1];
  const minor = steps.find((candidate) => candidate * px >= MINOR_GAP_PX && step % candidate === 0) ?? step;
  const labels: number[] = [];
  const minors: number[] = [];
  const end = view.start + view.span;
  for (let frame = Math.floor(view.start / step) * step; frame <= end && labels.length < MAX_TICKS; frame += step) labels.push(frame);
  if (minor < step) {
    for (let frame = Math.ceil(view.start / minor) * minor; frame <= end && minors.length < MAX_TICKS; frame += minor) if (frame % step !== 0) minors.push(frame);
  }
  return { labels, minors, step };
}

export function timeText(frame: number, fps: number, format: TimeFormat): string {
  if (format === "frames") return String(Math.round(frame));
  if (format === "timecode") return timecode(frame, fps);
  return `${(frame / Math.max(1, fps)).toFixed(2)}s`;
}

export function deltaText(frames: number, fps: number, format: TimeFormat): string {
  const sign = frames < 0 ? "−" : "+";
  return format === "frames" ? `${sign}${Math.abs(Math.round(frames))}f` : `${sign}${timeText(Math.abs(frames), fps, format)}`;
}

export type Snap = { delta: number; at: number | null };

function nearest(sorted: readonly number[], value: number): number | null {
  if (sorted.length === 0) return null;
  let low = 0;
  let high = sorted.length - 1;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (sorted[middle] < value) low = middle + 1;
    else high = middle;
  }
  const above = sorted[low];
  const below = sorted[Math.max(0, low - 1)];
  return Math.abs(above - value) < Math.abs(value - below) ? above : below;
}

export function snapDelta(points: readonly number[], delta: number, targets: readonly number[], px: number): Snap {
  let best: Snap = { delta: Math.round(delta), at: null };
  let gap = SNAP_PX;
  for (const point of points) {
    const target = nearest(targets, point + delta);
    if (target === null) continue;
    const distance = Math.abs(target - point - delta) * px;
    if (distance > gap || (best.at !== null && distance === gap)) continue;
    gap = distance;
    best = { delta: target - point, at: target };
  }
  return best;
}

export function sortedFrames(frames: Iterable<number>): number[] {
  return [...new Set(frames)].sort((a, b) => a - b);
}

export function gainText(volume: number): string {
  if (volume <= 0) return "−∞ dB";
  const decibels = Math.round(20 * Math.log10(volume) * 10) / 10;
  return `${decibels > 0 ? "+" : ""}${decibels === 0 ? "0" : decibels.toFixed(1).replace("-", "−")} dB`;
}

const UNITY = 0.7;
const LOUDEST = 4;

export function volumeLevel(volume: number): number {
  return volume <= 1 ? volume * UNITY : UNITY + ((volume - 1) / (LOUDEST - 1)) * (1 - UNITY);
}

export function volumeAtLevel(level: number): number {
  const held = clamp(level, 0, 1);
  return held <= UNITY ? held / UNITY : 1 + ((held - UNITY) / (1 - UNITY)) * (LOUDEST - 1);
}
