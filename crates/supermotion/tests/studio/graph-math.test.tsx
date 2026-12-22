import { expect, test } from "nsh/test";

import { bendOf, easingOf, fitValues, handleOf, speedAt, speedAtFrame, valueAtFrame, valueTicks, valueY, valueAtY, withHandle, withSpeed } from "../../../../tsx/native-studio-graph-math.ts";
import type { Keyframe } from "../../../../tsx/native-studio-model.ts";

const key = (frame: number, value: number, easing: Keyframe["easing"] = "linear"): Keyframe => ({ frame, value, easing });
const close = (a: number, b: number, by = 0.02): boolean => Math.abs(a - b) <= by;

test("the named easings are the curves that the renderer plays", () => {
  for (const name of ["linear", "easeIn", "easeOut", "easeInOut"] as const) {
    const bend = bendOf(name);
    expect(bend, name).not.toBeNull();
    const [named, bent] = [[key(0, 0, name), key(100, 1)], [key(0, 0, easingOf(bend!)), key(100, 1)]];
    for (const frame of [10, 35, 50, 80]) expect(close(valueAtFrame(named, frame), valueAtFrame(bent, frame)), `${name} at ${frame}`).toBe(true);
  }
  expect([bendOf("spring"), bendOf("hold")]).toEqual([null, null]);
});

test("a handle dragged in value space writes a cubic-bezier held to the segment", () => {
  const [from, to] = [key(20, 100), key(60, 300)];
  expect(withHandle(from, to, "out", { frame: 40, value: 100 })).toBe("cubic-bezier(0.5, 0, 0.667, 0.667)");
  expect(withHandle(from, to, "in", { frame: 0, value: 350 })).toBe("cubic-bezier(0.333, 0.333, 0, 1.25)");
  const easing = withHandle(from, to, "out", { frame: 30, value: 250 });
  expect(handleOf({ ...from, easing }, to, "out")).toEqual({ frame: 30, value: 250 });
});

test("speed is the slope at a keyframe, and setting it reads back", () => {
  const [from, to] = [key(0, 0), key(50, 100)];
  expect(close(speedAt(from, to, "out").speed, 2)).toBe(true);
  for (const side of ["out", "in"] as const) {
    const easing = withSpeed(from, to, side, { influence: 0.5, speed: 3 });
    const back = speedAt({ ...from, easing }, to, side);
    expect([close(back.influence, 0.5), close(back.speed, 3)], side).toEqual([true, true]);
  }
  const keys = [from, to];
  expect([close(speedAtFrame(keys, 25), 2), speedAtFrame(keys, -5), speedAtFrame(keys, 70)]).toEqual([true, 0, 0]);
});

test("the scale fits the values with room, and its ticks are round numbers", () => {
  const view = fitValues([100, 420, 260]);
  expect([view.low < 100, view.high > 420]).toEqual([true, true]);
  expect(valueTicks(view, 480)).toEqual([100, 150, 200, 250, 300, 350, 400, 450]);
  expect(close(valueAtY(valueY(333, view, 480), view, 480), 333)).toBe(true);
  const flat = fitValues([5, 5]);
  expect(flat.high).toBeGreaterThan(flat.low);
});
