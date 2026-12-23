import { expect, test, type App } from "nsh/test";

import { choose, enter, inspector, layerOf, load, obey, select, shape, shown, state, text, type Order, type Report } from "./inspector-driver.ts";

const MOTION: Order = { type: "SET_TAB", tab: "animate" };
const seek = (frame: number): Order => ({ type: "SEEK", frame });
const key = (frame: number, value: number | string, easing = "linear") => ({ frame, value, easing });
const named = (app: App, selector: string): string => app.accessibility(selector)?.name ?? "";

test("the diamond adds a keyframe with the value shown, walks the keyframes and removes the last one without moving the layer", async () => {
  const app = await inspector();
  const before = await obey(app, load(shape("a")), select("a"));
  await app.press("label:Add keyframe on Opacity");
  await obey(app, seek(20));
  await enter(app, "inspector-opacity-number", "50");
  const two = await state(app);
  expect([layerOf(two, "a").keyframes.opacity?.map(({ frame, value }) => [frame, value]), two.undo]).toEqual([[[0, 1], [20, 0.5]], before.undo + 2]);
  await app.press("label:Previous keyframe on Opacity");
  expect([(await state(app)).frame, shown(app, "inspector-opacity-number")]).toEqual([0, "100%"]);
  await obey(app, seek(10));
  expect(shown(app, "inspector-opacity-number")).toBe("75%");
  await app.press("label:Next keyframe on Opacity");
  await app.press("label:Remove keyframe on Opacity");
  await obey(app, seek(0));
  await app.press("label:Remove keyframe on Opacity");
  const none = layerOf(await state(app), "a");
  expect([none.keyframes.opacity ?? [], none.opacity]).toEqual([[], 1]);
});

test("a colour animates like a number", async () => {
  const app = await inspector({ height: 1200 });
  await obey(app, load(text("t", { color: "#000000" })), select("t"));
  await app.press("label:Add keyframe on Colour");
  await obey(app, seek(30));
  await app.press("label:Add keyframe on Colour");
  expect(layerOf(await state(app), "t").colorKeyframes.color?.map(({ frame, value }) => [frame, value])).toEqual([[0, "#000000"], [30, "#000000"]]);
});

test("a preset animates a layer in, and its length and easing follow in one step each", async () => {
  const app = await inspector({ height: 1200 });
  const before = await obey(app, load(shape("a")), select("a"), MOTION);
  await choose(app, "inspector-in-transition", "Slide Up");
  await enter(app, "inspector-in-duration", "20");
  await choose(app, "inspector-in-easing", "Spring");
  const after = await state(app);
  expect([layerOf(after, "a").transitionIn, after.undo]).toEqual([{ kind: "slideUp", duration: 20, delay: 0, easing: "spring" }, before.undo + 3]);
  await choose(app, "inspector-in-transition", "None");
  expect([layerOf(await state(app), "a").transitionIn, app.count("id:inspector-in-duration")]).toEqual([null, 0]);
});

test("the custom curve writes a bezier the presets and the numbers edit", async () => {
  const app = await inspector({ height: 1500 });
  await obey(app, load(shape("a", { transitionOut: { kind: "fade", duration: 10, easing: "linear" } })), select("a"), MOTION);
  await choose(app, "inspector-out-easing", "Custom curve");
  expect(layerOf(await state(app), "a").transitionOut?.easing).toBe("cubic-bezier(0.333, 0.333, 0.667, 0.667)");
  await enter(app, "inspector-out-easing-curve-x1", "0.5");
  expect(layerOf(await state(app), "a").transitionOut?.easing).toBe("cubic-bezier(0.5, 0.333, 0.667, 0.667)");
});

test("text animates by letter, word or line", async () => {
  const app = await inspector({ height: 1200 });
  await obey(app, load(text("t")), select("t"), MOTION);
  await choose(app, "inspector-text-in", "Rise");
  await choose(app, "inspector-text-in-unit", "Words");
  await enter(app, "inspector-text-in-stagger", "4");
  const motion = layerOf(await state(app), "t").textAnimation?.in;
  expect([motion?.kind, motion?.unit, motion?.stagger]).toEqual(["rise", "word", 4]);
});

test("a preview plays the transition and stops after it", async () => {
  const app = await inspector({ height: 1200 });
  await obey(app, load(shape("a", { from: 10, duration: 40, transitionIn: { kind: "fade", duration: 8, easing: "linear" } })), select("a"), MOTION, seek(50));
  await app.press("label:Preview the in animation");
  let now = await state(app);
  while (now.playing) now = await state(app);
  expect(now.frame, "the playhead stood at 50 before").toBe(24);
});

test("a loop writes keyframes around the resting value, and Remove takes them away", async () => {
  const app = await inspector({ height: 1500 });
  const before = await obey(app, load(shape("a")), select("a"), MOTION);
  await app.press("id:section-inspector-loop");
  await choose(app, "inspector-loop", "Float");
  await enter(app, "inspector-loop-period", "20");
  await enter(app, "inspector-loop-delay", "5");
  await app.press("id:inspector-loop-apply");
  const looped = await state(app);
  expect([layerOf(looped, "a").keyframes.y?.map(({ frame, value }) => [frame, value]), looped.undo]).toEqual([[[5, 30], [15, 18], [25, 30], [35, 18], [45, 30], [55, 18]], before.undo + 1]);
  await app.press("label:Remove loop");
  expect(layerOf(await state(app), "a").keyframes.y ?? []).toEqual([]);
});

test("stagger spreads the starts of the selection from the top or the bottom", async () => {
  const app = await inspector({ height: 1200 });
  await obey(app, load(shape("a", { duration: 20 }), shape("b", { duration: 20 }), shape("c", { duration: 20 })), select("a", "b", "c"), MOTION);
  await enter(app, "inspector-stagger", "7");
  await app.press("id:inspector-stagger-apply");
  expect((await state(app)).layers.map(({ from }) => from)).toEqual([14, 7, 0]);
  await app.press("label:Stagger order: Bottom");
  await app.press("id:inspector-stagger-apply");
  expect((await state(app)).layers.map(({ from }) => from)).toEqual([0, 7, 14]);
});

test("the keyframe list edits the exact time, value and easing of one key", async () => {
  const app = await inspector({ height: 1500 });
  const before = await obey(app, load(shape("a", { from: 10, duration: 50, keyframes: { x: [key(0, 10), key(20, 90)], opacity: [key(0, 0), key(12, 1)] } })), select("a"), MOTION);
  expect([shown(app, "inspector-key-1-time"), shown(app, "inspector-key-1-value")]).toEqual(["30", "90px"]);
  await enter(app, "inspector-key-1-time", "35");
  await enter(app, "inspector-key-1-value", "120");
  await app.press("label:Go to keyframe 2");
  await choose(app, "inspector-key-easing", "Ease out");
  const after = await state(app);
  expect([layerOf(after, "a").keyframes.x?.[1], after.frame, after.undo]).toEqual([key(25, 120, "easeOut"), 35, before.undo + 3]);
  await choose(app, "inspector-key-property", "Opacity");
  expect(shown(app, "inspector-key-1-value")).toBe("100%");
  await app.press("label:Delete keyframe 1");
  expect(layerOf(await state(app), "a").keyframes.opacity?.map(({ frame }) => frame)).toEqual([12]);
});

test("a copied animation keeps its path from where the other layer stands", async () => {
  const app = await inspector({ height: 1200 });
  await obey(app, load(shape("a", { transitionIn: { kind: "fade", duration: 9, easing: "linear" }, keyframes: { x: [key(0, 0), key(20, 50)] } }), shape("b", { x: 200 })), select("a"), MOTION);
  await app.press("label:Copy animation");
  await obey(app, select("b"));
  await app.press("label:Paste animation");
  const after = await state(app);
  expect([layerOf(after, "b").keyframes.x?.map(({ value }) => value), layerOf(after, "b").transitionIn?.duration, after.last]).toEqual([[150, 200], 9, "Paste animation"]);
  await app.press("label:Remove animation");
  expect([layerOf(await state(app), "b").transitionIn, app.enabled("label:Remove animation")]).toEqual([null, false]);
});

test("an empty selection says what the Motion tab is for", async () => {
  const app = await inspector();
  await obey(app, load(shape("a")), MOTION);
  expect(app.shows("text:Select a layer to animate it")).toBe(true);
  expect(named(app, "id:tab-animate")).toBe("Motion");
});

test("the keyframe list shares the timeline's selection: one easing for all of it, copied and pasted at the playhead", async () => {
  const app = await inspector();
  await obey(app, load(shape("a", { keyframes: { x: [key(0, 0), key(10, 10), key(20, 20)] } })), select("a"), MOTION);
  const easings = (report: Report): string[] => (layerOf(report, "a").keyframes.x ?? []).map(({ easing }) => easing);
  await app.press("label:Go to keyframe 2");
  await choose(app, "inspector-key-easing", "Ease in");
  expect(easings(await state(app))).toEqual(["linear", "easeIn", "linear"]);
  await obey(app, { type: "SELECT_KEYFRAMES", keys: [{ id: "a", prop: "x", frame: 0 }, { id: "a", prop: "x", frame: 10 }] });
  await choose(app, "inspector-key-easing", "Ease out");
  expect(easings(await state(app))).toEqual(["easeOut", "easeOut", "linear"]);
  expect(app.enabled("label:Paste keyframes at the playhead")).toBe(false);
  await app.press("label:Copy keyframes");
  await obey(app, seek(30));
  await app.press("label:Paste keyframes at the playhead");
  expect((layerOf(await state(app), "a").keyframes.x ?? []).map(({ frame, value }) => [frame, value])).toEqual([[0, 0], [10, 10], [20, 20], [30, 0], [40, 10]]);
  expect(app.accessibility("label:Graph editor")?.selected).toBe(false);
  await app.press("label:Graph editor");
  expect(app.accessibility("label:Graph editor")?.selected).toBe(true);
});
