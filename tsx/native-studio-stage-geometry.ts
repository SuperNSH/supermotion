import type { ViewStyle } from "nsh";

import { fitStage } from "./playback";
import { hasOwnKeys } from "./native-studio-eval";
import {
  ancestorsOf,
  applyAffine,
  clamp,
  evalLayerAtFrame,
  invert,
  isVisual,
  matrixBounds,
  MAX_ZOOM,
  MIN_ZOOM,
  multiply,
  parentMatrix,
  placedMatrix,
  samplePlaced,
  transitionSpan,
  type Affine,
  type LayerBounds,
  type PlacedLayer,
  type StudioLayer,
} from "./native-studio-state";

export type Point = { x: number; y: number };
export type Box = { width: number; height: number };
export type Handle = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";
export type Grip = Handle | "rotate";
export type StagePlacement = { scale: number; left: number; top: number; width: number; height: number };
export type StageLayer = { layer: StudioLayer; placed: PlacedLayer; matrix: Affine; seen: boolean; groups: string[] };
export type Quad = { centre: Point; width: number; height: number; rotation: number; skew: number };
export type Cursor = NonNullable<ViewStyle["cursor"]>;

export const HANDLES: readonly Handle[] = ["nw", "n", "ne", "e", "se", "s", "sw", "w"];
export const ROTATE_OFFSET = 18;

const WHEEL_ZOOM = 0.001;
const FADE_EPSILON = 1e-3;
const FULL_TURN = 360;
const RESIZE_CURSORS: readonly Cursor[] = ["ew-resize", "nwse-resize", "ns-resize", "nesw-resize"];

export function stagePoint(event: { position: Point; pagePosition: Point }, origin: Point | null): Point {
  // why: a move over a child reports its position in that child, so once a press has fixed the stage's page origin every point comes from pagePosition.
  return origin === null ? { x: event.position.x, y: event.position.y } : { x: event.pagePosition.x - origin.x, y: event.pagePosition.y - origin.y };
}

export function stagePlacement(zoom: "fit" | number, pan: Point, comp: Box | null, box: Box): StagePlacement {
  if (comp === null || !(comp.width > 0 && comp.height > 0) || !(box.width > 0 && box.height > 0)) {
    return { scale: 0, left: 0, top: 0, width: 0, height: 0 };
  }
  const scale = typeof zoom === "number" && zoom > 0 ? zoom : fitStage(comp.width, comp.height, box.width, box.height).scale;
  const width = comp.width * scale;
  const height = comp.height * scale;
  return { scale, left: (box.width - width) / 2 + pan.x, top: (box.height - height) / 2 + pan.y, width, height };
}

export type StageView = { zoom: "fit" | number; pan: Point };

export function zoomAround(view: StageView, point: Point, box: Box, comp: Box | null, scale: number): StageView {
  const current = stagePlacement(view.zoom, view.pan, comp, box);
  const next = clamp(scale, MIN_ZOOM, MAX_ZOOM);
  if (comp === null || current.scale <= 0 || next === current.scale) return view;
  const panAxis = (along: number, frame: number, inner: number, outer: number): number => {
    const under = (along - frame) / current.scale;
    return along - under * next - (outer - inner * next) / 2;
  };
  return { zoom: next, pan: { x: panAxis(point.x, current.left, comp.width, box.width), y: panAxis(point.y, current.top, comp.height, box.height) } };
}

const KEPT_IN_VIEW = 40;

export function heldInView(view: StageView, comp: Box | null, box: Box): StageView {
  if (comp === null || view.zoom === "fit" || !(box.width > 0 && box.height > 0)) return view;
  const hold = (pan: number, inner: number, outer: number): number => {
    const reach = (inner + outer) / 2 - Math.min(KEPT_IN_VIEW, inner, outer);
    return clamp(pan, -reach, reach);
  };
  return { zoom: view.zoom, pan: { x: hold(view.pan.x, comp.width * view.zoom, box.width), y: hold(view.pan.y, comp.height * view.zoom, box.height) } };
}

export function wheelZoom(zoom: "fit" | number, pan: Point, point: Point, box: Box, comp: Box | null, deltaY: number): StageView {
  const { scale } = stagePlacement(zoom, pan, comp, box);
  return zoomAround({ zoom, pan }, point, box, comp, scale * Math.exp(-deltaY * WHEEL_ZOOM));
}

export function zoomTo(area: LayerBounds, box: Box, comp: Box, margin: number): StageView {
  const width = Math.max(1, area.right - area.left);
  const height = Math.max(1, area.bottom - area.top);
  const zoom = clamp(Math.min((box.width - margin * 2) / width, (box.height - margin * 2) / height), MIN_ZOOM, MAX_ZOOM);
  const centred = (inner: number, middle: number): number => (inner / 2 - middle) * zoom;
  return { zoom, pan: { x: centred(comp.width, (area.left + area.right) / 2), y: centred(comp.height, (area.top + area.bottom) / 2) } };
}

export function rotatePoint(point: Point, centre: Point, degrees: number): Point {
  const radians = (degrees * Math.PI) / 180;
  const cos = Math.cos(radians);
  const sin = Math.sin(radians);
  const x = point.x - centre.x;
  const y = point.y - centre.y;
  return { x: centre.x + x * cos - y * sin, y: centre.y + x * sin + y * cos };
}

export function rotationFor(centre: Point, point: Point): number {
  return turned((Math.atan2(point.y - centre.y, point.x - centre.x) * 180) / Math.PI + 90);
}

export function turned(degrees: number): number {
  return ((degrees % FULL_TURN) + FULL_TURN) % FULL_TURN;
}

export function placedAt(layer: StudioLayer, frame: number, comp: Box): PlacedLayer | null {
  // why: evalLayerAtFrame answers null on a transition's first frame (opacity 0), which would drop the layer's outline and hit area there.
  return evalLayerAtFrame(layer, frame, comp) ?? evalLayerAtFrame(layer, frame + FADE_EPSILON, comp);
}

const STILL_KINDS = new Set<StudioLayer["kind"]>(["text", "shape", "badge", "image"]);

export function isStillLayer(layer: StudioLayer): boolean {
  return STILL_KINDS.has(layer.kind) && layer.textAnimation === null && !hasOwnKeys(layer.keyframes) && !hasOwnKeys(layer.colorKeyframes);
}

export function stillBounds(layer: StudioLayer): { from: number; settled: number; leaves: number; end: number } {
  const enters = layer.transitionIn === null ? null : transitionSpan(layer.transitionIn, layer.duration, false);
  const settled = enters === null ? 0 : enters.start + enters.length;
  const leaves = layer.transitionOut === null ? layer.duration : transitionSpan(layer.transitionOut, layer.duration, true).start;
  return { from: layer.from, settled: layer.from + settled, leaves: layer.from + leaves, end: layer.from + layer.duration };
}

export function momentOf(layer: StudioLayer, local: number, preroll: number): number {
  if (local < 0) return layer.kind === "video" && local >= -preroll ? local : Number.NEGATIVE_INFINITY;
  if (local >= layer.duration) return Number.POSITIVE_INFINITY;
  if (!isStillLayer(layer)) return local;
  const enters = layer.transitionIn === null ? null : transitionSpan(layer.transitionIn, layer.duration, false);
  const settled = enters === null ? 0 : enters.start + enters.length;
  const leaves = layer.transitionOut === null ? layer.duration : transitionSpan(layer.transitionOut, layer.duration, true).start;
  return local < settled || local >= leaves ? local : settled;
}

function stagedAt(layer: StudioLayer, frame: number, comp: Box): { placed: PlacedLayer; seen: boolean } | null {
  const placed = placedAt(layer, frame, comp);
  if (placed !== null) return { placed, seen: true };
  const local = frame - layer.from;
  return layer.visible && local >= 0 && local < layer.duration ? { placed: samplePlaced(layer, frame), seen: false } : null;
}

export function stageLayers(layers: readonly StudioLayer[], frame: number, comp: Box): StageLayer[] {
  const groups = new Map<string, StageLayer>();
  const out: StageLayer[] = [];
  for (let index = layers.length - 1; index >= 0; index--) {
    const layer = layers[index];
    if (!isVisual(layer.kind)) continue;
    const parent = layer.parent === null ? null : groups.get(layer.parent);
    if (parent === undefined) continue;
    const at = stagedAt(layer, parent === null ? frame : parent.placed.local, comp);
    if (at === null) continue;
    const own = placedMatrix(at.placed);
    const staged: StageLayer = {
      layer,
      placed: at.placed,
      matrix: parent === null ? own : multiply(parent.matrix, own),
      seen: at.seen && (parent === null || parent.seen),
      groups: parent === null ? [] : [...parent.groups, parent.layer.id],
    };
    if (layer.kind === "group") groups.set(layer.id, staged);
    out.push(staged);
  }
  return out.reverse();
}

export function stageLayer(layers: readonly StudioLayer[], layer: StudioLayer, frame: number, comp: Box): StageLayer | null {
  if (!isVisual(layer.kind)) return null;
  let local = frame;
  let seen = true;
  const groups: string[] = [];
  for (const group of ancestorsOf(layers, layer).reverse()) {
    const at = stagedAt(group, local, comp);
    if (at === null) return null;
    seen = seen && at.seen;
    groups.push(group.id);
    local -= group.from;
  }
  const at = stagedAt(layer, local, comp);
  return at === null ? null : { layer, placed: at.placed, matrix: multiply(parentMatrix(layers, layer, frame), placedMatrix(at.placed)), seen: seen && at.seen, groups };
}

export function quadOf(matrix: Affine, width: number, height: number): Quad {
  const [a, b, c, d] = matrix;
  const sx = Math.hypot(a, b);
  const angle = sx === 0 ? Math.atan2(-c, d) : Math.atan2(b, a);
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const lean = c * cos + d * sin;
  const sy = d * cos - c * sin;
  return {
    centre: applyAffine(matrix, width / 2, height / 2),
    width: width * sx,
    height: height * Math.abs(sy),
    rotation: tidy((angle * 180) / Math.PI),
    skew: sy === 0 ? 0 : tidy((Math.atan(lean / sy) * 180) / Math.PI),
  };
}

function tidy(value: number): number {
  const rounded = Math.round(value * 1e6) / 1e6;
  return rounded === 0 ? 0 : rounded;
}

export function boundsOf(item: StageLayer): LayerBounds {
  return matrixBounds(item.matrix, item.placed.width, item.placed.height);
}

export function edgePoint(width: number, height: number, handle: Handle): Point {
  return {
    x: handle.includes("w") ? 0 : handle.includes("e") ? width : width / 2,
    y: handle.includes("n") ? 0 : handle.includes("s") ? height : height / 2,
  };
}

export function gripPoint(matrix: Affine, width: number, height: number, grip: Grip, scale: number): Point {
  if (grip !== "rotate") {
    const at = edgePoint(width, height, grip);
    return applyAffine(matrix, at.x, at.y);
  }
  const top = applyAffine(matrix, width / 2, 0);
  const centre = applyAffine(matrix, width / 2, height / 2);
  const along = normalTo(applyAffine(matrix, 0, 0), applyAffine(matrix, width, 0));
  const outward = (top.x - centre.x) * along.x + (top.y - centre.y) * along.y < 0 ? -1 : 1;
  const reach = (ROTATE_OFFSET / scale) * outward;
  return { x: top.x + along.x * reach, y: top.y + along.y * reach };
}

function normalTo(from: Point, to: Point): Point {
  const length = Math.hypot(to.x - from.x, to.y - from.y);
  return length === 0 ? { x: 0, y: -1 } : { x: (to.y - from.y) / length, y: -(to.x - from.x) / length };
}

export function gripCursor(matrix: Affine, width: number, height: number, grip: Grip): Cursor {
  if (grip === "rotate") return "grab";
  const at = edgePoint(1, 1, grip);
  const centre = applyAffine(matrix, width / 2, height / 2);
  const point = applyAffine(matrix, at.x * width, at.y * height);
  const flat = grip.length === 2 ? cornerAngle(matrix, grip) : (Math.atan2(point.y - centre.y, point.x - centre.x) * 180) / Math.PI;
  return RESIZE_CURSORS[Math.round(turned(flat) / 45) % 4];
}

function cornerAngle(matrix: Affine, handle: Handle): number {
  const x = handle.includes("w") ? -1 : 1;
  const y = handle.includes("n") ? -1 : 1;
  const sx = Math.hypot(matrix[0], matrix[1]) || 1;
  const sy = Math.hypot(matrix[2], matrix[3]) || 1;
  const dx = (matrix[0] / sx) * x + (matrix[2] / sy) * y;
  const dy = (matrix[1] / sx) * x + (matrix[3] / sy) * y;
  return (Math.atan2(dy, dx) * 180) / Math.PI;
}

export function insideOf(item: StageLayer, point: Point, slack = 0): boolean {
  const back = invert(item.matrix);
  if (back === null) return false;
  const local = applyAffine(back, point.x, point.y);
  const slackX = slack / (Math.hypot(item.matrix[0], item.matrix[1]) || 1) + 1e-9;
  const slackY = slack / (Math.hypot(item.matrix[2], item.matrix[3]) || 1) + 1e-9;
  return local.x >= -slackX && local.x <= item.placed.width + slackX && local.y >= -slackY && local.y <= item.placed.height + slackY;
}

export function maskHides(item: StageLayer, point: Point): boolean {
  const { mask } = item.layer;
  if (mask === null) return false;
  const back = invert(item.matrix);
  if (back === null) return false;
  const local = applyAffine(back, point.x, point.y);
  const x = (local.x / item.placed.width - mask.x) / mask.width;
  const y = (local.y / item.placed.height - mask.y) / mask.height;
  const inside = mask.shape === "ellipse" ? Math.hypot(x - 0.5, y - 0.5) <= 0.5 : x >= 0 && x <= 1 && y >= 0 && y <= 1;
  return inside === mask.invert;
}

export function hitsAt(drawn: readonly StageLayer[], point: Point, slack = 0): StageLayer[] {
  const byId = new Map(drawn.map((item) => [item.layer.id, item]));
  const out: StageLayer[] = [];
  for (let index = drawn.length - 1; index >= 0; index--) {
    const item = drawn[index];
    if (item.layer.kind === "group" || !item.seen || !insideOf(item, point, slack) || maskHides(item, point)) continue;
    if (item.groups.some((id) => maskHides(byId.get(id) as StageLayer, point))) continue;
    out.push(item);
  }
  return out;
}

export function inScope(item: StageLayer, scope: string | null): string {
  if (scope === null) return item.groups[0] ?? item.layer.id;
  const at = item.groups.indexOf(scope);
  if (at < 0) return item.groups[0] ?? item.layer.id;
  return item.groups[at + 1] ?? item.layer.id;
}

export function targetsAt(drawn: readonly StageLayer[], point: Point, scope: string | null, slack = 0): string[] {
  return [...new Set(hitsAt(drawn, point, slack).map((item) => inScope(item, scope)))];
}

export function hitTestLayer(layers: readonly StudioLayer[], frame: number, comp: Box, point: Point): StudioLayer | null {
  const [id] = targetsAt(stageLayers(layers, frame, comp), point, null);
  return layers.find((layer) => layer.id === id) ?? null;
}

export function boxFrom(a: Point, b: Point): LayerBounds {
  return { left: Math.min(a.x, b.x), top: Math.min(a.y, b.y), right: Math.max(a.x, b.x), bottom: Math.max(a.y, b.y) };
}

export function withinArea(drawn: readonly StageLayer[], area: LayerBounds, scope: string | null, enclose: boolean): string[] {
  return drawn.flatMap((item) => {
    if (item.layer.parent !== scope || !item.seen) return [];
    const box = boundsOf(item);
    const held = enclose
      ? box.left >= area.left && box.right <= area.right && box.top >= area.top && box.bottom <= area.bottom
      : touches(item, area);
    return held ? [item.layer.id] : [];
  });
}

function touches(item: StageLayer, area: LayerBounds): boolean {
  const { width, height } = item.placed;
  const corners = [applyAffine(item.matrix, 0, 0), applyAffine(item.matrix, width, 0), applyAffine(item.matrix, width, height), applyAffine(item.matrix, 0, height)];
  const edges = [{ x: 1, y: 0 }, { x: 0, y: 1 }, normalTo(corners[0], corners[1]), normalTo(corners[1], corners[2])];
  const other = [{ x: area.left, y: area.top }, { x: area.right, y: area.top }, { x: area.right, y: area.bottom }, { x: area.left, y: area.bottom }];
  const span = (points: Point[], axis: Point): [number, number] => {
    const along = points.map((point) => point.x * axis.x + point.y * axis.y);
    return [Math.min(...along), Math.max(...along)];
  };
  return edges.every((axis) => {
    const [a, b] = [span(corners, axis), span(other, axis)];
    return a[0] <= b[1] && b[0] <= a[1];
  });
}
