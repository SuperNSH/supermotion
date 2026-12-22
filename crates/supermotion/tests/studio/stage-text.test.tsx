import { expect, test } from "nsh/test";
import { boxOf, click, doubleClick, look, run, shape, stageApp, sweep } from "./stage-drive";

const words = (id: string, x: number, y: number, more: object = {}): object => ({ id, kind: "text", name: id, from: 0, duration: 60, x, y, width: 200, height: 60, text: "Hello there", fontSize: 30, color: "#ffffff", ...more });

test("double click edits a text in place at its own size, and the session is one undo step", async () => {
  const app = await stageApp([words("title", 100, 100, { fontSize: 24 })]);
  await doubleClick(app, 150, 120);
  expect([app.count("id:stage-text-input"), app.value("id:stage-text-input")]).toEqual([1, "Hello there"]);
  await app.clear("id:stage-text-input");
  await app.type("id:stage-text-input", "Good");
  await app.type("id:stage-text-input", " day");
  expect(app.layout("id:stage-text-input")!.width, "the editor wraps where the text does").toBe(200);
  expect(look(app).layers.title.text!.text, "the stage follows the typing").toBe("Good day");
  await app.keyboard.press("escape");
  expect([app.count("id:stage-text-input"), look(app).undo, look(app).selection]).toEqual([0, 1, ["title"]]);
  await app.host.send("do", [{ type: "UNDO" }]);
  expect(look(app).layers.title.text!.text).toBe("Hello there");
});

test("composed input reaches the text as one edit", async () => {
  const app = await stageApp([words("title", 100, 100)]);
  await doubleClick(app, 150, 120);
  await app.clear("id:stage-text-input");
  await app.compose("id:stage-text-input", "にほん");
  await app.type("id:stage-text-input", "日本");
  await app.keyboard.press("escape");
  expect([look(app).layers.title.text!.text, look(app).undo]).toEqual(["日本", 1]);
});

test("a press outside ends the edit, and an emptied text is removed", async () => {
  const app = await stageApp([words("title", 100, 100), shape("box", 400, 200, 80, 60)]);
  await doubleClick(app, 150, 120);
  await app.clear("id:stage-text-input");
  await click(app, 440, 230);
  expect([look(app).order, look(app).selection, look(app).undo]).toEqual([["box"], ["box"], 1]);
});

test("the text tool types at once where it is clicked, or in the box it drags out; nothing typed leaves nothing", async () => {
  const app = await stageApp();
  await run(app, "stage.tool.text");
  await click(app, 200, 100);
  expect(app.count("id:stage-text-input")).toBe(1);
  await app.clear("id:stage-text-input");
  await app.keyboard.press("escape");
  expect([look(app).order, look(app).undo]).toEqual([[], 0]);
  await run(app, "stage.tool.text");
  await sweep(app, [100, 100], [340, 180], { command: true });
  await app.clear("id:stage-text-input");
  await app.type("id:stage-text-input", "Wrapped");
  await app.keyboard.press("escape");
  const [id] = look(app).order;
  expect([boxOf(app, id).slice(0, 3), look(app).layers[id].text!.text, look(app).undo]).toEqual([[100, 100, 240], "Wrapped", 1]);
});

test("badges and the cue under the playhead are edited in place", async () => {
  const cues = [{ from: 0, to: 20, text: "First cue" }, { from: 20, to: 60, text: "Second cue" }];
  const app = await stageApp([
    { id: "tag", kind: "badge", name: "tag", from: 0, duration: 60, x: 60, y: 60, width: 120, height: 40, text: "New", fontSize: 20, color: "#ffffff", fill: "#cc2244", padding: 8 },
    { id: "subs", kind: "caption", name: "subs", from: 0, duration: 60, x: 200, y: 240, width: 240, height: 60, fontSize: 24, color: "#ffffff", cues },
  ]);
  await doubleClick(app, 120, 80);
  await app.clear("id:stage-text-input");
  await app.type("id:stage-text-input", "Sale");
  await app.keyboard.press("escape");
  await app.host.send("do", [{ type: "SEEK", frame: 30 }]);
  await doubleClick(app, 320, 270);
  expect(app.value("id:stage-text-input")).toBe("Second cue");
  await app.clear("id:stage-text-input");
  await app.type("id:stage-text-input", "Changed");
  await app.keyboard.press("escape");
  expect([look(app).layers.tag.text!.text, look(app).layers.subs.caption!.cues.map((cue) => cue.text), look(app).undo]).toEqual(["Sale", ["First cue", "Changed"], 2]);
});
