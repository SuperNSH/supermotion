import { transitionSpan } from "./native-studio-eval";
import { baseValue, type StudioLayer } from "./native-studio-model";
import { trackOf, type TrackProp } from "./native-studio-reducer";
import { volumeLevel } from "./native-studio-timeline-math";
import type { Timeline } from "./native-studio-timeline-model";
import { rowAt, type CompRow, type LayerRow, type PropRow, type Row, type SequenceRow } from "./native-studio-timeline-rows";

export type Point = { x: number; y: number };
export type Band = { top: number; height: number };
type ClipBands = { film: Band | null; wave: Band | null };
export type ClipZone = "body" | "start" | "end" | "fadeIn" | "fadeOut" | "volume" | "transitionIn" | "transitionOut";
export type Hit =
  | { zone: "empty"; row: Row | null }
  | { zone: "base"; row: SequenceRow | CompRow }
  | { zone: ClipZone; row: LayerRow }
  | { zone: "key"; row: PropRow; frame: number }
  | { zone: "stretchStart" | "stretchEnd"; row: PropRow; pivot: number; frame: number };

export const CLIP_HEAD = 15;
const EDGE = 7;
const FADE_INSET = 12;
export const STRETCH_BAND = 7;
const HANDLE_REACH = 6;
const KEY_REACH = 7;
const LINE_REACH = 4;
const FILM_SHARE = 0.58;
const TALL = 60;

export function soundIn(tl: Timeline, layer: StudioLayer): boolean {
  if (layer.media === null || layer.src === null) return false;
  if (layer.kind === "audio") return true;
  const info = tl.strips.info(layer.src);
  return info.status !== "ready" || info.value.hasAudio !== false;
}

export function clipBands(layer: StudioLayer, height: number, sound: boolean): ClipBands {
  const room = height - CLIP_HEAD - 1;
  if (room < 12) return { film: null, wave: null };
  const whole: Band = { top: CLIP_HEAD, height: room };
  if (layer.kind === "audio") return { film: null, wave: whole };
  if (layer.kind === "image") return { film: whole, wave: null };
  if (layer.kind !== "video") return { film: null, wave: null };
  if (!sound) return { film: whole, wave: null };
  const film = Math.round(room * FILM_SHARE);
  return { film: { top: CLIP_HEAD, height: film }, wave: { top: CLIP_HEAD + film, height: room - film } };
}

export function hasVolumeLine(layer: StudioLayer, height: number, bands: ClipBands): boolean {
  return bands.wave !== null && (layer.kind === "audio" || height >= TALL);
}

export function volumeY(band: Band, volume: number): number {
  return band.top + band.height - 1 - volumeLevel(volume) * (band.height - 2);
}

export function fadeX(fade: number, px: number, width: number): number {
  return Math.min(Math.max(FADE_INSET, fade * px), Math.max(FADE_INSET, width - FADE_INSET));
}

export function fadeY(band: Band): number {
  return band.top + 3;
}

export function hasFadeHandles(width: number): boolean {
  return width > 5 * FADE_INSET;
}

export function hasTransitionHandles(height: number): boolean {
  return height > CLIP_HEAD * 2;
}

export type TransitionReach = { near: number; far: number };

export function transitionPx(layer: StudioLayer, edge: "in" | "out", px: number): TransitionReach | null {
  const transition = edge === "in" ? layer.transitionIn : layer.transitionOut;
  if (transition === null) return null;
  const { start, length } = transitionSpan(transition, layer.duration, false);
  return { near: start * px, far: (start + length) * px };
}

function clipZone(tl: Timeline, row: LayerRow, x: number, y: number): ClipZone | null {
  const { layer } = row;
  const px = tl.px();
  const left = tl.x(row.origin + layer.from);
  const width = Math.max(2, layer.duration * px);
  const at = x - left;
  if (at < -1 || at > width + 1) return null;
  const edge = Math.min(EDGE, width / 4);
  const near = (target: number): boolean => Math.abs(at - target) <= HANDLE_REACH;
  const bands = clipBands(layer, row.height, soundIn(tl, layer));
  if (bands.wave !== null && hasFadeHandles(width) && layer.media !== null && Math.abs(y - fadeY(bands.wave)) <= HANDLE_REACH) {
    if (near(fadeX(layer.media.fadeIn, px, width))) return "fadeIn";
    if (near(width - fadeX(layer.media.fadeOut, px, width))) return "fadeOut";
  }
  if (y <= CLIP_HEAD && hasTransitionHandles(row.height)) {
    const into = transitionPx(layer, "in", px);
    const out = transitionPx(layer, "out", px);
    if (into !== null && into.far > edge && near(into.far)) return "transitionIn";
    if (out !== null && out.far > edge && near(width - out.far)) return "transitionOut";
  }
  if (at <= edge) return "start";
  if (at >= width - edge) return "end";
  if (bands.wave !== null && hasVolumeLine(layer, row.height, bands) && Math.abs(y - volumeY(bands.wave, baseValue(layer, "volume"))) <= LINE_REACH) return "volume";
  return "body";
}

export function selectedFramesOf(tl: Timeline, id: string, prop: TrackProp): number[] {
  return tl.store.ui().selectedKeyframes.filter((key) => key.id === id && key.prop === prop).map(({ frame }) => frame).sort((a, b) => a - b);
}

function keyHit(tl: Timeline, row: PropRow, x: number, y: number): Hit {
  const { layer, prop } = row;
  const start = row.origin + layer.from;
  const chosen = selectedFramesOf(tl, layer.id, prop);
  if (chosen.length > 1 && y <= STRETCH_BAND) {
    const first = chosen[0];
    const last = chosen[chosen.length - 1];
    if (Math.abs(tl.x(start + first) - x) <= KEY_REACH) return { zone: "stretchStart", row, pivot: start + last, frame: start + first };
    if (Math.abs(tl.x(start + last) - x) <= KEY_REACH) return { zone: "stretchEnd", row, pivot: start + first, frame: start + last };
  }
  let best: number | null = null;
  let gap = KEY_REACH;
  for (const { frame } of trackOf(layer, prop)) {
    const distance = Math.abs(tl.x(start + frame) - x);
    if (distance > gap) continue;
    gap = distance;
    best = frame;
  }
  return best === null ? { zone: "empty", row } : { zone: "key", row, frame: best };
}

export function hitAt(tl: Timeline, { x, y }: Point): Hit {
  const at = y + tl.scrollTop();
  const row = rowAt(tl.rows(), at);
  if (row === null) return { zone: "empty", row };
  if (row.kind === "prop") return keyHit(tl, row, x, at - row.top);
  if (row.kind === "layer") {
    const zone = clipZone(tl, row, x, at - row.top);
    return zone === null ? { zone: "empty", row } : { zone, row };
  }
  const from = row.kind === "comp" ? 0 : row.sequence.from;
  const end = row.kind === "comp" ? tl.duration() : (row.sequence.end ?? tl.duration());
  return x >= tl.x(from) && x <= tl.x(end) ? { zone: "base", row } : { zone: "empty", row };
}
