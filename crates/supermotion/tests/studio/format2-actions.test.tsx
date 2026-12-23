import { expect, test } from "nsh/test";

import * as S from "../../../../tsx/native-studio-state.ts";
import groups from "../fixtures/studio/format2-groups.studio.json";
import layersDoc from "../fixtures/studio/format2-layers.studio.json";
import media from "../fixtures/studio/format2-media.studio.json";
import text from "../fixtures/studio/format2-text.studio.json";
import { isUndoable } from "./undoable.ts";

const COMP: S.StudioComp = { id: "main", width: 640, height: 360, fps: 30, duration: 60 };
const fps = (): number => COMP.fps;

function stateOf(sidecar: unknown, overrides: Partial<S.StudioState> = {}): S.StudioState {
  const loaded = S.reduceStudio(S.initialStudioState({ comps: [COMP], activeCompId: "main", documents: {} }), { type: "LOAD_SIDECAR", json: sidecar });
  return { ...loaded, ...overrides };
}

function docOf(state: S.StudioState): S.StudioDocument {
  return state.documents.main;
}

function layerIn(state: S.StudioState, id: string): S.StudioLayer {
  const layer = docOf(state).layers.find((item) => item.id === id);
  if (layer === undefined) throw new Error(`no layer ${id}`);
  return layer;
}

function run(state: S.StudioState, ...actions: S.StudioAction[]): S.StudioState {
  return actions.reduce(S.reduceStudio, state);
}

function sidecarOf(layers: Record<string, unknown>[], rest: Record<string, unknown> = {}): unknown {
  return { format: 2, compositions: { main: { layers, markers: [], ...rest } } };
}

type Picture = { corners: number[]; opacity: number; look: string };

function pictures(state: S.StudioState, frame: number, only?: readonly string[]): Picture[] {
  return S.drawnLayers(docOf(state).layers, frame, COMP)
    .filter(({ layer }) => layer.kind !== "group" && (only === undefined || only.includes(layer.id)))
    .map(({ layer, placed, matrix, opacity }) => {
      const bounds = [S.applyAffine(matrix, 0, 0), S.applyAffine(matrix, placed.width, 0), S.applyAffine(matrix, 0, placed.height)];
      const { cue, words } = S.captionAt(layer, placed.local) ?? { cue: null, words: [] };
      const color = layer.text?.color ?? layer.box?.fill;
      return { corners: bounds.flatMap(({ x, y }) => [x, y]), opacity, look: JSON.stringify([color, cue?.text, words.map((word) => [word.text, word.color])]) };
    });
}

function samePictures(a: Picture[], b: Picture[], at: string, tolerance = 0.05): void {
  expect(b.length, `pictures at ${at}`).toBe(a.length);
  a.forEach((picture, index) => {
    const other = b[index];
    expect(other.look, `${at}, picture ${index}`).toBe(picture.look);
    const worst = Math.max(Math.abs(picture.opacity - other.opacity) * 100, ...picture.corners.map((value, corner) => Math.abs(value - other.corners[corner])));
    if (!(worst <= tolerance)) throw new Error(`${at}, picture ${index}: off by ${worst}: ${JSON.stringify(picture)} and ${JSON.stringify(other)}`);
  });
}

function everyFrame(a: S.StudioState, b: S.StudioState, tolerance?: number): void {
  for (let frame = 0; frame < COMP.duration; frame += 1) samePictures(pictures(a, frame), pictures(b, frame), `frame ${frame}`, tolerance);
}

function soundAt(state: S.StudioState, src: string, frame: number): { time: number; gain: number }[] {
  const { layers } = docOf(state);
  return layers.filter((layer) => layer.src === src).flatMap((layer) => S.mediaAtFrame(layers, layer, frame, COMP.fps) ?? []);
}

test("grouping keeps every frame's picture, and ungrouping gives the layers back in place", () => {
  const start = stateOf(layersDoc, { frame: 12 });
  const grouped = run(start, { type: "SELECT_LAYERS", ids: ["flip", "star", "hole"] }, { type: "GROUP_SELECTED" });
  const [group] = grouped.selectedIds;
  expect([layerIn(grouped, group).kind, layerIn(grouped, "flip").parent, layerIn(grouped, "star").parent]).toEqual(["group", group, group]);
  for (let frame = 0; frame < 60; frame += 1) {
    const only = ["plate", "flip", "star", "hole"];
    const order = (state: S.StudioState): Picture[] => only.flatMap((id) => pictures(state, frame, [id]));
    samePictures(order(start), order(grouped), `frame ${frame}`);
  }
  const freed = run(grouped, { type: "UNGROUP_SELECTED" });
  expect(docOf(freed).layers.every((layer) => layer.parent === null)).toBe(true);
  expect([...freed.selectedIds].sort()).toEqual(["flip", "hole", "star"]);
  everyFrame(grouped, freed);
});

test("ungrouping a turned, flipped, moving group bakes what each child showed", () => {
  const start = stateOf(groups, { frame: 20 });
  const plain = run(start, { type: "UPDATE_LAYER", id: "outer", patch: { filters: null, mask: null, shadows: [] } });
  const inner = run(plain, { type: "SELECT_LAYER", id: "inner" }, { type: "UNGROUP_SELECTED" });
  expect(layerIn(inner, "leaf").parent).toBe("outer");
  const settled = (state: S.StudioState, frame: number): Picture[] => pictures(state, frame, ["label", "dot"]);
  for (let frame = 10; frame < 50; frame += 1) samePictures(settled(plain, frame), settled(inner, frame), `frame ${frame}`, 0.5);
});

test("a layer moved into a group, or out of it, stays where it was at the playhead", () => {
  const start = stateOf(groups, { frame: 25 });
  const out = run(start, { type: "MOVE_LAYER_TO", id: "dot", index: 0, parent: null });
  expect(layerIn(out, "dot").parent).toBeNull();
  const [before] = pictures(start, 25, ["dot"]);
  const [after] = pictures(out, 25, ["dot"]);
  samePictures([{ ...before, opacity: 1 }], [after], "out of the group");
  const back = run(out, { type: "MOVE_LAYER_TO", id: "dot", index: 1, parent: "inner" });
  samePictures([after], pictures(back, 25, ["dot"]).map((picture) => ({ ...picture, opacity: 1 })), "into the inner group");
  expect(S.reduceStudio(start, { type: "MOVE_LAYER_TO", id: "outer", index: 0, parent: "inner" })).toBe(start);
});

test("a split group, caption or clip shows the same frames, and its media time runs on", () => {
  const start = stateOf(groups);
  const calm = run(start, { type: "SET_TRANSITION", id: "outer", edge: "out", transition: null });
  const split = run(calm, { type: "SPLIT_CLIP_AT", id: "outer", frame: 24 });
  expect(docOf(split).layers.filter((layer) => layer.kind === "group" && layer.parent === null).length).toBe(3);
  everyFrame(calm, split);
  const titles = stateOf(text);
  for (const frame of [7, 30, 41]) everyFrame(titles, run(titles, { type: "SPLIT_CLIP_AT", id: "karaoke", frame }, { type: "SPLIT_CLIP_AT", id: "popcap", frame }));
  const clips = stateOf(media);
  const cut = run(clips, { type: "SPLIT_CLIP_AT", id: "clip", frame: 21 });
  expect(docOf(cut).layers.length).toBe(docOf(clips).layers.length + 1);
  const near = (a: { time: number; gain: number }[], b: { time: number; gain: number }[], frame: number): void => {
    expect(b.length, `clips at ${frame}`).toBe(a.length);
    a.forEach((sound, index) => {
      expect(Math.abs(sound.time - b[index].time) < 1e-6 && Math.abs(sound.gain - b[index].gain) < 1e-6, `frame ${frame}: ${JSON.stringify([sound, b[index]])}`).toBe(true);
    });
  };
  const own = (state: S.StudioState, frame: number) => soundAt(run(state, { type: "SELECT_LAYER", id: "looped" }, { type: "DELETE_SELECTED" }), "media/loop.mp4", frame);
  for (let frame = 0; frame < 60; frame += 1) near(own(clips, frame), own(cut, frame), frame);
  const trimmed = run(clips, { type: "TRIM_CLIP_START", id: "clip", from: 13 });
  expect(Math.abs((layerIn(trimmed, "clip").media?.trim ?? 0) - 1.15) < 1e-9).toBe(true);
  expect(S.reduceStudio(clips, { type: "SPLIT_CLIP_AT", id: "music", frame: 30 })).toBe(clips);
});

test("media actions slip, trim, mute and replace a clip and keep its limits", () => {
  const start = stateOf(media);
  expect(layerIn(run(start, { type: "SLIP_CLIP", id: "clip", seconds: -9 }), "clip").media?.trim).toBe(0);
  const set = run(start, { type: "SET_MEDIA", id: "clip", patch: { rate: 99, volume: 9, pan: -3, muted: true } });
  expect(layerIn(set, "clip").media).toMatchObject({ rate: 16, volume: 4, pan: -1, muted: true });
  expect(run(set, { type: "UNDO" }).documents).toEqual(start.documents);
  expect(layerIn(run(start, { type: "REPLACE_MEDIA", id: "clip", src: "media/other.webm" }), "clip").src).toBe("media/other.webm");
  expect(S.reduceStudio(start, { type: "REPLACE_MEDIA", id: "clip", src: "../out.mp4" })).toBe(start);
  const still = layerIn(run(start, { type: "REPLACE_MEDIA", id: "clip", src: "media/card.png" }), "clip");
  expect([still.kind, still.media, still.x, still.width]).toEqual(["image", null, 20, 320]);
});

test("ADD_LAYER takes a source, a size and cues for the media kinds", () => {
  const empty = stateOf(sidecarOf([]), { frame: 10 });
  const video = docOf(run(empty, { type: "ADD_LAYER", kind: "video", src: "media/a.mp4", size: { width: 1920, height: 1080 }, duration: 30 })).layers[0];
  expect([video.src, video.width, video.height, video.from, video.duration]).toEqual(["media/a.mp4", 640, 360, 10, 30]);
  const small = docOf(run(empty, { type: "ADD_LAYER", kind: "video", src: "media/b.mp4", size: { width: 160, height: 120 } })).layers[0];
  expect([small.x, small.y, small.width, small.height], "footage fills the frame as far as its shape allows").toEqual([80, 0, 480, 360]);
  const logo = docOf(run(empty, { type: "ADD_LAYER", kind: "image", src: "media/b.png", size: { width: 160, height: 120 } })).layers[0];
  expect([logo.width, logo.height], "a picture keeps its size").toEqual([160, 120]);
  const audio = docOf(run(empty, { type: "ADD_LAYER", kind: "audio", src: "media/a.wav" })).layers[0];
  expect([audio.kind, audio.box, audio.media]).toEqual(["audio", null, S.DEFAULT_MEDIA]);
  const caption = docOf(run(empty, { type: "ADD_LAYER", kind: "caption", cues: [{ from: 0, to: 20, text: "Hello" }] })).layers[0];
  expect(caption.caption?.cues).toEqual([{ from: 0, to: 20, text: "Hello" }]);
  expect(S.reduceStudio(empty, { type: "ADD_LAYER", kind: "video", src: "/etc/a.mp4" })).toBe(empty);
  expect(S.reduceStudio(empty, { type: "ADD_LAYER", kind: "audio" })).toBe(empty);
});

test("a set of keyframes moves, copies, pastes and is deleted as one step", () => {
  const start = stateOf(layersDoc);
  const keys: S.KeyframeRef[] = [{ id: "plate", prop: "width", frame: 30 }, { id: "plate", prop: "fill", frame: 50 }, { id: "star", prop: "width", frame: 40 }];
  const chosen = run(start, { type: "SELECT_KEYFRAMES", keys });
  const moved = run(chosen, { type: "MOVE_KEYFRAMES", keys, delta: 40 });
  expect(layerIn(moved, "plate").keyframes.width?.map(({ frame }) => frame)).toEqual([0, 39]);
  expect(layerIn(moved, "plate").colorKeyframes.fill?.map(({ frame }) => frame)).toEqual([0, 59]);
  expect(moved.selectedKeyframes.map(({ frame }) => frame)).toEqual([39, 59, 49]);
  expect([moved.undoStack.length, run(moved, { type: "UNDO" }).documents]).toEqual([1, start.documents]);
  const pasted = run(chosen, { type: "COPY_KEYFRAMES" }, { type: "PASTE_KEYFRAMES", frame: 35 });
  expect(layerIn(pasted, "plate").keyframes.width?.map(({ frame, value }) => [frame, value])).toEqual([[0, 180], [30, 240], [35, 240]]);
  expect(layerIn(pasted, "star").keyframes.width?.map(({ frame }) => frame)).toEqual([0, 40, 45]);
  const gone = run(chosen, { type: "DELETE_KEYFRAMES", keys });
  expect([layerIn(gone, "plate").keyframes.width?.length, layerIn(gone, "plate").colorKeyframes.fill?.length, gone.selectedKeyframes]).toEqual([1, 1, []]);
  const color = run(start, { type: "SET_COLOR_KEYFRAME", id: "flip", prop: "stroke", frame: 9, value: "#ABCDEF", easing: "hold" });
  expect(layerIn(color, "flip").colorKeyframes.stroke).toEqual([{ frame: 9, value: "#abcdef", easing: "hold" }]);
  const eased = run(color, { type: "SET_COLOR_KEYFRAME_EASING", id: "flip", prop: "stroke", frame: 9, easing: "cubic-bezier(0.2, 0, 0, 1)" });
  expect(layerIn(eased, "flip").colorKeyframes.stroke?.[0].easing).toBe("cubic-bezier(0.2, 0, 0, 1)");
  expect(layerIn(run(eased, { type: "DELETE_COLOR_KEYFRAME", id: "flip", prop: "stroke", frame: 9 }), "flip").colorKeyframes).toEqual({});
});

test("clips move together, ripple delete closes the gap, and layouts space, size and flip", () => {
  const box = (id: string, x: number, width: number, from: number): Record<string, unknown> => ({ id, kind: "shape", shape: "rect", name: id, x, y: 10, width, height: 20, from, duration: 10, fill: "#ffffff" });
  const start = stateOf(sidecarOf([box("a", 0, 10, 0), box("b", 40, 20, 10), box("c", 200, 30, 20), box("d", 90, 40, 30)]));
  const froms = (state: S.StudioState): number[] => docOf(state).layers.map((layer) => layer.from);
  expect(froms(run(start, { type: "MOVE_CLIPS", ids: ["b", "d"], delta: 50 }))).toEqual([0, 30, 20, 50]);
  expect(froms(run(start, { type: "SELECT_LAYERS", ids: ["b"] }, { type: "RIPPLE_DELETE" }))).toEqual([0, 10, 20]);
  const spread = run(start, { type: "SELECT_ALL" }, { type: "DISTRIBUTE_SELECTED", axis: "horizontal" });
  const xs = docOf(spread).layers.map((layer) => [layer.x, layer.x + layer.width]).sort((a, b) => a[0] - b[0]);
  const gaps = xs.slice(1).map(([left], index) => left - xs[index][1]);
  expect(gaps.every((gap) => Math.abs(gap - gaps[0]) < 1e-6), JSON.stringify(gaps)).toBe(true);
  const matched = run(start, { type: "SELECT_LAYERS", ids: ["c", "a"] }, { type: "MATCH_SIZE", dimension: "width" });
  expect([layerIn(matched, "a").width, layerIn(matched, "a").height, layerIn(matched, "b").width]).toEqual([30, 20, 20]);
  const flipped = run(start, { type: "SELECT_LAYERS", ids: ["a"] }, { type: "FLIP", axis: "vertical" });
  expect([layerIn(flipped, "a").scaleX, layerIn(flipped, "a").scaleY]).toEqual([1, -1]);
});

test("guides, markers and props are edited and undone", () => {
  const start = stateOf(sidecarOf([], { markers: [{ frame: 5, label: "A" }, { frame: 9, label: "B" }] }));
  const guided = run(start, { type: "ADD_GUIDE", axis: "x", at: 100 }, { type: "ADD_GUIDE", axis: "x", at: 200 }, { type: "MOVE_GUIDE", axis: "x", index: 0, at: 120 });
  expect(docOf(guided).guides).toEqual({ x: [120, 200], y: [] });
  const cleared = run(guided, { type: "DELETE_GUIDE", axis: "x", index: 0 }, { type: "DELETE_GUIDE", axis: "x", index: 0 });
  expect("guides" in docOf(cleared)).toBe(false);
  const marked = run(start, { type: "UPDATE_MARKER", frame: 5, patch: { frame: 20, label: "End", color: "teal" } });
  expect(docOf(marked).markers).toEqual([{ frame: 9, label: "B" }, { frame: 20, label: "End", color: "teal" }]);
  expect(S.reduceStudio(start, { type: "UPDATE_MARKER", frame: 5, patch: { frame: 9 } })).toBe(start);
  const props = run(start, { type: "SET_PROPS", props: { title: "Hi" } });
  expect(S.serializeStudioSidecar(props)).toMatchObject({ format: 2, compositions: { main: { props: { title: "Hi" } } } });
  expect("props" in docOf(run(props, { type: "SET_PROPS", props: null }))).toBe(false);
});

test("the history names each step and jumps to any of them", () => {
  const start = stateOf(layersDoc);
  const edited = run(start, { type: "SELECT_LAYER", id: "flip" }, { type: "NUDGE_SELECTED", dx: 3, dy: 0 }, { type: "FLIP", axis: "horizontal" }, { type: "BEGIN_GESTURE", label: "Drag" }, { type: "MOVE_SELECTED", dx: 1, dy: 1 }, { type: "MOVE_SELECTED", dx: 1, dy: 1 }, { type: "END_GESTURE" });
  expect(S.historyOf(edited)).toEqual({ labels: ["Nudge", "Flip", "Drag"], index: 3 });
  const first = run(edited, { type: "JUMP_TO_HISTORY", index: 0 });
  expect([first.documents, S.historyOf(first)]).toEqual([start.documents, { labels: ["Nudge", "Flip", "Drag"], index: 0 }]);
  expect(run(first, { type: "JUMP_TO_HISTORY", index: 3 }).documents).toEqual(edited.documents);
});

function random(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 0x100000000;
  };
}

function randomAction(state: S.StudioState, next: () => number): S.StudioAction {
  const { layers } = docOf(state);
  const whole = (limit: number): number => Math.floor(next() * limit);
  const pick = <T,>(items: readonly T[]): T => items[whole(items.length)];
  const id = layers.length === 0 ? "none" : pick(layers).id;
  const track = pick([...S.KEYFRAME_PROPS]);
  const keys = layers.flatMap((layer) => [...S.KEYFRAME_PROPS, ...S.COLOR_PROPS].flatMap((prop) => S.trackOf(layer, prop).map(({ frame }) => ({ id: layer.id, prop, frame })))).filter(() => next() < 0.2);
  const span = (): number => whole(80) - 10;
  const ids = layers.filter(() => next() < 0.3).map((layer) => layer.id);
  const easing = pick<S.StudioEasing>(["linear", "hold", "spring", "elasticOut", "cubic-bezier(0.34, 1.56, 0.64, 1)"]);
  const actions: S.StudioAction[] = [
    { type: "SELECT_LAYERS", ids },
    { type: "SELECT_LAYERS", ids },
    { type: "SELECT_LAYERS", ids },
    { type: "SELECT_ALL" },
    { type: "GROUP_SELECTED" },
    { type: "GROUP_SELECTED" },
    { type: "UNGROUP_SELECTED" },
    { type: "MOVE_LAYER_TO", id, index: whole(5), parent: next() < 0.4 ? null : pick(["none", ...layers.filter((layer) => layer.kind === "group").map((layer) => layer.id)]) },
    { type: "MOVE_CLIPS", ids, delta: span() },
    { type: "RIPPLE_DELETE" },
    { type: "SLIP_CLIP", id, seconds: next() * 4 - 2 },
    { type: "SET_MEDIA", id, patch: { trim: next() * 5, rate: 0.5 + next() * 2, fadeIn: whole(20), fadeOut: whole(20), loop: next() < 0.2 } },
    { type: "SET_KEYFRAME", id, prop: track, frame: span(), value: next() * 4 - 0.5, easing },
    { type: "SET_COLOR_KEYFRAME", id, prop: pick([...S.COLOR_PROPS]), frame: span(), value: pick(["#ff0000", "#00ff0080", "nope"]), easing },
    { type: "SELECT_KEYFRAMES", keys },
    { type: "MOVE_KEYFRAMES", keys, delta: span() },
    { type: "DELETE_KEYFRAMES", keys },
    { type: "COPY_KEYFRAMES" },
    { type: "PASTE_KEYFRAMES", frame: span() },
    { type: "DISTRIBUTE_SELECTED", axis: pick(["horizontal", "vertical"]) },
    { type: "MATCH_SIZE", dimension: pick(["width", "height", "both"]) },
    { type: "FLIP", axis: pick(["horizontal", "vertical"]) },
    { type: "ADD_GUIDE", axis: pick(["x", "y"]), at: span() },
    { type: "DELETE_GUIDE", axis: pick(["x", "y"]), index: whole(3) },
    { type: "ADD_LAYER", kind: pick(["group", "caption", "text", "shape"]) },
    { type: "ADD_LAYER", kind: "video", src: "media/a.mp4" },
    { type: "UPDATE_LAYER", id, patch: { from: span(), duration: whole(60), scaleX: next() * 4 - 2, filters: { brightness: next() * 5 }, mask: next() < 0.5 ? null : { feather: whole(30) }, textAnimation: { in: { kind: "rise", unit: "word", duration: 9, stagger: 1, easing } } } },
    { type: "SPLIT_CLIP_AT", id, frame: whole(60) },
    { type: "SPLIT_CLIP_AT", id, frame: whole(60) },
    { type: "TRIM_CLIP_START", id, from: span() },
    { type: "TRIM_CLIP_END", id, end: span() },
    { type: "MOVE_CLIP", id, from: span() },
    { type: "SET_TRANSITION", id, edge: pick(["in", "out"]), transition: { kind: pick([...S.TRANSITION_KINDS]), duration: 1 + whole(30), easing } },
    { type: "MOVE_SELECTED", dx: span(), dy: span() },
    { type: "RESIZE_LAYER", id, x: span(), y: span(), width: 1 + whole(200), height: 1 + whole(200) },
    { type: "ALIGN_SELECTED", edge: pick(["left", "middle", "bottom"]) },
    { type: "REORDER_LAYER", id, dir: pick(["up", "down", "front", "back"]) },
    { type: "DUPLICATE_SELECTED" },
    { type: "COPY_SELECTED" },
    { type: "PASTE_CLIPBOARD" },
    { type: "DELETE_SELECTED" },
    { type: "TOGGLE_LOCK", id },
    { type: "TOGGLE_LOCK", id },
    { type: "SEEK", frame: whole(60) },
    { type: "UNDO" },
    { type: "REDO" },
    { type: "JUMP_TO_HISTORY", index: whole(8) },
  ];
  return pick(actions);
}

const FREE_OF_LOCKS: readonly S.StudioAction["type"][] = ["TOGGLE_LOCK", "TOGGLE_VISIBLE", "UNDO", "REDO", "JUMP_TO_HISTORY"];

function broken(before: S.StudioState, action: S.StudioAction, after: S.StudioState): string | null {
  const { layers } = docOf(after);
  const written = S.serializeStudioSidecar(after);
  try {
    const read = S.parseStudioSidecar(JSON.parse(JSON.stringify(written)), fps);
    if (JSON.stringify(S.serializeStudioSidecar({ ...after, documents: read })) !== JSON.stringify(written)) return "the file does not read back as it was written";
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
  if (after.selectedIds.some((id) => S.layerById(layers, id) === undefined)) return "a selected layer is gone";
  if (after.selectedKeyframes.some(({ id, prop, frame }) => !S.trackOf(S.layerById(layers, id) as S.StudioLayer, prop).some((keyframe) => keyframe.frame === frame))) return "a selected keyframe is gone";
  if (!FREE_OF_LOCKS.includes(action.type)) {
    for (const layer of docOf(before).layers) {
      if (S.lockedIn(docOf(before).layers, layer) && JSON.stringify(S.layerById(layers, layer.id)) !== JSON.stringify(layer)) return `the locked layer ${layer.id} changed`;
    }
  }
  if (isUndoable(action) && after.documents !== before.documents) {
    const undone = S.reduceStudio(after, { type: "UNDO" });
    if (JSON.stringify(undone.documents) !== JSON.stringify(before.documents)) return "undo is not the inverse";
    if (JSON.stringify(S.reduceStudio(undone, { type: "REDO" }).documents) !== JSON.stringify(after.documents)) return "redo is not the inverse";
  }
  return null;
}

test("any run of edits leaves a file both readers take, keeps locked layers and undoes exactly", async () => {
  let edits = 0;
  for (let seed = 1; seed <= 24; seed += 1) {
    const next = random(seed);
    let state = stateOf([groups, layersDoc, media, text][seed % 4]);
    const trail: string[] = [];
    for (let count = 0; count < 120; count += 1) {
      const action = randomAction(state, next);
      if (docOf(state).layers.length > 40 && ["DUPLICATE_SELECTED", "PASTE_CLIPBOARD", "SPLIT_CLIP_AT"].includes(action.type)) continue;
      trail.push(JSON.stringify(action));
      const after = S.reduceStudio(state, action);
      const problem = broken(state, action, after);
      if (problem !== null) throw new Error(`seed ${seed}, step ${count}: ${problem} after\n${trail.slice(-4).join("\n")}`);
      if (after.documents !== state.documents) edits += 1;
      state = after;
    }
    await new Promise<void>((resolve) => setTimeout(resolve, 0));
  }
  expect(edits).toBeGreaterThan(800);
}, 120000);
