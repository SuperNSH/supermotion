import type { Signal } from "nsh";

import { layerById, lockedIn, originOf, propAt, sampleColor } from "./native-studio-eval";
import type { StudioCommand } from "./native-studio-commands";
import { baseColor, clamp, isColorProp, type StudioEasing, type StudioLabel, type StudioLayer, type TransitionKind } from "./native-studio-model";
import { trackOf, type StudioAction, type TrackProp } from "./native-studio-reducer";
import { stageSettings } from "./native-studio-stage-view";
import { closeGaps, rootsOf } from "./native-studio-timeline-edits";
import { fitView, rangeView, sortedFrames, type TimeFormat } from "./native-studio-timeline-math";
import { timelineFollow, timelineFormat, timelineOf, timelineRipple, timelineRowSize, timelineSnapping, type FollowMode } from "./native-studio-timeline-model";
import { animatedProps, hasAnimatedProps, type RowSize } from "./native-studio-timeline-rows";
import type { StudioStore } from "./native-studio-store";

export type TimelineCommand = Pick<StudioCommand, "id" | "shortcut" | "otherShortcuts" | "repeat" | "icon" | "danger" | "needs"> & {
  title: string;
  run: (store: StudioStore) => void;
  enabled?: (store: StudioStore) => boolean;
  checked?: (store: StudioStore) => boolean;
};

const ZOOM_STEP = 1.5;
const NUDGE_FRAMES = 10;
export const FOLLOW_TITLES: Record<FollowMode, string> = { page: "Page by page", smooth: "Keep the playhead centred", off: "Do not follow" };
export const ROW_TITLES: Record<RowSize, string> = { compact: "Compact", normal: "Normal", tall: "Tall" };
export const FORMAT_TITLES: Record<TimeFormat, string> = { timecode: "Timecode", frames: "Frames", seconds: "Seconds" };

const CLIP = "Select a clip that is not locked";
const CLIP_OR_KEYS = "Select a clip that is not locked, or keyframes";
const CLIP_UNDER = "Put the playhead over a clip that is not locked";
const SELECTION = "Select a layer or keyframes";

function oneStep(store: StudioStore, label: string, actions: readonly StudioAction[]): void {
  if (actions.length === 0) return;
  store.endGesture();
  store.dispatch({ type: "BEGIN_GESTURE", label });
  for (const action of actions) store.dispatch(action);
  store.dispatch({ type: "END_GESTURE" });
}

function single(store: StudioStore, action: StudioAction): void {
  store.endGesture();
  store.dispatch(action);
}

function openClips(store: StudioStore): StudioLayer[] {
  const layers = store.layers();
  return rootsOf(layers, store.selection()).filter((layer) => !lockedIn(layers, layer));
}

function onClips(run: (store: StudioStore) => void): (store: StudioStore) => void {
  return (store) => {
    stageSettings(store).lastPressed.set("timeline");
    run(store);
  };
}

const hasClips = (store: StudioStore): boolean => openClips(store).length > 0;
const hasKeys = (store: StudioStore): boolean => store.ui().selectedKeyframes.length > 0;
const startOf = (store: StudioStore, layer: StudioLayer): number => originOf(store.layers(), layer) + layer.from;

function under(store: StudioStore, layer: StudioLayer, frame: number): boolean {
  const start = startOf(store, layer);
  return frame > start && frame < start + layer.duration;
}

function splittable(store: StudioStore, layers: readonly StudioLayer[]): StudioLayer[] {
  return layers.filter((layer) => layer.media?.loop !== true && under(store, layer, store.frame()));
}

function split(store: StudioStore, targets: readonly StudioLayer[]): void {
  if (targets.length === 0) return;
  const frame = store.frame();
  const halves: string[] = [];
  store.endGesture();
  store.dispatch({ type: "BEGIN_GESTURE", label: targets.length > 1 ? "Split clips" : "Split clip" });
  for (const { id } of targets) {
    const before = store.layers();
    store.dispatch({ type: "SPLIT_CLIP_AT", id, frame });
    if (store.layers() !== before) halves.push(...store.selection());
  }
  if (halves.length > 0) store.dispatch({ type: "SELECT_LAYERS", ids: halves });
  store.dispatch({ type: "END_GESTURE" });
}

export const canSplitSelected = (store: StudioStore): boolean => splittable(store, openClips(store)).length > 0;

export function splitAtPlayhead(store: StudioStore): void {
  split(store, splittable(store, openClips(store)));
}

function everyClip(store: StudioStore): StudioLayer[] {
  return store.layers().filter((layer) => layer.parent === null && !layer.locked);
}

function canSplitAll(store: StudioStore): boolean {
  const frame = store.frame();
  for (const layer of store.layers()) {
    if (layer.parent === null && !layer.locked && layer.media?.loop !== true && frame > layer.from && frame < layer.from + layer.duration) return true;
  }
  return false;
}

function canTrim(store: StudioStore): boolean {
  const frame = store.frame();
  if (store.selection().length > 0) return openClips(store).some((layer) => under(store, layer, frame));
  for (const layer of store.layers()) {
    if (layer.parent === null && !layer.locked && frame > layer.from && frame < layer.from + layer.duration) return true;
  }
  return false;
}

export function splitAllAtPlayhead(store: StudioStore): void {
  split(store, splittable(store, everyClip(store)));
}

function trimTargets(store: StudioStore): StudioLayer[] {
  return (store.selection().length > 0 ? openClips(store) : everyClip(store)).filter((layer) => under(store, layer, store.frame()));
}

export function trimStartToPlayhead(store: StudioStore): void {
  const frame = store.frame();
  const kind = timelineRipple() ? "RIPPLE_TRIM" : "TRIM_CLIP_START";
  oneStep(store, "Trim start to playhead", trimTargets(store).map(({ id }): StudioAction => (kind === "RIPPLE_TRIM" ? { type: kind, id, edge: "start", to: frame } : { type: kind, id, from: frame })));
}

export function trimEndToPlayhead(store: StudioStore): void {
  const frame = store.frame();
  const kind = timelineRipple() ? "RIPPLE_TRIM" : "TRIM_CLIP_END";
  oneStep(store, "Trim end to playhead", trimTargets(store).map(({ id }): StudioAction => (kind === "RIPPLE_TRIM" ? { type: kind, id, edge: "end", to: frame } : { type: kind, id, end: frame })));
}

export function deleteSelection(store: StudioStore): void {
  if (hasKeys(store)) single(store, { type: "DELETE_KEYFRAMES", keys: store.ui().selectedKeyframes });
  else single(store, { type: timelineRipple() ? "RIPPLE_DELETE" : "DELETE_SELECTED" });
}

export function copySelection(store: StudioStore): void {
  store.dispatch({ type: hasKeys(store) ? "COPY_KEYFRAMES" : "COPY_SELECTED" });
  if (hasKeys(store)) copied.set(store, "keys");
  else copied.set(store, "clips");
}

const copied = new WeakMap<StudioStore, "keys" | "clips">();

export function pasteAtPlayhead(store: StudioStore): void {
  const keys = store.ui().keyframeClipboard.length > 0 && (copied.get(store) === "keys" || store.ui().clipboard.length === 0);
  single(store, keys ? { type: "PASTE_KEYFRAMES", frame: store.frame() } : { type: "PASTE_CLIPBOARD", frame: store.frame() });
}

function gapped(store: StudioStore): string[] {
  const chosen = openClips(store);
  return (chosen.length > 1 ? chosen : everyClip(store)).map(({ id }) => id);
}

const hasGaps = (store: StudioStore): boolean => closeGaps(store.layers(), gapped(store)) !== store.layers();

export function closeClipGaps(store: StudioStore): void {
  single(store, { type: "CLOSE_GAPS", ids: gapped(store) });
}

export function flipSelected(store: StudioStore, key: "visible" | "locked"): void {
  const now = store.selected()[0]?.[key];
  const label = key === "visible" ? (now ? "Hide" : "Show") : now ? "Unlock" : "Lock";
  oneStep(store, label, store.selected().filter((layer) => layer[key] === now).map(({ id }) => ({ type: key === "visible" ? "TOGGLE_VISIBLE" : "TOGGLE_LOCK", id })));
}

export function nudgeClips(store: StudioStore, frames: number): void {
  if (hasKeys(store)) single(store, { type: "MOVE_KEYFRAMES", keys: store.ui().selectedKeyframes, delta: frames });
  else single(store, { type: "MOVE_CLIPS", ids: store.selection(), delta: frames });
}

export function setLabel(store: StudioStore, label: StudioLabel | null): void {
  oneStep(store, "Label colour", store.selection().map((id) => ({ type: "UPDATE_LAYER", id, patch: { label } })));
}

export function setTransition(store: StudioStore, edge: "in" | "out", kind: TransitionKind | null): void {
  const targets = openClips(store).filter((layer) => layer.kind !== "audio");
  oneStep(store, "Change transition", targets.map((layer) => {
    const now = edge === "in" ? layer.transitionIn : layer.transitionOut;
    const duration = now?.duration ?? Math.min(12, Math.max(1, Math.floor(layer.duration / 2)));
    return { type: "SET_TRANSITION", id: layer.id, edge, transition: kind === null ? null : { kind, duration, delay: now?.delay ?? 0, easing: now?.easing ?? "easeOut" } };
  }));
}

export function setKeyEasing(store: StudioStore, easing: StudioEasing): void {
  single(store, { type: "SET_KEYFRAMES_EASING", keys: store.ui().selectedKeyframes, easing });
}

function soundClips(store: StudioStore): StudioLayer[] {
  return openClips(store).filter((layer) => layer.media !== null);
}

export function toggleMuted(store: StudioStore, ids?: readonly string[]): void {
  const clips = ids === undefined ? soundClips(store) : ids.map((id) => layerById(store.layers(), id)).filter((layer): layer is StudioLayer => layer !== undefined && layer.media !== null);
  const muted = clips.some((layer) => layer.media?.muted === false);
  oneStep(store, muted ? "Mute" : "Unmute", clips.map(({ id }) => ({ type: "SET_MEDIA", id, patch: { muted } })));
}

export function toggleKeyLanes(store: StudioStore, ids?: readonly string[]): void {
  const tl = timelineOf(store);
  const targets = (ids ?? store.selection()).filter((id) => animatedProps(layerById(store.layers(), id) as StudioLayer).length > 0);
  const open = targets.some((id) => !tl.expanded().has(id));
  const next = new Set(tl.expanded());
  for (const id of targets) if (open) next.add(id); else next.delete(id);
  tl.expanded.set(next);
}

export function valueAt(layer: StudioLayer, prop: TrackProp, local: number): number | string {
  if (!isColorProp(prop)) return propAt(layer, prop, local);
  const list = layer.colorKeyframes[prop] ?? [];
  return list.length > 0 ? sampleColor(list, local) : (baseColor(layer, prop) ?? "#ffffff");
}

export function toggleKeyAt(store: StudioStore, id: string, prop: TrackProp, frame: number): void {
  const layer = layerById(store.layers(), id);
  if (layer === undefined) return;
  const local = clamp(Math.round(frame - startOf(store, layer)), 0, layer.duration - 1);
  if (trackOf(layer, prop).some((keyframe) => keyframe.frame === local)) {
    single(store, { type: "DELETE_KEYFRAMES", keys: [{ id, prop, frame: local }] });
    return;
  }
  const easing = trackOf(layer, prop).filter((keyframe) => keyframe.frame < local).at(-1)?.easing ?? "linear";
  const value = valueAt(layer, prop, local);
  if (isColorProp(prop)) single(store, { type: "SET_COLOR_KEYFRAME", id, prop, frame: local, value: String(value), easing });
  else single(store, { type: "SET_KEYFRAME", id, prop, frame: local, value: Number(value), easing });
}

const keyframeMemo = new WeakMap<StudioStore, { layers: readonly StudioLayer[]; selected: readonly StudioLayer[]; keys: readonly number[] }>();

function keyframeTimeline(store: StudioStore): readonly number[] {
  const layers = store.layers();
  const selected = store.selected();
  const cached = keyframeMemo.get(store);
  if (cached !== undefined && cached.layers === layers && cached.selected === selected) return cached.keys;
  const targets = selected.length > 0 ? selected : layers;
  const out: number[] = [];
  for (const layer of targets) {
    if (!hasAnimatedProps(layer)) continue;
    const start = (layer.parent === null ? 0 : originOf(layers, layer)) + layer.from;
    for (const prop of animatedProps(layer)) {
      for (const key of trackOf(layer, prop)) out.push(start + key.frame);
    }
  }
  const keys = sortedFrames(out);
  keyframeMemo.set(store, { layers, selected, keys });
  return keys;
}

function hasKeyAround(store: StudioStore, dir: 1 | -1): boolean {
  const keys = keyframeTimeline(store);
  if (keys.length === 0) return false;
  const at = store.frame();
  return dir === 1 ? keys[keys.length - 1] > at : keys[0] < at;
}

function nextKey(store: StudioStore, dir: 1 | -1, only?: { id: string; prop: TrackProp }): number {
  const at = store.frame();
  if (only === undefined) {
    const keys = keyframeTimeline(store);
    if (dir === 1) return keys.find((frame) => frame > at) ?? Number.POSITIVE_INFINITY;
    for (let index = keys.length - 1; index >= 0; index--) if (keys[index] < at) return keys[index];
    return Number.NEGATIVE_INFINITY;
  }
  const layers = store.layers().filter(({ id }) => id === only.id);
  const frames = layers.flatMap((layer) => trackOf(layer, only.prop).map(({ frame }) => startOf(store, layer) + frame));
  return dir === 1 ? Math.min(...frames.filter((frame) => frame > at)) : Math.max(...frames.filter((frame) => frame < at));
}

export function stepKey(store: StudioStore, dir: 1 | -1, only?: { id: string; prop: TrackProp }): void {
  const next = nextKey(store, dir, only);
  if (Number.isFinite(next)) store.dispatch({ type: "SEEK", frame: next });
}

const choice = <T extends string>(id: string, name: string, titles: Record<T, string>, value: Signal<T>): TimelineCommand[] =>
  (Object.keys(titles) as T[]).map((option) => ({ id: `timeline.${id}.${option}`, title: `${name}: ${titles[option].toLowerCase()}`, run: () => value.set(option), checked: () => value() === option }));

export function stepEdit(store: StudioStore, dir: 1 | -1): void {
  const at = store.frame();
  const edges = store.layers().flatMap((layer) => [startOf(store, layer), startOf(store, layer) + layer.duration]);
  const frames = sortedFrames([0, timelineOf(store).duration() - 1, ...edges, ...store.markers().map(({ frame }) => frame)]);
  const next = dir === 1 ? frames.find((frame) => frame > at) : frames.filter((frame) => frame < at).at(-1);
  if (next !== undefined) store.dispatch({ type: "SEEK", frame: next });
}

export function selectedSpan(store: StudioStore): [from: number, to: number] | null {
  const keys = store.ui().selectedKeyframes.map(({ id, frame }) => {
    const layer = layerById(store.layers(), id);
    return layer === undefined ? 0 : startOf(store, layer) + frame;
  });
  if (keys.length > 1) return [Math.min(...keys), Math.max(...keys)];
  const clips = store.selected();
  if (clips.length === 0) return null;
  return [Math.min(...clips.map((layer) => startOf(store, layer))), Math.max(...clips.map((layer) => startOf(store, layer) + layer.duration))];
}

function zoomBy(store: StudioStore, factor: number): void {
  const tl = timelineOf(store);
  tl.zoomTo(tl.view().span * factor);
}

export function zoomToFit(store: StudioStore): void {
  const tl = timelineOf(store);
  tl.view.set(fitView(tl.duration()));
}

function zoomToRange(store: StudioStore, range: [number, number] | null): void {
  const tl = timelineOf(store);
  if (range !== null) tl.view.set(rangeView(range[0], range[1], tl.duration(), tl.laneWidth()));
}

const marks = (store: StudioStore): [number, number] | null => {
  const range = timelineOf(store).marks();
  return range === null ? null : [range.from, range.end];
};

export function marksToSelection(store: StudioStore): void {
  const range = selectedSpan(store);
  if (range !== null) store.dispatch({ type: "SET_MARKS", inFrame: range[0], outFrame: range[1] - 1 });
}

export function renameSelected(store: StudioStore): void {
  const id = store.selection()[0];
  if (id === undefined) return;
  timelineOf(store).reveal(id);
  timelineOf(store).renaming.set({ kind: "layer", id });
}

export function toggleMode(store: StudioStore): void {
  const { mode } = timelineOf(store);
  mode.set(mode() === "graph" ? "clips" : "graph");
}

export const timelineCommands: readonly TimelineCommand[] = [
  { id: "timeline.split", title: "Split at playhead", icon: "split", shortcut: "mod+b", otherShortcuts: ["mod+shift+k"], run: onClips(splitAtPlayhead), enabled: canSplitSelected, needs: "Select a clip under the playhead; a looping clip cannot be split" },
  { id: "timeline.splitAll", title: "Split all at playhead", shortcut: "mod+shift+b", run: onClips(splitAllAtPlayhead), enabled: canSplitAll, needs: "Put the playhead over a clip that is not locked and does not loop" },
  { id: "timeline.trimStart", title: "Trim start to playhead", shortcut: "q", run: onClips(trimStartToPlayhead), enabled: canTrim, needs: CLIP_UNDER },
  { id: "timeline.trimEnd", title: "Trim end to playhead", shortcut: "w", run: onClips(trimEndToPlayhead), enabled: canTrim, needs: CLIP_UNDER },
  { id: "timeline.delete", title: "Delete", icon: "trash", shortcut: "backspace", otherShortcuts: ["delete"], danger: true, run: deleteSelection, enabled: (store) => hasKeys(store) || hasClips(store), needs: CLIP_OR_KEYS },
  { id: "timeline.rippleDelete", title: "Ripple delete", shortcut: "shift+backspace", otherShortcuts: ["shift+delete"], danger: true, run: onClips((store) => single(store, { type: "RIPPLE_DELETE" })), enabled: hasClips, needs: CLIP },
  { id: "timeline.closeGaps", title: "Close gaps", run: onClips(closeClipGaps), enabled: hasGaps, needs: "There is no gap between the clips" },
  { id: "timeline.copy", title: "Copy", icon: "copy", shortcut: "mod+c", run: copySelection, enabled: (store) => hasKeys(store) || hasClips(store), needs: CLIP_OR_KEYS },
  { id: "timeline.cut", title: "Cut", shortcut: "mod+x", run: (store) => { copySelection(store); deleteSelection(store); }, enabled: (store) => hasKeys(store) || hasClips(store), needs: CLIP_OR_KEYS },
  { id: "timeline.paste", title: "Paste at playhead", icon: "paste", shortcut: "mod+v", run: pasteAtPlayhead, enabled: (store) => store.ui().clipboard.length > 0 || store.ui().keyframeClipboard.length > 0, needs: "Copy something first" },
  { id: "timeline.duplicate", title: "Duplicate", icon: "duplicate", shortcut: "mod+d", run: (store) => single(store, { type: "DUPLICATE_SELECTED" }), enabled: hasClips, needs: CLIP },
  { id: "timeline.group", title: "Group", icon: "group", shortcut: "mod+g", run: (store) => single(store, { type: "GROUP_SELECTED" }), enabled: hasClips, needs: CLIP },
  { id: "timeline.ungroup", title: "Ungroup", icon: "ungroup", shortcut: "mod+shift+g", run: (store) => single(store, { type: "UNGROUP_SELECTED" }), enabled: (store) => openClips(store).some(({ kind }) => kind === "group"), needs: "Select a group that is not locked" },
  { id: "timeline.visibility", title: "Hide or show", icon: "eye", shortcut: "mod+shift+h", run: (store) => flipSelected(store, "visible"), enabled: (store) => store.selection().length > 0, needs: "Select a layer" },
  { id: "timeline.lock", title: "Lock or unlock", icon: "lock", shortcut: "mod+l", run: (store) => flipSelected(store, "locked"), enabled: (store) => store.selection().length > 0, needs: "Select a layer" },
  { id: "timeline.rename", title: "Rename", run: renameSelected, enabled: (store) => store.selection().length === 1, needs: "Select one layer" },
  { id: "timeline.nudgeLeft", title: "Move clips a frame earlier", shortcut: ",", run: onClips((store) => nudgeClips(store, -1)), enabled: (store) => hasKeys(store) || hasClips(store), needs: CLIP_OR_KEYS },
  { id: "timeline.nudgeRight", title: "Move clips a frame later", shortcut: ".", run: onClips((store) => nudgeClips(store, 1)), enabled: (store) => hasKeys(store) || hasClips(store), needs: CLIP_OR_KEYS },
  { id: "timeline.nudgeLeftMore", title: `Move clips ${NUDGE_FRAMES} frames earlier`, shortcut: "shift+,", run: onClips((store) => nudgeClips(store, -NUDGE_FRAMES)), enabled: (store) => hasKeys(store) || hasClips(store), needs: CLIP_OR_KEYS },
  { id: "timeline.nudgeRightMore", title: `Move clips ${NUDGE_FRAMES} frames later`, shortcut: "shift+.", run: onClips((store) => nudgeClips(store, NUDGE_FRAMES)), enabled: (store) => hasKeys(store) || hasClips(store), needs: CLIP_OR_KEYS },
  { id: "timeline.mute", title: "Mute or unmute", icon: "mute", run: (store) => toggleMuted(store), enabled: (store) => soundClips(store).length > 0, needs: "Select a video or sound clip that is not locked" },
  { id: "timeline.solo", title: "Solo", icon: "solo", run: (store) => { for (const { id } of soundClips(store)) timelineOf(store).toggle(timelineOf(store).soloed, id); }, enabled: (store) => soundClips(store).length > 0, needs: "Select a video or sound clip that is not locked" },
  { id: "timeline.keyframes", title: "Show or hide keyframes", icon: "keyframe", shortcut: "u", run: (store) => toggleKeyLanes(store), enabled: (store) => store.selected().some(hasAnimatedProps), needs: "Select a layer that has keyframes" },
  { id: "timeline.previousKeyframe", title: "Previous keyframe", icon: "previousKeyframe", shortcut: "j", run: (store) => stepKey(store, -1), enabled: (store) => hasKeyAround(store, -1), needs: "There is no keyframe before the playhead" },
  { id: "timeline.nextKeyframe", title: "Next keyframe", icon: "nextKeyframe", shortcut: "k", run: (store) => stepKey(store, 1), enabled: (store) => hasKeyAround(store, 1), needs: "There is no keyframe after the playhead" },
  { id: "timeline.previousEdit", title: "Previous edit or marker", shortcut: "pageup", otherShortcuts: ["up"], run: (store) => stepEdit(store, -1) },
  { id: "timeline.nextEdit", title: "Next edit or marker", shortcut: "pagedown", otherShortcuts: ["down"], run: (store) => stepEdit(store, 1) },
  { id: "timeline.goTo", title: "Go to a time…", shortcut: "mod+j", run: (store) => timelineOf(store).goingTo.set(true), enabled: (store) => store.comp() !== null, needs: "This file has no composition" },
  { id: "timeline.marksToSelection", title: "Set in and out to the selection", shortcut: "x", run: marksToSelection, enabled: (store) => selectedSpan(store) !== null, needs: SELECTION },
  { id: "timeline.zoomIn", title: "Zoom in on the timeline", icon: "zoomIn", shortcut: "=", run: (store) => zoomBy(store, 1 / ZOOM_STEP) },
  { id: "timeline.zoomOut", title: "Zoom out of the timeline", icon: "zoomOut", shortcut: "-", run: (store) => zoomBy(store, ZOOM_STEP) },
  { id: "timeline.fit", title: "Fit the timeline", icon: "fit", shortcut: "shift+z", run: zoomToFit },
  { id: "timeline.zoomSelection", title: "Zoom the timeline to the selection", run: (store) => zoomToRange(store, selectedSpan(store)), enabled: (store) => selectedSpan(store) !== null, needs: SELECTION },
  { id: "timeline.zoomMarks", title: "Zoom the timeline to in and out", run: (store) => zoomToRange(store, marks(store)), enabled: (store) => marks(store) !== null, needs: "Set an in or out point" },
  { id: "timeline.snapping", title: "Snap on the timeline", icon: "snap", shortcut: "n", run: () => timelineSnapping.set(!timelineSnapping()), checked: () => timelineSnapping() },
  { id: "timeline.ripple", title: "Ripple edits", icon: "ripple", run: () => timelineRipple.set(!timelineRipple()), checked: () => timelineRipple() },
  { id: "timeline.graph", title: "Graph editor", icon: "curve", shortcut: "shift+g", run: toggleMode, checked: (store) => timelineOf(store).mode() === "graph" },
  ...choice("follow", "Follow the playhead", FOLLOW_TITLES, timelineFollow),
  ...choice("format", "Time format", FORMAT_TITLES, timelineFormat),
  ...choice("rows", "Row height", ROW_TITLES, timelineRowSize),
];

export function timelineCommand(id: string): TimelineCommand {
  const command = timelineCommands.find((item) => item.id === id);
  if (command === undefined) throw new Error(`no timeline command "${id}"`);
  return command;
}

export function runTimelineCommand(store: StudioStore, id: string): boolean {
  const command = timelineCommand(id);
  if (!(command.enabled?.(store) ?? true)) return false;
  command.run(store);
  return true;
}

export function studioTimelineCommands(store: StudioStore): StudioCommand[] {
  return timelineCommands.map(({ run, enabled, checked, ...command }) => ({
    ...command,
    section: "Timeline",
    run: () => run(store),
    enabled: enabled === undefined ? undefined : () => enabled(store),
    checked: checked === undefined ? undefined : () => checked(store),
  }));
}
