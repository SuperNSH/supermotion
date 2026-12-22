import { untracked } from "nsh";

import { blockOf, layerById, lockedIn, transitionSpan } from "./native-studio-eval";
import { baseValue, clamp, MAX_TRANSITION, type StudioLayer } from "./native-studio-model";
import { gestureBase, trackOf, type KeyframeRef, type StudioAction } from "./native-studio-reducer";
import { neighbourAt, rootsOf, type ClipEdge } from "./native-studio-timeline-edits";
import { clipBands, soundIn, type Hit, type Point } from "./native-studio-timeline-hit";
import { deltaText, gainText, snapDelta, sortedFrames, timeText, volumeAtLevel, volumeLevel, type Snap } from "./native-studio-timeline-math";
import { timelineFormat, timelineRipple, timelineSnapping, type Cursor, type Timeline } from "./native-studio-timeline-model";
import { animatedProps, dropPlace, rowsWithin, type DropPlace, type LayerRow } from "./native-studio-timeline-rows";
import { previewSequences } from "./host";

export type Keys = { alt: boolean; shift: boolean; mod: boolean };
export type Session = {
  cursor: Cursor;
  scrolls: "x" | "y" | "xy" | "none";
  move: (at: Point, keys: Keys) => void;
  end: (at: Point, keys: Keys) => void;
  cancel: () => void;
};
type Step = { actions: StudioAction[]; tip?: () => string; snap?: number | null };

const SLOP = 3;
const EDGE_ZONE = 28;
const SCROLL_SPEED = 0.35;
const TICK_MS = 16;
const ROW_SWITCH = 0.6;
const ABOVE_POINTER = 30;

export class Dragger {
  private readonly tl: Timeline;
  private session: Session | null = null;
  private start: Point = { x: 0, y: 0 };
  private at: Point = { x: 0, y: 0 };
  private keys: Keys = { alt: false, shift: false, mod: false };
  private moved = false;
  private ticker: ReturnType<typeof setInterval> | null = null;
  private click: (() => void) | null = null;

  constructor(tl: Timeline) {
    this.tl = tl;
  }

  begin(at: Point, session: Session | null, click: (() => void) | null, keys: Keys): void {
    this.cancel();
    this.session = session;
    this.click = click;
    this.start = at;
    this.at = at;
    this.keys = keys;
    this.moved = false;
  }

  get holding(): boolean {
    return this.session !== null || this.click !== null;
  }

  move(at: Point, keys: Keys): void {
    if (this.session === null) return;
    if (!this.moved) {
      if (Math.hypot(at.x - this.start.x, at.y - this.start.y) < SLOP) return;
      this.moved = true;
      this.tl.dragging.set(true);
      this.tl.cursor.set(this.session.cursor);
      if (this.session.scrolls !== "none") this.ticker = setInterval(() => this.autoScroll(), TICK_MS);
    }
    const same = this.at.x === at.x && this.at.y === at.y && this.keys.shift === keys.shift && this.keys.alt === keys.alt && this.keys.mod === keys.mod;
    this.at = at;
    this.keys = keys;
    if (!same) this.session.move(at, keys);
  }

  release(): void {
    const { session, click } = this;
    if (session !== null && this.moved) {
      this.settle();
      session.end(this.at, this.keys);
    } else {
      this.settle();
      click?.();
    }
  }

  cancel(): boolean {
    const { session } = this;
    const running = session !== null && this.moved;
    this.settle();
    if (running) session.cancel();
    return running;
  }

  private settle(): void {
    if (this.ticker !== null) clearInterval(this.ticker);
    this.ticker = null;
    this.session = null;
    this.click = null;
    if (!this.moved) return;
    this.moved = false;
    const { tl } = this;
    tl.dragging.set(false);
    tl.tip.set(null);
    tl.snapAt.set(null);
    tl.drop.set(null);
    tl.marquee.set(null);
  }

  private autoScroll(): void {
    const { tl, session } = this;
    if (session === null) return;
    const push = (at: number, size: number): number => (at < EDGE_ZONE ? at - EDGE_ZONE : at > size - EDGE_ZONE ? at - size + EDGE_ZONE : 0);
    const dx = session.scrolls === "y" ? 0 : clamp(push(this.at.x, tl.laneWidth()), -80, 80) * SCROLL_SPEED;
    const dy = session.scrolls !== "x" ? clamp(push(this.at.y, tl.laneHeight()), -80, 80) * SCROLL_SPEED : 0;
    if (dx === 0 && dy === 0) return;
    const before = [tl.view().start, tl.scrollTop()];
    tl.scrollBy(dx, dy);
    if (before[0] !== tl.view().start || before[1] !== tl.scrollTop()) session.move(this.at, this.keys);
  }
}

export function snapTargets(tl: Timeline, skip: ReadonlySet<string>, skipKeys: ReadonlySet<string> = new Set()): number[] {
  const { store } = tl;
  const { inFrame, outFrame } = store.ui();
  const frames: number[] = [0, tl.duration(), store.frame()];
  if (inFrame !== null) frames.push(inFrame);
  if (outFrame !== null) frames.push(outFrame);
  for (const marker of store.markers()) frames.push(marker.frame);
  for (const { from, end } of previewSequences()) frames.push(from, end ?? tl.duration());
  for (const row of tl.rows()) {
    if (row.kind !== "layer" || skip.has(row.layer.id)) continue;
    const { id, from, duration } = row.layer;
    const start = row.origin + from;
    frames.push(start, start + duration);
    for (const prop of animatedProps(row.layer)) for (const { frame } of trackOf(row.layer, prop)) if (skipKeys.size === 0 || !skipKeys.has(`${id}/${prop}/${frame}`)) frames.push(start + frame);
  }
  return sortedFrames(frames);
}

export function snapped(tl: Timeline, points: readonly number[], delta: number, targets: readonly number[], keys: Keys): Snap {
  return timelineSnapping() && !keys.shift ? snapDelta(points, delta, targets, tl.px()) : { delta: Math.round(delta), at: null };
}

export function replayed(tl: Timeline, label: string, cursor: Cursor, scrolls: Session["scrolls"], startX: number, stepOf: (delta: number, at: Point, keys: Keys) => Step, finish?: (at: Point) => StudioAction[]): Session {
  const { store } = tl;
  store.endGesture();
  const base = gestureBase(store.state());
  const origin = tl.frameAt(startX);
  let sent = "";
  let actions: StudioAction[] = [];
  const replay = (next: StudioAction[]): void => store.dispatch({ type: "REPLAY_GESTURE", base, actions: next, label });
  return {
    cursor,
    scrolls,
    move: (at, keys) => {
      const step = stepOf(tl.frameAt(at.x) - origin, at, keys);
      const key = JSON.stringify(step.actions);
      if (key !== sent) {
        sent = key;
        actions = step.actions;
        replay(actions);
      }
      tl.snapAt.set(step.snap ?? null);
      tl.tip.set(step.tip === undefined ? null : { x: at.x, y: at.y - ABOVE_POINTER, text: step.tip() });
    },
    end: (at) => {
      const last = finish?.(at) ?? [];
      if (last.length > 0) replay([...actions, ...last]);
      store.endGesture();
    },
    cancel: () => {
      replay([]);
      store.endGesture();
    },
  };
}

export const say = (tl: Timeline, frame: number): string => timeText(frame, tl.fps(), timelineFormat());
export const sayDelta = (tl: Timeline, frames: number): string => deltaText(frames, tl.fps(), timelineFormat());

function movable(tl: Timeline, id: string): string[] {
  const layers = tl.store.layers();
  const chosen = tl.selectedIds().has(id) ? tl.store.selection() : [id];
  return rootsOf(layers, chosen).filter((layer) => !lockedIn(layers, layer)).map((layer) => layer.id);
}

function insideOf(layers: readonly StudioLayer[], ids: readonly string[]): Set<string> {
  return new Set(ids.flatMap((id) => blockOf(layers, layerById(layers, id) as StudioLayer).map((layer) => layer.id)));
}

export function moveClips(tl: Timeline, row: LayerRow, start: Point, keys: Keys): Session {
  const { store } = tl;
  const { layer } = row;
  const layers = store.layers();
  const ids = movable(tl, layer.id);
  const moving = insideOf(layers, ids);
  const copies = keys.alt;
  const targets = snapTargets(tl, copies ? new Set() : moving);
  const spans = ids.map((id) => layerById(layers, id)).filter((item): item is StudioLayer => item !== undefined).map((item) => [tl.startOf(item), tl.startOf(item) + item.duration]);
  const own = tl.startOf(layer);
  const points = sortedFrames([own, own + layer.duration, Math.min(...spans.map(([from]) => from)), Math.max(...spans.map(([, end]) => end))]);
  const select: StudioAction[] = tl.selectedIds().has(layer.id) ? [] : [{ type: "SELECT_LAYERS", ids: [layer.id] }];
  let place: DropPlace | null = null;
  const inner = replayed(tl, copies ? "Duplicate" : ids.length > 1 ? "Move clips" : "Move clip", "grabbing", "xy", start.x, (delta, at, now) => {
    const snap = snapped(tl, points, delta, targets, now);
    const away = Math.abs(at.y - start.y) > row.height * ROW_SWITCH;
    place = away ? dropPlace(tl.rows(), store.layers(), at.y + tl.scrollTop(), copies ? new Set() : moving) : null;
    tl.drop.set(place);
    const actions: StudioAction[] = copies ? [{ type: "DUPLICATE_SELECTED", delta: snap.delta }] : [{ type: "MOVE_CLIPS", ids, delta: snap.delta }];
    return {
      actions: [...select, ...actions],
      snap: snap.at,
      tip: () => {
        const now = copies ? own + snap.delta : tl.startOf(layerById(store.layers(), layer.id) ?? layer);
        return `${say(tl, now)}  ${sayDelta(tl, now - own)}`;
      },
    };
  }, () => (place === null ? [] : [{ type: "MOVE_LAYERS_TO", ids: copies ? store.selection() : ids, index: place.index, parent: place.parent }]));
  return inner;
}

export function moveRows(tl: Timeline, id: string): Session {
  const { store } = tl;
  const ids = movable(tl, id);
  const moving = insideOf(store.layers(), ids);
  let place: DropPlace | null = null;
  return {
    cursor: "grabbing",
    scrolls: "y",
    move: (at) => {
      place = dropPlace(tl.rows(), store.layers(), at.y + tl.scrollTop(), moving);
      tl.drop.set(place);
    },
    end: () => {
      if (place === null) return;
      store.endGesture();
      store.dispatch({ type: "MOVE_LAYERS_TO", ids, index: place.index, parent: place.parent });
    },
    cancel: () => {},
  };
}

type TrimMode = "trim" | "ripple" | "roll";

export function trimClip(tl: Timeline, row: LayerRow, edge: ClipEdge, start: Point, keys: Keys): Session {
  const { store } = tl;
  const { layer } = row;
  const layers = store.layers();
  const partner = keys.alt ? neighbourAt(layers, layer, edge) : null;
  const mode: TrimMode = partner !== null ? "roll" : keys.mod || timelineRipple() ? "ripple" : "trim";
  const ids = mode === "trim" ? movable(tl, layer.id) : [layer.id];
  const skip = insideOf(layers, partner === null ? ids : [layer.id, partner.id]);
  const targets = snapTargets(tl, skip);
  const edgeOf = (item: StudioLayer): number => tl.startOf(item) + (edge === "start" ? 0 : item.duration);
  const from = edgeOf(layer);
  const starts = new Map(ids.map((id) => [id, edgeOf(layerById(layers, id) ?? layer)]));
  const select: StudioAction[] = tl.selectedIds().has(layer.id) ? [] : [{ type: "SELECT_LAYERS", ids: [layer.id] }];
  const actionsAt = (delta: number): StudioAction[] => {
    if (mode === "ripple") return [{ type: "RIPPLE_TRIM", id: layer.id, edge, to: from + delta }];
    if (partner !== null) return [{ type: "ROLL_CLIPS", left: edge === "end" ? layer.id : partner.id, right: edge === "end" ? partner.id : layer.id, to: from + delta }];
    return ids.map((id): StudioAction => (edge === "start" ? { type: "TRIM_CLIP_START", id, from: (starts.get(id) ?? from) + delta } : { type: "TRIM_CLIP_END", id, end: (starts.get(id) ?? from) + delta }));
  };
  const labels: Record<TrimMode, string> = { trim: edge === "start" ? "Trim start" : "Trim end", ripple: "Ripple trim", roll: "Roll edit" };
  return replayed(tl, labels[mode], mode === "roll" ? "col-resize" : "ew-resize", "x", start.x, (delta, _at, now) => {
    const snap = snapped(tl, [from], delta, targets, now);
    return {
      actions: [...select, ...actionsAt(snap.delta)],
      snap: snap.at,
      tip: () => {
        const next = layerById(store.layers(), layer.id) ?? layer;
        const moved = edge === "start" ? layer.duration - next.duration : next.duration - layer.duration;
        const name = mode === "trim" ? "" : `${labels[mode]}  `;
        return `${name}${say(tl, from + moved)}  ${sayDelta(tl, moved)}  (${say(tl, next.duration)})`;
      },
    };
  });
}

export function slipClip(tl: Timeline, row: LayerRow, start: Point): Session | null {
  const { layer } = row;
  const { media, src } = layer;
  if (media === null || src === null) return null;
  const info = tl.strips.info(src);
  const seconds = info.status === "ready" ? info.value.seconds : undefined;
  const used = (layer.duration * media.rate) / tl.fps();
  const most = seconds === undefined || media.loop ? Infinity : Math.max(media.trim, seconds - used);
  return replayed(tl, "Slip clip", "ew-resize", "none", start.x, (delta) => {
    const trim = clamp(media.trim + (media.reverse ? 1 : -1) * ((Math.round(delta) * media.rate) / tl.fps()), 0, most);
    return {
      actions: [{ type: "SLIP_CLIP", id: layer.id, seconds: trim - media.trim }],
      tip: () => `Source from ${trim.toFixed(2)}s  ${trim >= media.trim ? "+" : "−"}${Math.abs(trim - media.trim).toFixed(2)}s`,
    };
  });
}

export function dragFade(tl: Timeline, row: LayerRow, edge: "fadeIn" | "fadeOut", start: Point): Session | null {
  const { layer } = row;
  const { media } = layer;
  if (media === null) return null;
  const other = edge === "fadeIn" ? media.fadeOut : media.fadeIn;
  return replayed(tl, edge === "fadeIn" ? "Fade in" : "Fade out", "ew-resize", "none", start.x, (delta) => {
    const frames = clamp(Math.round(media[edge] + (edge === "fadeIn" ? delta : -delta)), 0, Math.max(0, layer.duration - other));
    return { actions: [{ type: "SET_MEDIA", id: layer.id, patch: { [edge]: frames } }], tip: () => `${edge === "fadeIn" ? "Fade in" : "Fade out"}  ${say(tl, frames)}` };
  });
}

export function dragVolume(tl: Timeline, row: LayerRow, start: Point): Session | null {
  const { layer } = row;
  const band = clipBands(layer, row.height, soundIn(tl, layer)).wave;
  if (layer.media === null || band === null) return null;
  const keyed = layer.keyframes.volume ?? [];
  const from = volumeLevel(baseValue(layer, "volume"));
  return replayed(tl, "Change volume", "ns-resize", "none", start.x, (_delta, at) => {
    const by = (start.y - at.y) / Math.max(1, band.height - 2);
    const moved = (volume: number): number => Math.round(volumeAtLevel(volumeLevel(volume) + by) * 100) / 100;
    const unity = Math.abs(from + by - volumeLevel(1)) < 0.02 ? 1 : Math.round(volumeAtLevel(from + by) * 100) / 100;
    if (keyed.length === 0) return { actions: [{ type: "SET_MEDIA", id: layer.id, patch: { volume: unity } }], tip: () => gainText(unity) };
    const actions = keyed.map((keyframe): StudioAction => ({ type: "SET_KEYFRAME", id: layer.id, prop: "volume", frame: keyframe.frame, value: moved(keyframe.value), easing: keyframe.easing }));
    return { actions, tip: () => `Every keyframe  ${deltaText(Math.round(by * 100), 100, "frames").replace("f", "%")}` };
  });
}

export function dragTransition(tl: Timeline, row: LayerRow, edge: "in" | "out", start: Point): Session | null {
  const { layer } = row;
  const transition = edge === "in" ? layer.transitionIn : layer.transitionOut;
  if (transition === null) return null;
  const { start: delay, length: first } = transitionSpan(transition, layer.duration, false);
  const most = Math.min(MAX_TRANSITION, layer.duration - delay);
  return replayed(tl, "Change transition", "ew-resize", "none", start.x, (delta) => {
    const duration = clamp(Math.round(first + (edge === "in" ? delta : -delta)), 1, most);
    return { actions: [{ type: "SET_TRANSITION", id: layer.id, edge, transition: { ...transition, duration } }], tip: () => `${transition.kind}  ${say(tl, duration)}` };
  });
}

export const refKey = ({ id, prop, frame }: KeyframeRef): string => `${id}/${prop}/${frame}`;

export function moveKeys(tl: Timeline, hit: Extract<Hit, { zone: "key" }>, start: Point, keys: Keys): Session {
  const { store } = tl;
  const { layer, prop, origin } = hit.row;
  const ref: KeyframeRef = { id: layer.id, prop, frame: hit.frame };
  const chosen = tl.selectedKeys().has(refKey(ref)) ? store.ui().selectedKeyframes : [ref];
  const select: StudioAction[] = chosen.length === 1 ? [{ type: "SELECT_KEYFRAMES", keys: chosen }] : [];
  const own = origin + layer.from + hit.frame;
  const index = chosen.findIndex((key) => refKey(key) === refKey(ref));
  const targets = snapTargets(tl, new Set(), new Set(chosen.map(refKey)));
  const copies = keys.alt;
  return replayed(tl, copies ? "Duplicate keyframes" : "Move keyframes", "grabbing", "x", start.x, (delta, _at, now) => {
    const snap = snapped(tl, [own], delta, targets, now);
    return {
      actions: [...select, copies ? { type: "DUPLICATE_KEYFRAMES", keys: chosen, delta: snap.delta } : { type: "MOVE_KEYFRAMES", keys: chosen, delta: snap.delta }],
      snap: snap.at,
      tip: () => {
        const by = copies ? snap.delta : (store.ui().selectedKeyframes[index]?.frame ?? hit.frame) - hit.frame;
        return `${say(tl, own + by)}  ${sayDelta(tl, by)}`;
      },
    };
  });
}

export function stretchKeys(tl: Timeline, hit: Extract<Hit, { zone: "stretchStart" | "stretchEnd" }>, start: Point): Session {
  const { store } = tl;
  const keys = store.ui().selectedKeyframes;
  const { pivot, frame } = hit;
  const targets = snapTargets(tl, new Set(), new Set(keys.map(refKey)));
  return replayed(tl, "Stretch keyframes", "ew-resize", "x", start.x, (delta, _at, now) => {
    const snap = snapped(tl, [frame], delta, targets, now);
    const factor = Math.max(0.01, (frame + snap.delta - pivot) / (frame - pivot));
    return { actions: [{ type: "SCALE_KEYFRAMES", keys, pivot, factor }], snap: snap.at, tip: () => `${Math.round(factor * 100)}%  ${sayDelta(tl, snap.delta)}` };
  });
}

export function marqueeClips(tl: Timeline, start: Point, keys: Keys, onKeys: boolean): Session {
  const { store } = tl;
  const base = gestureBase(store.state());
  const from = { frame: tl.frameAt(start.x), y: start.y + tl.scrollTop() };
  const extend = keys.shift || keys.mod;
  const before = extend ? base.selectedIds : [];
  const beforeKeys = extend ? base.selectedKeyframes : [];
  return {
    cursor: "crosshair",
    scrolls: "xy",
    move: (at) => {
      const y = at.y + tl.scrollTop();
      const box = { left: Math.min(tl.x(from.frame), at.x), right: Math.max(tl.x(from.frame), at.x), top: Math.min(from.y, y), bottom: Math.max(from.y, y) };
      tl.marquee.set(box);
      const first = tl.frameAt(box.left);
      const last = tl.frameAt(box.right);
      const rows = rowsWithin(tl.rows(), box.top, box.bottom);
      if (onKeys) {
        const inside = rows.flatMap((row): KeyframeRef[] => {
          if (row.kind !== "prop" || row.locked) return [];
          const origin = row.origin + row.layer.from;
          return trackOf(row.layer, row.prop).filter(({ frame }) => origin + frame >= first && origin + frame <= last).map(({ frame }) => ({ id: row.layer.id, prop: row.prop, frame }));
        });
        store.dispatch({ type: "SELECT_KEYFRAMES", keys: [...beforeKeys, ...inside] });
        return;
      }
      const inside = rows.flatMap((row) => (row.kind === "layer" && row.origin + row.layer.from < last && row.origin + row.layer.from + row.layer.duration > first ? [row.layer.id] : []));
      store.dispatch({ type: "SELECT_LAYERS", ids: [...before, ...inside] });
    },
    end: () => {},
    cancel: () => {
      store.dispatch({ type: "SELECT_LAYERS", ids: base.selectedIds });
      store.dispatch({ type: "SELECT_KEYFRAMES", keys: base.selectedKeyframes });
    },
  };
}

export function panView(tl: Timeline, start: Point): Session {
  const view = untracked(tl.view);
  const top = untracked(tl.scrollTop);
  const px = tl.px();
  return {
    cursor: "grabbing",
    scrolls: "none",
    move: (at) => {
      tl.show({ start: view.start - (at.x - start.x) / px, span: view.span });
      tl.scrollTop.set(clamp(top - (at.y - start.y), 0, tl.mostScroll()));
    },
    end: () => {},
    cancel: () => {
      tl.show(view);
      tl.scrollTop.set(top);
    },
  };
}

export function scrub(tl: Timeline): Session {
  const { store } = tl;
  const before = store.frame();
  const targets = snapTargets(tl, new Set()).filter((frame) => frame !== before);
  return {
    cursor: "ew-resize",
    scrolls: "x",
    move: (at, keys) => {
      const frame = tl.frameAt(at.x);
      const snap = keys.shift ? snapDelta([0], frame, targets, tl.px()) : { delta: Math.round(frame), at: null };
      tl.snapAt.set(snap.at);
      store.dispatch({ type: "SEEK", frame: snap.delta });
    },
    end: () => {},
    cancel: () => store.dispatch({ type: "SEEK", frame: before }),
  };
}

export function dragMarks(tl: Timeline, part: "in" | "out" | "range", start: Point): Session {
  const { store } = tl;
  const { inFrame, outFrame } = store.ui();
  const last = tl.duration() - 1;
  const first = { in: inFrame ?? 0, out: outFrame ?? last };
  const origin = tl.frameAt(start.x);
  const targets = snapTargets(tl, new Set()).filter((frame) => frame !== inFrame && frame !== outFrame);
  return {
    cursor: part === "range" ? "grabbing" : "ew-resize",
    scrolls: "x",
    move: (at, keys) => {
      const points = part === "range" ? [first.in, first.out] : [first[part]];
      const snap = snapped(tl, points, tl.frameAt(at.x) - origin, targets, keys);
      const by = part === "range" ? clamp(snap.delta, -first.in, last - first.out) : snap.delta;
      const next = { in: part === "out" ? first.in : clamp(first.in + by, 0, part === "in" ? first.out : last), out: part === "in" ? first.out : clamp(first.out + by, part === "out" ? first.in : 0, last) };
      store.dispatch({ type: "SET_MARKS", inFrame: next.in, outFrame: next.out });
      tl.snapAt.set(snap.at);
      tl.tip.set({ x: at.x, y: 0, text: `${say(tl, next.in)} – ${say(tl, next.out)}  (${say(tl, next.out - next.in + 1)})` });
    },
    end: () => {},
    cancel: () => store.dispatch({ type: "SET_MARKS", inFrame, outFrame }),
  };
}

export function moveMarker(tl: Timeline, frame: number, start: Point): Session {
  const taken = new Set(tl.store.markers().map((marker) => marker.frame).filter((other) => other !== frame));
  const targets = snapTargets(tl, new Set()).filter((target) => target !== frame && !taken.has(target));
  const free = (wanted: number): number => {
    const last = tl.duration() - 1;
    for (let away = 0; away <= last; away++) for (const at of [wanted + away, wanted - away]) if (at >= 0 && at <= last && !taken.has(at)) return at;
    return frame;
  };
  return replayed(tl, "Move marker", "grabbing", "x", start.x, (delta, _at, now) => {
    const snap = snapped(tl, [frame], delta, targets, now);
    const next = free(clamp(frame + snap.delta, 0, tl.duration() - 1));
    return { actions: [{ type: "UPDATE_MARKER", frame, patch: { frame: next } }], snap: snap.at, tip: () => `${say(tl, next)}  ${sayDelta(tl, next - frame)}` };
  });
}

