import { expect, test } from "nsh/test";
import { boxOf, click, look, run, shape, stageApp, sweep } from "./stage-drive";

const ONE = [shape("box", 103, 97, 120, 80)];
test("a drag is one undo step, shows its position beside the pointer, and Escape puts everything back", async () => {
  const app = await stageApp(ONE);
  await sweep(app, [160, 130], [200, 150], { command: true, hold: true });
  expect([boxOf(app, "box"), app.accessibility("id:stage-readout-text")?.name, look(app).undo]).toEqual([[143, 117, 120, 80], "X 143  Y 117", 1]);
  expect(app.layout("id:stage-readout")!.width, "the whole readout is on one line").toBeGreaterThan(60);
  await app.keyboard.press("escape");
  expect([boxOf(app, "box"), look(app).undo, look(app).selection, app.count("id:stage-readout")]).toEqual([[103, 97, 120, 80], 0, ["box"], 0]);
  await sweep(app, [160, 130], [200, 150], { command: true });
  expect([boxOf(app, "box"), look(app).undo]).toEqual([[143, 117, 120, 80], 1]);
});

test("Alt resizes from the centre, Shift keeps a shape's ratio, and an image keeps its own", async () => {
  const app = await stageApp([shape("box", 200, 100, 120, 80), { id: "pic", kind: "image", src: "media/card.png", name: "pic", from: 0, duration: 60, x: 400, y: 200, width: 100, height: 50 }]);
  await click(app, 260, 140);
  await sweep(app, [320, 180], [340, 190], { command: true, alt: true });
  expect(boxOf(app, "box")).toEqual([180, 90, 160, 100]);
  await sweep(app, [340, 190], [420, 190], { command: true, shift: true });
  const [x, y, width, height] = boxOf(app, "box");
  expect([x, y, Math.round((width / height) * 100)]).toEqual([180, 90, 160]);
  await click(app, 450, 225);
  await sweep(app, [500, 250], [560, 250], { command: true });
  const pic = boxOf(app, "pic");
  expect([Math.round((pic[2] / pic[3]) * 100), pic[2] > 100]).toEqual([200, true]);
});

test("a corner dot rounds a rectangle and its readout names the radius", async () => {
  const app = await stageApp([shape("box", 200, 100, 200, 120, { radius: 0 })]);
  await click(app, 300, 160);
  await app.dragAndHold("id:radius-box-nw", { x: 20, y: 20 });
  expect(app.accessibility("id:stage-readout-text")?.name).toMatch(/^Radius \d+/);
  await app.drop();
  expect([look(app).layers.box.box!.radius > 10, look(app).undo]).toEqual([true, 1]);
});

test("smart guides and distances are drawn while a layer snaps; Cmd and the toggle switch that off", async () => {
  const app = await stageApp([shape("a", 100, 100, 100, 60), shape("b", 300, 220, 100, 60)]);
  await sweep(app, [350, 250], [352, 133], { hold: true });
  expect([boxOf(app, "b").slice(0, 2), app.count("id:snap-guide") > 0]).toEqual([[302, 100], true]);
  await app.drop();
  expect(app.count("id:snap-guide")).toBe(0);
  await app.host.send("do", [{ type: "UNDO" }]);
  await sweep(app, [350, 250], [352, 133], { command: true });
  expect(boxOf(app, "b").slice(0, 2)).toEqual([302, 103]);
  await app.host.send("do", [{ type: "UNDO" }]);
  await run(app, "stage.snapping");
  await sweep(app, [350, 250], [352, 133]);
  expect(boxOf(app, "b").slice(0, 2)).toEqual([302, 103]);
});

test("the shape tool drags out a size, Shift makes it square and Alt grows it from the press", async () => {
  const app = await stageApp();
  await run(app, "stage.tool.shape");
  await sweep(app, [100, 100], [220, 160], { command: true, hold: true });
  expect([app.count("id:stage-drawing"), app.accessibility("id:stage-readout-text")?.name]).toEqual([1, "120 × 60"]);
  await app.drop();
  const [first] = look(app).order;
  expect([boxOf(app, first), look(app).tool, look(app).undo]).toEqual([[100, 100, 120, 60], "select", 1]);
  await run(app, "stage.tool.shape");
  await sweep(app, [300, 100], [380, 130], { command: true, shift: true });
  const second = look(app).selection[0];
  expect(boxOf(app, second)).toEqual([300, 100, 80, 80]);
  await run(app, "stage.tool.badge");
  await sweep(app, [300, 260], [350, 280], { command: true, alt: true });
  expect([boxOf(app, look(app).selection[0]), look(app).layers[look(app).selection[0]].kind]).toEqual([[250, 240, 100, 40], "badge"]);
});

test("arrow keys nudge the selection by 1 and by 10, in one undo step each", async () => {
  const app = await stageApp(ONE);
  await click(app, 160, 130);
  await run(app, "stage.nudge.right");
  await run(app, "stage.nudge.down.big");
  expect([boxOf(app, "box").slice(0, 2), look(app).undo]).toEqual([[104, 107], 2]);
});

test("the mask handles move, resize and feather the mask; crop moves the picture inside its box", async () => {
  const app = await stageApp([shape("box", 200, 100, 200, 100), { id: "pic", kind: "image", src: "media/card.png", fit: "cover", name: "pic", from: 0, duration: 60, x: 440, y: 100, width: 100, height: 100 }]);
  await click(app, 300, 150);
  await run(app, "stage.mask");
  expect([app.count("id:gizmo-mask"), app.count("id:stage-mode"), look(app).undo]).toEqual([1, 1, 0]);
  await app.press("id:stage-mode-done");
  expect([look(app).layers.box.mask ?? null, look(app).undo], "opening and closing the mode is no edit").toEqual([null, 0]);
  await run(app, "stage.mask");
  await sweep(app, [400, 200], [300, 200], { command: true });
  expect(look(app).layers.box.mask).toMatchObject({ x: 0, y: 0, width: 0.5, height: 1 });
  await app.drag("id:mask-feather", { x: 20, y: 0 });
  expect(look(app).layers.box.mask!.feather > 0).toBe(true);
  await app.press("id:stage-mode-done");
  expect([app.count("id:gizmo-mask"), app.count("id:stage-mode")]).toEqual([0, 0]);
  await click(app, 490, 150);
  await run(app, "stage.crop");
  await sweep(app, [540, 150], [500, 150], { command: true });
  expect(look(app).layers.pic.mask).toMatchObject({ x: 0, width: 0.6 });
  const steps = look(app).undo;
  await sweep(app, [470, 150], [450, 150], { command: true });
  expect([boxOf(app, "pic"), look(app).undo], "the picture moves under a window that stays").toEqual([[420, 100, 100, 100], steps + 1]);
  expect(look(app).layers.pic.mask).toMatchObject({ x: 0.2, width: 0.6 });
  await app.keyboard.press("escape");
  expect([look(app).settings.mode, look(app).selection]).toEqual([null, ["pic"]]);
});

test("the dots of a motion path are its keyframes and dragging one moves that keyframe only", async () => {
  const keyframes = { x: [{ frame: 0, value: 100, easing: "linear" }, { frame: 40, value: 300, easing: "linear" }], y: [{ frame: 0, value: 100, easing: "linear" }, { frame: 40, value: 200, easing: "linear" }] };
  const app = await stageApp([shape("box", 100, 100, 60, 40, { keyframes })]);
  await click(app, 130, 120);
  expect([app.count("id:motion-path"), app.count("id:motion-dot-0"), app.count("id:motion-dot-40")]).toEqual([1, 1, 1]);
  await app.drag("id:motion-dot-40", { x: 30, y: -20 });
  const moved = look(app).layers.box.keyframes;
  expect([moved.x.map((key) => key.value), moved.y.map((key) => key.value), look(app).undo]).toEqual([[100, 330], [100, 180], 1]);
});

const PICTURE = { id: "pic", kind: "image", src: "media/card.png", fit: "cover", name: "pic", from: 0, duration: 60, x: 440, y: 100, width: 100, height: 100 };

test("a crop frames a measured picture: the handles open the box over it and a drag pans it, without a mask", async () => {
  const app = await stageApp([PICTURE]);
  await app.host.send("measured", { src: "media/card.png", width: 200, height: 100 });
  await click(app, 490, 150);
  await run(app, "stage.crop");
  expect([look(app).layers.pic.mask, app.count("id:gizmo-picture"), app.count("id:gizmo-mask")]).toEqual([null, 1, 1]);
  await sweep(app, [540, 150], [500, 150], { command: true });
  expect([boxOf(app, "pic"), look(app).layers.pic.framing, look(app).layers.pic.mask, look(app).undo]).toEqual([[440, 100, 60, 100], { x: 0.35714, y: 0.5, zoom: 1 }, null, 1]);
  await sweep(app, [470, 150], [450, 150], { command: true });
  expect([boxOf(app, "pic"), look(app).layers.pic.framing, look(app).undo]).toEqual([[440, 100, 60, 100], { x: 0.5, y: 0.5, zoom: 1 }, 2]);
  await sweep(app, [500, 150], [620, 150], { command: true });
  expect([boxOf(app, "pic"), look(app).layers.pic.framing], "the box stops at the picture's edge").toEqual([[440, 100, 130, 100], { x: 1, y: 0.5, zoom: 1 }]);
  await app.host.send("do", [{ type: "UNDO" }, { type: "UNDO" }, { type: "UNDO" }]);
  expect([boxOf(app, "pic"), look(app).layers.pic.framing]).toEqual([[440, 100, 100, 100], { x: 0.5, y: 0.5, zoom: 1 }]);
});

test("a corner dot with Alt rounds that corner alone, and one that is apart stays apart", async () => {
  const app = await stageApp([shape("box", 200, 100, 200, 120, { radius: 0 })]);
  await click(app, 300, 160);
  const dot = async (corner: string, x: number, y: number, alt: boolean): Promise<void> => {
    if (alt) await app.keyboard.down("alt");
    await app.drag(`id:radius-box-${corner}`, { x, y });
    if (alt) await app.keyboard.up("alt");
  };
  await dot("ne", -20, 20, true);
  const { radius, corners } = look(app).layers.box.box!;
  expect([radius, Object.keys(corners ?? {}), corners!.topRight! > 10, look(app).undo]).toEqual([0, ["topRight"], true, 1]);
  await dot("sw", 20, -20, false);
  expect([look(app).layers.box.box!.radius, Object.keys(look(app).layers.box.box!.corners ?? {}).sort()]).toEqual([0, ["bottomLeft", "topRight"]]);
});

test("the rotate handle turns a layer about its saved anchor", async () => {
  const app = await stageApp([shape("box", 200, 120, 200, 100, { anchor: { x: 0, y: 1 } })]);
  await click(app, 300, 170);
  const { x: left, y: top, width: across, height: down } = app.layout("id:anchor-box")!;
  const stage = app.layout("id:stage")!;
  expect([Math.round(left + across / 2 - stage.x), Math.round(top + down / 2 - stage.y)]).toEqual([280, 260]);
  await app.drag("id:rotate-box", { x: 120, y: 60 });
  expect([look(app).layers.box.rotation !== 0, boxOf(app, "box").slice(0, 2)]).toEqual([true, [200, 120]]);
});
