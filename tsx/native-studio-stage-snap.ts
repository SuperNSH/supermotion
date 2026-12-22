import type { LayerBounds } from "./native-studio-state";
import type { Box, Point } from "./native-studio-stage-geometry";

export type SnapKind = "stage" | "third" | "guide" | "grid" | "layer" | "spacing" | "size";
export type SnapLine = { vertical: boolean; at: number; from: number; to: number; kind: SnapKind };
export type SnapLabel = { vertical: boolean; at: number; from: number; to: number; text: string };
export type SnapMarks = { lines: SnapLine[]; labels: SnapLabel[] };
export type Snap = SnapMarks & { dx: number; dy: number };
export type SnapScene = { comp: Box; boxes: readonly LayerBounds[]; guides: { x: readonly number[]; y: readonly number[] }; grid: number | null };

type Span = { start: number; end: number };
type Rail = { at: number; kind: SnapKind; box: LayerBounds | null };
type Candidate = { shift: number; lines: SnapLine[]; labels: SnapLabel[] };

export const NO_MARKS: SnapMarks = { lines: [], labels: [] };

const TOUCH = 0.01;
const GAP_TOLERANCE = 0.51;

function alongOf(box: LayerBounds, vertical: boolean): Span {
  return vertical ? { start: box.left, end: box.right } : { start: box.top, end: box.bottom };
}

function acrossOf(box: LayerBounds, vertical: boolean): Span {
  return alongOf(box, !vertical);
}

function middleOf({ start, end }: Span): number {
  return (start + end) / 2;
}

function railsOf(scene: SnapScene, vertical: boolean): Rail[] {
  const extent = vertical ? scene.comp.width : scene.comp.height;
  const guides = vertical ? scene.guides.x : scene.guides.y;
  const rails: Rail[] = [
    ...[0, extent / 2, extent].map((at): Rail => ({ at, kind: "stage", box: null })),
    ...guides.map((at): Rail => ({ at, kind: "guide", box: null })),
    ...[extent / 3, (extent * 2) / 3].map((at): Rail => ({ at, kind: "third", box: null })),
  ];
  for (const box of scene.boxes) {
    const span = alongOf(box, vertical);
    for (const at of [span.start, middleOf(span), span.end]) rails.push({ at, kind: "layer", box });
  }
  return rails;
}

function nearest(own: readonly number[], rails: readonly Rail[], grid: number | null, margin: number): number | null {
  let best: number | null = null;
  let gap = margin;
  const offer = (shift: number): void => {
    if (Math.abs(shift) <= gap) {
      gap = Math.abs(shift);
      best = shift;
    }
  };
  if (grid !== null) for (const at of own) offer(Math.round(at / grid) * grid - at);
  for (const rail of rails) for (const at of own) offer(rail.at - at);
  return best;
}

function reachOf(box: LayerBounds, rail: Rail, scene: SnapScene, vertical: boolean): Span {
  if (rail.box === null) return { start: 0, end: vertical ? scene.comp.height : scene.comp.width };
  const [a, b] = [acrossOf(box, vertical), acrossOf(rail.box, vertical)];
  return { start: Math.min(a.start, b.start), end: Math.max(a.end, b.end) };
}

function linesMet(box: LayerBounds, own: readonly number[], rails: readonly Rail[], scene: SnapScene, vertical: boolean): SnapLine[] {
  const out = new Map<number, SnapLine>();
  for (const rail of rails) {
    if (!own.some((at) => Math.abs(at - rail.at) < TOUCH)) continue;
    const { start, end } = reachOf(box, rail, scene, vertical);
    const known = [...out.values()].find((line) => Math.abs(line.at - rail.at) < TOUCH);
    if (known === undefined) out.set(rail.at, { vertical, at: rail.at, from: start, to: end, kind: rail.kind });
    else out.set(known.at, { ...known, from: Math.min(known.from, start), to: Math.max(known.to, end) });
  }
  return [...out.values()].sort((a, b) => a.at - b.at);
}

function distanceText(value: number): string {
  return String(Math.round(value));
}

function gapLabel(vertical: boolean, at: number, from: number, to: number): SnapLabel {
  return { vertical: !vertical, at, from, to, text: distanceText(to - from) };
}

function gapsTo(box: LayerBounds, lines: readonly SnapLine[], scene: SnapScene, vertical: boolean): SnapLabel[] {
  const labels: SnapLabel[] = [];
  const own = acrossOf(box, vertical);
  for (const line of lines) {
    if (line.kind !== "layer") continue;
    const near = scene.boxes
      .filter((other) => {
        const span = alongOf(other, vertical);
        return [span.start, middleOf(span), span.end].some((at) => Math.abs(at - line.at) < TOUCH);
      })
      .map((other) => acrossOf(other, vertical))
      .map((span) => (span.start >= own.end ? { from: own.end, to: span.start } : span.end <= own.start ? { from: span.end, to: own.start } : null))
      .filter((gap) => gap !== null)
      .sort((a, b) => a.to - a.from - (b.to - b.from))[0];
    if (near !== undefined && near.to - near.from >= 1) labels.push({ vertical, at: line.at, from: near.from, to: near.to, text: distanceText(near.to - near.from) });
  }
  return labels.slice(0, 1);
}

function neighbours(box: LayerBounds, scene: SnapScene, vertical: boolean): Span[] {
  const own = acrossOf(box, vertical);
  return scene.boxes
    .filter((other) => {
      const span = acrossOf(other, vertical);
      return span.start < own.end && span.end > own.start;
    })
    .map((other) => alongOf(other, vertical))
    .sort((a, b) => a.start - b.start);
}

function spacing(box: LayerBounds, scene: SnapScene, vertical: boolean, margin: number): Candidate | null {
  const own = alongOf(box, vertical);
  const size = own.end - own.start;
  const row = neighbours(box, scene, vertical);
  if (row.length < 2) return null;
  const across = acrossOf(box, vertical);
  const at = middleOf(across);
  let best: Candidate | null = null;
  const offer = (start: number, gaps: [number, number][]): void => {
    const shift = start - own.start;
    if (Math.abs(shift) > margin || (best !== null && Math.abs(shift) >= Math.abs(best.shift))) return;
    best = { shift, lines: [], labels: gaps.map(([from, to]) => gapLabel(vertical, at, from, to)) };
  };
  for (let index = 0; index + 1 < row.length; index++) {
    const [a, b] = [row[index], row[index + 1]];
    const gap = b.start - a.end;
    if (gap >= size + 2) {
      const start = (a.end + b.start - size) / 2;
      offer(start, [[a.end, start], [start + size, b.start]]);
    }
    if (gap <= 0) continue;
    offer(b.end + gap, [[a.end, b.start], [b.end, b.end + gap]]);
    offer(a.start - gap - size, [[a.start - gap, a.start], [a.end, b.start]]);
  }
  return best;
}

function snapAxis(box: LayerBounds, scene: SnapScene, vertical: boolean, margin: number): Candidate {
  const span = alongOf(box, vertical);
  const own = [span.start, middleOf(span), span.end];
  const rails = railsOf(scene, vertical);
  const line = nearest(own, rails, scene.grid, margin);
  const even = spacing(box, scene, vertical, margin);
  if (even !== null && (line === null || Math.abs(even.shift) < Math.abs(line) - TOUCH)) return even;
  const shift = line ?? 0;
  const moved = vertical ? shifted(box, shift, 0) : shifted(box, 0, shift);
  const lines = linesMet(moved, own.map((at) => at + shift), rails, scene, vertical);
  const equal = even !== null && Math.abs(even.shift - shift) < GAP_TOLERANCE ? even.labels : [];
  return { shift, lines, labels: equal.length > 0 ? equal : gapsTo(moved, lines, scene, vertical) };
}

export function shifted(box: LayerBounds, dx: number, dy: number): LayerBounds {
  return { left: box.left + dx, top: box.top + dy, right: box.right + dx, bottom: box.bottom + dy };
}

export function snapMove(box: LayerBounds, scene: SnapScene, margin: number): Snap {
  const x = snapAxis(box, scene, true, margin);
  const moved = shifted(box, x.shift, 0);
  const y = snapAxis(moved, scene, false, margin);
  const repeats = (label: SnapLabel): boolean => x.labels.some((other) => other.vertical === label.vertical && other.from === label.from && other.to === label.to);
  return { dx: x.shift, dy: y.shift, lines: [...x.lines, ...y.lines], labels: [...x.labels, ...y.labels.filter((label) => !repeats(label))] };
}

export type MovingEdges = { x: "left" | "right" | null; y: "top" | "bottom" | null };

function edgeAxis(box: LayerBounds, edge: number | null, scene: SnapScene, vertical: boolean, margin: number, growing: 1 | -1): Candidate {
  if (edge === null) return { shift: 0, lines: [], labels: [] };
  const rails = railsOf(scene, vertical);
  const line = nearest([edge], rails, scene.grid, margin);
  const span = alongOf(box, vertical);
  const size = span.end - span.start;
  let twin: { shift: number; box: LayerBounds } | null = null;
  for (const other of scene.boxes) {
    const its = alongOf(other, vertical);
    const shift = (its.end - its.start - size) * growing;
    if (Math.abs(shift) <= margin && (twin === null || Math.abs(shift) < Math.abs(twin.shift))) twin = { shift, box: other };
  }
  if (twin !== null && (line === null || Math.abs(twin.shift) < Math.abs(line) - TOUCH)) {
    const own = { start: span.start + (growing < 0 ? twin.shift : 0), end: span.end + (growing > 0 ? twin.shift : 0) };
    const its = alongOf(twin.box, vertical);
    return {
      shift: twin.shift,
      lines: [],
      labels: [gapLabel(vertical, middleOf(acrossOf(box, vertical)), own.start, own.end), gapLabel(vertical, middleOf(acrossOf(twin.box, vertical)), its.start, its.end)],
    };
  }
  const shift = line ?? 0;
  return { shift, lines: line === null ? [] : linesMet(box, [edge + shift], rails, scene, vertical), labels: [] };
}

export function snapEdges(box: LayerBounds, edges: MovingEdges, scene: SnapScene, margin: number): Snap {
  const x = edgeAxis(box, edges.x === null ? null : box[edges.x], scene, true, margin, edges.x === "left" ? -1 : 1);
  const y = edgeAxis(box, edges.y === null ? null : box[edges.y], scene, false, margin, edges.y === "top" ? -1 : 1);
  return { dx: x.shift, dy: y.shift, lines: [...x.lines, ...y.lines], labels: [...x.labels, ...y.labels] };
}

export function snapPoint(point: Point, scene: SnapScene, margin: number): Snap {
  const box = { left: point.x, right: point.x, top: point.y, bottom: point.y };
  return snapEdges(box, { x: "right", y: "bottom" }, { ...scene, boxes: [] }, margin);
}
