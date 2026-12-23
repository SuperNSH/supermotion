import { expect, test } from "nsh/test";

import { choose, enter, inspector, layerOf, load, obey, select, shape, shown, state, text } from "./inspector-driver.ts";

test("a typed value edits the layer as one named undo step, and arithmetic works", async () => {
  const app = await inspector();
  const before = await obey(app, load(shape("a")), select("a"));
  await enter(app, "inspector-x", "40+25/5");
  const after = await state(app);
  expect([layerOf(after, "a").x, after.undo, after.last]).toEqual([45, before.undo + 1, "Position"]);
});

test("several layers show what they share, a dash where they differ, and take one value or a relative one", async () => {
  const app = await inspector();
  const before = await obey(app, load(shape("a", { x: 10 }), shape("b", { x: 30 }), shape("c", { x: 90, locked: true })), select("a", "b"));
  expect([shown(app, "inspector-x"), shown(app, "inspector-w"), app.shows("text:2 layers selected")]).toEqual(["Mixed", "100", true]);
  await enter(app, "inspector-x", "+=10");
  const moved = await state(app);
  expect([layerOf(moved, "a").x, layerOf(moved, "b").x, moved.undo]).toEqual([20, 40, before.undo + 1]);
  await app.drag("id:inspector-x", { x: 8 });
  const scrubbed = await state(app);
  const [a, b] = [layerOf(scrubbed, "a").x, layerOf(scrubbed, "b").x];
  expect([b - a, a > 20, scrubbed.undo]).toEqual([20, true, before.undo + 2]);
  await enter(app, "inspector-x", "5");
  const same = await state(app);
  expect([layerOf(same, "a").x, layerOf(same, "b").x, layerOf(same, "c").x]).toEqual([5, 5, 90]);
});

test("a property only some of the layers have edits just those", async () => {
  const app = await inspector();
  await obey(app, load(shape("a"), text("t")), select("a", "t"));
  await enter(app, "inspector-font-size", "33");
  const after = await state(app);
  expect([layerOf(after, "t").text?.fontSize, layerOf(after, "a").text]).toEqual([33, null]);
});

test("Escape during a scrub restores the value and leaves no undo step", async () => {
  const app = await inspector();
  const before = await obey(app, load(shape("a")), select("a"));
  await app.dragAndHold("id:inspector-x", { x: 30 });
  expect(shown(app, "inspector-x")).not.toBe("40");
  await app.keyboard.press("escape");
  expect(shown(app, "inspector-x")).toBe("40");
  await app.drop();
  const after = await state(app);
  expect([layerOf(after, "a").x, after.undo]).toEqual([40, before.undo]);
});

test("a pointer that keeps moving after Escape changes nothing more", async () => {
  const app = await inspector();
  const before = (await obey(app, load(shape("a")), select("a")), await obey(app, { do: "hold", x: 70 }));
  expect(layerOf(before, "a").x).toBe(70);
  await app.keyboard.press("escape");
  const after = await obey(app, { do: "move", x: 90 });
  expect([layerOf(after, "a").x, after.undo]).toEqual([40, 0]);
});

test("a number left half typed is dropped when a shortcut selects another layer", async () => {
  const app = await inspector();
  await obey(app, load(shape("a", { x: 10 }), shape("b", { x: 30 }), { ...shape("c"), x: 70 }), select("a"));
  await app.type("id:orders", JSON.stringify([select("b")]));
  await app.press("id:inspector-x");
  await app.clear("id:inspector-x-input");
  await app.type("id:inspector-x-input", "999");
  await app.keyboard.press("mod+j");
  expect([app.count("id:inspector-x-input"), shown(app, "inspector-x")]).toEqual([0, "30"]);
  const after = await state(app);
  expect(after.layers.map(({ x }) => x)).toEqual([10, 30, 70]);
});

test("a locked layer shows its values and changes nothing", async () => {
  const app = await inspector();
  const before = await obey(app, load(shape("a", { locked: true })), select("a"));
  for (const id of ["inspector-name", "inspector-x", "inspector-opacity", "inspector-blend", "inspector-fill"]) expect(app.enabled(`id:${id}`), id).toBe(false);
  await app.drag("id:inspector-x", { x: 30 });
  const after = await state(app);
  expect(layerOf(after, "a")).toEqual(layerOf(before, "a"));
  await app.press("id:inspector-lock");
  expect([layerOf(await state(app), "a").locked, app.enabled("id:inspector-x")]).toEqual([false, true]);
});

test("the proportions lock keeps the ratio, and the reference point decides which point stays", async () => {
  const app = await inspector();
  await obey(app, load(shape("a")), select("a"));
  await app.press("id:inspector-ratio");
  await enter(app, "inspector-w", "200");
  const wide = layerOf(await state(app), "a");
  expect([wide.width, wide.height, wide.x, wide.y]).toEqual([200, 120, 40, 30]);
  await app.press("label:Measure from centre");
  expect([shown(app, "inspector-x"), shown(app, "inspector-y")]).toEqual(["140", "90"]);
  await enter(app, "inspector-w", "100");
  const narrow = layerOf(await state(app), "a");
  expect([narrow.width, narrow.height, narrow.x, narrow.y]).toEqual([100, 60, 90, 60]);
});

test("align goes to the stage for one layer, and to the selection or the stage for several", async () => {
  const app = await inspector();
  await obey(app, load(shape("a", { x: 10 }), shape("b", { x: 50 })), select("a"));
  await app.press("label:Align right");
  expect(layerOf(await state(app), "a").x).toBe(220);
  await obey(app, { type: "UPDATE_LAYER", id: "a", patch: { x: 10 } }, select("a", "b"));
  await app.press("label:Align right");
  const inside = await state(app);
  expect([layerOf(inside, "a").x, layerOf(inside, "b").x]).toEqual([50, 50]);
  await app.press("label:Align to: To stage");
  await app.press("label:Align left");
  const outside = await state(app);
  expect([layerOf(outside, "a").x, layerOf(outside, "b").x]).toEqual([0, 0]);
});

test("search leaves the matching properties, opens their sections, and says nothing about the rest", async () => {
  const app = await inspector();
  await obey(app, load(shape("a")), select("a"));
  expect([app.count("id:inspector-brightness-number"), app.count("id:inspector-x")]).toEqual([0, 1]);
  await app.type("id:inspector-search", "radius");
  expect([app.count("id:inspector-radius"), app.count("id:inspector-x"), app.count("id:inspector-stroke")]).toEqual([1, 0, 0]);
  await app.clear("id:inspector-search");
  await app.type("id:inspector-search", "kerning");
  expect(app.count("id:inspector-radius")).toBe(0);
});

test("Tab walks from the search to a property and its keyframe, and the keys edit them", async () => {
  const app = await inspector();
  await obey(app, load(shape("a")), select("a"));
  await app.type("id:inspector-search", "opacity");
  const walk = async (key: string, done: () => boolean): Promise<boolean> => {
    for (let stop = 0; stop < 12 && !done(); stop += 1) {
      await app.keyboard.press("tab");
      await app.keyboard.press(key);
    }
    return done();
  };
  expect(await walk("down", () => shown(app, "inspector-opacity-number") === "99%")).toBe(true);
  await app.keyboard.press("up");
  expect(await walk("space", () => app.count("label:Remove keyframe on Opacity") === 1)).toBe(true);
});

test("the dot resets one property and the section's button resets them all", async () => {
  const app = await inspector();
  const before = await obey(app, load(shape("a", { rotation: 30, opacity: 0.5 })), select("a"));
  await app.press("label:Reset Rotation");
  expect([layerOf(await state(app), "a").rotation, app.count("label:Reset Rotation")]).toEqual([0, 0]);
  await enter(app, "inspector-scale", "150");
  await app.press("label:Reset Transform");
  const after = await state(app);
  const layer = layerOf(after, "a");
  expect([layer.scale, layer.opacity, layer.x, after.undo]).toEqual([1, 1, 40, before.undo + 3]);
});

test("the fill switches between none, a colour and a gradient and remembers the last colour", async () => {
  const app = await inspector();
  await obey(app, load(shape("a")), select("a"));
  await app.press("label:Fill type: None");
  expect(layerOf(await state(app), "a").box?.fill).toBe(null);
  await app.press("label:Fill type: Colour");
  expect(layerOf(await state(app), "a").box?.fill).toBe("#ff0000");
  await app.press("label:Fill type: Gradient");
  const fill = layerOf(await state(app), "a").box?.fill;
  expect(typeof fill === "object" && fill !== null ? fill.stops[0].color : fill).toBe("#ff0000");
  expect(app.count("id:inspector-gradient")).toBe(1);
});

test("a shadow and a mask are switched on with their defaults, edited and switched off", async () => {
  const app = await inspector({ height: 1600 });
  await obey(app, load(shape("a")), select("a"));
  await app.press("id:inspector-shadow-on");
  await enter(app, "inspector-shadow-blur-number", "20");
  await app.press("id:inspector-mask-on");
  await app.press("label:Mask shape: Ellipse");
  const on = layerOf(await state(app), "a");
  expect([on.shadows, on.mask?.shape]).toEqual([[{ color: "#00000080", x: 0, y: 4, blur: 20, inset: false }], "ellipse"]);
  await app.press("id:inspector-shadow-on");
  await app.press("id:inspector-mask-on");
  const off = layerOf(await state(app), "a");
  expect([off.shadows, off.mask]).toEqual([[], null]);
});

test("filters are added, muted without losing their value, removed, and set by a look", async () => {
  const app = await inspector({ height: 1600 });
  await obey(app, load(shape("a")), select("a"));
  await app.press("id:section-inspector-filters");
  await choose(app, "inspector-add-filter", "Saturation");
  await enter(app, "inspector-saturate-number", "40");
  expect(layerOf(await state(app), "a").filters?.saturate).toBe(0.4);
  await app.press("label:Turn off saturation");
  expect(layerOf(await state(app), "a").filters?.saturate ?? 1).toBe(1);
  await app.press("label:Turn on saturation");
  expect(layerOf(await state(app), "a").filters?.saturate).toBe(0.4);
  await app.press("label:Remove saturation");
  expect([layerOf(await state(app), "a").filters?.saturate ?? 1, app.count("id:inspector-saturate-number")]).toEqual([1, 0]);
  await choose(app, "inspector-look", "Black and white");
  const noir = layerOf(await state(app), "a").filters;
  expect([noir?.grayscale, noir?.contrast]).toEqual([1, 1.25]);
});

test("a cleared text field stays empty, keeps the last text in the layer, and one typing session is one undo step", async () => {
  const app = await inspector();
  const before = await obey(app, load(text("t")), select("t"));
  await app.clear("id:inspector-text");
  expect([app.value("id:inspector-text"), layerOf(await state(app), "t").text?.text]).toEqual(["", "Make it move"]);
  await app.clear("id:inspector-text");
  await app.type("id:inspector-text", "Ship it");
  const after = await state(app);
  expect([layerOf(after, "t").text?.text, after.undo]).toEqual(["Ship it", before.undo + 1]);
});

test("the font list searches, and text settings write the layer", async () => {
  const app = await inspector({ height: 1400 });
  await obey(app, load(text("t")), select("t"));
  await app.press("id:inspector-font-family");
  await app.type("id:inspector-font-family-search", "jetb");
  await app.press("text:JetBrains Mono");
  await choose(app, "inspector-case", "UPPERCASE");
  await app.press("label:Align: Centre text");
  await app.press("label:Vertical: Align text to the bottom");
  const style = layerOf(await state(app), "t").text;
  expect([style?.fontFamily, style?.textTransform, style?.align, style?.verticalAlign]).toEqual(["JetBrains Mono", "uppercase", "center", "bottom"]);
});

test("a crop insets the picture through its mask and gives the whole picture back at zero", async () => {
  const app = await inspector();
  await obey(app, load({ ...shape("i"), kind: "image", src: "media/skyline.png", fill: undefined }), select("i"));
  await enter(app, "inspector-crop-left", "25");
  await enter(app, "inspector-crop-bottom", "10");
  const mask = layerOf(await state(app), "i").mask;
  expect([mask?.x, mask?.y, mask?.width, mask?.height]).toEqual([0.25, 0, 0.75, 0.9]);
  await enter(app, "inspector-crop-left", "0");
  await enter(app, "inspector-crop-bottom", "0");
  expect(layerOf(await state(app), "i").mask).toBe(null);
});

test("a picture is replaced by another file of the project", async () => {
  const app = await inspector();
  await obey(app, load({ ...shape("i"), kind: "image", src: "media/skyline.png", fill: undefined }), select("i"));
  await choose(app, "inspector-file", "media/portrait.png");
  const after = await state(app);
  expect([layerOf(after, "i").src, after.last]).toEqual(["media/portrait.png", "Replace media"]);
});

test("volume reads in decibels, normalize lifts the loudest peak to -1 dB, and an audio layer has no picture controls", async () => {
  const app = await inspector();
  await obey(app, load({ id: "a", name: "Theme", kind: "audio", from: 0, duration: 60, src: "media/theme.wav" }), select("a"));
  expect([shown(app, "inspector-volume-number"), app.count("id:inspector-x"), app.count("id:inspector-opacity")]).toEqual(["0dB", 0, 0]);
  await enter(app, "inspector-volume-number", "-6");
  expect(Math.abs((layerOf(await state(app), "a").media?.volume ?? 0) - 10 ** (-6 / 20)) < 1e-6).toBe(true);
  await app.press("id:inspector-normalize");
  await app.waitUntil(() => shown(app, "inspector-volume-number") === "11dB");
  await enter(app, "inspector-fade-in", "12");
  expect(layerOf(await state(app), "a").media?.fadeIn).toBe(12);
});

test("start, end and duration take frames, seconds or a timecode", async () => {
  const app = await inspector({ height: 1400 });
  await obey(app, load(shape("a", { duration: 20 })), select("a"));
  await enter(app, "inspector-start", "10");
  await enter(app, "inspector-end", "1.5s");
  const layer = layerOf(await state(app), "a");
  expect([layer.from, layer.duration]).toEqual([10, 35]);
  await app.press("label:Show times as timecode");
  expect(shown(app, "inspector-duration")).toBe("00:01.05");
  await enter(app, "inspector-duration", "0:01.00");
  expect(layerOf(await state(app), "a").duration).toBe(30);
});

test("a group selects its contents and comes apart", async () => {
  const app = await inspector();
  const group = { ...shape("g"), kind: "group", fill: undefined };
  await obey(app, load(shape("a", { parent: "g" }), group), select("g"));
  await app.press("label:Select contents");
  expect((await state(app)).selection).toEqual(["a"]);
  await obey(app, select("g"));
  await app.press("label:Ungroup");
  expect((await state(app)).layers.map(({ id, parent }) => [id, parent])).toEqual([["a", null]]);
});

test("a copied style lands on another layer without its words, place or time", async () => {
  const app = await inspector({ height: 1800 });
  await obey(app, load(text("t", { fontSize: 70, color: "#00ff00", opacity: 0.4 }), text("u", { text: "Other", x: 5 })), select("t"));
  await app.press("id:section-inspector-presets");
  await app.press("label:Copy style");
  await obey(app, select("u"));
  await app.press("label:Paste style");
  const after = await state(app);
  const pasted = layerOf(after, "u");
  expect([pasted.text?.fontSize, pasted.text?.color, pasted.opacity, pasted.text?.text, pasted.x, after.last]).toEqual([70, "#00ff00", 0.4, "Other", 5, "Paste style"]);
});

test("a style preset is saved, put on another layer, renamed, deleted and brought back", async () => {
  const app = await inspector({ height: 1800 });
  await obey(app, load(text("t", { fontSize: 70 }), text("u")), select("t"));
  const names = async (): Promise<string[]> => (JSON.parse((await state(app)).styles ?? '{"styles":[]}') as { styles: { name: string }[] }).styles.map(({ name }) => name);
  await app.press("id:section-inspector-presets");
  await app.press("label:Save as preset");
  await app.type("id:inspector-style-name", "Loud");
  await app.submit("id:inspector-style-name");
  expect(await names()).toEqual(["Loud"]);
  await obey(app, select("u"));
  await app.press("label:Apply the style Loud");
  const applied = await state(app);
  expect([layerOf(applied, "u").text?.fontSize, applied.last]).toEqual([70, "Apply Loud"]);
  await app.press("label:Rename the style Loud");
  await app.clear("id:inspector-style-name");
  await app.type("id:inspector-style-name", "Opening");
  await app.submit("id:inspector-style-name");
  expect([await names(), app.count("label:Apply the style Opening")]).toEqual([["Opening"], 1]);
  await app.press("label:Delete the style Opening");
  expect(await names()).toEqual([]);
  await app.press("label:Undo");
  expect(await names()).toEqual(["Opening"]);
});

test("a style file that cannot be read is named and never overwritten", async () => {
  const app = await inspector({ height: 1800 });
  const broken = '{"format":9,"styles":[]}';
  await obey(app, load(text("t")), { do: "styles", text: broken }, select("t"));
  await app.press("id:section-inspector-presets");
  expect(app.shows('text:supermotion.styles.json must be { "format": 1, "styles": [...] }. The file was left unchanged.')).toBe(true);
  expect([app.count("label:Save as preset"), (await state(app)).styles]).toEqual([0, broken]);
});

test("a text without a width limit reads Auto, and rows name a property without repeating their section", async () => {
  const app = await inspector();
  await obey(app, load(text("a")), select("a"));
  expect(shown(app, "inspector-max-width")).toBe("Auto");
  await enter(app, "inspector-max-width", "320");
  expect([shown(app, "inspector-max-width"), layerOf(await state(app), "a").text?.maxWidth]).toEqual(["320 px", 320]);
  await enter(app, "inspector-max-width", "+=10");
  expect(layerOf(await state(app), "a").text?.maxWidth).toBe(330);
  await enter(app, "inspector-max-width", "auto");
  expect(layerOf(await state(app), "a").text?.maxWidth).toBe(null);
  await app.press("id:inspector-shadow-on");
  expect([app.count("text:Shadow Blur"), app.count("id:inspector-shadow-blur-number")]).toEqual([0, 1]);
});
