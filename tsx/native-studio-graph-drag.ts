import { layerById, lockedIn, originOf } from "./native-studio-eval";
import { isColorProp, type Keyframe, type KeyframeProp, type StudioLayer } from "./native-studio-model";
import { gestureBase, type KeyframeRef, type StudioAction } from "./native-studio-reducer";
import { fitValues, handleOf, speedAt, speedAtFrame, valueAtFrame, valueAtY, valueY, withHandle, withSpeed, type GraphView, type Side } from "./native-studio-graph-math";
import { refKey, replayed, say, sayDelta, snapTargets, snapped, type Keys, type Session } from "./native-studio-timeline-drag";
import type { Point } from "./native-studio-timeline-hit";
import type { Timeline } from "./native-studio-timeline-model";
import { animatedProps } from "./native-studio-timeline-rows";

export type GraphKind = "value" | "speed";
export type Track = { id: string; prop: KeyframeProp; name: string; start: number; locked: boolean; keys: readonly Keyframe[]; layer: StudioLayer };
type GraphHit =
  | { on: "handle"; track: Track; index: number; side: Side }
  | { on: "key"; track: Track; index: number }
  | { on: "curve"; track: Track }
  | { on: "empty" };

const GRAPH_PADDING = 18;
const KEY_REACH = 7;
const CURVE_REACH = 5;
const VALUE_SNAP_PX = 6;
const AXIS_SLOP = 5;
const SPEED_HANDLE_PX = 90;
const FINE: ReadonlySet<KeyframeProp> = new Set(["scale", "scaleX", "scaleY", "opacity", "volume", "brightness", "contrast", "saturate", "letterSpacing"]);

export function graphTracks(tl: Timeline): Track[] {
  const { store } = tl;
  const layers = store.layers();
  const chosen = new Set([...store.selection(), ...store.ui().selectedKeyframes.map(({ id }) => id)]);
  const tracks: Track[] = [];
  for (const layer of [...layers].reverse()) {
    if (chosen.size > 0 && !chosen.has(layer.id)) continue;
    const start = originOf(layers, layer) + layer.from;
    for (const prop of animatedProps(layer)) {
      if (!isColorProp(prop)) tracks.push({ id: layer.id, prop, name: layer.name, start, locked: lockedIn(layers, layer), keys: layer.keyframes[prop] ?? [], layer });
    }
  }
  return tracks;
}

export function focusOf(tl: Timeline, tracks: readonly Track[]): Track[] {
  const chosen = new Set(tl.store.ui().selectedKeyframes.map(({ id, prop }) => `${id}/${prop}`));
  const focused = tracks.filter(({ id, prop }) => chosen.has(`${id}/${prop}`));
  return focused.length > 0 ? focused : [...tracks];
}

export const trackKey = ({ id, prop }: Track): string => `${id}/${prop}`;

export function trackView({ keys }: Track, kind: GraphKind, fps: number): GraphView {
  if (keys.length === 0) return fitValues([]);
  const first = keys[0].frame;
  const last = keys[keys.length - 1].frame;
  const read = kind === "value" ? valueAtFrame : speedAtFrame;
  const values = kind === "value" ? keys.map(({ value }) => value) : [0];
  const steps = Math.min(400, Math.max(1, last - first));
  for (let step = 0; step <= steps; step++) values.push(read(keys, first + ((last - first) * step) / steps) * (kind === "speed" ? fps : 1));
  return fitValues(values);
}

export type Plot = { kind: GraphKind; height: number; views: ReadonlyMap<string, GraphView> };

export function plotY({ height, views }: Plot, track: Track, value: number): number {
  const view = views.get(trackKey(track)) ?? { low: 0, high: 1 };
  return GRAPH_PADDING + valueY(value, view, height - GRAPH_PADDING * 2);
}

function plotValue({ height, views }: Plot, track: Track, y: number): number {
  return valueAtY(y - GRAPH_PADDING, views.get(trackKey(track)) ?? { low: 0, high: 1 }, height - GRAPH_PADDING * 2);
}

export function keyPoint(tl: Timeline, plot: Plot, track: Track, index: number): Point {
  const { frame, value } = track.keys[index];
  const speed = (): number => {
    const next = track.keys[index + 1];
    if (next !== undefined) return speedAt(track.keys[index], next, "out").speed * tl.fps();
    return index === 0 ? 0 : speedAt(track.keys[index - 1], track.keys[index], "in").speed * tl.fps();
  };
  return { x: tl.x(track.start + frame), y: plotY(plot, track, plot.kind === "value" ? value : speed()) };
}

export function handlePoint(tl: Timeline, plot: Plot, track: Track, index: number, side: Side): Point | null {
  const [from, to] = side === "out" ? [track.keys[index], track.keys[index + 1]] : [track.keys[index - 1], track.keys[index]];
  if (from === undefined || to === undefined) return null;
  const handle = handleOf(from, to, side);
  if (handle === null) return null;
  if (plot.kind === "value") return { x: tl.x(track.start + handle.frame), y: plotY(plot, track, handle.value) };
  const { influence, speed } = speedAt(from, to, side);
  const reach = Math.min(SPEED_HANDLE_PX, (to.frame - from.frame) * tl.px()) * influence;
  const own = side === "out" ? from.frame : to.frame;
  return { x: tl.x(track.start + own) + (side === "out" ? reach : -reach), y: plotY(plot, track, speed * tl.fps()) };
}

export function shownHandles(tl: Timeline, track: Track): { index: number; side: Side }[] {
  const chosen = tl.selectedKeys();
  return track.keys.flatMap(({ frame }, index) => (chosen.has(`${track.id}/${track.prop}/${frame}`) ? [{ index, side: "in" as const }, { index, side: "out" as const }] : []));
}

export function graphHit(tl: Timeline, plot: Plot, tracks: readonly Track[], at: Point): GraphHit {
  const near = (point: Point | null, reach: number): boolean => point !== null && Math.hypot(point.x - at.x, point.y - at.y) <= reach;
  for (const track of tracks) {
    for (const { index, side } of shownHandles(tl, track)) if (near(handlePoint(tl, plot, track, index, side), KEY_REACH)) return { on: "handle", track, index, side };
  }
  for (const track of tracks) {
    const index = track.keys.findIndex((_, key) => near(keyPoint(tl, plot, track, key), KEY_REACH));
    if (index >= 0) return { on: "key", track, index };
  }
  const frame = tl.frameAt(at.x);
  const read = plot.kind === "value" ? valueAtFrame : (keys: readonly Keyframe[], local: number) => speedAtFrame(keys, local) * tl.fps();
  const track = tracks.find((item) => Math.abs(plotY(plot, item, read(item.keys, frame - item.start)) - at.y) <= CURVE_REACH);
  return track === undefined ? { on: "empty" } : { on: "curve", track };
}

function rounded(prop: KeyframeProp, value: number): number {
  const scale = FINE.has(prop) ? 1000 : 10;
  return Math.round(value * scale) / scale;
}

function valueText(value: number): string {
  return String(Math.round(value * 100) / 100);
}

export function moveGraphKeys(tl: Timeline, plot: Plot, tracks: readonly Track[], track: Track, index: number, start: Point, keys: Keys): Session {
  const { store } = tl;
  const grabbed = track.keys[index];
  const ref: KeyframeRef = { id: track.id, prop: track.prop, frame: grabbed.frame };
  const chosen = tl.selectedKeys().has(refKey(ref)) ? store.ui().selectedKeyframes : [ref];
  const owners = new Map(tracks.map((item) => [trackKey(item), item]));
  const own = track.start + grabbed.frame;
  const targets = snapTargets(tl, new Set(), new Set(chosen.map(refKey)));
  const levels = track.keys.filter((_, key) => key !== index).map(({ value }) => value);
  const select: StudioAction[] = chosen.length === 1 ? [{ type: "SELECT_KEYFRAMES", keys: chosen }] : [];
  let axis: "x" | "y" | "both" | null = plot.kind === "speed" ? "x" : null;
  return replayed(tl, keys.alt ? "Duplicate keyframes" : "Move keyframes", "grabbing", "x", start.x, (delta, at, now) => {
    const [dx, dy] = [at.x - start.x, at.y - start.y];
    if (axis === null) axis = Math.abs(dx) >= Math.abs(dy) ? "x" : "y";
    if (plot.kind === "value" && ((axis === "x" && Math.abs(dy) > AXIS_SLOP * 2) || (axis === "y" && Math.abs(dx) > AXIS_SLOP * 2))) axis = "both";
    const snap = axis === "y" ? { delta: 0, at: null } : snapped(tl, [own], delta, targets, now);
    let value = grabbed.value;
    if (axis !== "x") {
      value = plotValue(plot, track, plotY(plot, track, grabbed.value) + dy);
      const level = now.shift ? undefined : levels.find((candidate) => Math.abs(plotY(plot, track, candidate) - plotY(plot, track, value)) <= VALUE_SNAP_PX);
      value = level ?? rounded(track.prop, value);
    }
    const lift = plotY(plot, track, value) - plotY(plot, track, grabbed.value);
    const raise: StudioAction[] = axis === "x" ? [] : chosen.flatMap((key): StudioAction[] => {
      const owner = owners.get(`${key.id}/${key.prop}`);
      const keyframe = owner?.keys.find(({ frame }) => frame === key.frame);
      if (owner === undefined || keyframe === undefined) return [];
      const next = refKey(key) === refKey(ref) ? value : rounded(owner.prop, plotValue(plot, owner, plotY(plot, owner, keyframe.value) + lift));
      return [{ type: "SET_KEYFRAME", id: owner.id, prop: owner.prop, frame: key.frame, value: next, easing: keyframe.easing }];
    });
    const shift: StudioAction[] = snap.delta === 0 ? [] : [keys.alt ? { type: "DUPLICATE_KEYFRAMES", keys: chosen, delta: snap.delta } : { type: "MOVE_KEYFRAMES", keys: chosen, delta: snap.delta }];
    return { actions: [...select, ...raise, ...shift], snap: snap.at, tip: () => `${say(tl, own + snap.delta)}  ${sayDelta(tl, snap.delta)}  ${valueText(value)}` };
  });
}

export function bendCurve(tl: Timeline, plot: Plot, hit: Extract<GraphHit, { on: "handle" }>, start: Point): Session {
  const { track, index, side } = hit;
  const segment = side === "out" ? index : index - 1;
  const from = track.keys[segment];
  const to = track.keys[segment + 1];
  const grip = handlePoint(tl, plot, track, index, side) ?? start;
  const mirrored = side === "out" ? track.keys[index - 1] : track.keys[index + 1];
  const own = track.keys[index];
  const ease = (frame: number, easing: Keyframe["easing"]): StudioAction => ({ type: "SET_KEYFRAME_EASING", id: track.id, prop: track.prop, frame, easing });
  return replayed(tl, "Change easing", "grabbing", "none", start.x, (_delta, at, now) => {
    const x = grip.x + at.x - start.x;
    const y = grip.y + at.y - start.y;
    let easing: Keyframe["easing"];
    if (plot.kind === "value") easing = withHandle(from, to, side, { frame: tl.frameAt(x) - track.start, value: plotValue(plot, track, y) });
    else {
      const reach = Math.min(SPEED_HANDLE_PX, (to.frame - from.frame) * tl.px());
      const away = side === "out" ? x - tl.x(track.start + own.frame) : tl.x(track.start + own.frame) - x;
      easing = withSpeed(from, to, side, { influence: away / reach, speed: plotValue(plot, track, y) / tl.fps() });
    }
    const actions = [ease(from.frame, easing)];
    const speed = speedAt({ ...from, easing }, to, side);
    if (now.alt && mirrored !== undefined) {
      const next = side === "out" ? withSpeed(mirrored, own, "in", { influence: speedAt(mirrored, own, "in").influence, speed: speed.speed }) : withSpeed(own, mirrored, "out", { influence: speedAt(own, mirrored, "out").influence, speed: speed.speed });
      actions.push(ease(side === "out" ? mirrored.frame : own.frame, next));
    }
    return { actions, tip: () => `${Math.round(speed.influence * 100)}%  ${valueText(speed.speed * tl.fps())}/s` };
  });
}

export function marqueeGraph(tl: Timeline, plot: Plot, tracks: readonly Track[], start: Point, keys: Keys): Session {
  const { store } = tl;
  const base = gestureBase(store.state());
  const before = keys.shift || keys.mod ? base.selectedKeyframes : [];
  return {
    cursor: "crosshair",
    scrolls: "none",
    move: (at) => {
      const box = { left: Math.min(start.x, at.x), right: Math.max(start.x, at.x), top: Math.min(start.y, at.y), bottom: Math.max(start.y, at.y) };
      tl.marquee.set(box);
      const inside = tracks.flatMap((track) =>
        track.locked ? [] : track.keys.flatMap(({ frame }, index): KeyframeRef[] => {
          const { x, y } = keyPoint(tl, plot, track, index);
          return x >= box.left && x <= box.right && y >= box.top && y <= box.bottom ? [{ id: track.id, prop: track.prop, frame }] : [];
        }),
      );
      store.dispatch({ type: "SELECT_KEYFRAMES", keys: [...before, ...inside] });
    },
    end: () => {},
    cancel: () => store.dispatch({ type: "SELECT_KEYFRAMES", keys: base.selectedKeyframes }),
  };
}
