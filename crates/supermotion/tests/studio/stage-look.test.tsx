import { expect, test } from "nsh/test";
import { shadowPasses, shadowUniforms, spillOf } from "../../../../tsx/native-studio-stage-look.ts";
import { lookPlan, needsLook } from "../../../../tsx/native-studio-stage-mask.tsx";
import { defaultLayer, DEFAULT_FILTERS, type StudioLayer, type StudioMask } from "../../../../tsx/native-studio-state.ts";
import { stageCommandList } from "../../../../tsx/native-studio-stage-commands.ts";

const layer = (fields: Partial<StudioLayer> = {}): StudioLayer => ({ ...defaultLayer("shape", "rect", 30), id: "box", width: 200, height: 100, ...fields });
const mask = (fields: Partial<StudioMask> = {}): StudioMask => ({ shape: "rect", x: 0.25, y: 0.1, width: 0.5, height: 0.8, radius: 0, feather: 0, invert: false, ...fields });
const size = { width: 200, height: 100, blur: 0, captured: false };
const kinds = (of: StudioLayer, shaders: boolean): string => lookPlan(of, size, shaders).kind;

test("a plain rectangle mask is a clip; feather, invert, ellipses and colour filters need the shader", () => {
  expect(kinds(layer(), true)).toBe("none");
  expect(lookPlan(layer({ mask: mask({ radius: 12 }) }), size, true)).toEqual({ kind: "clip", box: { left: 0, top: 0, width: 200, height: 100 }, path: "inset(10px 50px 10px 50px round 12px)" });
  expect([mask({ feather: 8 }), mask({ invert: true }), mask({ shape: "ellipse" })].map((item) => kinds(layer({ mask: item }), true))).toEqual(["shader", "shader", "shader"]);
  expect(kinds(layer({ filters: { ...DEFAULT_FILTERS, contrast: 1.4 } }), true)).toBe("shader");
  expect(kinds(layer({ filters: { ...DEFAULT_FILTERS } }), true)).toBe("none");
});

test("without shaders a feathered mask is made of gradients and an inverted rectangle shows whole", () => {
  expect([mask({ feather: 8 }), mask({ shape: "ellipse" }), mask({ shape: "ellipse", invert: true }), mask({ invert: true })].map((item) => kinds(layer({ mask: item }), false))).toEqual(["gradient", "gradient", "gradient", "none"]);
});

test("the shader's numbers are the mask in pixels, a feather as half its width, and the hue in radians", () => {
  const plan = lookPlan(layer({ mask: mask({ feather: 8 }), filters: { ...DEFAULT_FILTERS, hue: 180, sepia: 0.5 } }), size, true);
  if (plan.kind !== "shader") throw new Error(plan.kind);
  const pad = -plan.box.left;
  const { area, mask: edge, tone, tint } = plan.uniforms;
  expect([area, edge, (tone as number[]).map((value) => Number(value.toFixed(4))), tint]).toEqual([[100 + pad, 50 + pad, 50, 40], [0, 4, 0, 0], [1, 1, 1, 3.1416], [0, 0.5, 0, 1]]);
});

test("a layer with neither mask nor filter keeps no wrapper, unless a shader reads its shadow", () => {
  const shadow = { color: "#000000", x: 0, y: 8, blur: 12 };
  expect([needsLook(layer(), 4, false), needsLook(layer({ mask: mask() }), 0, false), needsLook(layer({ shadows: [{ ...shadow, inset: false }] }), 0, false)]).toEqual([false, true, false]);
});

test("the shader runs the filters in the layer's order", () => {
  const order = (of: Partial<StudioLayer>): unknown => {
    const plan = lookPlan(layer({ filters: { ...DEFAULT_FILTERS, invert: 1 }, ...of }), size, true);
    if (plan.kind !== "shader") throw new Error(plan.kind);
    return [plan.uniforms.first, plan.uniforms.rest];
  };
  expect(order({})).toEqual([[0, 1, 2, 3], [4, 5, 6, 0]]);
  expect(order({ filterOrder: ["invert", "hue", "brightness", "contrast", "saturate", "grayscale", "sepia"] })).toEqual([[6, 3, 0, 1], [2, 4, 5, 0]]);
});

test("a box casts its shadows side by side, a star one through the other, and an inner shadow is not cast", () => {
  const near = { color: "#ff0000", x: 0, y: 8, blur: 12, inset: false };
  const far = { color: "#0000ff80", x: 30, y: 0, blur: 0, inset: false };
  const shadows = [near, { ...near, inset: true }, far];
  expect(shadowPasses(layer({ shadows }))).toEqual([[near, far]]);
  expect(shadowPasses(layer({ shape: "star", shadows: [near, far] }))).toEqual([[near], [far]]);
  expect([spillOf(layer({ shadows: [near, far] }), 0), spillOf(layer({ shape: "star", shadows: [near, far] }), 0)]).toEqual([33, 63]);
  const { count, drops, colors } = shadowUniforms([near, far]);
  expect([count, (drops as number[][]).slice(0, 3), (colors as string[]).slice(0, 3)]).toEqual([2, [[0, 8, 6, 0], [30, 0, 0, 0], [0, 0, 0, 0]], ["#ff0000", "#0000ff80", "#00000000"]]);
});

test("every stage command has its own id and its own keys", () => {
  const ids = stageCommandList.map((command) => command.id);
  const keys = stageCommandList.flatMap((command) => [command.shortcut, ...(command.otherShortcuts ?? [])]).filter((item) => item !== undefined);
  expect([new Set(ids).size, new Set(keys).size]).toEqual([ids.length, keys.length]);
});
