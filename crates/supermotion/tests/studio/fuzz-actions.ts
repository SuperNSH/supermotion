import * as S from "../../../../tsx/native-studio-state.ts";
import { CUE_STYLES, TEXT_MOTION_KINDS, TEXT_MOTION_UNITS } from "../../../../tsx/text-motion.ts";

export type Dice = { chance: (odds: number) => boolean; whole: (limit: number) => number; pick: <T>(items: readonly T[]) => T; real: (low: number, high: number) => number };

export function diceOf(seed: number): Dice {
  let state = seed >>> 0;
  const next = (): number => {
    state = (state + 0x6d2b79f5) >>> 0;
    let mixed = Math.imul(state ^ (state >>> 15), state | 1);
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61);
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 0x100000000;
  };
  const whole = (limit: number): number => Math.floor(next() * limit);
  return { chance: (odds) => next() < odds, whole, pick: (items) => items[whole(items.length)], real: (low, high) => low + next() * (high - low) };
}

const EASINGS: readonly S.StudioEasing[] = [...S.EASING_NAMES, "cubic-bezier(0.34, 1.56, 0.64, 1)", "cubic-bezier(0.2, 0, 0, 1)"];
const COLORS = ["#ff0000", "#00ff0080", "#ABCDEF", "nope"] as const;
const TEXTS = ["Hello", "two words", "", "line\nbreak", "Ünïcödé 👩‍👩‍👧 مرحبا", "x".repeat(130), "tab\there"] as const;
const FILES: Partial<Record<S.StudioKind, readonly string[]>> = { image: ["media/card.png", "../x.png"], video: ["media/a.mp4", "media/loop.mp4"], audio: ["media/music.wav"] };
const EXTREMES = [0, -1, 1e-9, 0.1 + 0.2, 1e9, -1e9, 1e300, Number.NaN, Number.POSITIVE_INFINITY] as const;
const CHOICES = {
  blend: S.BLEND_MODES,
  fit: S.FITS,
  shape: S.SHAPES,
  label: [...S.LABEL_COLORS, null],
  fontStyle: S.FONT_STYLES,
  textTransform: S.TEXT_TRANSFORMS,
  textDecoration: S.DECORATIONS,
  align: S.ALIGNMENTS,
  verticalAlign: S.VERTICAL_ALIGNS,
  fontFamily: [...S.STUDIO_FONT_FAMILIES, "My Font"],
} as const;

function amount(dice: Dice, low: number, high: number): number {
  if (dice.chance(0.06)) return dice.pick(EXTREMES);
  return dice.chance(0.4) ? Math.round(dice.real(low, high)) : dice.real(low, high);
}

function motion(dice: Dice): Partial<S.StudioTextMotion> | null {
  if (dice.chance(0.3)) return null;
  return { kind: dice.pick(TEXT_MOTION_KINDS), unit: dice.pick(TEXT_MOTION_UNITS), duration: amount(dice, 0, 60), stagger: amount(dice, 0, 10), easing: dice.pick(EASINGS) };
}

function transition(dice: Dice): S.StudioTransition | null {
  return dice.chance(0.2) ? null : { kind: dice.pick(S.TRANSITION_KINDS), duration: amount(dice, 1, 90), easing: dice.pick(EASINGS), delay: amount(dice, 0, 30) };
}

function cues(dice: Dice): NonNullable<S.StudioLayer["caption"]>["cues"] {
  let at = dice.whole(10);
  return Array.from({ length: dice.whole(4) }, () => {
    const from = at;
    const to = from + 1 + dice.whole(20);
    at = to + dice.whole(5) - (dice.chance(0.1) ? 8 : 0);
    const text = dice.pick(TEXTS);
    const words = text.split(" ").map((word, index, all) => ({ text: word, from: from + Math.floor((index * (to - from)) / all.length), to: from + Math.floor(((index + 1) * (to - from)) / all.length) }));
    return { from, to, text, ...(dice.chance(0.4) ? { words } : {}) };
  });
}

function styled(dice: Dice): S.StudioLayerPatch {
  const all: S.StudioLayerPatch[] = [
    { from: amount(dice, -10, 80), duration: amount(dice, 0, 90) },
    { duration: amount(dice, 0, 90) },
    { from: amount(dice, -10, 80) },
    { x: amount(dice, -300, 900), y: amount(dice, -300, 900), width: amount(dice, 0, 900), height: amount(dice, 0, 900) },
    { rotation: amount(dice, -720, 720), scale: amount(dice, 0, 3), scaleX: amount(dice, -3, 3), scaleY: amount(dice, -3, 3) },
    { opacity: amount(dice, 0, 1), blur: amount(dice, 0, 120), backdropBlur: amount(dice, 0, 120), blend: dice.pick(CHOICES.blend) },
    { fit: dice.pick(CHOICES.fit), shape: dice.pick(CHOICES.shape), starPoints: amount(dice, 2, 30), starInner: amount(dice, 0, 1), headLength: amount(dice, 0, 200), headAngle: amount(dice, 0, 90) },
    { name: dice.pick(TEXTS), visible: dice.chance(0.8), label: dice.pick(CHOICES.label), padding: amount(dice, 0, 500) },
    { anchor: { x: amount(dice, -2, 3) }, framing: { x: amount(dice, 0, 1), y: amount(dice, 0, 1), zoom: amount(dice, 0.1, 5) } },
    { shadows: Array.from({ length: dice.whole(10) }, () => ({ color: dice.pick(COLORS), x: amount(dice, -30, 30), y: amount(dice, -30, 30), blur: amount(dice, 0, 90), inset: dice.chance(0.3) })) },
    { box: { fill: dice.chance(0.4) ? { angle: amount(dice, 0, 360), stops: [{ at: 0, color: "#ff0000" }, { at: dice.real(0, 1), color: dice.pick(COLORS) }] } : dice.pick([...COLORS, null]), stroke: dice.pick([...COLORS, null]), strokeWidth: amount(dice, 0, 40), radius: amount(dice, 0, 90) } },
    { box: { corners: dice.chance(0.3) ? null : { topLeft: amount(dice, 0, 90), bottomRight: amount(dice, 0, 90) } } },
    { text: { text: dice.pick(TEXTS), fontFamily: dice.pick(CHOICES.fontFamily), fontSize: amount(dice, 0, 200), fontWeight: amount(dice, 100, 900), letterSpacing: amount(dice, -20, 40), lineHeight: amount(dice, 0.5, 3), color: dice.pick(COLORS) } },
    { text: { align: dice.pick(CHOICES.align), verticalAlign: dice.pick(CHOICES.verticalAlign), fontStyle: dice.pick(CHOICES.fontStyle), textTransform: dice.pick(CHOICES.textTransform), textDecoration: dice.pick(CHOICES.textDecoration), maxWidth: dice.chance(0.5) ? null : amount(dice, 0, 900), stroke: dice.pick([...COLORS, null]), strokeWidth: amount(dice, 0, 20) } },
    { filters: dice.chance(0.2) ? null : { [dice.pick(S.FILTER_NAMES)]: amount(dice, 0, 4), [dice.pick(S.FILTER_NAMES)]: amount(dice, 0, 4) }, filterOrder: [dice.pick(S.FILTER_NAMES), dice.pick(S.FILTER_NAMES)] },
    { mask: dice.chance(0.2) ? null : { shape: dice.pick(S.MASK_SHAPES), x: amount(dice, -1, 1), y: amount(dice, -1, 1), width: amount(dice, 0, 2), height: amount(dice, 0, 2), radius: amount(dice, 0, 50), feather: amount(dice, 0, 40), invert: dice.chance(0.3) } },
    { textAnimation: dice.chance(0.2) ? null : { in: motion(dice), out: motion(dice) } },
    { transitionIn: transition(dice), transitionOut: transition(dice) },
    { media: mediaPatch(dice) },
    { caption: { cues: cues(dice), style: dice.pick(CUE_STYLES), activeColor: dice.pick(COLORS) } },
    { keyframes: { [dice.pick(S.KEYFRAME_PROPS)]: Array.from({ length: dice.whole(4) }, () => ({ frame: amount(dice, -5, 90), value: amount(dice, 0, 4), easing: dice.pick(EASINGS) })) } },
    { colorKeyframes: { [dice.pick(S.COLOR_PROPS)]: Array.from({ length: dice.whole(4) }, () => ({ frame: amount(dice, -5, 90), value: dice.pick(COLORS), easing: dice.pick(EASINGS) })) } },
  ];
  return dice.pick(all);
}

function mediaPatch(dice: Dice): Partial<S.StudioMedia> {
  return { trim: amount(dice, 0, 5), rate: amount(dice, 0.1, 4), fadeIn: amount(dice, 0, 40), fadeOut: amount(dice, 0, 40), volume: amount(dice, 0, 4), pan: amount(dice, -1, 1), lowpass: dice.chance(0.6) ? null : amount(dice, 20, 20000), highpass: dice.chance(0.6) ? null : amount(dice, 20, 20000), loop: dice.chance(0.2), reverse: dice.chance(0.3), muted: dice.chance(0.2), toneMapping: dice.pick(S.TONE_MAPPINGS) };
}

type Makers = { [T in S.StudioAction["type"]]: () => Extract<S.StudioAction, { type: T }> };

function documentOf(state: S.StudioState): S.StudioDocument {
  return state.documents[state.activeCompId ?? ""] ?? S.EMPTY_DOCUMENT;
}

export const OUTSIDE_EDITS: readonly S.StudioAction["type"][] = ["LOAD_SIDECAR", "RESTORE_DOCUMENTS", "LOAD_COMPS", "MARK_SAVED", "BEGIN_GESTURE", "END_GESTURE", "CANCEL_GESTURE", "REPLAY_GESTURE", "SWITCH_COMP", "UNDO", "REDO", "JUMP_TO_HISTORY"];

export function makers(state: S.StudioState, dice: Dice): Makers {
  const comp = state.comps.find((item) => item.id === state.activeCompId) ?? null;
  const document = documentOf(state);
  const { layers, markers } = document;
  const total = comp?.duration ?? 1;
  const ids = ["none", ...layers.map((layer) => layer.id)];
  const id = dice.chance(0.05) || layers.length === 0 ? "none" : dice.pick(layers).id;
  const some = (): string[] => ids.filter(() => dice.chance(0.3));
  const groups = [null, "none", ...layers.filter((layer) => layer.kind === "group").map((layer) => layer.id)];
  const frame = (): number => (dice.chance(0.05) ? dice.pick(EXTREMES) : dice.whole(total + 20) - 10);
  const held = layers.flatMap((layer) => [...S.KEYFRAME_PROPS, ...S.COLOR_PROPS].flatMap((prop) => S.trackOf(layer, prop).map((keyframe) => ({ id: layer.id, prop, frame: keyframe.frame }))));
  const keys = dice.chance(0.5) && state.selectedKeyframes.length > 0 ? state.selectedKeyframes : held.filter(() => dice.chance(0.25));
  const key = held.length === 0 ? { id, prop: "x" as const, frame: 0 } : dice.pick(held);
  const number = [...held.filter((item): item is { id: string; prop: S.KeyframeProp; frame: number } => S.isKeyframeProp(item.prop)), { id, prop: "x" as const, frame: 0 }];
  const color = [...held.filter((item): item is { id: string; prop: S.ColorProp; frame: number } => S.isColorProp(item.prop)), { id, prop: "fill" as const, frame: 0 }];
  const prop = dice.pick(S.KEYFRAME_PROPS);
  const easing = dice.pick(EASINGS);
  const axis = dice.pick(["horizontal", "vertical"] as const);
  const to = dice.pick(["stage", "selection"] as const);
  const line = dice.pick(["x", "y"] as const);
  const kind = dice.pick(S.KINDS);
  const marker = markers.length === 0 ? 0 : dice.pick(markers).frame;
  const place = (target: string): S.LayerPlace => ({ id: target, x: amount(dice, -300, 900), width: amount(dice, 0, 400), rotation: amount(dice, -90, 90), scaleX: amount(dice, -2, 2) });
  return {
    SELECT_TOOL: () => ({ type: "SELECT_TOOL", tool: dice.pick(["select", "text", "razor"] as const) }),
    ADD_LAYER: () => ({
      type: "ADD_LAYER",
      kind,
      shape: dice.pick(S.SHAPES),
      ...(FILES[kind] === undefined ? {} : { src: dice.pick(FILES[kind] ?? []), size: { width: amount(dice, 1, 4000), height: amount(dice, 1, 4000) } }),
      ...(dice.chance(0.3) ? { at: { x: amount(dice, 0, 900), y: amount(dice, 0, 900) } } : {}),
      ...(dice.chance(0.3) ? { box: { x: amount(dice, 0, 900), y: amount(dice, 0, 900), width: amount(dice, 1, 900), height: amount(dice, 1, 900) } } : {}),
      ...(dice.chance(0.5) ? { duration: amount(dice, 0, 200) } : {}),
      ...(dice.chance(0.3) ? { from: frame(), index: dice.whole(5), parent: dice.pick(groups) } : {}),
      ...(kind === "caption" ? { cues: cues(dice) } : {}),
    }),
    UPDATE_LAYER: () => ({ type: "UPDATE_LAYER", id, patch: styled(dice) }),
    UPDATE_LAYERS: () => {
      const patch = styled(dice);
      return { type: "UPDATE_LAYERS", patches: some().map((target) => ({ id: target, patch })) };
    },
    SET_VALUES: () => ({ type: "SET_VALUES", values: some().map((target) => ({ id: target, prop: dice.pick([...S.KEYFRAME_PROPS, ...S.COLOR_PROPS]), value: dice.chance(0.2) ? dice.pick(COLORS) : amount(dice, 0, 4) })) }),
    DELETE_SELECTED: () => ({ type: "DELETE_SELECTED" }),
    DUPLICATE_SELECTED: () => ({ type: "DUPLICATE_SELECTED", ...(dice.chance(0.5) ? { delta: frame() } : {}) }),
    COPY_SELECTED: () => ({ type: "COPY_SELECTED" }),
    PASTE_CLIPBOARD: () => ({ type: "PASTE_CLIPBOARD", ...(dice.chance(0.5) ? { frame: frame() } : {}) }),
    SELECT_LAYER: () => ({ type: "SELECT_LAYER", id, extend: dice.chance(0.5) }),
    TOGGLE_SELECT_LAYER: () => ({ type: "TOGGLE_SELECT_LAYER", id }),
    CLEAR_SELECTION: () => ({ type: "CLEAR_SELECTION" }),
    MOVE_SELECTED: () => ({ type: "MOVE_SELECTED", dx: amount(dice, -90, 90), dy: amount(dice, -90, 90) }),
    PLACE_LAYERS: () => ({ type: "PLACE_LAYERS", places: some().map(place) }),
    RESIZE_LAYER: () => ({ type: "RESIZE_LAYER", id, x: amount(dice, -90, 900), y: amount(dice, -90, 900), width: amount(dice, 0, 900), height: amount(dice, 0, 900) }),
    ROTATE_LAYER: () => ({ type: "ROTATE_LAYER", id, rotation: amount(dice, -720, 720) }),
    NUDGE_SELECTED: () => ({ type: "NUDGE_SELECTED", dx: amount(dice, -10, 10), dy: amount(dice, -10, 10) }),
    ALIGN_SELECTED: () => ({ type: "ALIGN_SELECTED", edge: dice.pick(["left", "centerH", "right", "top", "centerV", "bottom"] as const), to }),
    REORDER_LAYER: () => ({ type: "REORDER_LAYER", id, dir: dice.pick(["up", "down", "front", "back"] as const) }),
    TOGGLE_VISIBLE: () => ({ type: "TOGGLE_VISIBLE", id }),
    TOGGLE_LOCK: () => ({ type: "TOGGLE_LOCK", id }),
    SPLIT_CLIP_AT: () => ({ type: "SPLIT_CLIP_AT", id, frame: frame() }),
    TRIM_CLIP_START: () => ({ type: "TRIM_CLIP_START", id, from: frame() }),
    TRIM_CLIP_END: () => ({ type: "TRIM_CLIP_END", id, end: frame() }),
    MOVE_CLIP: () => ({ type: "MOVE_CLIP", id, from: frame() }),
    SET_KEYFRAME: () => ({ type: "SET_KEYFRAME", id, prop, frame: frame(), value: amount(dice, -1, 4), easing }),
    DELETE_KEYFRAME: () => ({ type: "DELETE_KEYFRAME", ...dice.pick(number) }),
    SET_KEYFRAME_EASING: () => ({ type: "SET_KEYFRAME_EASING", ...dice.pick(number), easing }),
    SET_TRANSITION: () => ({ type: "SET_TRANSITION", id, edge: dice.pick(["in", "out"] as const), transition: transition(dice) }),
    ADD_MARKER: () => ({ type: "ADD_MARKER", frame: frame(), ...(dice.chance(0.5) ? { label: dice.pick(TEXTS) } : {}) }),
    DELETE_MARKER: () => ({ type: "DELETE_MARKER", frame: marker }),
    SEEK: () => ({ type: "SEEK", frame: frame() }),
    SET_IN: () => ({ type: "SET_IN" }),
    SET_OUT: () => ({ type: "SET_OUT" }),
    CLEAR_MARKS: () => ({ type: "CLEAR_MARKS" }),
    TOGGLE_PLAY: () => ({ type: "TOGGLE_PLAY" }),
    PLAY: () => ({ type: "PLAY" }),
    PAUSE: () => ({ type: "PAUSE" }),
    TOGGLE_LOOP: () => ({ type: "TOGGLE_LOOP" }),
    SET_RATE: () => ({ type: "SET_RATE", rate: amount(dice, 0, 4) }),
    SET_ZOOM: () => ({ type: "SET_ZOOM", zoom: dice.chance(0.3) ? "fit" : amount(dice, 0, 20) }),
    SET_PAN: () => ({ type: "SET_PAN", x: amount(dice, -90, 90), y: amount(dice, -90, 90) }),
    UNDO: () => ({ type: "UNDO" }),
    REDO: () => ({ type: "REDO" }),
    SWITCH_COMP: () => ({ type: "SWITCH_COMP", id: dice.pick([...state.comps.map((item) => item.id), "none"]) }),
    SET_TAB: () => ({ type: "SET_TAB", tab: dice.pick(S.STUDIO_TABS) }),
    TOGGLE_SAFE: () => ({ type: "TOGGLE_SAFE" }),
    TOGGLE_GRID: () => ({ type: "TOGGLE_GRID" }),
    LOAD_SIDECAR: () => ({ type: "LOAD_SIDECAR", json: JSON.parse(JSON.stringify(S.serializeStudioSidecar(state))) as unknown }),
    MARK_SAVED: () => ({ type: "MARK_SAVED" }),
    RESTORE_DOCUMENTS: () => ({ type: "RESTORE_DOCUMENTS", documents: state.saved ?? state.documents }),
    COPY_DOCUMENT: () => ({ type: "COPY_DOCUMENT", from: dice.pick([...Object.keys(state.documents), "none"]) }),
    SYNC_PLAYBACK: () => ({ type: "SYNC_PLAYBACK", frame: frame(), playing: dice.chance(0.5) }),
    LOAD_COMPS: () => ({ type: "LOAD_COMPS", comps: state.comps.map((item) => ({ ...item, width: dice.pick([640, 360, 1920]), fps: dice.pick([24, 30, 60]), duration: dice.pick([1, 12, 60, 90, 240]) })) }),
    SELECT_LAYERS: () => ({ type: "SELECT_LAYERS", ids: some(), extend: dice.chance(0.3) }),
    SELECT_ALL: () => ({ type: "SELECT_ALL" }),
    INVERT_SELECTION: () => ({ type: "INVERT_SELECTION" }),
    ENTER_GROUP: () => ({ type: "ENTER_GROUP", id: dice.pick(groups) ?? "none" }),
    LEAVE_GROUP: () => ({ type: "LEAVE_GROUP" }),
    GROUP_SELECTED: () => ({ type: "GROUP_SELECTED" }),
    UNGROUP_SELECTED: () => ({ type: "UNGROUP_SELECTED" }),
    MOVE_LAYER_TO: () => ({ type: "MOVE_LAYER_TO", id, index: dice.whole(6), parent: dice.pick(groups) }),
    MOVE_LAYERS_TO: () => ({ type: "MOVE_LAYERS_TO", ids: some(), index: dice.whole(6), parent: dice.pick(groups) }),
    MOVE_CLIPS: () => ({ type: "MOVE_CLIPS", ids: some(), delta: frame() }),
    RIPPLE_TRIM: () => ({ type: "RIPPLE_TRIM", id, edge: dice.pick(["start", "end"] as S.ClipEdge[]), to: frame() }),
    ROLL_CLIPS: () => ({ type: "ROLL_CLIPS", left: id, right: dice.pick(ids), to: frame() }),
    CLOSE_GAPS: () => ({ type: "CLOSE_GAPS", ids: some() }),
    RIPPLE_DELETE: () => ({ type: "RIPPLE_DELETE" }),
    SLIP_CLIP: () => ({ type: "SLIP_CLIP", id, seconds: amount(dice, -2, 2) }),
    SET_MEDIA: () => ({ type: "SET_MEDIA", id, patch: mediaPatch(dice) }),
    REPLACE_MEDIA: () => ({ type: "REPLACE_MEDIA", id, src: dice.pick(["media/b.mp4", "media/b.png", "media/b.wav", "/etc/x.mp4"]) }),
    SET_COLOR_KEYFRAME: () => ({ type: "SET_COLOR_KEYFRAME", id, prop: dice.pick(S.COLOR_PROPS), frame: frame(), value: dice.pick(COLORS), easing }),
    DELETE_COLOR_KEYFRAME: () => ({ type: "DELETE_COLOR_KEYFRAME", ...dice.pick(color) }),
    SET_COLOR_KEYFRAME_EASING: () => ({ type: "SET_COLOR_KEYFRAME_EASING", ...dice.pick(color), easing }),
    SELECT_KEYFRAMES: () => ({ type: "SELECT_KEYFRAMES", keys, extend: dice.chance(0.3) }),
    MOVE_KEYFRAMES: () => ({ type: "MOVE_KEYFRAMES", keys, delta: frame() }),
    DELETE_KEYFRAMES: () => ({ type: "DELETE_KEYFRAMES", keys: dice.chance(0.3) ? keys : [key] }),
    DUPLICATE_KEYFRAMES: () => ({ type: "DUPLICATE_KEYFRAMES", keys, delta: frame() }),
    SCALE_KEYFRAMES: () => ({ type: "SCALE_KEYFRAMES", keys, pivot: frame(), factor: amount(dice, -2, 4) }),
    SET_KEYFRAMES_EASING: () => ({ type: "SET_KEYFRAMES_EASING", keys, easing }),
    COPY_KEYFRAMES: () => ({ type: "COPY_KEYFRAMES" }),
    PASTE_KEYFRAMES: () => ({ type: "PASTE_KEYFRAMES", frame: frame() }),
    DISTRIBUTE_SELECTED: () => ({ type: "DISTRIBUTE_SELECTED", axis, to }),
    MATCH_SIZE: () => ({ type: "MATCH_SIZE", dimension: dice.pick(["width", "height", "both"] as const) }),
    FLIP: () => ({ type: "FLIP", axis }),
    ADD_GUIDE: () => ({ type: "ADD_GUIDE", axis: line, at: amount(dice, -10, 900) }),
    MOVE_GUIDE: () => ({ type: "MOVE_GUIDE", axis: line, index: dice.whole(3), at: amount(dice, -10, 900) }),
    DELETE_GUIDE: () => ({ type: "DELETE_GUIDE", axis: line, index: dice.whole(3) }),
    UPDATE_MARKER: () => ({ type: "UPDATE_MARKER", frame: marker, patch: { frame: frame(), label: dice.pick(TEXTS), color: dice.pick(CHOICES.label) } }),
    SET_PROPS: () => ({ type: "SET_PROPS", props: dice.chance(0.3) ? null : { title: dice.pick(TEXTS), size: dice.whole(9), nested: { list: [1, "two", null] } } }),
    JUMP_TO_HISTORY: () => ({ type: "JUMP_TO_HISTORY", index: dice.whole(8) }),
    SET_MARKS: () => ({ type: "SET_MARKS", inFrame: frame(), outFrame: frame() }),
    REPLAY_GESTURE: () => ({ type: "REPLAY_GESTURE", base: S.gestureBase(state), actions: [{ type: "MOVE_SELECTED", dx: 3, dy: 4 }, { type: "MOVE_CLIPS", ids: some(), delta: 5 }] }),
    BEGIN_GESTURE: () => ({ type: "BEGIN_GESTURE", label: "Drag" }),
    END_GESTURE: () => ({ type: "END_GESTURE" }),
    CANCEL_GESTURE: () => ({ type: "CANCEL_GESTURE" }),
  };
}

const OFTEN: readonly S.StudioAction["type"][] = ["ADD_LAYER", "UPDATE_LAYER", "UPDATE_LAYER", "UPDATE_LAYERS", "SELECT_LAYERS", "SELECT_LAYERS", "GROUP_SELECTED", "SPLIT_CLIP_AT", "SET_KEYFRAME", "SET_KEYFRAME", "SET_COLOR_KEYFRAME", "SELECT_KEYFRAMES", "TRIM_CLIP_START", "TRIM_CLIP_END", "MOVE_LAYER_TO"];
const ROOM = 40;
const GROWING: readonly S.StudioAction["type"][] = ["DUPLICATE_SELECTED", "PASTE_CLIPBOARD", "SPLIT_CLIP_AT", "ADD_LAYER", "COPY_DOCUMENT"];

export function randomAction(state: S.StudioState, dice: Dice): S.StudioAction {
  const make = makers(state, dice);
  const types = [...(Object.keys(make) as S.StudioAction["type"][]), ...OFTEN];
  const crowded = documentOf(state).layers.length > ROOM;
  const type = dice.pick(types.filter((item) => !(crowded && GROWING.includes(item))));
  return make[type]();
}
