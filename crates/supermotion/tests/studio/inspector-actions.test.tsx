import { expect, test } from "nsh/test";

import * as S from "../../../../tsx/native-studio-state.ts";
import { isUndoable } from "./undoable.ts";

const COMP: S.StudioComp = { id: "main", width: 320, height: 180, fps: 30, duration: 60 };
const run = (state: S.StudioState, ...actions: S.StudioAction[]): S.StudioState => actions.reduce(S.reduceStudio, state);
const layerIn = (state: S.StudioState, id: string): S.StudioLayer => state.documents.main.layers.find((layer) => layer.id === id)!;
const shape = (id: string, rest: Record<string, unknown> = {}): Record<string, unknown> => ({ id, name: id, kind: "shape", from: 0, duration: 60, x: 10, y: 20, width: 40, height: 30, fill: "#ff0000", ...rest });

function loaded(layers: Record<string, unknown>[]): S.StudioState {
  const empty = S.initialStudioState({ comps: [COMP], activeCompId: "main", documents: {} });
  return S.reduceStudio(empty, { type: "LOAD_SIDECAR", json: { format: 2, compositions: { main: { layers, markers: [] } } } });
}

test("one update edits many layers in one undo step and leaves locked ones alone", () => {
  const start = loaded([shape("a"), shape("b"), shape("c", { locked: true })]);
  const next = S.reduceStudio(start, { type: "UPDATE_LAYERS", patches: ["a", "b", "c", "gone"].map((id) => ({ id, patch: { box: { radius: 8 }, blend: "screen" } })), label: "Radius" });
  expect(["a", "b", "c"].map((id) => layerIn(next, id).box?.radius)).toEqual([8, 8, layerIn(start, "c").box?.radius]);
  expect(layerIn(next, "c")).toBe(layerIn(start, "c"));
  expect([next.undoStack.length, S.historyOf(next).labels[0]]).toEqual([start.undoStack.length + 1, "Radius"]);
  expect(S.reduceStudio(next, { type: "UPDATE_LAYERS", patches: [{ id: "a", patch: { blend: "screen" } }] })).toBe(next);
  expect(isUndoable({ type: "UPDATE_LAYERS", patches: [] }) && isUndoable({ type: "SET_VALUES", values: [] })).toBe(true);
});

test("a value written at the playhead is a keyframe where the property is animated and the base value where it is not", () => {
  const track = [{ frame: 0, value: 0, easing: "linear" }, { frame: 20, value: 10, easing: "linear" }];
  const colors = [{ frame: 0, value: "#000000", easing: "linear" }, { frame: 20, value: "#ffffff", easing: "linear" }];
  const start = run(loaded([shape("a", { keyframes: { radius: track }, colorKeyframes: { fill: colors } }), shape("b"), shape("c", { locked: true })]), { type: "SEEK", frame: 10 });
  const next = S.reduceStudio(start, {
    type: "SET_VALUES",
    values: ["a", "b", "c"].flatMap((id): S.LayerValue[] => [{ id, prop: "radius", value: 7 }, { id, prop: "fill", value: "#00ff00" }, { id, prop: "fontSize", value: 9 }]),
  });
  expect(layerIn(next, "a").keyframes.radius?.map(({ frame, value }) => [frame, value])).toEqual([[0, 0], [10, 7], [20, 10]]);
  expect(layerIn(next, "a").colorKeyframes.fill?.map(({ frame, value }) => [frame, value])).toEqual([[0, "#000000"], [10, "#00ff00"], [20, "#ffffff"]]);
  expect([layerIn(next, "b").box?.radius, layerIn(next, "b").box?.fill]).toEqual([7, "#00ff00"]);
  expect(layerIn(next, "c")).toBe(layerIn(start, "c"));
  expect(next.undoStack.length).toBe(start.undoStack.length + 1);
  expect(S.reduceStudio(next, { type: "SET_VALUES", values: [{ id: "b", prop: "radius", value: Number.NaN }, { id: "b", prop: "fill", value: "no colour" }] })).toBe(next);
});

test("a cancelled gesture restores the layers and what could be redone", () => {
  const start = run(loaded([shape("a")]), { type: "SELECT_LAYER", id: "a" }, { type: "MOVE_SELECTED", dx: 5, dy: 0 }, { type: "UNDO" });
  const back = run(start, { type: "BEGIN_GESTURE" }, { type: "SET_VALUES", values: [{ id: "a", prop: "x", value: 70 }] }, { type: "SET_VALUES", values: [{ id: "a", prop: "x", value: 90 }] }, { type: "CANCEL_GESTURE" });
  expect([layerIn(back, "a").x, back.gesture, back.undoStack.length]).toEqual([10, null, 0]);
  expect(layerIn(S.reduceStudio(back, { type: "REDO" }), "a").x).toBe(15);
});

test("several layers align and spread over the stage as well as over their own box", () => {
  const start = run(loaded([shape("a"), shape("b", { x: 100 }), shape("c", { x: 130 })]), { type: "SELECT_LAYERS", ids: ["a", "b", "c"] });
  const places = (state: S.StudioState): number[] => state.documents.main.layers.map(({ x }) => x);
  expect(places(S.reduceStudio(start, { type: "ALIGN_SELECTED", edge: "right" }))).toEqual([130, 130, 130]);
  expect(places(S.reduceStudio(start, { type: "ALIGN_SELECTED", edge: "right", to: "stage" }))).toEqual([280, 280, 280]);
  expect(places(S.reduceStudio(start, { type: "DISTRIBUTE_SELECTED", axis: "horizontal" }))).toEqual([10, 70, 130]);
  expect(places(S.reduceStudio(start, { type: "DISTRIBUTE_SELECTED", axis: "horizontal", to: "stage" }))).toEqual([0, 140, 280]);
  const two = S.reduceStudio(start, { type: "SELECT_LAYERS", ids: ["a", "b"] });
  expect(S.reduceStudio(two, { type: "DISTRIBUTE_SELECTED", axis: "horizontal" })).toBe(two);
  expect(places(S.reduceStudio(two, { type: "DISTRIBUTE_SELECTED", axis: "horizontal", to: "stage" }))).toEqual([0, 280, 130]);
});
