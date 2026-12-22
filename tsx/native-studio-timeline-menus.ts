import type { Point } from "nsh";
import { Menu, type MenuItem } from "nsh/desktop";

import { PLAYBACK_RATES } from "./playback";
import { EASING_NAMES, LABEL_COLORS, TRANSITION_KINDS, type StudioEasing, type TransitionKind } from "./native-studio-model";
import { FOLLOW_MODES, ROW_SIZES, runTimelineCommand, setKeyEasing, setLabel, setTransition, timelineCommand } from "./native-studio-timeline-commands";
import { EASING_PRESETS } from "./native-studio-graph-math";
import { hitAt } from "./native-studio-timeline-hit";
import { timelineFollow, timelineFormat, timelineRowSize, type Timeline } from "./native-studio-timeline-model";
import type { TimeFormat } from "./native-studio-timeline-math";
import type { StudioStore } from "./native-studio-store";

const LINE: MenuItem = { type: "separator" };
const TRANSITION_TITLES: Record<TransitionKind, string> = { fade: "Fade", slideUp: "Slide Up", slideDown: "Slide Down", slideLeft: "Slide Left", slideRight: "Slide Right", scalePop: "Scale Pop", blur: "Blur", wipe: "Wipe", circleIris: "Circle Iris" };
const EASING_TITLES: Record<(typeof EASING_NAMES)[number], string> = { linear: "Linear", easeIn: "Ease in", easeOut: "Ease out", easeInOut: "Ease in and out", spring: "Spring", hold: "Hold", bounceOut: "Bounce", elasticOut: "Elastic" };
const FOLLOW_TITLES = { page: "Page by page", smooth: "Keep the playhead centred", off: "Do not follow" } as const;
const ROW_TITLES = { compact: "Compact", normal: "Normal", tall: "Tall" } as const;
const FORMAT_TITLES: Record<TimeFormat, string> = { timecode: "Timecode", frames: "Frames", seconds: "Seconds" };

const titled = (text: string): string => text[0].toUpperCase() + text.slice(1);

function item(store: StudioStore, id: string, label?: string): MenuItem {
  const command = timelineCommand(id);
  return {
    label: label ?? command.title,
    shortcut: command.shortcut,
    disabled: !(command.enabled?.(store) ?? true),
    checked: command.checked?.(store),
    destructive: command.danger,
    onSelect: () => runTimelineCommand(store, id),
  };
}

function transitionMenu(store: StudioStore, edge: "in" | "out"): MenuItem {
  const kinds = store.selected().map((layer) => (edge === "in" ? layer.transitionIn : layer.transitionOut)?.kind ?? null);
  const pick = (label: string, kind: TransitionKind | null): MenuItem => ({ label, checked: kinds.length > 0 && kinds.every((now) => now === kind), onSelect: () => setTransition(store, edge, kind) });
  return { label: edge === "in" ? "Transition in" : "Transition out", submenu: [pick("None", null), LINE, ...TRANSITION_KINDS.map((kind) => pick(TRANSITION_TITLES[kind], kind))] };
}

function labelMenu(store: StudioStore): MenuItem {
  const labels = store.selected().map(({ label }) => label);
  const pick = (title: string, label: (typeof LABEL_COLORS)[number] | null): MenuItem => ({ label: title, checked: labels.length > 0 && labels.every((now) => now === label), onSelect: () => setLabel(store, label) });
  return { label: "Label colour", submenu: [pick("None", null), LINE, ...LABEL_COLORS.map((color) => pick(titled(color), color))] };
}

function toggleItem(store: StudioStore, type: "TOGGLE_VISIBLE" | "TOGGLE_LOCK", label: string): MenuItem {
  return {
    label,
    onSelect: () => {
      store.endGesture();
      for (const id of store.selection()) store.dispatch({ type, id });
    },
  };
}

function clipMenu(store: StudioStore): MenuItem[] {
  const first = store.selected()[0];
  const sound = store.selected().some((layer) => layer.media !== null);
  return [
    item(store, "timeline.split"),
    item(store, "timeline.trimStart"),
    item(store, "timeline.trimEnd"),
    LINE,
    item(store, "timeline.cut"),
    item(store, "timeline.copy"),
    item(store, "timeline.paste"),
    item(store, "timeline.duplicate"),
    item(store, "timeline.delete"),
    item(store, "timeline.rippleDelete"),
    item(store, "timeline.closeGaps"),
    LINE,
    transitionMenu(store, "in"),
    transitionMenu(store, "out"),
    ...(sound ? [item(store, "timeline.mute"), item(store, "timeline.solo")] : []),
    LINE,
    item(store, "timeline.group"),
    item(store, "timeline.ungroup"),
    item(store, "timeline.rename"),
    labelMenu(store),
    toggleItem(store, "TOGGLE_VISIBLE", first?.visible === false ? "Show" : "Hide"),
    toggleItem(store, "TOGGLE_LOCK", first?.locked === true ? "Unlock" : "Lock"),
    LINE,
    item(store, "timeline.keyframes"),
    item(store, "timeline.graph"),
    item(store, "timeline.zoomSelection"),
    item(store, "timeline.marksToSelection"),
  ];
}

export function keyframeMenu(store: StudioStore): MenuItem[] {
  const easings = store.ui().selectedKeyframes.map(({ id, prop, frame }) => {
    const layer = store.layers().find((candidate) => candidate.id === id);
    const track: readonly { frame: number; easing: StudioEasing }[] = (layer === undefined ? undefined : prop in layer.colorKeyframes ? layer.colorKeyframes[prop as "fill"] : layer.keyframes[prop as "x"]) ?? [];
    return track.find((keyframe) => keyframe.frame === frame)?.easing;
  });
  const pick = (label: string, easing: StudioEasing): MenuItem => ({ label, checked: easings.length > 0 && easings.every((now) => now === easing), onSelect: () => setKeyEasing(store, easing) });
  return [
    ...EASING_NAMES.map((name) => pick(EASING_TITLES[name], name)),
    { label: "Curves", submenu: EASING_PRESETS.map(({ title, easing }) => pick(title, easing)) },
    LINE,
    item(store, "timeline.graph", "Edit in the graph"),
    LINE,
    item(store, "timeline.cut"),
    item(store, "timeline.copy"),
    item(store, "timeline.paste"),
    item(store, "timeline.delete", "Delete keyframes"),
  ];
}

function emptyMenu(store: StudioStore, frame: number): MenuItem[] {
  return [
    { ...item(store, "timeline.paste", "Paste here"), onSelect: () => { store.dispatch({ type: "SEEK", frame }); runTimelineCommand(store, "timeline.paste"); } },
    { label: "Select all", shortcut: "mod+a", onSelect: () => store.dispatch({ type: "SELECT_ALL" }) },
    { label: "Add a marker here", onSelect: () => { store.endGesture(); store.dispatch({ type: "ADD_MARKER", frame }); } },
    LINE,
    item(store, "timeline.splitAll"),
    item(store, "timeline.closeGaps"),
    LINE,
    ...viewMenu(store),
  ];
}

export function rulerMenu(store: StudioStore, frame: number): MenuItem[] {
  const { inFrame, outFrame } = store.ui();
  return [
    { label: "Add a marker here", disabled: store.markers().some((marker) => marker.frame === frame), onSelect: () => { store.endGesture(); store.dispatch({ type: "ADD_MARKER", frame }); } },
    LINE,
    { label: "Set in here", shortcut: "i", onSelect: () => store.dispatch({ type: "SET_MARKS", inFrame: frame, outFrame }) },
    { label: "Set out here", shortcut: "o", onSelect: () => store.dispatch({ type: "SET_MARKS", inFrame, outFrame: frame }) },
    { label: "Clear in and out", disabled: inFrame === null && outFrame === null, onSelect: () => store.dispatch({ type: "CLEAR_MARKS" }) },
    item(store, "timeline.zoomMarks"),
    LINE,
    ...formatItems(),
  ];
}

export function markerMenu(tl: Timeline, frame: number): MenuItem[] {
  const { store } = tl;
  const now = store.markers().find((marker) => marker.frame === frame);
  const paint = (title: string, color: (typeof LABEL_COLORS)[number] | null): MenuItem => ({ label: title, checked: (now?.color ?? null) === color, onSelect: () => { store.endGesture(); store.dispatch({ type: "UPDATE_MARKER", frame, patch: { color } }); } });
  return [
    { label: "Go to marker", onSelect: () => store.dispatch({ type: "SEEK", frame }) },
    { label: "Rename", onSelect: () => tl.renaming.set({ kind: "marker", frame }) },
    { label: "Colour", submenu: [paint("Default", null), LINE, ...LABEL_COLORS.map((color) => paint(titled(color), color))] },
    LINE,
    { label: "Delete marker", destructive: true, onSelect: () => { store.endGesture(); store.dispatch({ type: "DELETE_MARKER", frame }); } },
    { label: "Delete every marker", destructive: true, onSelect: () => { store.endGesture(); store.dispatch({ type: "BEGIN_GESTURE", label: "Delete markers" }); for (const marker of store.markers()) store.dispatch({ type: "DELETE_MARKER", frame: marker.frame }); store.dispatch({ type: "END_GESTURE" }); } },
  ];
}

function formatItems(): MenuItem[] {
  return (["timecode", "frames", "seconds"] as const).map((format) => ({ label: FORMAT_TITLES[format], checked: timelineFormat() === format, onSelect: () => timelineFormat.set(format) }));
}

export function viewMenu(store: StudioStore): MenuItem[] {
  return [
    { label: "Row height", submenu: ROW_SIZES.map((size) => ({ label: ROW_TITLES[size], checked: timelineRowSize() === size, onSelect: () => timelineRowSize.set(size) })) },
    { label: "Follow the playhead", submenu: FOLLOW_MODES.map((mode) => ({ label: FOLLOW_TITLES[mode], checked: timelineFollow() === mode, onSelect: () => timelineFollow.set(mode) })) },
    { label: "Time format", submenu: formatItems() },
    LINE,
    item(store, "timeline.snapping"),
    item(store, "timeline.ripple"),
    LINE,
    item(store, "timeline.fit"),
    item(store, "timeline.zoomSelection"),
    item(store, "timeline.zoomMarks"),
  ];
}

export function rateMenu(store: StudioStore): MenuItem[] {
  return PLAYBACK_RATES.map((rate) => ({ label: `${rate}x`, checked: store.ui().rate === rate, onSelect: () => store.dispatch({ type: "SET_RATE", rate }) }));
}

export function popup(items: readonly MenuItem[], at?: Point): void {
  void Menu.popup(items, at);
}

export function lanesMenu(tl: Timeline, at: Point): MenuItem[] {
  const { store } = tl;
  const hit = hitAt(tl, at);
  if (hit.zone === "empty" || hit.zone === "base") return emptyMenu(store, Math.round(tl.frameAt(at.x)));
  if (hit.zone === "key") {
    const { layer, prop } = hit.row;
    if (!tl.selectedKeys().has(`${layer.id}/${prop}/${hit.frame}`)) store.dispatch({ type: "SELECT_KEYFRAMES", keys: [{ id: layer.id, prop, frame: hit.frame }] });
    return keyframeMenu(store);
  }
  if (hit.zone === "stretchStart" || hit.zone === "stretchEnd") return keyframeMenu(store);
  return layerMenu(tl, hit.row.layer.id);
}

export function layerMenu(tl: Timeline, id: string): MenuItem[] {
  if (!tl.selectedIds().has(id)) tl.store.dispatch({ type: "SELECT_LAYER", id });
  return clipMenu(tl.store);
}
