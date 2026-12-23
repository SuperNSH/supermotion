import { expect, test } from "nsh/test";

import { chosen, click, clips, drag, look, order, px, read, rich, view } from "./timeline-driver.ts";

test("the In and Out handles and the range between them drag, and a move keeps the length", async () => {
  const app = await rich();
  await app.press("label:Marks 120 to 400");
  await drag(app, "id:inout-start", { frames: 20 });
  expect([read(app, "marks"), read(app, "undo")]).toEqual(["140-400", "0"]);
  await drag(app, "id:inout-end", { frames: -30 });
  expect(read(app, "marks")).toBe("140-370");
  await drag(app, "id:inout-range", { frames: 25 });
  expect(read(app, "marks")).toBe("165-395");
});

test("a marker moves, renames, recolours and goes", async () => {
  const app = await rich();
  await drag(app, "id:marker-300", { frames: 25 });
  expect([read(app, "markers"), read(app, "undo")]).toEqual(["90:Marker 1,325:Chorus", "1"]);
  await app.press("id:marker-325");
  await app.press("id:marker-325");
  await app.clear("id:rename");
  await app.type("id:rename", "Bridge");
  await app.submit("id:rename");
  expect([read(app, "markers"), app.shows("text:Bridge")]).toEqual(["90:Marker 1,325:Bridge", true]);
  await app.rightClick("id:marker-325");
  await app.chooseMenuItem("Delete marker");
  expect([read(app, "markers"), read(app, "undo")]).toEqual(["90:Marker 1", "3"]);
  await app.press("label:Undo");
  await app.rightClick("id:marker-325");
  await app.chooseMenuItem("Delete every marker");
  expect([read(app, "markers"), read(app, "undo")]).toEqual(["", "3"]);
});

test("Ctrl-wheel zooms around the pointer, a wheel scrolls the rows and Shift turns it sideways", async () => {
  const app = await rich();
  const middle = (): number => view(app).start + view(app).span * ((app.layout("id:tracks")!.width / 2) / (app.layout("id:tracks")!.width - 8));
  const before = middle();
  await app.keyboard.down("ctrl");
  for (let turn = 0; turn < 4; turn++) await app.wheel("id:tracks", { y: -50 });
  await app.keyboard.up("ctrl");
  expect(view(app).span).toBeLessThan(300);
  expect(Math.abs(middle() - before)).toBeLessThan(1);
  const start = view(app).start;
  await app.keyboard.down("shift");
  await app.wheel("id:tracks", { y: 100 });
  await app.keyboard.up("shift");
  expect(Math.round((view(app).start - start) * px(app))).toBe(100);
  await app.press("label:Tall");
  const top = app.layout("id:lane-captions")!.y;
  await app.wheel("id:tracks", { y: 40 });
  expect([app.layout("id:lane-captions")!.y - top, app.layout("id:header-captions")!.y - top]).toEqual([-40, -40]);
});

test("the overview pans by its middle and zooms by its ends", async () => {
  const app = await rich();
  await drag(app, "id:minimap-start", { frames: 200 });
  expect([Math.round(view(app).start), Math.round(view(app).span)]).toEqual([200, 400]);
  const lane = app.layout("id:ruler")!.width - 8;
  await app.drag("id:minimap-end", { x: (-200 / 600) * lane });
  expect([Math.round(view(app).start), Math.round(view(app).span)]).toEqual([200, 200]);
  await app.drag("id:minimap-thumb", { x: (-100 / 600) * lane });
  expect([Math.round(view(app).start), Math.round(view(app).span)]).toEqual([100, 200]);
});

test("the view turns a page after the playhead, and stays when following is off", async () => {
  const app = await rich();
  await look(app, 50, 100);
  await app.press("label:Seek 100");
  await app.press("label:Next frame of 1");
  expect([view(app).start > 0, view(app).start <= 101, view(app).span]).toEqual([true, true, 100]);
  await app.press("label:Timeline options");
  await app.chooseMenuItem("Follow the playhead > Do not follow");
  await look(app, 400, 100);
  await app.press("label:Next frame of 1");
  expect(view(app)).toEqual({ start: 350, span: 100 });
  await app.press("label:Timeline options");
  await app.chooseMenuItem("Follow the playhead > Keep the playhead centred");
  await app.press("label:Seek 100");
  await app.press("label:Play");
  await app.wait(300);
  await app.press("label:Pause");
  const [seconds, frames] = app.accessibility("id:timecode-now")!.name!.split(":")[1].split(".").map(Number);
  expect([seconds * 30 + frames > 100, view(app)]).toEqual([true, { start: seconds * 30 + frames - 50, span: 100 }]);
  await app.press("label:Timeline options");
  await app.chooseMenuItem("Follow the playhead > Page by page");
});

test("zoom to selection, to in and out, and to fit", async () => {
  const app = await rich();
  await click(app, "lane-city", 300);
  await app.rightClick("id:clip-city");
  await app.chooseMenuItem("Zoom the timeline to the selection");
  expect([view(app).start < 240, view(app).start + view(app).span > 420, view(app).span < 260]).toEqual([true, true, true]);
  await app.press("label:Marks 120 to 400");
  await app.rightClick("id:ruler");
  await app.chooseMenuItem("Zoom the timeline to in and out");
  expect([view(app).start < 120, view(app).start + view(app).span > 401, view(app).span < 340]).toEqual([true, true, true]);
  await app.press("label:Fit the timeline");
  expect(view(app)).toEqual({ start: 0, span: 600 });
});

test("the options change the row height and the time format", async () => {
  const app = await rich();
  await app.press("label:Timeline options");
  await app.chooseMenuItem("Row height > Compact");
  expect(app.layout("id:lane-walk")!.height).toBe(24);
  await app.press("label:Timeline options");
  await app.chooseMenuItem("Time format > Frames");
  expect(app.accessibility("id:timecode-end")?.name).toBe("600");
});

test("a clip's menu edits what is selected, and a right click on another clip selects it", async () => {
  const app = await rich();
  await click(app, "lane-walk", 100);
  await app.rightClick("id:clip-city");
  expect(read(app, "selection")).toBe("city");
  await app.chooseMenuItem("Label colour > Violet");
  await app.rightClick("id:clip-city");
  await app.chooseMenuItem("Transition in > Wipe");
  await app.rightClick("id:clip-city");
  await app.chooseMenuItem("Mute or unmute");
  expect([chosen(app)[0].label, chosen(app)[0].transitionIn.kind, chosen(app)[0].media.muted, read(app, "undo")]).toEqual(["violet", "wipe", true, "3"]);
  await app.rightClick("id:clip-city");
  await app.chooseMenuItem("Ripple delete");
  expect([clips(app).city, clips(app).lost]).toEqual([undefined, "260+120"]);
});

test("the ruler's and the empty lane's menus act at the pointer", async () => {
  const app = await rich();
  await look(app, 200, 300);
  await app.rightClick("id:ruler");
  const at = Math.round(view(app).start + view(app).span * ((app.layout("id:ruler")!.width / 2) / (app.layout("id:ruler")!.width - 8)));
  await app.chooseMenuItem("Set in here");
  expect([read(app, "marks"), read(app, "frame")]).toEqual([`${at}-`, "0"]);
  await app.rightClick("id:lane-lost");
  await app.chooseMenuItem("Add a marker here");
  expect(read(app, "markers").split(",").length).toBe(3);
});

test("media dropped on the lanes becomes a clip at that time and row", async () => {
  const app = await rich();
  await app.dragAndHold("id:drag-video", "id:lane-lost");
  expect([app.count("id:drop-ghost"), app.count("id:drop-line")]).toEqual([1, 2]);
  await app.drop();
  const id = read(app, "selection");
  expect([clips(app)[id], read(app, "undo"), chosen(app)[0].src, app.count("id:drop-ghost")]).toEqual(["300+180", "1", "media/silent.mp4", 0]);
  expect([order(app).split(" ").indexOf(id) >= 3, order(app).split(" ").indexOf(id) <= 4]).toEqual([true, true]);
});

test("captions, a transition and an effect drop where they belong, and anything else is refused", async () => {
  const app = await rich();
  await app.drag("id:drag-captions", "id:lane-lost");
  expect([read(app, "undo"), clips(app)[read(app, "selection")].startsWith("300+")]).toEqual(["1", true]);
  await app.dragAndHold("id:drag-wipe", "id:clip-walk");
  expect(app.count("id:drop-clip")).toBe(1);
  await app.drop();
  await app.drag("id:drag-fade", "id:clip-walk");
  await click(app, "lane-walk", 30);
  expect([[chosen(app)[0].transitionIn?.kind, chosen(app)[0].transitionOut?.kind].includes("wipe"), chosen(app)[0].opacity, read(app, "undo")]).toEqual([true, 0.5, "3"]);
  await app.drag("id:drag-other", "id:clip-walk");
  expect(read(app, "undo")).toBe("3");
});

test("film and peaks are asked for the range in view only, once, and a missing file says so", async () => {
  const app = await rich();
  await app.waitUntil(() => ["film media/walk.mp4", "peaks media/song.mp3"].every((call) => read(app, "calls").includes(call)) && app.count("id:missing-lost") === 1);
  const asked = read(app, "calls").split("|");
  expect(new Set(asked).size, "nothing is asked twice").toBe(asked.length);
  expect([asked.some((call) => call.startsWith("film media/walk.mp4")), asked.some((call) => call.startsWith("peaks media/song.mp3")), app.count("id:missing-lost"), app.shows("text:Missing")]).toEqual([true, true, 1, true]);
  await look(app, 60, 40);
  await app.waitUntil(() => read(app, "calls").split("|").slice(asked.length).some((call) => call.startsWith("film")));
  const fresh = read(app, "calls").split("|").slice(asked.length).filter((call) => call.startsWith("film"));
  const spans = fresh.map((call) => call.split(" ")[2].split("-").map(Number));
  expect(fresh.length).toBeGreaterThan(0);
  for (const [from, to] of spans) expect([from < 4, to > 2], "frames 40 to 80 show seconds 2.3 to 3.7 of the source").toEqual([true, true]);
});

test("the dock's height follows its handle within limits", async () => {
  const app = await rich();
  expect(app.layout("id:timeline-dock")!.height).toBe(640);
  await app.drag("id:timeline-resize", { y: 700 });
  expect(app.layout("id:timeline-dock")!.height).toBe(190);
});
