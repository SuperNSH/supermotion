import { expect, test, type App } from "nsh/test";
import { click, look, run, shape, stageApp, sweep } from "./stage-drive";

const REST = 160;
const BOX = [shape("box", 200, 100, 120, 80)];
const status = (app: App): string => app.accessibility("id:stage-exact-text")?.name ?? "";

async function answered(app: App): Promise<void> {
  await app.host.send("answer");
  expect(app.count("id:stage-exact-picture"), "a picture still loading stays hidden").toBe(0);
  await app.host.send("load");
}

test("a paused stage asks for the frame after a rest and shows it once it has loaded", async () => {
  const app = await stageApp(BOX);
  expect([look(app).asked.length, status(app)]).toEqual([0, "Live"]);
  await app.clock.runFor(REST);
  expect([look(app).asked, status(app), app.count("id:stage-exact-picture")]).toEqual([[{ frame: 0, scale: 1, layers: 1 }], "Rendering", 0]);
  await answered(app);
  expect([status(app), app.count("id:stage-exact-picture"), app.viewStyle("id:stage-live")?.opacity]).toEqual(["Exact", 1, 0]);
});

test("an edit shows the live stage again at once, and a late answer is never shown", async () => {
  const app = await stageApp(BOX);
  await app.clock.runFor(REST);
  await answered(app);
  await run(app, "stage.selectAll");
  expect(status(app), "a selection changes no pixel").toBe("Exact");
  await sweep(app, [240, 140], [260, 140], { hold: true });
  expect([status(app), app.count("id:stage-exact-picture"), app.viewStyle("id:stage-live")?.opacity]).toEqual(["Live", 0, 1]);
  await app.clock.runFor(REST);
  expect(look(app).asked.length, "nothing is asked during a drag").toBe(1);
  await app.drop();
  await app.clock.runFor(REST);
  expect(look(app).asked.length).toBe(2);
  await app.host.send("do", [{ type: "SEEK", frame: 9 }]);
  await app.host.send("answer");
  expect([status(app), app.count("id:stage-exact-picture")], "the answer was for frame 0").toEqual(["Live", 0]);
  await app.clock.runFor(REST);
  expect(look(app).asked[2].frame).toBe(9);
});

test("scrubbing asks for one frame when it rests, and playback for none", async () => {
  const app = await stageApp(BOX);
  for (const frame of [3, 6, 9, 12]) {
    await app.host.send("do", [{ type: "SEEK", frame }]);
    await app.clock.runFor(60);
  }
  expect(look(app).asked).toEqual([]);
  await app.clock.runFor(REST);
  expect(look(app).asked.map((ask) => ask.frame)).toEqual([12]);
  await answered(app);
  await app.host.send("do", [{ type: "PLAY" }]);
  expect([status(app), app.count("id:stage-exact-picture")]).toEqual(["Live", 0]);
  await app.host.send("do", [{ type: "PAUSE" }]);
});

test("a source error shows with its file and line until the source is mended", async () => {
  const app = await stageApp(BOX);
  await app.clock.runFor(REST);
  await app.host.send("refuse", { file: "scene.tsx", line: 12, column: 7 });
  expect([status(app), app.texts().includes("scene.tsx:12:7 unexpected token")]).toEqual(["Error", true]);
  await app.host.send("sources");
  await app.clock.runFor(REST);
  await answered(app);
  expect([status(app), app.count("id:stage-exact-error")]).toEqual(["Exact", 0]);
});

test("a source the host cannot build is an error at once, and asks for no frame", async () => {
  const app = await stageApp(BOX);
  await app.host.send("fault", { file: "intro.tsx", line: 3, column: 1 });
  await app.clock.runFor(REST);
  expect([status(app), app.texts().includes("intro.tsx:3:1 missing import"), look(app).asked]).toEqual(["Error", true, []]);
  await app.host.send("fault", null);
  await app.clock.runFor(REST);
  expect(look(app).asked.length).toBe(1);
});

test("always live asks for nothing; half resolution asks for half the pixels", async () => {
  const app = await stageApp(BOX);
  await run(app, "stage.exact");
  await app.clock.runFor(REST);
  expect([look(app).asked, status(app)]).toEqual([[], "Always live"]);
  await run(app, "stage.exact");
  await app.host.send("set", { quality: 0.5 });
  await app.clock.runFor(REST);
  expect(look(app).asked.map((ask) => ask.scale)).toEqual([0.5]);
});

test("compare splits the stage between live and exact at a divider that drags, without an undo step", async () => {
  const app = await stageApp(BOX);
  await run(app, "stage.compare");
  await app.clock.runFor(REST);
  await answered(app);
  expect([app.count("id:stage-compare"), app.count("id:stage-divider"), app.viewStyle("id:stage-live")?.opacity]).toEqual([1, 1, 1]);
  await sweep(app, [320, 300], [160, 300]);
  expect([look(app).settings.comparePosition, look(app).undo]).toEqual([0.25, 0]);
  await click(app, 240, 140);
  expect([look(app).selection, status(app)]).toEqual([["box"], "Exact"]);
});

test("while a layer's file cannot be read the stage stays live, so its placeholder shows, and other frames are still exact", async () => {
  const app = await stageApp([...BOX, { id: "gone", kind: "image", name: "gone", src: "media/gone.png", from: 0, duration: 10, x: 20, y: 20, width: 100, height: 80 }]);
  await app.clock.runFor(REST);
  await answered(app);
  expect(status(app)).toBe("Exact");
  await app.failImages("asset:/media/gone.png");
  expect([status(app), app.count("id:stage-exact-picture"), app.viewStyle("id:stage-live")?.opacity, app.count("id:overlay-missing-gone")]).toEqual(["Media missing", 0, 1, 1]);
  await app.clock.runFor(REST);
  expect(look(app).asked.length, "the renderer would leave the layer out").toBe(1);
  await app.host.send("do", [{ type: "SEEK", frame: 20 }]);
  await app.clock.runFor(REST);
  await answered(app);
  expect([status(app), look(app).asked.length]).toEqual(["Exact", 2]);
});
