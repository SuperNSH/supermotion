import { blockOf, layerById, lockedIn, originOf } from "./native-studio-eval";
import { clamp, type StudioLayer } from "./native-studio-model";

export type ClipEdge = "start" | "end";
type TrimClip = (layers: StudioLayer[], id: string, to: number) => StudioLayer[];
export type ClipTrims = { start: TrimClip; end: TrimClip };

const endOf = (layer: StudioLayer): number => layer.from + layer.duration;

function shifted(layers: StudioLayer[], ids: ReadonlySet<string>, by: number): StudioLayer[] {
  return by === 0 || ids.size === 0 ? layers : layers.map((layer) => (ids.has(layer.id) ? { ...layer, from: layer.from + by } : layer));
}

function followers(layers: readonly StudioLayer[], clip: StudioLayer): StudioLayer[] {
  return layers.filter((layer) => layer.parent === clip.parent && layer.id !== clip.id && layer.from >= endOf(clip) && !lockedIn(layers, layer));
}

export function rippleTrim(layers: StudioLayer[], id: string, edge: ClipEdge, to: number, total: number, trims: ClipTrims): StudioLayer[] {
  const clip = layerById(layers, id);
  if (clip === undefined || lockedIn(layers, clip)) return layers;
  const later = followers(layers, clip);
  const room = total - Math.max(endOf(clip), ...later.map(endOf));
  const origin = originOf(layers, clip);
  const target = Math.round(to) - origin;
  const held = origin + (edge === "end" ? Math.min(target, endOf(clip) + room) : Math.max(target, clip.from - room));
  const trimmed = trims[edge](layers, id, held);
  const next = layerById(trimmed, id);
  if (next === undefined || next === clip) return layers;
  const by = next.duration - clip.duration;
  const back = edge === "start" ? shifted(trimmed, new Set([id]), clip.from - next.from) : trimmed;
  return shifted(back, new Set(later.map((layer) => layer.id)), by);
}

export function rollTrim(layers: StudioLayer[], left: string, right: string, to: number, trims: ClipTrims): StudioLayer[] {
  const before = layerById(layers, left);
  const after = layerById(layers, right);
  if (before === undefined || after === undefined || before.parent !== after.parent || endOf(before) !== after.from) return layers;
  if (lockedIn(layers, before) || lockedIn(layers, after)) return layers;
  const origin = originOf(layers, after);
  const cut = origin + clamp(Math.round(to) - origin, before.from + 1, endOf(after) - 1);
  const opened = trims.start(layers, right, cut);
  const start = layerById(opened, right)?.from ?? after.from;
  return start === after.from ? layers : trims.end(opened, left, origin + start);
}

export function neighbourAt(layers: readonly StudioLayer[], clip: StudioLayer, edge: ClipEdge): StudioLayer | null {
  const touches = (layer: StudioLayer): boolean => layer.id !== clip.id && layer.parent === clip.parent && !lockedIn(layers, layer) && (edge === "end" ? layer.from === endOf(clip) : endOf(layer) === clip.from);
  const at = layers.indexOf(clip);
  return layers.filter(touches).sort((a, b) => Math.abs(layers.indexOf(a) - at) - Math.abs(layers.indexOf(b) - at))[0] ?? null;
}

export function closeGaps(layers: StudioLayer[], ids: readonly string[]): StudioLayer[] {
  const chosen = new Set(ids);
  const spaces = new Map<string | null, StudioLayer[]>();
  for (const layer of layers) {
    if (lockedIn(layers, layer) || !chosen.has(layer.id)) continue;
    spaces.set(layer.parent, [...(spaces.get(layer.parent) ?? []), layer]);
  }
  const moves = new Map<string, number>();
  for (const clips of spaces.values()) {
    clips.sort((a, b) => a.from - b.from);
    let reached = clips[0].from;
    let closed = 0;
    for (const clip of clips) {
      closed += Math.max(0, clip.from - reached);
      reached = Math.max(reached, endOf(clip));
      if (closed > 0) moves.set(clip.id, clip.from - closed);
    }
  }
  return moves.size === 0 ? layers : layers.map((layer) => (moves.has(layer.id) ? { ...layer, from: moves.get(layer.id) ?? layer.from } : layer));
}

export function rootsOf(layers: readonly StudioLayer[], ids: readonly string[]): StudioLayer[] {
  const inside = new Set<string>();
  const chosen = new Set(ids);
  for (const layer of layers) if (chosen.has(layer.id)) for (const item of blockOf(layers, layer)) if (item !== layer) inside.add(item.id);
  return layers.filter((layer) => chosen.has(layer.id) && !inside.has(layer.id));
}

export function scaledFrames(frames: readonly number[], pivot: number, factor: number, duration: number): Map<number, number> | null {
  const out = new Map<number, number>();
  const place = (list: readonly number[], step: 1 | -1): void => {
    let last: number | null = null;
    for (const frame of list) {
      const wanted = Math.round(pivot + (frame - pivot) * factor);
      const next: number = last === null ? wanted : step === 1 ? Math.max(wanted, last + 1) : Math.min(wanted, last - 1);
      out.set(frame, next);
      last = next;
    }
  };
  const sorted = [...new Set(frames)].sort((a, b) => a - b);
  const later = sorted.filter((frame) => frame >= pivot);
  place(later, 1);
  const earlier = sorted.filter((frame) => frame < pivot).reverse();
  place(later.length > 0 && earlier.length > 0 ? [later[0], ...earlier] : earlier, -1);
  const inRange = [...out.values()].every((frame) => frame >= 0 && frame < duration);
  return inRange ? out : null;
}
