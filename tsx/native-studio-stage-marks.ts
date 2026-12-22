import type { StudioStore } from "./native-studio-store";
import {
  ancestorsOf,
  applyAffine,
  clamp,
  cornerRadii,
  lockedIn,
  multiply,
  originOf,
  parentMatrix,
  placedMatrix,
  samplePlaced,
  selectionBounds,
  type Affine,
  type LayerBounds,
  type StudioLayer,
} from "./native-studio-state";
import { boundsOf, gripPoint, HANDLES, type Grip, type Handle, type Point, type StageLayer } from "./native-studio-stage-geometry";
import { maskArea } from "./native-studio-stage-look";
import { pictureArea } from "./native-studio-stage-picture";
import { cropsByFraming, pictureSize, selectedOnStage, stageSettings } from "./native-studio-stage-view";

export type GripTarget = { id: string; kind: "layer" | "selection" | "mask" | "crop" | "picture"; matrix: Affine; width: number; height: number; rotates: boolean };
export type PathDot = { frame: number; at: Point };
export type MotionPath = { id: string; curve: Point[]; dots: PathDot[] };

const HANDLE_REACH = 7;
const ROTATE_REACH = 9;
const EDGE_HANDLES_FROM = 20;
const RADIUS_HANDLES_FROM = 56;
const RADIUS_REACH = 7;
const RADIUS_INSET = 12;
const FEATHER_GAP = 22;
const PATH_SAMPLES = 120;
export const CORNERS: readonly Handle[] = ["nw", "ne", "se", "sw"];

function shift(x: number, y: number): Affine {
  return [1, 0, 0, 1, x, y];
}

export function maskTarget(item: StageLayer): GripTarget | null {
  const { mask } = item.layer;
  if (mask === null) return null;
  const area = maskArea(mask, item.placed.width, item.placed.height);
  return { id: "mask", kind: "mask", matrix: multiply(item.matrix, shift(area.left, area.top)), width: area.right - area.left, height: area.bottom - area.top, rotates: false };
}

function framedPicture(store: StudioStore, item: StageLayer): LayerBounds | null {
  const natural = pictureSize(store, item.layer);
  const { width, height } = item.placed;
  return natural === undefined || !cropsByFraming(store, item.layer) ? null : pictureArea(item.layer, { width, height }, natural);
}

export function wholePicture(store: StudioStore, item: StageLayer): GripTarget | null {
  const mode = stageSettings(store).mode();
  const area = mode?.kind === "crop" && mode.id === item.layer.id ? framedPicture(store, item) : null;
  return area === null ? null : { id: "picture", kind: "picture", matrix: multiply(item.matrix, shift(area.left, area.top)), width: area.right - area.left, height: area.bottom - area.top, rotates: false };
}

export function modeTarget(store: StudioStore, item: StageLayer): GripTarget | null {
  if (wholePicture(store, item) === null) return maskTarget(item);
  return { id: "mask", kind: "crop", matrix: item.matrix, width: item.placed.width, height: item.placed.height, rotates: false };
}

export function selectionBox(items: readonly StageLayer[]): LayerBounds | null {
  return items.length > 1 ? selectionBounds(items.map(boundsOf)) : null;
}

export function gripTarget(store: StudioStore, items: readonly StageLayer[]): GripTarget | null {
  const mode = stageSettings(store).mode();
  const free = items.filter((item) => !lockedIn(store.layers(), item.layer));
  if (free.length === 0) return null;
  if (items.length === 1) {
    const [item] = items;
    if (mode !== null && mode.id === item.layer.id) return modeTarget(store, item);
    return { id: item.layer.id, kind: "layer", matrix: item.matrix, width: item.placed.width, height: item.placed.height, rotates: true };
  }
  const box = selectionBox(free.length > 1 ? free : items);
  return box === null ? null : { id: "selection", kind: "selection", matrix: shift(box.left, box.top), width: box.right - box.left, height: box.bottom - box.top, rotates: true };
}

export function handlesOf(target: GripTarget, scale: number): readonly Handle[] {
  const across = target.width * Math.hypot(target.matrix[0], target.matrix[1]) * scale;
  const down = target.height * Math.hypot(target.matrix[2], target.matrix[3]) * scale;
  return HANDLES.filter((handle) => handle.length === 2 || (handle === "n" || handle === "s" ? across : down) >= EDGE_HANDLES_FROM);
}

export function gripAt(target: GripTarget | null, point: Point, scale: number): Grip | null {
  if (target === null) return null;
  let best: { grip: Grip; distance: number } | null = null;
  const grips: Grip[] = [...handlesOf(target, scale), ...(target.rotates ? (["rotate"] as const) : [])];
  for (const grip of grips) {
    const at = gripPoint(target.matrix, target.width, target.height, grip, scale);
    const distance = Math.hypot(at.x - point.x, at.y - point.y) * scale;
    if (distance <= (grip === "rotate" ? ROTATE_REACH : HANDLE_REACH) && (best === null || distance < best.distance)) best = { grip, distance };
  }
  return best?.grip ?? null;
}

export function hasRadius(layer: StudioLayer): boolean {
  return layer.box !== null && (layer.kind !== "shape" || layer.shape === "rect" || layer.shape === null);
}

export function radiusDots(item: StageLayer, scale: number): { corner: Handle; at: Point }[] {
  const across = Math.hypot(item.matrix[0], item.matrix[1]) * scale;
  const down = Math.hypot(item.matrix[2], item.matrix[3]) * scale;
  const { width, height } = item.placed;
  if (!hasRadius(item.layer) || Math.min(width * across, height * down) < RADIUS_HANDLES_FROM) return [];
  const most = Math.min(width, height) / 2;
  const radii = cornerRadii(item.layer.box, width, height);
  return CORNERS.map((corner, index) => {
    const inset = clamp(radii[index], Math.min(RADIUS_INSET / Math.min(across, down), most), most);
    return { corner, at: applyAffine(item.matrix, corner.includes("w") ? inset : width - inset, corner.includes("n") ? inset : height - inset) };
  });
}

export function radiusDotAt(item: StageLayer, point: Point, scale: number): Handle | null {
  return radiusDots(item, scale).find(({ at }) => Math.hypot(at.x - point.x, at.y - point.y) * scale <= RADIUS_REACH)?.corner ?? null;
}

export function featherDot(item: StageLayer, scale: number): Point | null {
  const { mask } = item.layer;
  if (mask === null) return null;
  const area = maskArea(mask, item.placed.width, item.placed.height);
  const across = Math.hypot(item.matrix[0], item.matrix[1]) * scale || 1;
  return applyAffine(item.matrix, area.right + mask.feather + FEATHER_GAP / across, (area.top + area.bottom) / 2);
}

export function featherFrom(item: StageLayer, local: Point, scale: number): number {
  const area = maskArea(item.layer.mask as NonNullable<StudioLayer["mask"]>, item.placed.width, item.placed.height);
  const across = Math.hypot(item.matrix[0], item.matrix[1]) * scale || 1;
  return Math.max(0, Math.round(local.x - area.right - FEATHER_GAP / across));
}

function anchorAt(layers: readonly StudioLayer[], layer: StudioLayer, local: number): Point {
  const frame = originOf(layers, layer) + layer.from + local;
  const inner = frame - originOf(layers, layer);
  const placed = samplePlaced(layer, inner);
  const matrix = multiply(ancestorsOf(layers, layer).length === 0 ? [1, 0, 0, 1, 0, 0] : parentMatrix(layers, layer, frame), placedMatrix(placed));
  return applyAffine(matrix, placed.width * placed.anchor.x, placed.height * placed.anchor.y);
}

const paths = new WeakMap<StudioLayer, { layers: readonly StudioLayer[]; path: MotionPath | null }>();

export function motionPathOf(layers: readonly StudioLayer[], layer: StudioLayer): MotionPath | null {
  const known = paths.get(layer);
  if (known !== undefined && known.layers === layers) return known.path;
  const path = tracePath(layers, layer);
  paths.set(layer, { layers, path });
  return path;
}

function tracePath(layers: readonly StudioLayer[], layer: StudioLayer): MotionPath | null {
  const frames = [...new Set([...(layer.keyframes.x ?? []), ...(layer.keyframes.y ?? [])].map((keyframe) => keyframe.frame))].sort((a, b) => a - b);
  if (frames.length < 2) return null;
  const [first, last] = [frames[0], frames[frames.length - 1]];
  const steps = Math.min(PATH_SAMPLES, last - first);
  const curve = Array.from({ length: steps + 1 }, (_, index) => anchorAt(layers, layer, first + ((last - first) * index) / steps));
  return { id: layer.id, curve, dots: frames.map((frame) => ({ frame, at: anchorAt(layers, layer, frame) })) };
}

export function shownPath(store: StudioStore): MotionPath | null {
  const [layer, ...rest] = store.selected();
  if (layer === undefined || rest.length > 0 || !stageSettings(store).motionPath() || stageSettings(store).mode() !== null) return null;
  return layer.kind === "audio" ? null : motionPathOf(store.layers(), layer);
}
