import { expect, test } from "nsh/test";

import { choose, enter, inspector, layerOf, load, obey, select, shape, shown, state } from "./inspector-driver.ts";

const image = (rest: Record<string, unknown> = {}): Record<string, unknown> => ({ ...shape("i"), kind: "image", src: "media/skyline.png", fill: undefined, ...rest });
const video = (rest: Record<string, unknown> = {}): Record<string, unknown> => ({ ...shape("v"), kind: "video", src: "media/walk.mp4", fill: undefined, ...rest });

test("the anchor grid saves the point a layer turns about and leaves the picture where it was", async () => {
  const app = await inspector();
  const before = await obey(app, load(shape("a", { rotation: 90 })), select("a"));
  await app.press("label:Anchor top left");
  const after = await state(app);
  const layer = layerOf(after, "a");
  expect([layer.anchor, layer.x, layer.y, after.undo, after.last]).toEqual([{ x: 0, y: 0 }, 120, 10, before.undo + 1, "Anchor"]);
  await enter(app, "inspector-anchor-y", "150");
  expect(layerOf(await state(app), "a").anchor).toEqual({ x: 0, y: 1.5 });
  expect(app.accessibility("id:inspector-anchor")?.value).toBe("Custom");
});

test("each corner takes its own radius, can be animated, and one switch makes them one again", async () => {
  const app = await inspector({ height: 1600 });
  await obey(app, load(shape("a", { radius: 6 })), select("a"));
  expect([app.count("id:inspector-radius"), app.count("id:inspector-radius-tl")]).toEqual([1, 0]);
  await app.press("id:inspector-corners");
  expect([app.count("id:inspector-radius"), shown(app, "inspector-radius-tl")]).toEqual([0, "6"]);
  await enter(app, "inspector-radius-br", "20");
  expect(layerOf(await state(app), "a").box?.corners).toEqual({ topLeft: 6, topRight: 6, bottomRight: 20, bottomLeft: 6 });
  await app.press("label:Add keyframe on Bottom corners");
  expect(Object.keys(layerOf(await state(app), "a").keyframes).sort()).toEqual(["radiusBottomLeft", "radiusBottomRight"]);
  await app.press("id:inspector-corners");
  const joined = await state(app);
  expect([layerOf(joined, "a").box?.corners, layerOf(joined, "a").box?.radius, layerOf(joined, "a").keyframes]).toEqual([null, 6, {}]);
});

test("shadows are added, turned inward, reordered and removed one by one", async () => {
  const app = await inspector({ height: 1800 });
  const before = await obey(app, load(shape("a")), select("a"));
  await app.press("id:inspector-shadow-on");
  expect(app.count("label:Move shadow 1 down")).toBe(0);
  await app.press("label:Add shadow");
  await enter(app, "inspector-shadow-2-y", "-7");
  await app.press("id:inspector-shadow-2-inset");
  const two = await state(app);
  expect([layerOf(two, "a").shadows.map(({ y, inset }) => [y, inset]), two.undo]).toEqual([[[4, false], [-7, true]], before.undo + 4]);
  await app.press("label:Move shadow 2 up");
  expect(layerOf(await state(app), "a").shadows.map(({ y }) => y)).toEqual([-7, 4]);
  await app.press("label:Remove shadow 1");
  const one = await state(app);
  expect([layerOf(one, "a").shadows.map(({ y }) => y), one.undo]).toEqual([[4], before.undo + 6]);
});

test("a star casts shadows but has no inner one", async () => {
  const app = await inspector({ height: 1600 });
  await obey(app, load(shape("a", { shape: "star" })), select("a"));
  await app.press("id:inspector-shadow-on");
  expect([app.count("id:inspector-shadow-y"), app.count("id:inspector-shadow-inset"), app.count("id:inspector-corners")]).toEqual([1, 0, 0]);
});

test("a filter moves ahead of the one before it, and the standard order comes back with one press", async () => {
  const app = await inspector({ height: 1600 });
  await obey(app, load(shape("a", { filters: { brightness: 1.5, invert: 1 } })), select("a"));
  await app.press("id:section-inspector-filters");
  expect(app.count("label:Standard filter order")).toBe(0);
  await app.press("label:Apply invert colours earlier");
  const moved = await state(app);
  expect([layerOf(moved, "a").filterOrder.slice(0, 2), moved.last]).toEqual([["invert", "brightness"], "Reorder filters"]);
  await app.press("label:Standard filter order");
  expect([layerOf(await state(app), "a").filterOrder[0], app.count("label:Standard filter order")]).toEqual(["brightness", 0]);
});

test("a picture is placed and zoomed in its box, and both take keyframes", async () => {
  const app = await inspector({ height: 1400 });
  await obey(app, load(image()), select("i"));
  await enter(app, "inspector-framing-x", "20");
  await enter(app, "inspector-framing-zoom", "150");
  expect(layerOf(await state(app), "i").framing).toEqual({ x: 0.2, y: 0.5, zoom: 1.5 });
  await app.press("label:Add keyframe on Picture zoom");
  expect(layerOf(await state(app), "i").keyframes.framingZoom).toEqual([{ frame: 0, value: 1.5, easing: "linear" }]);
});

test("a video plays in reverse and keeps or maps its HDR; an audio layer offers neither", async () => {
  const app = await inspector({ height: 1600 });
  await obey(app, load(video(), { id: "s", name: "Bed", kind: "audio", from: 0, duration: 60, src: "media/theme.wav" }), select("v"));
  await app.press("id:inspector-media-reverse");
  await choose(app, "inspector-tone-mapping", "As recorded");
  expect(layerOf(await state(app), "v").media).toMatchObject({ reverse: true, toneMapping: "none" });
  await obey(app, select("s"));
  expect([app.count("id:inspector-media-reverse"), app.count("id:inspector-tone-mapping")]).toEqual([0, 0]);
});

test("the cut-offs are off at zero and hold their lowest frequency otherwise", async () => {
  const app = await inspector({ height: 1400 });
  await obey(app, load({ id: "s", name: "Bed", kind: "audio", from: 0, duration: 60, src: "media/theme.wav" }), select("s"));
  expect([shown(app, "inspector-lowpass"), shown(app, "inspector-highpass")]).toEqual(["Off", "Off"]);
  await enter(app, "inspector-lowpass", "800");
  await enter(app, "inspector-highpass", "5");
  expect(layerOf(await state(app), "s").media).toMatchObject({ lowpass: 800, highpass: 20 });
  await enter(app, "inspector-lowpass", "0");
  expect(layerOf(await state(app), "s").media?.lowpass).toBe(null);
});

test("a transition waits for its delay", async () => {
  const app = await inspector({ height: 1400 });
  await obey(app, load(shape("a", { transitionIn: { kind: "fade", duration: 10, easing: "linear" } })), select("a"));
  await app.press("id:tab-animate");
  await enter(app, "inspector-in-delay", "15");
  expect(layerOf(await state(app), "a").transitionIn).toEqual({ kind: "fade", duration: 10, delay: 15, easing: "linear" });
});

test("a preset saved with one shadow, before shadows were a list, still puts it on", async () => {
  const app = await inspector({ height: 1800 });
  const saved = { name: "Lifted", style: { opacity: 1, shadow: { color: "#112233", x: 1, y: 2, blur: 3 } } };
  await obey(app, load(shape("a")), { do: "styles", text: JSON.stringify({ format: 1, styles: [saved] }) }, select("a"));
  await app.press("id:section-inspector-presets");
  await app.press("label:Apply the style Lifted");
  expect(layerOf(await state(app), "a").shadows).toEqual([{ color: "#112233", x: 1, y: 2, blur: 3, inset: false }]);
});

test("a copied style carries the corners, the shadows and the filter order", async () => {
  const app = await inspector({ height: 1800 });
  const look = { corners: { topLeft: 30 }, shadows: [{ color: "#000000", x: 1, y: 1, blur: 1 }, { color: "#ffffff", x: 2, y: 2, blur: 2, inset: true }], filters: { invert: 1 }, filterOrder: ["invert"] };
  await obey(app, load(shape("a", look), shape("b")), select("a"));
  await app.press("id:section-inspector-presets");
  await app.press("label:Copy style");
  await obey(app, select("b"));
  await app.press("label:Paste style");
  const after = await state(app);
  const [a, b] = [layerOf(after, "a"), layerOf(after, "b")];
  expect([b.box?.corners?.topLeft, b.shadows, b.filterOrder]).toEqual([30, a.shadows, a.filterOrder]);
});
