import { expect, test } from "nsh/test";

import { choose, enter, inspector, load, obey, shape, state } from "./inspector-driver.ts";

test("nothing selected shows the composition, and a size preset copies the attributes for its tag", async () => {
  const app = await inspector({ height: 1300 });
  await obey(app, load(shape("a")));
  for (const fact of ["320 × 180", "30 fps", "00:02.00 · 60 frames", "#0b1220"]) expect(app.shows(`text:${fact}`), fact).toBe(true);
  await choose(app, "inspector-size-preset", "Vertical 9:16 · 1080 × 1920");
  expect(app.clipboard()).toBe("width={1080} height={1920}");
});

test("every kind of prop in the schema has its control, and an edit reaches the picture", async () => {
  const app = await inspector({ height: 1500 });
  const before = await state(app);
  await app.clear("id:inspector-prop-title");
  await app.type("id:inspector-prop-title", "Launch");
  expect(app.accessibility("id:scene-title")?.name).toBe("Launch");
  await enter(app, "inspector-prop-rows", "5");
  await choose(app, "inspector-prop-tone", "Bold");
  await app.press("id:inspector-prop-captions");
  await app.press("label:Add to tags");
  await app.type("id:inspector-prop-tags-2", "three");
  await app.press("label:Move tags 3 up");
  await app.press("label:Remove tags 1");
  await enter(app, "inspector-prop-speaker-age", "40");
  const after = await state(app);
  expect(after.props).toEqual({ title: "Launch", rows: 5, tone: "bold", captions: false, tags: ["three", "two"], speaker: { name: "Ada", age: 40 } });
  expect(after.undo).toBe(before.undo + 9);
});

test("a prop the schema refuses stays a draft, says why, and never reaches the document", async () => {
  const app = await inspector({ height: 1500 });
  await app.clear("id:inspector-prop-title");
  await app.type("id:inspector-prop-title", "Far too long a title");
  expect([app.count("id:inspector-props-problem"), app.value("id:inspector-prop-title")]).toEqual([1, "Far too long a title"]);
  expect(String((await state(app)).props?.title ?? "").length <= 12).toBe(true);
  await app.clear("id:inspector-prop-title");
  await app.type("id:inspector-prop-title", "Short");
  expect([app.count("id:inspector-props-problem"), (await state(app)).props?.title]).toEqual([0, "Short"]);
});

test("a prop goes back to its default, and the document drops it", async () => {
  const app = await inspector({ height: 1500 });
  await enter(app, "inspector-prop-rows", "5");
  await app.press("label:Reset Rows");
  expect((await state(app)).props).toBe(null);
});

test("a composition without a schema gets controls from its default props", async () => {
  const app = await inspector({ height: 1300 });
  await obey(app, { type: "SWITCH_COMP", id: "plain" });
  expect([app.value("id:inspector-prop-caption"), app.accessibility("id:inspector-prop-size")?.value]).toEqual(["Plain", "4"]);
});

test("markers are added at the playhead, moved, named, coloured and deleted", async () => {
  const app = await inspector({ height: 1500 });
  const before = await obey(app, { type: "SEEK", frame: 12 });
  await app.press("id:tab-markers");
  await app.press("label:Add at the playhead");
  expect(app.enabled("label:Add at the playhead"), "one marker a frame").toBe(false);
  await app.clear("label:Note at 00:00.12");
  await app.type("label:Note at 00:00.12", "Drop");
  await app.press("label:Colour of the marker at 00:00.12");
  await app.press("label:Green");
  const named = await state(app);
  expect([named.markers, named.undo]).toEqual([[{ frame: 12, label: "Drop", color: "green" }], before.undo + 3]);
  await obey(app, { type: "SEEK", frame: 0 });
  await app.press("label:Go to the marker at 00:00.12");
  expect((await state(app)).frame).toBe(12);
  await enter(app, "marker-time-0", "1s");
  expect((await state(app)).markers.map(({ frame }) => frame)).toEqual([30]);
  await app.press("label:Delete the marker at 00:01.00");
  expect((await state(app)).markers).toEqual([]);
});
