import { expect, test } from "nsh/test";

import { framesItsCrop, framingFor, pictureArea } from "../../../../tsx/native-studio-stage-picture.ts";
import { boxShadowCss, filterStyle, radiusStyle } from "../../../../tsx/native-studio-stage-style.ts";
import * as S from "../../../../tsx/native-studio-state.ts";
import table from "../fixtures/studio/eval-format2-details.json";

type Row = { opacity?: number; quad?: number[][]; radii?: number[]; framing?: number[]; sourceTime?: number; gain?: number };

const COMP = { id: "main", width: table.width, height: table.height, fps: table.fps, duration: 60 };
const SECONDS: Record<string, number> = table.mediaSeconds;
const LAYERS = S.parseStudioSidecar(table.sidecar, () => COMP.fps).main.layers;
const SHADOW = { color: "#000000", x: 0, y: 4, blur: 8, inset: false };

function stateOf(...layers: Record<string, unknown>[]): S.StudioState {
  const empty = S.initialStudioState({ comps: [COMP], activeCompId: "main", documents: {} });
  return S.reduceStudio(empty, { type: "LOAD_SIDECAR", json: { format: 2, compositions: { main: { layers, markers: [] } } } });
}

function box(fields: Record<string, unknown> = {}): Record<string, unknown> {
  return { id: "a", kind: "shape", shape: "rect", name: "A", x: 100, y: 50, width: 200, height: 100, from: 0, duration: 60, fill: "#ffffff", ...fields };
}

function clip(fields: Record<string, unknown> = {}): Record<string, unknown> {
  return { id: "a", kind: "video", name: "A", src: "media/loop.mp4", x: 0, y: 0, width: 160, height: 90, from: 0, duration: 60, ...fields };
}

function run(state: S.StudioState, ...actions: S.StudioAction[]): S.StudioState {
  return actions.reduce(S.reduceStudio, state);
}

function layersOf(state: S.StudioState): readonly S.StudioLayer[] {
  return state.documents.main.layers;
}

function first(state: S.StudioState): S.StudioLayer {
  return layersOf(state)[0];
}

function patched(state: S.StudioState, patch: S.StudioLayerPatch): S.StudioState {
  return run(state, { type: "UPDATE_LAYER", id: "a", patch });
}

function quadOf(state: S.StudioState, frame: number): number[] {
  const [{ matrix, placed }] = S.drawnLayers(layersOf(state), frame, COMP);
  return [[0, 0], [placed.width, 0], [placed.width, placed.height], [0, placed.height]].flatMap(([x, y]) => Object.values(S.applyAffine(matrix, x, y)));
}

function near(actual: readonly number[], expected: readonly number[], at: string, tolerance = 0.01): void {
  const worst = Math.max(...expected.map((value, index) => Math.abs(value - actual[index])));
  if (!(worst <= tolerance)) throw new Error(`${at}: ${JSON.stringify(actual)}, not ${JSON.stringify(expected)}`);
}

function rowAt(layer: S.StudioLayer, frame: number): Row | null {
  const drawn = S.drawnLayers(LAYERS, frame, COMP).find((item) => item.layer.id === layer.id);
  const media = layer.media === null ? null : S.mediaAtFrame(LAYERS, layer, frame, COMP.fps, SECONDS[layer.src ?? ""]);
  if (drawn === undefined && media === null) return null;
  const local = frame - layer.from;
  const shown = S.layerAtFrame(layer, local);
  const { matrix, placed, opacity } = drawn ?? { matrix: null, placed: null, opacity: 1 };
  const corners = placed === null ? [] : [[0, 0], [placed.width, 0], [placed.width, placed.height], [0, placed.height]];
  return {
    opacity,
    quad: corners.map(([x, y]) => Object.values(S.applyAffine(matrix as S.Affine, x, y))),
    radii: S.cornerRadii(shown.box, shown.width, shown.height, 0),
    framing: [shown.framing.x, shown.framing.y, shown.framing.zoom],
    sourceTime: media?.time,
    gain: media?.gain,
  };
}

test("every layer gives the numbers the renderer asserts too", () => {
  let compared = 0;
  for (const { frame, layers } of table.frames) {
    for (const [id, expected] of Object.entries(layers as Record<string, Row | null>)) {
      const layer = LAYERS.find((item) => item.id === id) as S.StudioLayer;
      const found = rowAt(layer, frame);
      expect(found === null, `${id} at ${frame} is off`).toBe(expected === null);
      if (found === null || expected === null) continue;
      for (const [name, value] of Object.entries(expected)) {
        near([found[name as keyof Row] ?? []].flat(2) as number[], [value].flat(2) as number[], `${id} at ${frame}, ${name}`, table.tolerance);
        compared += 1;
      }
    }
  }
  expect(compared).toBeGreaterThan(200);
});

test("a new anchor keeps the picture where it is at the playhead, and undo brings the old one back", () => {
  const start = stateOf(box({ rotation: 30, scale: 1.5, scaleX: -1, keyframes: { x: [{ frame: 0, value: 100, easing: "linear" }, { frame: 40, value: 300, easing: "linear" }] } }));
  const at = { ...start, frame: 20 };
  const moved = patched(at, { anchor: { x: 0, y: 1 } });
  expect(first(moved).anchor).toEqual({ x: 0, y: 1 });
  near(quadOf(moved, 20), quadOf(at, 20), "the picture");
  expect(layersOf(run(moved, { type: "UNDO" }))).toEqual(layersOf(start));
  const turned = run(moved, { type: "ROTATE_LAYER", id: "a", rotation: 75 });
  near(quadOf(turned, 20).slice(6), quadOf(moved, 20).slice(6), "the corner it turns about");
});

test("one shadow is written as shadow, several or an inner one as shadows, and undo takes one step", () => {
  const start = stateOf(box());
  const written = (state: S.StudioState): Record<string, unknown> => {
    const { shadow, shadows } = S.serializeLayer(first(state)) as Record<string, unknown>;
    return { shadow, shadows };
  };
  const { inset: _, ...plain } = SHADOW;
  expect(written(patched(start, { shadows: [SHADOW] }))).toEqual({ shadow: plain, shadows: undefined });
  const two = patched(start, { shadows: [SHADOW, { ...SHADOW, inset: true, blur: 2 }] });
  expect(written(two)).toEqual({ shadow: null, shadows: [plain, { ...plain, inset: true, blur: 2 }] });
  expect(first(run(two, { type: "UNDO" })).shadows).toEqual([]);
  expect(first(patched(two, { shape: "star" })).shadows).toEqual([SHADOW]);
  expect(first(patched(start, { shadows: Array.from({ length: 12 }, () => SHADOW) })).shadows.length).toBe(S.MAX_SHADOWS);
});

test("corners merge one by one, go with the shape, and null takes their keyframes too", () => {
  const start = stateOf(box({ radius: 10 }));
  const one = patched(patched(start, { box: { corners: { topLeft: 40 } } }), { box: { corners: { bottomRight: 999 } } });
  expect([first(one).box?.corners, radiusStyle(first(patched(one, { box: { corners: { bottomRight: 50 } } })))]).toEqual([
    { topLeft: 40, bottomRight: S.MAX_RADIUS },
    { borderTopLeftRadius: 40, borderTopRightRadius: 10, borderBottomRightRadius: 50, borderBottomLeftRadius: 10 },
  ]);
  const keyed = run(one, { type: "SET_KEYFRAME", id: "a", prop: "radiusTopLeft", frame: 4, value: 3 });
  const round = patched(keyed, { box: { corners: null } });
  expect([first(round).box?.corners, first(round).keyframes, radiusStyle(first(round))]).toEqual([null, {}, { borderRadius: 10 }]);
  expect(first(patched(one, { shape: "ellipse" })).box).toMatchObject({ radius: null, corners: null });
  expect(layersOf(run(round, { type: "UNDO" }))).toEqual(layersOf(keyed));
});

test("filters run in the layer's own order, named first and the rest behind them", () => {
  const start = stateOf(box({ filters: { invert: 1, brightness: 1.5, hue: 90 } }));
  const ordered = patched(start, { filterOrder: ["hue", "invert"] });
  expect([filterStyle(first(start), 0), filterStyle(first(ordered), 0)]).toEqual([{ filter: "brightness(1.5) hue-rotate(90deg) invert(1)" }, { filter: "hue-rotate(90deg) invert(1) brightness(1.5)" }]);
  expect(first(ordered).filterOrder.length).toBe(S.FILTER_NAMES.length);
  expect(first(patched(ordered, { filterOrder: ["hue", "hue"] })).filterOrder).toEqual(first(ordered).filterOrder);
  expect(JSON.stringify(S.serializeLayer(first(patched(ordered, { filterOrder: S.FILTER_NAMES }))))).not.toContain("filterOrder");
});

test("shadows of a box are one list with the first on top, and an inner one says so", () => {
  expect(boxShadowCss([SHADOW, { ...SHADOW, y: -2, inset: true }])).toBe("0px 4px 8px #000000, inset 0px -2px 8px #000000");
});

test("a delayed transition is cut, split and trimmed without changing a frame", () => {
  const start = stateOf(box({ transitionIn: { kind: "slideLeft", duration: 10, delay: 8, easing: "easeOut" }, transitionOut: { kind: "fade", duration: 6, delay: 5, easing: "linear" } }));
  const opacities = (state: S.StudioState): string[] =>
    Array.from({ length: 60 }, (_, frame) => S.drawnLayers(layersOf(state), frame, COMP).map(({ opacity, placed }) => `${opacity.toFixed(2)} ${placed.left.toFixed(0)}`).join());
  const whole = opacities(start);
  expect([whole[0], whole[7], whole[48], whole[55]]).toEqual([whole[7], whole[0], "1.00 100", ""]);
  for (const frame of [5, 12, 30, 52, 57]) expect(opacities(run(start, { type: "SPLIT_CLIP_AT", id: "a", frame })), `split at ${frame}`).toEqual(whole);
  expect(opacities(run(start, { type: "TRIM_CLIP_START", id: "a", from: 12 })).slice(12)).toEqual(whole.slice(12));
});

test("a reversed clip shows the same source frames after a split or a trim", () => {
  const start = stateOf(clip({ trim: 0.5, rate: 0.75, reverse: true }));
  const times = (state: S.StudioState): number[] => Array.from({ length: 60 }, (_, frame) => layersOf(state).flatMap((layer) => S.mediaAtFrame(layersOf(state), layer, frame, COMP.fps, 2.5)?.time ?? [])).flat();
  const whole = times(start);
  near([whole[0], whole[59]], [2, 0.5245], "the first and last frame", 0.0006);
  near(times(run(start, { type: "SPLIT_CLIP_AT", id: "a", frame: 23 })), whole, "split", 1e-6);
  near(times(run(start, { type: "TRIM_CLIP_START", id: "a", from: 11 })), whole.slice(11), "start trimmed", 1e-6);
  near(times(run(start, { type: "TRIM_CLIP_END", id: "a", end: 41 })), whole.slice(0, 41), "end trimmed", 1e-6);
  expect(S.mediaAtFrame(layersOf(start), first(start), 10, COMP.fps, 2.5)?.gain).toBe(0);
});

test("sound cut-offs, tone mapping and reverse are edited where the layer takes them", () => {
  const sound = stateOf({ id: "a", kind: "audio", name: "A", src: "media/bed.wav", from: 0, duration: 60 });
  const media = (state: S.StudioState, patch: Partial<S.StudioMedia>): S.StudioMedia | null => first(run(state, { type: "SET_MEDIA", id: "a", patch })).media;
  expect(media(sound, { lowpass: 5, highpass: 9e9, reverse: true, toneMapping: "none" })).toMatchObject({ lowpass: S.MIN_CUTOFF, highpass: S.MAX_CUTOFF, reverse: false, toneMapping: "auto" });
  const film = stateOf(clip({ lowpass: 900 }));
  expect(media(film, { lowpass: null, reverse: true, toneMapping: "none" })).toMatchObject({ lowpass: null, reverse: true, toneMapping: "none" });
});

test("a video replaced by an image keeps no value only a video takes", () => {
  const start = stateOf(clip({ reverse: true, lowpass: 900, toneMapping: "none", framing: { zoom: 2 } }));
  const swapped = run(start, { type: "REPLACE_MEDIA", id: "a", src: "media/card.png" });
  expect([first(swapped).kind, first(swapped).media, first(swapped).framing.zoom]).toEqual(["image", null, 2]);
  expect(() => S.parseStudioSidecar(JSON.parse(JSON.stringify(S.serializeStudioSidecar(swapped))), () => COMP.fps)).not.toThrow();
});

test("the framing found for a picture's rectangle puts it back there, for every fit that keeps its shape", () => {
  const natural = { width: 400, height: 300 };
  for (const fit of ["cover", "contain", "none", "scale-down"] as const) {
    const layer = first(stateOf(box({ kind: "image", shape: undefined, fill: undefined, src: "media/card.png", fit, stroke: "#ffffff", strokeWidth: 6, framing: { x: 0.2, y: 0.9, zoom: 1.7 } })));
    const size = { width: layer.width, height: layer.height };
    const area = pictureArea(layer, size, natural);
    expect([area.right - area.left, (area.right - area.left) / (area.bottom - area.top)].map((value) => Number(value.toFixed(3))), fit).toEqual([Number((1.7 * { cover: 188, contain: (88 * 4) / 3, none: 400, "scale-down": (88 * 4) / 3 }[fit]).toFixed(3)), 1.333]);
    expect(framingFor(layer, area, { left: 0, top: 0, right: size.width, bottom: size.height }, natural), fit).toEqual(layer.framing);
  }
});

test("a crop frames the picture itself, unless it is stretched, masked, moving or not measured yet", () => {
  const natural = { width: 400, height: 300 };
  const image = (fields: Record<string, unknown> = {}): S.StudioLayer => first(stateOf(box({ kind: "image", shape: undefined, fill: undefined, src: "media/card.png", fit: "cover", ...fields })));
  expect([image(), image({ fit: "fill" }), image({ mask: { shape: "rect" } }), image({ keyframes: { width: [{ frame: 0, value: 9, easing: "linear" }] } })].map((layer) => framesItsCrop(layer, natural))).toEqual([true, false, false, false]);
  expect(framesItsCrop(image(), undefined)).toBe(false);
});
