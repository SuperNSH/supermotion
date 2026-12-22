import {
  anchoredAt,
  applyAffine,
  CENTRE,
  clamp,
  invert,
  MAX_SCALE,
  MIN_SCALE,
  parentMatrix,
  placedMatrix,
  type Affine,
  type LayerBounds,
  type LayerPlace,
  type PlacedBox,
  type PlacedLayer,
  type StudioKind,
  type StudioLayer,
} from "./native-studio-state";
import { edgePoint, rotatePoint, type Handle, type Point, type StageLayer } from "./native-studio-stage-geometry";

export type TransformStart = { id: string; kind: StudioKind; placed: PlacedLayer; matrix: Affine; parent: Affine };
export type ResizeOptions = { keep: boolean; centre: boolean };

const HUNDREDTH = 100;
const SCALE_STEP = 10000;

export function transformStart(layers: readonly StudioLayer[], item: StageLayer, frame: number): TransformStart {
  return { id: item.layer.id, kind: item.layer.kind, placed: item.placed, matrix: item.matrix, parent: parentMatrix(layers, item.layer, frame) };
}

export function keepsRatio(kind: StudioKind, handle: Handle, shift: boolean): boolean {
  const corner = handle.length === 2;
  const kept = kind === "image" || kind === "video" || (kind !== "shape" && corner);
  return kept !== shift;
}

function round(value: number, steps = HUNDREDTH): number {
  const rounded = Math.round(value * steps) / steps;
  return rounded === 0 ? 0 : rounded;
}

function centreOf(box: LayerBounds): Point {
  return { x: (box.left + box.right) / 2, y: (box.top + box.bottom) / 2 };
}

function freeResize(box: LayerBounds, handle: Handle, dx: number, dy: number): LayerBounds {
  const left = box.left + (handle.includes("w") ? dx : 0);
  const right = box.right + (handle.includes("e") ? dx : 0);
  const top = box.top + (handle.includes("n") ? dy : 0);
  const bottom = box.bottom + (handle.includes("s") ? dy : 0);
  return {
    left: handle.includes("w") ? Math.min(left, right - 1) : left,
    right: handle.includes("e") ? Math.max(right, left + 1) : right,
    top: handle.includes("n") ? Math.min(top, bottom - 1) : top,
    bottom: handle.includes("s") ? Math.max(bottom, top + 1) : bottom,
  };
}

function anchorOf(box: LayerBounds, handle: Handle): Point {
  const opposite = edgePoint(box.right - box.left, box.bottom - box.top, handle);
  return { x: box.right - opposite.x, y: box.bottom - opposite.y };
}

function scaledBox(box: LayerBounds, anchor: Point, kx: number, ky: number): LayerBounds {
  const left = anchor.x + (box.left - anchor.x) * kx;
  const right = anchor.x + (box.right - anchor.x) * kx;
  const top = anchor.y + (box.top - anchor.y) * ky;
  const bottom = anchor.y + (box.bottom - anchor.y) * ky;
  return { left, top, right: Math.max(left + 1, right), bottom: Math.max(top + 1, bottom) };
}

export function applyResize(box: LayerBounds, handle: Handle, dx: number, dy: number, { keep, centre }: ResizeOptions): LayerBounds {
  const reach = centre ? 2 : 1;
  const free = freeResize(box, handle, dx * reach, dy * reach);
  if (!keep && !centre) return free;
  const kx = (free.right - free.left) / (box.right - box.left);
  const ky = (free.bottom - free.top) / (box.bottom - box.top);
  const anchor = centre ? centreOf(box) : anchorOf(box, handle);
  if (!keep) return scaledBox(box, anchor, kx, ky);
  const k = handle.length === 2 ? Math.max(kx, ky) : handle === "e" || handle === "w" ? kx : ky;
  return scaledBox(box, anchor, k, k);
}

function linear(matrix: Affine, dx: number, dy: number): Point {
  const back = invert(matrix);
  return back === null ? { x: 0, y: 0 } : { x: back[0] * dx + back[2] * dy, y: back[1] * dx + back[3] * dy };
}

function scaleWithin(value: number, factor: number): number {
  return round(clamp(value * factor, MIN_SCALE, MAX_SCALE), SCALE_STEP);
}

function stretchWithin(value: number, factor: number): number {
  const size = clamp(Math.abs(value) * factor, MIN_SCALE, MAX_SCALE);
  return round(value < 0 ? -size : size, SCALE_STEP);
}

function scalesWhole(kind: StudioKind): boolean {
  return kind !== "shape" && kind !== "image" && kind !== "video";
}

export function centredAt({ placed }: TransformStart, centre: Point, change: Partial<PlacedBox>): { x: number; y: number } {
  const box = { ...placed, ...change, anchor: CENTRE };
  const { left, top } = anchoredAt({ ...box, left: centre.x - box.width / 2, top: centre.y - box.height / 2 }, placed.anchor);
  return { x: round(left), y: round(top) };
}

export function resizeLayer(start: TransformStart, handle: Handle, dx: number, dy: number, options: ResizeOptions): LayerPlace {
  const { id, kind, placed } = start;
  const { width, height } = placed;
  const own = placedMatrix(placed);
  const local = linear(start.matrix, dx, dy);
  const whole = { left: 0, top: 0, right: width, bottom: height };
  const box = applyResize(whole, handle, local.x, local.y, options);
  const kx = (box.right - box.left) / width;
  const ky = (box.bottom - box.top) / height;
  const anchor = options.centre ? centreOf(whole) : anchorOf(whole, handle);
  const placedAbout = (sx: number, sy: number, change: Partial<PlacedBox>): { x: number; y: number } => {
    const middle = centreOf(scaledBox(whole, anchor, sx, sy));
    return centredAt(start, applyAffine(own, middle.x, middle.y), change);
  };
  if (scalesWhole(kind) && options.keep) {
    const scale = scaleWithin(placed.scale, kx);
    const k = scale / placed.scale;
    return { id, ...placedAbout(k, k, { scale }), scale };
  }
  if (kind === "group") {
    const scaleX = stretchWithin(placed.scaleX, kx);
    const scaleY = stretchWithin(placed.scaleY, ky);
    return { id, ...placedAbout(scaleX / placed.scaleX, scaleY / placed.scaleY, { scaleX, scaleY }), scaleX, scaleY };
  }
  const middle = centreOf(box);
  const [w, h] = [round(box.right - box.left), round(box.bottom - box.top)];
  return { id, ...centredAt(start, applyAffine(own, middle.x, middle.y), { width: w, height: h }), width: w, height: h };
}

export function resizeMany(starts: readonly TransformStart[], union: LayerBounds, handle: Handle, dx: number, dy: number, options: ResizeOptions): LayerPlace[] {
  const next = applyResize(union, handle, dx, dy, options);
  const kx = (next.right - next.left) / (union.right - union.left);
  const ky = (next.bottom - next.top) / (union.bottom - union.top);
  const anchor = options.centre ? centreOf(union) : anchorOf(union, handle);
  const uniform = Math.abs(kx - ky) < 1e-9;
  return starts.map((start) => {
    const { id, kind, placed, matrix } = start;
    const middle = applyAffine(matrix, placed.width / 2, placed.height / 2);
    const moved = inParent(start, { x: anchor.x + (middle.x - anchor.x) * kx, y: anchor.y + (middle.y - anchor.y) * ky });
    const along = stretchAlong(matrix[0], matrix[1], kx, ky);
    const across = stretchAlong(matrix[2], matrix[3], kx, ky);
    if (scalesWhole(kind) && uniform) {
      const scale = scaleWithin(placed.scale, kx);
      return { id, ...centredAt(start, moved, { scale }), scale };
    }
    if (kind === "group") {
      const stretch = { scaleX: stretchWithin(placed.scaleX, along), scaleY: stretchWithin(placed.scaleY, across) };
      return { id, ...centredAt(start, moved, stretch), ...stretch };
    }
    const [width, height] = [Math.max(1, round(placed.width * along)), Math.max(1, round(placed.height * across))];
    return { id, ...centredAt(start, moved, { width, height }), width, height };
  });
}

function stretchAlong(x: number, y: number, kx: number, ky: number): number {
  const length = Math.hypot(x, y);
  return length === 0 ? 1 : Math.hypot(x * kx, y * ky) / length;
}

function inParent(start: TransformStart, point: Point): Point {
  const back = invert(start.parent);
  return back === null ? point : applyAffine(back, point.x, point.y);
}

export function moveMany(starts: readonly TransformStart[], dx: number, dy: number): LayerPlace[] {
  return starts.map((start) => {
    const step = linear(start.parent, dx, dy);
    return { id: start.id, x: round(start.placed.left + step.x), y: round(start.placed.top + step.y) };
  });
}

export function rotateMany(starts: readonly TransformStart[], pivot: Point, degrees: number): LayerPlace[] {
  return starts.map((start) => {
    const mirrored = start.parent[0] * start.parent[3] - start.parent[1] * start.parent[2] < 0;
    const rotation = round(start.placed.rotation + (mirrored ? -degrees : degrees));
    const middle = applyAffine(start.matrix, start.placed.width / 2, start.placed.height / 2);
    const moved = inParent(start, rotatePoint(middle, pivot, degrees));
    return starts.length === 1 ? { id: start.id, rotation } : { id: start.id, ...centredAt(start, moved, { rotation }), rotation };
  });
}

export function isUpright(matrix: Affine): boolean {
  return (Math.abs(matrix[1]) < 1e-6 && Math.abs(matrix[2]) < 1e-6) || (Math.abs(matrix[0]) < 1e-6 && Math.abs(matrix[3]) < 1e-6);
}
