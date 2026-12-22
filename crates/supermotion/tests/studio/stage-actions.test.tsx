import { expect, test } from "nsh/test";

import * as S from "../../../../tsx/native-studio-state.ts";

const COMP: S.StudioComp = { id: "main", width: 320, height: 180, fps: 30, duration: 60 };

function loaded(layers: Record<string, unknown>[]): S.StudioState {
  const empty = S.initialStudioState({ comps: [COMP], activeCompId: "main", documents: {} });
  return S.reduceStudio(empty, { type: "LOAD_SIDECAR", json: { format: 2, compositions: { main: { layers, markers: [] } } } });
}

const shape = (id: string, rest: Record<string, unknown> = {}): Record<string, unknown> => ({ id, name: id, kind: "shape", from: 0, duration: 60, x: 10, y: 20, width: 40, height: 30, fill: "#ff0000", ...rest });
const group = (id: string, rest: Record<string, unknown> = {}): Record<string, unknown> => ({ id, name: id, kind: "group", from: 0, duration: 60, x: 0, y: 0, width: 100, height: 100, ...rest });
const run = (state: S.StudioState, ...actions: S.StudioAction[]): S.StudioState => actions.reduce(S.reduceStudio, state);
const layerIn = (state: S.StudioState, id: string): S.StudioLayer => state.documents.main.layers.find((layer) => layer.id === id)!;

test("a cancelled gesture restores the document, the selection and what could be redone", () => {
  const start = run(loaded([shape("a"), shape("b")]), { type: "SELECT_LAYER", id: "a" }, { type: "MOVE_SELECTED", dx: 5, dy: 0 }, { type: "UNDO" });
  const moving = run(start, { type: "BEGIN_GESTURE" }, { type: "MOVE_SELECTED", dx: 9, dy: 9 }, { type: "MOVE_SELECTED", dx: 1, dy: 1 }, { type: "SELECT_LAYER", id: "b" });
  expect(layerIn(moving, "a").x).toBe(20);
  const back = S.reduceStudio(moving, { type: "CANCEL_GESTURE" });
  expect(layerIn(back, "a")).toEqual(layerIn(start, "a"));
  expect(back.selectedIds).toEqual(["a"]);
  expect(back.gesture).toBe(null);
  expect(back.undoStack.length).toBe(start.undoStack.length);
  expect(layerIn(S.reduceStudio(back, { type: "REDO" }), "a").x).toBe(15);
});

test("a cancelled gesture that changed nothing only ends", () => {
  const start = run(loaded([shape("a")]), { type: "SELECT_LAYER", id: "a" }, { type: "MOVE_SELECTED", dx: 5, dy: 0 });
  const back = run(start, { type: "BEGIN_GESTURE" }, { type: "CANCEL_GESTURE" });
  expect(back.documents).toBe(start.documents);
  expect(back.undoStack).toBe(start.undoStack);
  expect(S.reduceStudio(start, { type: "CANCEL_GESTURE" })).toBe(start);
});

test("placing layers writes absolute values, keys animated ones, and skips locked layers", () => {
  const start = run(
    loaded([shape("a"), shape("b", { keyframes: { x: [{ frame: 0, value: 0, easing: "linear" }, { frame: 20, value: 100, easing: "linear" }] } }), shape("c", { locked: true })]),
    { type: "SEEK", frame: 10 },
  );
  const next = S.reduceStudio(start, { type: "PLACE_LAYERS", places: [{ id: "a", x: 1, y: 2, width: 0.2, height: 9, rotation: 30, scaleX: -1 }, { id: "b", x: 70 }, { id: "c", x: 99 }, { id: "gone", x: 1 }] });
  const a = layerIn(next, "a");
  expect([a.x, a.y, a.width, a.height, a.rotation, a.scaleX]).toEqual([1, 2, 1, 9, 30, -1]);
  expect(layerIn(next, "b").keyframes.x?.map(({ frame, value }) => [frame, value])).toEqual([[0, 0], [10, 70], [20, 100]]);
  expect(layerIn(next, "c")).toBe(layerIn(start, "c"));
  expect(next.undoStack.length).toBe(start.undoStack.length + 1);
  expect(S.reduceStudio(next, { type: "PLACE_LAYERS", places: [{ id: "a", x: 1, y: Number.NaN }] })).toBe(next);
});

test("an entered group scopes select all and invert, and follows the selection", () => {
  const start = loaded([shape("in1", { parent: "g" }), shape("in2", { parent: "g" }), group("g"), shape("out")]);
  const inside = S.reduceStudio(start, { type: "ENTER_GROUP", id: "g", select: "in1" });
  expect([inside.enteredGroup, inside.selectedIds]).toEqual(["g", ["in1"]]);
  expect(S.reduceStudio(inside, { type: "SELECT_ALL" }).selectedIds).toEqual(["in1", "in2"]);
  expect(S.reduceStudio(inside, { type: "INVERT_SELECTION" }).selectedIds).toEqual(["in2"]);
  expect(S.reduceStudio(inside, { type: "CLEAR_SELECTION" }).enteredGroup).toBe("g");
  const left = S.reduceStudio(inside, { type: "LEAVE_GROUP" });
  expect([left.enteredGroup, left.selectedIds]).toEqual([null, ["g"]]);
  expect(S.reduceStudio(left, { type: "INVERT_SELECTION" }).selectedIds).toEqual(["out"]);
  expect(S.reduceStudio(inside, { type: "SELECT_LAYER", id: "out" }).enteredGroup).toBe(null);
  expect(S.reduceStudio(start, { type: "SELECT_LAYER", id: "in2" }).enteredGroup).toBe("g");
  expect(S.reduceStudio(start, { type: "ENTER_GROUP", id: "out" })).toBe(start);
});

test("deleting the entered group leaves it", () => {
  const start = run(loaded([shape("in1", { parent: "g" }), group("g")]), { type: "ENTER_GROUP", id: "g" });
  expect(run(start, { type: "SELECT_LAYER", id: "g" }, { type: "DELETE_SELECTED" }).enteredGroup).toBe(null);
});

test("a layer can be added with an exact box", () => {
  const next = S.reduceStudio(loaded([]), { type: "ADD_LAYER", kind: "shape", shape: "ellipse", box: { x: -5, y: 7, width: 33, height: 44 } });
  const [layer] = next.documents.main.layers;
  expect([layer.x, layer.y, layer.width, layer.height]).toEqual([-5, 7, 33, 44]);
});

test("the stage zooms between 5% and 1600%", () => {
  const start = loaded([]);
  expect(S.reduceStudio(start, { type: "SET_ZOOM", zoom: 16 }).zoom).toBe(16);
  expect(S.reduceStudio(start, { type: "SET_ZOOM", zoom: 16.1 })).toBe(start);
  expect(S.reduceStudio(start, { type: "SET_ZOOM", zoom: 0.04 })).toBe(start);
});
