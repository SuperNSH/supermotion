import { expect, test } from "nsh/test";

import { chosen, click, clips, drag, hold, look, order, px, read, rich, view } from "./timeline-driver.ts";

test("a click selects, Shift extends over the rows, Cmd toggles, and an empty click clears and seeks", async () => {
  const app = await rich();
  await click(app, "lane-walk", 100);
  expect(read(app, "selection")).toBe("walk");
  await click(app, "lane-lost", 500, { keys: "shift" });
  expect(read(app, "selection").split(",").sort()).toEqual(["city", "lost", "walk"]);
  await click(app, "lane-city", 300, { keys: "mod" });
  expect(read(app, "selection").split(",").sort()).toEqual(["lost", "walk"]);
  await click(app, "lane-city", 100);
  expect([read(app, "selection"), read(app, "frame"), read(app, "undo")]).toEqual(["", "100", "0"]);
});

test("a marquee selects the clips it touches, and Escape gives the old selection back", async () => {
  const app = await rich();
  await click(app, "lane-title", 100);
  await hold(app, "id:lane-lost", { frames: 160, down: 45 });
  expect([app.count("id:marquee"), read(app, "selection").split(",").sort()]).toEqual([1, ["city", "lost"]]);
  await app.keyboard.press("escape");
  await app.drop();
  expect([app.count("id:marquee"), read(app, "selection"), read(app, "undo")]).toEqual([0, "title", "0"]);
});

test("several clips move together as one undo step", async () => {
  const app = await rich();
  await click(app, "lane-walk", 100);
  await click(app, "lane-city", 300, { keys: "mod" });
  await drag(app, "id:clip-walk", { frames: 60 });
  expect([clips(app).walk, clips(app).city, read(app, "undo")]).toEqual(["60+240", "300+180", "1"]);
  await app.press("label:Undo");
  expect([clips(app).walk, clips(app).city, read(app, "undo")]).toEqual(["0+240", "240+180", "0"]);
});

test("a clip dragged over another row moves there, and the drop line shows where", async () => {
  const app = await rich();
  expect(order(app)).toBe("song walk city lost logo card tag intro title captions");
  await hold(app, "id:clip-title", { down: 45 * 5 - 15 });
  expect(app.count("id:drop-line"), "across the headers and the lanes").toBe(2);
  await app.drop();
  expect(order(app)).toBe("song walk city lost title logo card tag intro captions");
  expect([clips(app).title, read(app, "undo"), app.count("id:drop-line")]).toEqual(["40+150", "1", 0]);
});

test("a clip dragged into an open group keeps its time on the timeline", async () => {
  const app = await rich();
  await drag(app, "id:clip-title", { frames: 200, down: 45 * 2 + 10 });
  expect([clips(app).title, order(app)]).toEqual(["40+150@intro", "song walk city lost logo card title tag intro captions"]);
});

test("a move snaps to other clips with a visible line, Shift moves freely, and the snap button turns it off", async () => {
  const app = await rich();
  await hold(app, "id:clip-lost", { frames: -17 });
  expect([clips(app).lost, app.count("id:snap-line"), app.shows("text:00:14.00  −00:00.20")]).toEqual(["420+120", 1, true]);
  await app.drop();
  expect(app.count("id:snap-line")).toBe(0);
  await app.press("label:Undo");
  await drag(app, "id:clip-lost", { frames: -17, keys: "shift" });
  expect(clips(app).lost).toBe("423+120");
  await app.press("label:Undo");
  await app.press("label:Snap on the timeline");
  await drag(app, "id:clip-lost", { frames: -17 });
  expect(clips(app).lost).toBe("423+120");
  await app.press("label:Snap on the timeline");
});

test("Escape during a drag restores every clip and leaves no undo step", async () => {
  const app = await rich();
  const before = read(app, "clips");
  await hold(app, "id:clip-walk", { frames: 50, down: -60 });
  expect(read(app, "clips")).not.toBe(before);
  await app.keyboard.press("escape");
  await app.drop();
  expect([read(app, "clips"), read(app, "undo"), app.count("id:drag-tip")]).toEqual([before, "0", 0]);
});

test("a drag held at the edge scrolls the view and carries the clip along, and Escape stops it", async () => {
  const app = await rich();
  await look(app, 100, 200);
  const lane = app.layout("id:ruler")!.width - 8;
  await app.dragAndHold("id:clip-title", { x: lane - 20 - 115 * px(app) });
  const from = (): number => Number(clips(app).title.split("+")[0]);
  await app.waitUntil(() => view(app).start > 10);
  const held = from();
  await app.waitUntil(() => from() > held);
  expect(view(app).span).toBe(200);
  await app.keyboard.press("escape");
  const { start } = view(app);
  await app.wait(200);
  expect([clips(app).title, view(app).start]).toEqual(["40+150", start]);
});

test("an edge trims, Cmd ripples what follows, and Alt rolls the cut between two clips", async () => {
  const app = await rich();
  await drag(app, "id:clip-walk-end", { frames: -60 });
  expect([clips(app).walk, clips(app).city]).toEqual(["0+180", "240+180"]);
  await app.press("label:Undo");
  await drag(app, "id:clip-walk-end", { frames: -60, keys: "mod" });
  expect([clips(app).walk, clips(app).city, clips(app).lost, read(app, "undo")]).toEqual(["0+180", "180+180", "380+120", "1"]);
  await app.press("label:Undo");
  await drag(app, "id:clip-walk-end", { frames: -60, keys: "alt" });
  expect([clips(app).walk, clips(app).city, clips(app).lost, read(app, "undo")]).toEqual(["0+180", "180+240", "440+120", "1"]);
});

test("the slip tool and Cmd+Alt move the source under a clip that stays in place", async () => {
  const app = await rich();
  await click(app, "lane-walk", 100);
  await drag(app, "id:clip-walk", { frames: -30, keys: "mod+alt" });
  expect([clips(app).walk, chosen(app)[0].media.trim, read(app, "undo")]).toEqual(["0+240", 2, "1"]);
  await app.press("label:Slip tool");
  await drag(app, "id:clip-walk", { frames: -30 });
  expect([clips(app).walk, chosen(app)[0].media.trim, read(app, "undo")]).toEqual(["0+240", 3, "2"]);
  await drag(app, "id:clip-walk", { frames: 300 });
  expect(chosen(app)[0].media.trim, "the source starts at 0").toBe(0);
});

test("a reversed clip says so, shows its frames the other way round, and slips with the pointer", async () => {
  const app = await rich();
  await app.press("label:Reverse walk");
  await look(app, 30, 40);
  await app.wait(1000);
  expect(app.count("text:Reverse")).toBe(1);
  expect(read(app, "calls")).toContain("film media/walk.mp4 8.5-9|film media/walk.mp4 8-8.5|film media/walk.mp4 7.5-8|film media/walk.mp4 7-7.5");
  await click(app, "lane-walk", 30);
  await drag(app, "id:clip-walk", { frames: 6, keys: "mod+alt" });
  expect([clips(app).walk, Number(chosen(app)[0].media.trim.toFixed(3)), read(app, "undo")]).toEqual(["0+240", 1.2, "2"]);
});

test("a delayed transition is drawn where it runs, and its handle keeps the delay", async () => {
  const app = await rich();
  await app.press("label:Delay title");
  await click(app, "lane-title", 120);
  const [clip, wedge] = [app.layout("id:clip-title")!, app.layout("id:transition-in-title")!];
  expect([Math.round((wedge.x - clip.x) / px(app)), Math.round(wedge.width / px(app)), app.accessibility("id:transition-in-title")?.name]).toEqual([12, 20, "Transition in fade 20f after 12f"]);
  await drag(app, "id:transition-in-title-grip", { frames: 15 });
  expect(chosen(app)[0].transitionIn).toEqual({ kind: "fade", duration: 35, delay: 12, easing: "easeOut" });
});

test("Alt-drag leaves the clip and drops a copy", async () => {
  const app = await rich();
  await drag(app, "id:clip-walk", { frames: 300, keys: "alt" });
  const added = Object.entries(clips(app)).filter(([id]) => !["song", "walk", "city", "lost", "logo", "card", "tag", "intro", "title", "captions"].includes(id));
  expect([clips(app).walk, added.length, added[0]?.[1], read(app, "selection"), read(app, "undo")]).toEqual(["0+240", 1, "300+240", added[0]?.[0], "1"]);
});

test("a locked clip neither moves, trims, slips nor splits", async () => {
  const app = await rich();
  await app.press("label:Lock walk");
  const before = [read(app, "clips"), read(app, "undo")];
  await drag(app, "id:clip-walk", { frames: 50 });
  await drag(app, "id:clip-walk-end", { frames: -60 });
  await click(app, "lane-walk", 100);
  await app.press("label:Seek 100");
  await app.keyboard.press("q");
  await app.keyboard.press("mod+b");
  await app.keyboard.press("backspace");
  await app.press("label:Razor tool");
  await click(app, "lane-walk", 100);
  expect([read(app, "clips"), read(app, "undo")]).toEqual(before);
});

test("the fade handles and the volume line change the sound", async () => {
  const app = await rich();
  await click(app, "lane-song", 300, { down: 6 });
  await drag(app, "id:fade-in-song", { frames: 30 });
  expect([chosen(app)[0].media.fadeIn, read(app, "undo")]).toEqual([75, "1"]);
  await drag(app, "id:fade-out-song", { frames: 20 });
  expect([chosen(app)[0].media.fadeOut, read(app, "undo")]).toEqual([40, "2"]);
  const loud = chosen(app)[0].media.volume;
  const line = app.layout("id:lane-song")!.height;
  await hold(app, "id:volume-song", { down: line });
  expect(chosen(app)[0].media.volume).toBe(0);
  await app.keyboard.press("escape");
  await app.drop();
  expect([chosen(app)[0].media.volume, read(app, "undo")]).toEqual([loud, "2"]);
});

test("a transition's handle changes its length", async () => {
  const app = await rich();
  await click(app, "lane-title", 120);
  await drag(app, "id:transition-in-title-grip", { frames: 15 });
  expect([chosen(app)[0].transitionIn, read(app, "undo")]).toEqual([{ kind: "fade", duration: 35, delay: 0, easing: "easeOut" }, "1"]);
  await drag(app, "id:transition-out-title-grip", { frames: 6 });
  expect(chosen(app)[0].transitionOut.duration).toBe(10);
});

test("the playhead commands split, trim, delete, close gaps, nudge and paste", async () => {
  const app = await rich();
  await app.press("label:Seek 100");
  await click(app, "lane-walk", 50);
  await app.keyboard.press("q");
  expect(clips(app).walk).toBe("100+140");
  await app.press("label:Undo");
  await app.keyboard.press("w");
  expect(clips(app).walk).toBe("0+100");
  await app.press("label:Undo");
  await app.keyboard.press("mod+shift+b");
  expect([Object.values(clips(app)).filter((span) => span.startsWith("100+")).sort(), read(app, "undo")]).toEqual([["100+140", "100+260", "100+500", "100+90"], "1"]);
  await app.press("label:Undo");
  await app.keyboard.press("shift+.");
  expect(clips(app).walk).toBe("10+240");
  await app.keyboard.press(",");
  expect(clips(app).walk).toBe("9+240");
  await app.keyboard.press("mod+c");
  await app.keyboard.press("mod+v");
  expect(Object.values(clips(app)).filter((span) => span === "100+240").length).toBe(1);
  await app.keyboard.press("shift+backspace");
  expect(Object.values(clips(app)).filter((span) => span === "100+240").length).toBe(0);
});

test("a header folds, renames, mutes, solos and reorders", async () => {
  const app = await rich();
  await app.press("label:Fold Intro");
  expect([app.count("id:lane-card"), app.count("label:Unfold Intro")]).toEqual([0, 1]);
  await app.press("label:Unfold Intro");
  await app.press("label:Mute Walk");
  await app.press("label:Solo Song");
  await app.press("id:header-walk", { position: { x: 60, y: 20 } });
  expect([chosen(app)[0].media.muted, app.accessibility("label:Solo Song")?.selected, read(app, "undo")]).toEqual([true, true, "1"]);
  await app.press("id:header-walk", { position: { x: 60, y: 20 } });
  await app.clear("id:rename");
  await app.type("id:rename", "Harbour");
  await app.submit("id:rename");
  expect([chosen(app)[0].name, read(app, "undo"), app.count("id:rename")]).toEqual(["Harbour", "2", 0]);
  await app.drag("id:header-title", { y: 45 * 5 - 15 });
  expect(order(app)).toBe("song walk city lost title logo card tag intro captions");
  await app.drag("id:header-title", { y: -45 * 3 + 10 });
  expect([clips(app).title, read(app, "undo")]).toEqual(["0+150@intro", "4"]);
});
