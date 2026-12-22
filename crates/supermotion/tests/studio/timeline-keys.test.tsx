import { expect, test, type App } from "nsh/test";

import { chosen, click, drag, hold, look, read, rich, view } from "./timeline-driver.ts";

const X = "keys-title-x";
const KEYS = "title/x/";
const picked = (app: App): string => read(app, "keys").split(",").map((key) => key.replace(KEYS, "")).join(",");
const track = (app: App): [number, number, string][] => chosen(app)[0].keyframes.x.map((key: { frame: number; value: number; easing: string }) => [key.frame, key.value, key.easing]);
const frames = (app: App): number[] => track(app).map(([frame]) => frame);

async function keyed(): Promise<App> {
  const app = await rich();
  await click(app, "lane-title", 70);
  await app.press("label:Expand title");
  return app;
}

test("the lanes show each property's value and step, add and remove keyframes at the playhead", async () => {
  const app = await keyed();
  expect([app.count(`id:${X}`), app.count("id:keys-title-opacity"), app.count("id:keys-title-color")]).toEqual([1, 1, 1]);
  await app.press("label:Seek 100");
  expect([app.accessibility("id:value-title-x")?.name, app.accessibility("id:value-title-opacity")?.name]).toEqual(["420", "1"]);
  await app.press("label:Next keyframe on Position X");
  expect([read(app, "frame"), app.accessibility("id:value-title-x")?.name]).toEqual(["160", "260"]);
  await app.press("label:Previous keyframe on Position X");
  await app.press("label:Next frame of 1");
  await app.press("label:Add keyframe on Position X");
  expect([frames(app), read(app, "undo")]).toEqual([[0, 60, 61, 120], "1"]);
  await app.press("label:Remove keyframe on Position X");
  expect([frames(app), read(app, "undo")]).toEqual([[0, 60, 120], "2"]);
});

test("a keyframe selects, extends, drags with the others and duplicates with Alt", async () => {
  const app = await keyed();
  await click(app, X, 40);
  expect(picked(app)).toBe("0");
  await click(app, X, 100, { keys: "shift" });
  expect(picked(app)).toBe("0,60");
  await look(app, 100, 100);
  await drag(app, `id:${X}`, { frames: 13 });
  expect([frames(app), picked(app), read(app, "undo")]).toEqual([[13, 73, 120], "13,73", "1"]);
  await app.press("label:Undo");
  await click(app, X, 100);
  await drag(app, `id:${X}`, { frames: 13, keys: "alt" });
  expect([frames(app), picked(app), read(app, "undo")]).toEqual([[0, 60, 73, 120], "73", "1"]);
  await hold(app, `id:${X}`, { frames: 13 });
  await app.keyboard.press("escape");
  await app.drop();
  expect([frames(app), read(app, "undo")]).toEqual([[0, 60, 73, 120], "1"]);
});

test("a marquee over the lanes selects keyframes, and the ends of the selection stretch them", async () => {
  const app = await keyed();
  await app.press("label:Select every Position X keyframe");
  expect(picked(app)).toBe("0,60,120");
  await drag(app, "id:stretch-right-title-x", { frames: -60 });
  expect([frames(app), read(app, "undo")]).toEqual([[0, 30, 60], "1"]);
  await drag(app, "id:stretch-left-title-x", { frames: 20 });
  expect(frames(app)).toEqual([20, 40, 60]);
  await app.press("label:Undo");
  await app.press("label:Undo");
  await look(app, 145, 40);
  await drag(app, `id:${X}`, { frames: 18, down: 20 });
  expect(picked(app)).toBe("120");
});

test("keyframes copy, paste at the playhead, delete and take an easing from the menu", async () => {
  const app = await keyed();
  await click(app, X, 40);
  await click(app, X, 100, { keys: "shift" });
  await app.keyboard.press("mod+c");
  await app.press("label:Seek 100");
  await app.press("label:Next frame of 1");
  await app.keyboard.press("mod+v");
  expect(frames(app)).toEqual([0, 60, 61, 120, 121]);
  await app.keyboard.press("backspace");
  expect(frames(app)).toEqual([0, 60, 120]);
  await look(app, 100, 100);
  await app.rightClick(`id:${X}`);
  await app.chooseMenuItem("Hold");
  expect([track(app)[1][2], read(app, "undo")]).toEqual(["hold", "3"]);
});

test("the graph drags a keyframe in time and value, one axis at a time until the pointer leaves it", async () => {
  const app = await keyed();
  await app.press("label:Graph editor");
  await app.press("label:Curve of Position X on Title");
  await look(app, 160, 200);
  await click(app, "graph", 160);
  expect(picked(app)).toBe("120");
  await drag(app, "id:graph", { frames: -7, down: 6 });
  expect([track(app).map(([frame, value]) => [frame, value]), read(app, "undo")]).toEqual([[[0, 100], [60, 420], [113, 260]], "1"]);
  await app.press("label:Undo");
  await app.dragAndHold("id:graph", { x: 6, y: -60 });
  await app.drop();
  expect([frames(app), track(app)[2][1] > 260, read(app, "undo")]).toEqual([[0, 60, 120], true, "1"]);
});

test("a graph handle writes a cubic-bezier, Alt keeps the other side in line, and Escape gives it back", async () => {
  const app = await keyed();
  await app.press("label:Graph editor");
  await app.press("label:Curve of Position X on Title");
  await drag(app, "id:grip-title/x/0/out", { frames: 15 });
  const easing = track(app)[0][2];
  expect([easing.startsWith("cubic-bezier(0.583, "), track(app)[1][2], read(app, "undo")]).toEqual([true, "cubic-bezier(0.65, 0, 0.35, 1)", "1"]);
  await app.dragAndHold("id:grip-title/x/1/out", { y: 40 });
  expect(track(app)[1][2]).not.toBe("cubic-bezier(0.65, 0, 0.35, 1)");
  await app.keyboard.press("escape");
  await app.drop();
  expect([track(app)[0][2], track(app)[1][2], read(app, "undo")]).toEqual([easing, "cubic-bezier(0.65, 0, 0.35, 1)", "1"]);
  await app.keyboard.down("alt");
  await app.drag("id:grip-title/x/1/out", { y: 40 });
  await app.keyboard.up("alt");
  expect([track(app)[0][2] !== easing, track(app)[1][2] !== "cubic-bezier(0.65, 0, 0.35, 1)", read(app, "undo")]).toEqual([true, true, "2"]);
});

test("the speed view bends the same easing, and the presets and Fit act on the selection", async () => {
  const app = await keyed();
  await app.press("label:Graph editor");
  await app.press("label:Curve of Position X on Title");
  await app.press("label:Graph: Speed");
  await app.drag("id:grip-title/x/1/out", { y: 50 });
  expect([track(app)[1][2].startsWith("cubic-bezier("), track(app)[1][2] !== "cubic-bezier(0.65, 0, 0.35, 1)", read(app, "undo")]).toEqual([true, true, "1"]);
  await app.press("label:Linear easing");
  expect([track(app).map(([, , easing]) => easing), read(app, "undo")]).toEqual([["linear", "linear", "linear"], "2"]);
  await app.press("label:Fit the curves");
  expect([view(app).start < 40, view(app).start + view(app).span > 160, view(app).span < 200]).toEqual([true, true, true]);
});
