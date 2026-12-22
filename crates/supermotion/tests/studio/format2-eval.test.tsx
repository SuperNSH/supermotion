import { expect, test } from "nsh/test";

import * as S from "../../../../tsx/native-studio-state.ts";
import table from "../fixtures/studio/eval-format2.json";

type Pose = { opacity: number; dy: number; scale: number; blur: number };
type Values = Record<string, unknown> & { words?: { text: string; color: string; scale: number }[]; textAnimation?: Record<"in" | "out", { unit: string; units: Pose[] }> };

const COMP = { width: table.width, height: table.height };
const FPS = table.fps;
const SECONDS: Record<string, number> = table.mediaSeconds;
const LAYERS = S.parseStudioSidecar(table.sidecar, () => FPS).main.layers;

function placedValues(layer: S.StudioLayer, placed: S.PlacedLayer): Record<string, unknown> {
  const shown = S.layerAtFrame(layer, placed.local);
  return {
    ...placed,
    scaleX: placed.scale * placed.scaleX,
    scaleY: placed.scale * placed.scaleY,
    blur: shown.blur + placed.blur,
    filters: shown.filters,
    radius: shown.box?.radius,
    strokeWidth: S.baseValue(shown, "strokeWidth"),
    stroke: S.baseColor(shown, "stroke"),
    fill: S.baseColor(shown, "fill"),
    color: S.baseColor(shown, "color"),
    fontSize: shown.text?.fontSize,
    letterSpacing: shown.text?.letterSpacing,
  };
}

function valuesAt(layer: S.StudioLayer, frame: number): Record<string, unknown> | null {
  const drawn = S.drawnLayers(LAYERS, frame, COMP).find((item) => item.layer.id === layer.id);
  const media = layer.media === null ? null : S.mediaAtFrame(LAYERS, layer, frame, FPS, SECONDS[layer.src ?? ""]);
  if (drawn === undefined && media === null) return null;
  const local = drawn?.placed.local ?? frame - S.originOf(LAYERS, layer) - layer.from;
  const motion = S.textMotionAt(layer, local);
  const caption = S.captionAt(layer, local);
  return {
    local,
    ...(drawn === undefined ? {} : placedValues(layer, drawn.placed)),
    ...(media === null ? {} : { sourceTime: media.time, gain: media.gain }),
    textAnimation: { in: motion.in && { unit: motion.in.unit, units: motion.in.poses }, out: motion.out && { unit: motion.out.unit, units: motion.out.poses } },
    cue: caption?.index ?? null,
    words: caption?.words.map(({ text, color, scale }) => ({ text, color, scale })) ?? [],
  };
}

function differences(expected: unknown, found: unknown, at: string): string[] {
  if (typeof expected === "number") return typeof found === "number" && Math.abs(expected - found) <= table.tolerance ? [] : [`${at}: ${String(found)}, not ${expected}`];
  if (typeof expected !== "object" || expected === null) return expected === found ? [] : [`${at}: ${JSON.stringify(found)}, not ${JSON.stringify(expected)}`];
  if (typeof found !== "object" || found === null) return [`${at}: ${JSON.stringify(found)}, not an object`];
  if (Array.isArray(expected) && (!Array.isArray(found) || found.length !== expected.length)) return [`${at}: ${JSON.stringify(found)}, not ${expected.length} items`];
  return Object.entries(expected).flatMap(([key, value]) => differences(value, (found as Record<string, unknown>)[key], `${at}.${key}`));
}

test("every easing gives the shared table's values", () => {
  const wrong = table.easing.flatMap(({ easing, p, value }) => p.flatMap((at, index) => differences(value[index], S.ease(easing as S.StudioEasing, at), `${easing} at ${at}`)));
  expect(wrong).toEqual([]);
});

test("every layer gives the shared table's values at every frame of it", () => {
  const wrong: string[] = [];
  let compared = 0;
  for (const { frame, layers } of table.frames) {
    for (const [id, expected] of Object.entries(layers as Record<string, Values | null>)) {
      const layer = LAYERS.find((item) => item.id === id);
      if (layer === undefined) throw new Error(`the sidecar has no layer ${id}`);
      const found = valuesAt(layer, frame);
      compared += 1;
      if (expected === null) {
        if (found !== null) wrong.push(`${id} at ${frame}: drawn, and the table hides it`);
      } else wrong.push(...differences(expected, found, `${id} at ${frame}`));
    }
  }
  expect(wrong.slice(0, 20)).toEqual([]);
  expect(compared).toBe(table.frames.length * LAYERS.length);
});
