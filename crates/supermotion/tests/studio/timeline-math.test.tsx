import { expect, test } from "nsh/test";

import * as M from "../../../../tsx/native-studio-timeline-math.ts";

const near = (a: number, b: number, by = 1e-6): boolean => Math.abs(a - b) <= by;

test("ticks come at round times, a label apart, and the minor ones divide them", () => {
  const wide = M.rulerTicks({ start: 0, span: 300 }, 1000, 30, "timecode");
  expect([wide.step, wide.labels.join(), wide.minors.slice(0, 3).join()]).toEqual([30, "0,30,60,90,120,150,180,210,240,270,300", "5,10,15"]);
  const deep = M.rulerTicks({ start: 10, span: 20 }, 1000, 30, "timecode");
  expect([deep.step, deep.labels[0], deep.minors[0]]).toEqual([2, 10, 11]);
  expect(M.rulerTicks({ start: 0, span: 108_000 }, 1000, 30, "timecode").step).toBe(9000);
  expect(M.rulerTicks({ start: 0, span: 300 }, 1000, 30, "frames").step).toBe(50);
  expect(M.rulerTicks({ start: 0, span: 10_000_000 }, 1000, 30, "timecode").labels.length < 40).toBe(true);
  expect(M.rulerTicks({ start: 0, span: 300 }, 0, 30, "timecode").labels).toEqual([]);
});

test("zoom keeps the frame under the pointer, and stays between one page and a few frames", () => {
  const view = M.zoomAround({ start: 0, span: 300 }, 100, 90, 300, 1000);
  expect(near(M.clipX(90, 1000, view), M.clipX(90, 1000, { start: 0, span: 300 }), 1e-6)).toBe(true);
  expect(M.zoomAround(view, 9999, 90, 300, 1000)).toEqual({ start: 0, span: 300 });
  expect(near(M.zoomAround(view, 0, 90, 300, 1000).span, 1000 / 48)).toBe(true);
  for (const value of [0, 0.3, 1]) expect(near(M.zoomValue({ start: 0, span: M.spanAt(value, 3000, 1000) }, 3000, 1000), value)).toBe(true);
});

test("the view follows a playhead that leaves it by pages, or keeps it in the middle", () => {
  expect(M.pageTo(120, { start: 0, span: 100 }, 1000)).toEqual({ start: 107.5, span: 100 });
  expect(M.pageTo(50, { start: 107.5, span: 100 }, 1000)).toEqual({ start: 0, span: 100 });
  const held = { start: 0, span: 100 };
  expect(M.pageTo(40, held, 1000)).toBe(held);
  expect(M.centreOn(500, held, 1000).start).toBe(450);
  expect(M.centreOn(990, held, 1000).start).toBe(900);
});

test("the closest pair of a moved edge and a target snaps, and only within reach", () => {
  const targets = M.sortedFrames([100, 0, 40, 40]);
  expect(M.snapDelta([10, 30], 8, targets, 2)).toEqual({ delta: 10, at: 40 });
  expect(M.snapDelta([10, 30], 20.4, targets, 2)).toEqual({ delta: 20, at: null });
  expect(M.snapDelta([10, 30], 33, targets, 2)).toEqual({ delta: 30, at: 40 });
  expect(M.snapDelta([10], 3.4, [], 2)).toEqual({ delta: 3, at: null });
});

test("times read as timecode, frames or seconds, and deltas carry their sign", () => {
  expect([M.timeText(75, 30, "timecode"), M.timeText(75, 30, "frames"), M.timeText(75, 30, "seconds")]).toEqual(["00:02.15", "75", "2.50s"]);
  expect([M.deltaText(-15, 30, "frames"), M.deltaText(15, 30, "timecode"), M.deltaText(-15, 30, "seconds")]).toEqual(["−15f", "+00:00.15", "−0.50s"]);
});

test("the volume line gives most of its height to 0..1 and reaches 4", () => {
  expect([M.volumeLevel(0), M.volumeLevel(1), M.volumeLevel(4)]).toEqual([0, 0.7, 1]);
  for (const volume of [0, 0.25, 1, 2.5, 4]) expect(near(M.volumeAtLevel(M.volumeLevel(volume)), volume)).toBe(true);
  expect([M.gainText(1), M.gainText(0), M.gainText(0.5), M.gainText(2)]).toEqual(["0 dB", "−∞ dB", "−6.0 dB", "+6.0 dB"]);
});
