import { expect, test } from "nsh/test";

import * as S from "../../../../tsx/native-studio-state.ts";

const COMP: S.StudioComp = { id: "main", width: 640, height: 360, fps: 30, duration: 300 };

type Clip = { id: string; from: number; duration: number } & Partial<S.StudioLayer>;

function layer({ id, ...rest }: Clip): S.StudioLayer {
  return { ...S.defaultLayer(rest.kind ?? "shape", "rect", COMP.fps), id, name: id, ...rest };
}

function stateOf(clips: Clip[], overrides: Partial<S.StudioState> = {}): S.StudioState {
  const documents = { main: { layers: clips.map(layer), markers: [] } };
  return S.initialStudioState({ comps: [COMP], activeCompId: "main", documents, saved: documents, nextId: 100, ...overrides });
}

const layersOf = (state: S.StudioState): S.StudioLayer[] => state.documents.main.layers;
const spans = (state: S.StudioState): string => layersOf(state).map(({ id, from, duration }) => `${id}:${from}+${duration}`).join(" ");
const order = (state: S.StudioState): string => layersOf(state).map(({ id, parent }) => (parent === null ? id : `${parent}/${id}`)).join(" ");
const run = (state: S.StudioState, ...actions: S.StudioAction[]): S.StudioState => actions.reduce(S.reduceStudio, state);
const key = (frame: number, value: number, easing: S.StudioEasing = "linear"): S.Keyframe => ({ frame, value, easing });
const xs = (state: S.StudioState, id: string): number[] => (layersOf(state).find((item) => item.id === id)?.keyframes.x ?? []).map(({ frame }) => frame);
const THREE: Clip[] = [{ id: "a", from: 0, duration: 50 }, { id: "b", from: 50, duration: 50 }, { id: "c", from: 120, duration: 30 }];

test("a ripple trim of an end moves every later clip of the same space by the same frames", () => {
  expect(spans(run(stateOf(THREE), { type: "RIPPLE_TRIM", id: "a", edge: "end", to: 40 }))).toBe("a:0+40 b:40+50 c:110+30");
  expect(spans(run(stateOf(THREE), { type: "RIPPLE_TRIM", id: "a", edge: "end", to: 60 }))).toBe("a:0+60 b:60+50 c:130+30");
});

test("a ripple trim of a start keeps the clip where it is and pulls the later clips in", () => {
  expect(spans(run(stateOf(THREE), { type: "RIPPLE_TRIM", id: "b", edge: "start", to: 60 }))).toBe("a:0+50 b:50+40 c:110+30");
});

test("a ripple trim stops where the last clip meets the end of the composition", () => {
  expect(spans(run(stateOf(THREE), { type: "RIPPLE_TRIM", id: "a", edge: "end", to: 290 }))).toBe("a:0+200 b:200+50 c:270+30");
});

test("a ripple trim leaves locked clips alone, and a locked clip takes none", () => {
  const locked = THREE.map((clip) => (clip.id === "b" ? { ...clip, locked: true } : clip));
  expect(spans(run(stateOf(locked), { type: "RIPPLE_TRIM", id: "a", edge: "end", to: 40 }))).toBe("a:0+40 b:50+50 c:110+30");
  const state = stateOf(locked);
  expect(run(state, { type: "RIPPLE_TRIM", id: "b", edge: "end", to: 80 })).toBe(state);
});

test("a roll moves the cut between two touching clips and nothing else", () => {
  expect(spans(run(stateOf(THREE), { type: "ROLL_CLIPS", left: "a", right: "b", to: 30 }))).toBe("a:0+30 b:30+70 c:120+30");
  expect(spans(run(stateOf(THREE), { type: "ROLL_CLIPS", left: "a", right: "b", to: 500 }))).toBe("a:0+99 b:99+1 c:120+30");
  const apart = stateOf(THREE);
  expect(run(apart, { type: "ROLL_CLIPS", left: "b", right: "c", to: 110 })).toBe(apart);
});

test("a roll goes no further left than the source of the right clip reaches", () => {
  const video: Clip = { id: "b", from: 50, duration: 50, kind: "video", src: "b.mp4", media: { ...S.DEFAULT_MEDIA, trim: 0.5 } };
  expect(spans(run(stateOf([THREE[0], video]), { type: "ROLL_CLIPS", left: "a", right: "b", to: 10 }))).toBe("a:0+35 b:35+65");
});

test("closing gaps joins the chosen clips and keeps overlaps", () => {
  const clips: Clip[] = [{ id: "a", from: 10, duration: 20 }, { id: "b", from: 20, duration: 20 }, { id: "c", from: 60, duration: 10 }, { id: "d", from: 90, duration: 10 }];
  expect(spans(run(stateOf(clips), { type: "CLOSE_GAPS", ids: ["a", "b", "c", "d"] }))).toBe("a:10+20 b:20+20 c:40+10 d:50+10");
  expect(spans(run(stateOf(clips), { type: "CLOSE_GAPS", ids: ["c", "d"] }))).toBe("a:10+20 b:20+20 c:60+10 d:70+10");
});

test("several layers move to one place together, into a group and out of it, and keep their order and time", () => {
  const clips: Clip[] = [
    { id: "a", from: 0, duration: 50 },
    { id: "in", from: 5, duration: 20, parent: "g" },
    { id: "g", from: 10, duration: 100, kind: "group", width: 100, height: 100 },
    { id: "b", from: 30, duration: 50 },
    { id: "c", from: 60, duration: 30 },
  ];
  const into = run(stateOf(clips), { type: "MOVE_LAYERS_TO", ids: ["c", "b"], index: 0, parent: "g" });
  expect(order(into)).toBe("a g/b g/c g/in g");
  expect(spans(into)).toBe("a:0+50 b:20+50 c:50+30 in:5+20 g:10+100");
  const out = run(stateOf(clips), { type: "MOVE_LAYERS_TO", ids: ["in", "a"], index: 2, parent: null });
  expect(order(out)).toBe("g b a in c");
  expect(out.undoStack.length).toBe(1);
  const inside = stateOf(clips);
  expect(run(inside, { type: "MOVE_LAYERS_TO", ids: ["g"], index: 0, parent: "g" })).toBe(inside);
});

test("a duplicate with a delta lies in front of its source, at the same place on the stage", () => {
  const next = run(stateOf(THREE, { selectedIds: ["a", "b"] }), { type: "DUPLICATE_SELECTED", delta: 100 });
  expect(spans(next)).toBe("a:0+50 layer-100:100+50 b:50+50 layer-101:150+50 c:120+30");
  expect(next.selectedIds.join()).toBe("layer-100,layer-101");
  expect(layersOf(next)[1].x).toBe(layersOf(next)[0].x);
});

test("a paste at a frame puts the first clip there and keeps the distances", () => {
  const copied = run(stateOf(THREE, { selectedIds: ["b", "c"] }), { type: "COPY_SELECTED" });
  expect(spans(run(copied, { type: "PASTE_CLIPBOARD", frame: 10 }))).toBe("a:0+50 b:50+50 c:120+30 layer-100:10+50 layer-101:80+30");
});

test("a new layer goes to the given frame, place and group", () => {
  const group: Clip = { id: "g", from: 10, duration: 100, kind: "group", x: 100, y: 50, width: 100, height: 100 };
  const added = run(stateOf([THREE[0], group]), { type: "ADD_LAYER", kind: "image", src: "a.png", from: 40, index: 0 });
  expect([order(added), layersOf(added)[0].from]).toEqual(["layer-100 a g", 40]);
  const inside = run(stateOf([THREE[0], group]), { type: "ADD_LAYER", kind: "image", src: "a.png", size: { width: 64, height: 36 }, from: 40, parent: "g" });
  const child = layersOf(inside)[1];
  expect([order(inside), child.from, child.x, child.y]).toEqual(["a g/layer-100 g", 30, 188, 112]);
});

const KEYED: Clip[] = [{ id: "a", from: 10, duration: 60, keyframes: { x: [key(0, 1), key(10, 2, "easeIn"), key(20, 3)] } }];
const refs = (...frames: number[]): S.KeyframeRef[] => frames.map((frame) => ({ id: "a", prop: "x", frame }));

test("keyframes duplicate with their easing and the copies are selected", () => {
  const next = run(stateOf(KEYED), { type: "DUPLICATE_KEYFRAMES", keys: refs(0, 10), delta: 25 });
  expect(xs(next, "a").join()).toBe("0,10,20,25,35");
  expect(layersOf(next)[0].keyframes.x?.[4].easing).toBe("easeIn");
  expect(next.selectedKeyframes.map(({ frame }) => frame).join()).toBe("25,35");
});

test("keyframes stretch around an end, stay a frame apart, and refuse to leave the clip", () => {
  const state = stateOf(KEYED, { selectedKeyframes: refs(0, 10, 20) });
  const wide = run(state, { type: "SCALE_KEYFRAMES", keys: refs(0, 10, 20), pivot: 10, factor: 2 });
  expect([xs(wide, "a").join(), wide.selectedKeyframes.map(({ frame }) => frame).join()]).toEqual(["0,20,40", "0,20,40"]);
  expect(xs(run(state, { type: "SCALE_KEYFRAMES", keys: refs(0, 10, 20), pivot: 30, factor: 0.01 }), "a").join()).toBe("18,19,20");
  expect(run(state, { type: "SCALE_KEYFRAMES", keys: refs(0, 10, 20), pivot: 10, factor: 9 })).toBe(state);
});

test("one easing goes to every chosen keyframe in one undo step", () => {
  const next = run(stateOf(KEYED), { type: "SET_KEYFRAMES_EASING", keys: refs(0, 20), easing: "hold" });
  expect([layersOf(next)[0].keyframes.x?.map(({ easing }) => easing).join(), next.undoStack.length]).toEqual(["hold,easeIn,hold", 1]);
});

test("in and out are set together, in order and inside the composition", () => {
  const next = run(stateOf(THREE), { type: "SET_MARKS", inFrame: 40, outFrame: 900 });
  expect([next.inFrame, next.outFrame, next.undoStack.length]).toEqual([40, 299, 0]);
});

test("a replayed gesture is a function of its last step: a trim that comes back loses no keyframe, and it is one undo step", () => {
  const redo = run(stateOf(KEYED), { type: "MOVE_CLIPS", ids: ["a"], delta: 5 }, { type: "UNDO" });
  const base = S.gestureBase(redo);
  const trimmed = run(redo, { type: "REPLAY_GESTURE", base, actions: [{ type: "TRIM_CLIP_START", id: "a", from: 35 }], label: "Trim" });
  expect([spans(trimmed), trimmed.undoStack.length, trimmed.undoStack[0].label, trimmed.redoStack.length]).toEqual(["a:35+35", 1, "Trim", 0]);
  const back = run(trimmed, { type: "REPLAY_GESTURE", base, actions: [{ type: "TRIM_CLIP_START", id: "a", from: 11 }] });
  expect([xs(back, "a").slice(-2).join(), back.undoStack.length]).toEqual(["9,19", 1]);
  const cancelled = run(back, { type: "REPLAY_GESTURE", base, actions: [] }, { type: "END_GESTURE" });
  expect([cancelled.documents === redo.documents, cancelled.undoStack.length, cancelled.redoStack.length, cancelled.dirty]).toEqual([true, 0, 1, false]);
});

test("a replay with something that is no action throws, and one for another composition does nothing", () => {
  const state = stateOf(KEYED);
  const base = S.gestureBase(state);
  expect(() => run(state, { type: "REPLAY_GESTURE", base, actions: [{ type: "NOPE" } as unknown as S.StudioAction] })).toThrow();
  const other = { ...base, activeCompId: "other" };
  expect(run(state, { type: "REPLAY_GESTURE", base: other, actions: [] })).toBe(state);
});
