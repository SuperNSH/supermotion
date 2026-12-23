import { expect, test } from "nsh/test";
import { boxOf, click, contextMenu, doubleClick, holding, labels, look, onStage, placed, point, run, shape, stageApp, sweep } from "./stage-drive";

const STACK = [shape("under", 100, 100, 120, 80), shape("over", 120, 110, 120, 80)];
const GROUPED = [shape("a", 10, 10, 60, 40, { parent: "g" }), shape("b", 100, 50, 60, 40, { parent: "g" }), { id: "g", kind: "group", name: "Card", from: 0, duration: 60, x: 60, y: 60, width: 200, height: 120 }, shape("free", 400, 60, 80, 80)];

test("repeated clicks walk down the layers under the pointer", async () => {
  const app = await stageApp(STACK);
  placed(app);
  await click(app, 160, 140);
  expect(look(app).selection).toEqual(["over"]);
  await click(app, 160, 140);
  expect(look(app).selection).toEqual(["under"]);
  await click(app, 160, 140);
  expect(look(app).selection, "the round starts again at the top").toEqual(["over"]);
  await click(app, 160, 140);
  await sweep(app, [160, 140], [180, 140], { command: true });
  expect([boxOf(app, "over")[0], boxOf(app, "under")[0]], "Cmd press takes the top layer again").toEqual([140, 100]);
});

test("a drag moves the layer that a repeated click reached, though another lies over it", async () => {
  const app = await stageApp(STACK);
  await click(app, 160, 140);
  await click(app, 160, 140);
  await sweep(app, [160, 140], [175, 140], { alt: true });
  expect([look(app).selection, boxOf(app, "over")[0], boxOf(app, "under")[0]]).toEqual([["under"], 120, 115]);
});

test("a click picks the group, Cmd-click its child, double click enters it and Escape leaves it", async () => {
  const app = await stageApp(GROUPED);
  await click(app, 90, 90);
  expect(look(app).selection).toEqual(["g"]);
  await holding(app, "mod", () => click(app, 90, 90));
  expect([look(app).selection, look(app).group]).toEqual([["a"], "g"]);
  await app.keyboard.press("escape");
  expect([look(app).selection, look(app).group]).toEqual([["g"], null]);
  await doubleClick(app, 90, 90);
  expect([look(app).group, look(app).selection, app.count("id:stage-breadcrumb")]).toEqual(["g", ["a"], 1]);
  expect(app.accessibility("id:crumb-g")?.name).toBe("Card");
  await click(app, 190, 130);
  expect(look(app).selection, "inside a group a click picks its layers").toEqual(["b"]);
  await app.press("text:Stage");
  expect([look(app).group, app.count("id:stage-breadcrumb")]).toEqual([null, 0]);
});

test("a marquee takes what it touches, or only what it encloses, and Shift adds to the selection", async () => {
  const app = await stageApp([shape("left", 60, 200, 80, 60), shape("right", 200, 200, 80, 60), shape("far", 500, 200, 60, 60)]);
  await app.press("id:stage", { position: onStage(20, 180) });
  await sweep(app, [40, 180], [240, 280]);
  expect(look(app).selection).toEqual(["left", "right"]);
  await run(app, "stage.enclose");
  await sweep(app, [40, 180], [240, 280]);
  expect(look(app).selection).toEqual(["left"]);
  await sweep(app, [480, 180], [600, 280], { shift: true });
  expect(look(app).selection).toEqual(["left", "far"]);
  expect([look(app).undo, app.count("id:stage-marquee")]).toEqual([0, 0]);
});

test("select all, invert and deselect stay inside the entered group", async () => {
  const app = await stageApp(GROUPED);
  await run(app, "stage.selectAll");
  expect(look(app).selection).toEqual(["g", "free"]);
  await app.host.send("do", [{ type: "SELECT_LAYER", id: "g" }]);
  await run(app, "stage.invert");
  expect(look(app).selection).toEqual(["free"]);
  await app.host.send("do", [{ type: "SELECT_LAYER", id: "g" }]);
  await run(app, "stage.enterGroup");
  await run(app, "stage.selectAll");
  expect(look(app).selection).toEqual(["a", "b"]);
  await run(app, "stage.deselect");
  expect(look(app).selection).toEqual([]);
});

test("the pointer outlines and names the layer under it, and nothing while it is selected", async () => {
  const app = await stageApp(STACK);
  await point(app, 230, 180);
  expect(app.accessibility("id:stage-hover-name")?.name).toBe("over");
  await click(app, 230, 180);
  await point(app, 231, 180);
  expect(app.count("id:stage-hover-name")).toBe(0);
});

test("the pointer still finds a layer after the panels around the stage moved it", async () => {
  const app = await stageApp(STACK);
  await click(app, 230, 180);
  await click(app, 5, 5);
  await app.host.send("lead", 60);
  await point(app, 230, 180);
  expect(app.accessibility("id:stage-hover-name")?.name).toBe("over");
});

test("the layer menu edits the layer under the pointer and lists the ones beneath; the empty stage has its own", async () => {
  const app = await stageApp(STACK);
  await contextMenu(app, 160, 140);
  const open = labels(app.menu());
  expect([look(app).selection, open.includes("Duplicate"), open.includes("Select layer below > under"), open.includes("Flip > Flip horizontally")]).toEqual([["over"], true, true, true]);
  await app.chooseMenuItem("Duplicate");
  expect(look(app).order.length).toBe(3);
  await contextMenu(app, 500, 300);
  expect([look(app).selection, labels(app.menu()).includes("Add here > Text"), labels(app.menu()).includes("Rulers")]).toEqual([[], true, true]);
  await app.chooseMenuItem("Rulers");
  expect([app.count("id:ruler-x"), app.count("id:ruler-y")]).toEqual([1, 1]);
});

test("a locked layer is picked but never moved, resized or nudged", async () => {
  const app = await stageApp([shape("fixed", 100, 100, 120, 80, { locked: true })]);
  await click(app, 160, 140);
  await sweep(app, [160, 140], [220, 180]);
  await run(app, "stage.nudge.right");
  await run(app, "stage.flipHorizontal");
  expect([look(app).selection, boxOf(app, "fixed"), look(app).undo, app.count("id:locked-fixed"), app.count("id:handle-fixed-se")]).toEqual([["fixed"], [100, 100, 120, 80], 0, 1, 0]);
});
