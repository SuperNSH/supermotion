import { KEYFRAME_PROPS, COLOR_PROPS, type StudioLayer } from "./native-studio-model";
import type { TrackProp } from "./native-studio-reducer";

export type RowSize = "compact" | "normal" | "tall";
export type BaseSpan = { from: number; end: number | null; name?: string | null; depth: number };
type Placed = { key: string; top: number; height: number; depth: number };
type OfLayer = { layer: StudioLayer; origin: number; locked: boolean; hidden: boolean };
export type LayerRow = Placed & OfLayer & { kind: "layer"; folded: boolean; expanded: boolean };
export type PropRow = Placed & OfLayer & { kind: "prop"; prop: TrackProp };
export type SequenceRow = Placed & { kind: "sequence"; index: number; sequence: BaseSpan };
export type CompRow = Placed & { kind: "comp" };
export type Row = LayerRow | PropRow | SequenceRow | CompRow;
export type DropPlace = { parent: string | null; index: number; y: number; depth: number; into: string | null };

const ROW_HEIGHTS: Record<RowSize, number> = { compact: 24, normal: 44, tall: 76 };
const PROP_ROW_HEIGHT = 26;
const BASE_ROW_HEIGHT = 24;
const ROW_GAP = 1;
const INTO_ZONE = 0.3;

export function hasAnimatedProps(layer: StudioLayer): boolean {
  for (const prop of KEYFRAME_PROPS) if ((layer.keyframes[prop]?.length ?? 0) > 0) return true;
  for (const prop of COLOR_PROPS) if ((layer.colorKeyframes[prop]?.length ?? 0) > 0) return true;
  return false;
}

export function animatedProps(layer: StudioLayer): TrackProp[] {
  const numbers = KEYFRAME_PROPS.filter((prop) => (layer.keyframes[prop]?.length ?? 0) > 0);
  const colors = COLOR_PROPS.filter((prop) => (layer.colorKeyframes[prop]?.length ?? 0) > 0);
  return [...numbers, ...colors];
}

export type RowInput = {
  layers: readonly StudioLayer[];
  sequences: readonly BaseSpan[];
  size: RowSize;
  folded: ReadonlySet<string>;
  expanded: ReadonlySet<string>;
};

function sameRow(a: Row, b: Row): boolean {
  const left = a as unknown as Record<string, unknown>;
  const right = b as unknown as Record<string, unknown>;
  return Object.keys(right).every((key) => Object.is(left[key], right[key]));
}

export function buildRows({ layers, sequences, size, folded, expanded }: RowInput, previous: readonly Row[] = []): Row[] {
  const known = new Map(previous.map((row) => [row.key, row]));
  const rows: Row[] = [];
  let top = 0;
  const add = (row: Row): void => {
    const before = known.get(row.key);
    rows.push(before !== undefined && sameRow(before, row) ? before : row);
    top += row.height + ROW_GAP;
  };
  type Open = { origin: number; depth: number; locked: boolean; hidden: boolean; open: boolean };
  const groups = new Map<string, Open>();
  for (let index = layers.length - 1; index >= 0; index--) {
    const layer = layers[index];
    const parent = layer.parent === null ? undefined : groups.get(layer.parent);
    const depth = parent === undefined ? 0 : parent.depth + 1;
    const locked = layer.locked || (parent?.locked ?? false);
    const hidden = !layer.visible || (parent?.hidden ?? false);
    const origin = parent?.origin ?? 0;
    const shut = layer.kind === "group" && folded.has(layer.id);
    const shown = parent?.open ?? true;
    if (layer.kind === "group") groups.set(layer.id, { origin: origin + layer.from, depth, locked, hidden, open: shown && !shut });
    if (!shown) continue;
    const props = expanded.has(layer.id) ? animatedProps(layer) : [];
    add({ kind: "layer", key: layer.id, layer, origin, depth, locked, hidden, folded: shut, expanded: props.length > 0, top, height: ROW_HEIGHTS[size] });
    for (const prop of props) add({ kind: "prop", key: `${layer.id}/${prop}`, layer, prop, origin, depth, locked, hidden, top, height: PROP_ROW_HEIGHT });
  }
  sequences.forEach((sequence, index) => add({ kind: "sequence", key: `sequence-${index}`, index, sequence, depth: Math.max(0, sequence.depth - 1), top, height: BASE_ROW_HEIGHT }));
  add({ kind: "comp", key: "comp", depth: 0, top, height: BASE_ROW_HEIGHT });
  const same = rows.length === previous.length && rows.every((row, index) => row === previous[index]);
  return same ? (previous as Row[]) : rows;
}

export function rowsHeight(rows: readonly Row[]): number {
  const last = rows[rows.length - 1];
  return last === undefined ? 0 : last.top + last.height;
}

function rowIndexAt(rows: readonly Row[], y: number): number {
  let low = 0;
  let high = rows.length - 1;
  while (low < high) {
    const middle = (low + high + 1) >> 1;
    if (rows[middle].top <= y) low = middle;
    else high = middle - 1;
  }
  return low;
}

export function rowAt(rows: readonly Row[], y: number): Row | null {
  if (rows.length === 0 || y < 0) return null;
  const row = rows[rowIndexAt(rows, y)];
  return y < row.top + row.height + ROW_GAP ? row : null;
}

export function rowsWithin(rows: readonly Row[], top: number, bottom: number): Row[] {
  if (rows.length === 0) return [];
  const first = rowIndexAt(rows, Math.max(0, top));
  let last = first;
  while (last < rows.length && rows[last].top < bottom) last += 1;
  return rows.slice(first, last);
}

export function dropPlace(rows: readonly Row[], layers: readonly StudioLayer[], y: number, moving: ReadonlySet<string>): DropPlace | null {
  const siblings = (parent: string | null): StudioLayer[] => layers.filter((layer) => layer.parent === parent && !moving.has(layer.id));
  const base = rows.findIndex((row) => row.kind === "sequence" || row.kind === "comp");
  const bottom = rows[base]?.top ?? rowsHeight(rows);
  if (y >= bottom) return { parent: null, index: 0, y: bottom, depth: 0, into: null };
  const row = rowAt(rows, Math.max(0, y));
  if (row === null || (row.kind !== "layer" && row.kind !== "prop") || moving.has(row.layer.id)) return null;
  const head = rows.find((item): item is LayerRow => item.kind === "layer" && item.layer === row.layer);
  if (head === undefined) return null;
  const { layer, depth } = row;
  const start = rows.indexOf(head);
  let end = start + 1;
  while (rows[end]?.kind === "prop") end += 1;
  const after = rows[end]?.top ?? rowsHeight(rows);
  const at = row === head ? (y - row.top) / row.height : 1;
  const inside = (line: number): DropPlace => ({ parent: layer.id, index: siblings(layer.id).length, y: line, depth: depth + 1, into: layer.id });
  if (layer.kind === "group" && at >= INTO_ZONE && (!head.folded || at <= 1 - INTO_ZONE)) return inside(after);
  const own = siblings(layer.parent).indexOf(layer);
  if (at < 0.5) return { parent: layer.parent, index: own + 1, y: row.top, depth, into: null };
  return { parent: layer.parent, index: own, y: after, depth, into: null };
}
