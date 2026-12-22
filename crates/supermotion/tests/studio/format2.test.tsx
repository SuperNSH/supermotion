import { effect, untracked } from "nsh";
import { expect, test } from "nsh/test";

import { createStudioStore } from "../../../../tsx/native-studio-store.ts";
import * as S from "../../../../tsx/native-studio-state.ts";
import { createPlayer } from "../../../../tsx/player.tsx";
import golden from "../fixtures/studio/export-format2.golden.json";
import details from "../fixtures/studio/format2-details.studio.json";
import groups from "../fixtures/studio/format2-groups.studio.json";
import layers from "../fixtures/studio/format2-layers.studio.json";
import media from "../fixtures/studio/format2-media.studio.json";
import text from "../fixtures/studio/format2-text.studio.json";

const COMP: S.StudioComp = { id: "main", width: 640, height: 360, fps: 30, duration: 60 };
const FILES: Record<keyof typeof golden, unknown> = { details, groups, layers, media, text };
const fps = (): number => COMP.fps;

function stateOf(sidecar: unknown): S.StudioState {
  return S.reduceStudio(S.initialStudioState({ comps: [COMP], activeCompId: "main", documents: {} }), { type: "LOAD_SIDECAR", json: sidecar });
}

function file(layer: Record<string, unknown>, rest: Record<string, unknown> = {}, format = 2): unknown {
  const base = { id: "a", name: "A", kind: "shape", shape: "rect", x: 0, y: 0, width: 100, height: 50, from: 0, duration: 30, fill: "#ffffff" };
  return { format, compositions: { main: { layers: [{ ...base, ...layer }], markers: [], ...rest } } };
}

function refusal(sidecar: unknown): string {
  try {
    S.parseStudioSidecar(sidecar, fps);
    return "taken";
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
}

test("each format 2 fixture reads, writes back the same and exports its golden TSX", () => {
  for (const [name, sidecar] of Object.entries(FILES) as [keyof typeof golden, unknown][]) {
    const state = stateOf(sidecar);
    expect(JSON.parse(JSON.stringify(S.serializeStudioSidecar(state))), name).toEqual(sidecar as Record<string, unknown>);
    expect(S.exportStudioTsx(state), name).toBe(golden[name]);
  }
});

test("a file stays format 1 until an edit needs format 2, and defaults are not written", () => {
  const plain = file({}, {}, 1);
  const state = stateOf(plain);
  expect(S.serializeStudioSidecar(state)).toMatchObject({ format: 1 });
  const edits: [string, S.StudioAction][] = [
    ["scaleX", { type: "UPDATE_LAYER", id: "a", patch: { scaleX: -1 } }],
    ["filters", { type: "UPDATE_LAYER", id: "a", patch: { filters: { sepia: 1 } } }],
    ["mask", { type: "UPDATE_LAYER", id: "a", patch: { mask: { feather: 4 } } }],
    ["guides", { type: "ADD_GUIDE", axis: "y", at: 4 }],
    ["hold", { type: "SET_KEYFRAME", id: "a", prop: "x", frame: 3, value: 1, easing: "hold" }],
    ["width", { type: "SET_KEYFRAME", id: "a", prop: "width", frame: 3, value: 10 }],
    ["anchor", { type: "UPDATE_LAYER", id: "a", patch: { anchor: { x: 0, y: 1 } } }],
    ["corners", { type: "UPDATE_LAYER", id: "a", patch: { box: { corners: { topLeft: 9 } } } }],
    ["radiusTopLeft", { type: "SET_KEYFRAME", id: "a", prop: "radiusTopLeft", frame: 3, value: 10 }],
    ["shadows", { type: "UPDATE_LAYER", id: "a", patch: { shadows: [{ color: "#000000", x: 0, y: 0, blur: 1, inset: true }] } }],
    ["filterOrder", { type: "UPDATE_LAYER", id: "a", patch: { filterOrder: ["invert"] } }],
    ["delay", { type: "SET_TRANSITION", id: "a", edge: "in", transition: { kind: "fade", duration: 3, delay: 2, easing: "linear" } }],
  ];
  for (const [field, action] of edits) {
    const written = JSON.stringify(S.serializeStudioSidecar(S.reduceStudio(state, action)));
    expect([written.includes('"format":2'), written.includes(field)], field).toEqual([true, true]);
  }
  const reset = S.reduceStudio(S.reduceStudio(state, edits[0][1]), { type: "UPDATE_LAYER", id: "a", patch: { scaleX: 1 } });
  expect(S.serializeStudioSidecar(reset)).toEqual(S.serializeStudioSidecar(state));
});

test("format 2 fields are refused with their path when they are wrong, or in a format 1 file", () => {
  const wrong: [string, unknown][] = [
    ["scaleX", file({ scaleX: 1 }, {}, 1)],
    ["guides", file({}, { guides: { x: [1], y: [] } }, 1)],
    ["scaleX", file({ scaleX: 101 })],
    ["filters", file({ filters: { brightness: -1 } })],
    ["mask", file({ mask: { shape: "star" } })],
    ["parent", file({ parent: "nobody" })],
    ["parent", file({ parent: "a" })],
    ["easing", file({ keyframes: { x: [{ frame: 0, value: 0, easing: "cubic-bezier(2, 0, 0, 1)" }] } })],
    ["volume", file({ keyframes: { volume: [{ frame: 0, value: 0, easing: "linear" }] } })],
    ["colorKeyframes", file({ colorKeyframes: { fill: [{ frame: 0, value: "red", easing: "linear" }] } })],
    ["src", file({ kind: "video", shape: undefined, fill: undefined, src: "../a.mp4" })],
    ["anchor", file({ anchor: { x: 11, y: 0 } })],
    ["anchor", file({ anchor: { x: 0.5, y: 0.2 } }, {}, 1)],
    ["corners", file({ corners: { left: 4 } })],
    ["corners", file({ shape: "ellipse", corners: { topLeft: 4 } })],
    ["shadows", file({ shadows: [] })],
    ["shadows", file({ shadow: { color: "#000000" }, shadows: [{ color: "#000000" }] })],
    ["inset", file({ shape: "star", shadows: [{ color: "#000000", inset: true }] })],
    ["filterOrder", file({ filterOrder: ["hue", "hue"] })],
    ["framing", file({ framing: { zoom: 2 } })],
    ["zoom", file({ kind: "image", shape: undefined, fill: undefined, src: "a.png", framing: { zoom: 21 } })],
    ["delay", file({ transitionIn: { kind: "fade", delay: 241 } })],
    ["delay", file({ transitionIn: { kind: "fade", delay: 2 } }, {}, 1)],
    ["reverse", file({ kind: "audio", shape: undefined, fill: undefined, src: "a.wav", reverse: true })],
    ["lowpass", file({ kind: "audio", shape: undefined, fill: undefined, src: "a.wav", lowpass: 19 })],
    ["toneMapping", file({ kind: "video", shape: undefined, fill: undefined, src: "a.mp4", toneMapping: "hable" })],
    ["cues", file({ kind: "caption", shape: undefined, fill: undefined, text: "", cues: [{ from: 5, to: 5, text: "x" }] })],
  ];
  for (const [path, sidecar] of wrong) {
    const message = refusal(sidecar);
    expect(message.includes(path) && message.includes("main"), `${path}: ${message}`).toBe(true);
  }
});

test("frames that play wake the frame reader each time and nothing that reads the document", () => {
  const player = createPlayer({ entries: () => [{ id: "main", width: 640, height: 360, fps: 30, durationInFrames: 60, component: () => null as never }] });
  const store = createStudioStore(player, { load: false });
  store.dispatch({ type: "ADD_LAYER", kind: "text" });
  const names = ["ui", "layers", "selected", "markers", "comp", "history", "canUndo", "dirty", "tool", "frame"] as const;
  const runs = new Map<string, number>();
  for (const name of names) {
    effect(() => {
      store[name]();
      untracked(() => runs.set(name, (runs.get(name) ?? 0) + 1));
    });
  }
  runs.clear();
  for (let frame = 1; frame <= 20; frame += 1) player.seek(frame);
  expect(Object.fromEntries(runs)).toEqual({ frame: 20 });
  store.dispatch({ type: "UPDATE_LAYER", id: "layer-1", patch: { x: 5 } });
  expect([runs.get("layers"), runs.get("selected"), runs.get("tool"), runs.get("frame")]).toEqual([1, 1, undefined, 20]);
});
