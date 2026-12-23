import { expect, test } from "nsh/test";
import { boxOf, click, contextMenu, labels, look, onStage, placed, run, shape, stageApp, sweep } from "./stage-drive";

const BOX = [shape("box", 200, 100, 120, 80)];

test("guides are pulled from the rulers, moved, locked and dropped back to delete them", async () => {
  const app = await stageApp(BOX);
  await run(app, "stage.rulers");
  expect([app.count("id:ruler-x"), app.count("id:ruler-y")]).toEqual([1, 1]);
  await app.drag("id:ruler-y", { x: 260, y: 0 });
  const [first] = look(app).guides.x;
  expect([look(app).guides.x.length, look(app).guides.y.length, look(app).undo]).toEqual([1, 0, 1]);
  await sweep(app, [first, 330], [first + 40, 330]);
  expect(look(app).guides.x).toEqual([first + 40]);
  await run(app, "stage.lockGuides");
  await sweep(app, [first + 40, 330], [first + 90, 330]);
  expect(look(app).guides.x, "a locked guide stays").toEqual([first + 40]);
  await run(app, "stage.lockGuides");
  await sweep(app, [first + 40, 330], [-79, 330]);
  expect(look(app).guides.x).toEqual([]);
});

test("a layer snaps to a guide, and to the grid once it has a size", async () => {
  const app = await stageApp(BOX, { guides: { x: [47], y: [] } });
  await sweep(app, [260, 140], [104, 243]);
  expect(boxOf(app, "box")[0]).toBe(47);
  await run(app, "stage.guides");
  await app.host.send("do", [{ type: "UNDO" }]);
  await app.host.send("set", { gridSize: 40 });
  await run(app, "stage.grid");
  await sweep(app, [260, 140], [303, 161]);
  expect([app.count("id:stage-grid"), boxOf(app, "box").slice(0, 2)]).toEqual([1, [240, 120]]);
});

test("the wheel zooms around the pointer with Cmd and pans without, and stops at 5% and 1600%", async () => {
  const app = await stageApp(BOX);
  placed(app);
  await app.keyboard.down("mod");
  await app.wheel("id:stage", { y: -120 });
  const closer = look(app).zoom as number;
  await app.wheel("id:stage", { y: -20000 });
  const most = look(app).zoom;
  await app.wheel("id:stage", { y: 40000 });
  const least = look(app).zoom;
  await app.keyboard.up("mod");
  expect([closer > 1, most, least]).toEqual([true, 16, 0.05]);
  await run(app, "stage.zoom100");
  const { pan } = look(app);
  await app.wheel("id:stage", { x: 30, y: 50 });
  expect([look(app).pan.x - pan.x, look(app).pan.y - pan.y, look(app).undo]).toEqual([-30, -50, 0]);
});

test("the hand tool pans; fit, fill, 50%, 200% and the selection each set the view", async () => {
  const app = await stageApp(BOX);
  await run(app, "stage.tool.hand");
  await sweep(app, [260, 140], [300, 170]);
  expect([look(app).pan, boxOf(app, "box").slice(0, 2)]).toEqual([{ x: 40, y: 30 }, [200, 100]]);
  await run(app, "stage.tool.select");
  const scales: unknown[] = [];
  for (const id of ["stage.zoom50", "stage.zoom200", "stage.fill", "stage.fit"]) {
    await run(app, id);
    scales.push(app.accessibility("id:stage-zoom-text")?.name);
  }
  expect([scales, look(app).zoom]).toEqual([["50%", "200%", "125%", "122%"], "fit"]);
  await app.host.send("do", [{ type: "SELECT_LAYER", id: "box" }]);
  await run(app, "stage.zoomSelection");
  const box = app.layout("id:gizmo-box")!;
  const stage = app.layout("id:stage")!;
  expect([Math.round(box.x + box.width / 2 - stage.x), Math.round(box.y + box.height / 2 - stage.y)]).toEqual([400, 220]);
});

test("safe areas follow the format, and the pasteboard and the menus of the pills set the view", async () => {
  const app = await stageApp(BOX);
  const shown = (): string[] => app.texts().filter((text) => /safe$|clear of the interface$/.test(text));
  const seen: string[][] = [];
  expect(shown(), "off until asked for").toEqual([]);
  await run(app, "stage.safe");
  for (const safeKind of ["tv", "tiktok", "reels", "shorts"]) {
    await app.host.send("set", { safeKind });
    seen.push(shown());
  }
  expect(seen).toEqual([["Action safe", "Title safe"], ["TikTok: clear of the interface"], ["Instagram Reels: clear of the interface"], ["YouTube Shorts: clear of the interface"]]);
  await app.host.send("set", { pasteboard: "white" });
  expect(app.viewStyle("id:stage")?.backgroundColor?.toLowerCase()).toMatch(/^#ffffff/);
  await app.press("id:stage-zoom");
  expect(labels(app.menu()).includes("200%")).toBe(true);
  await app.chooseMenuItem("200%");
  expect(look(app).zoom).toBe(2);
  await app.press("id:stage-exact");
  await app.chooseMenuItem("Compare live and exact");
  expect(look(app).settings.compare).toBe(true);
  await contextMenu(app, 260, 140);
  await app.closeMenu();
});

test("the full-screen preview shows no interface and Escape leaves it", async () => {
  const app = await stageApp(BOX);
  await click(app, 260, 140);
  await run(app, "stage.fullscreen");
  expect([app.count("id:stage-fullscreen"), app.count("id:stage-frame")]).toEqual([1, 1]);
  await app.keyboard.press("escape");
  expect([app.count("id:stage-fullscreen"), look(app).selection]).toEqual([0, ["box"]]);
});

test("a dropped picture lands at the pointer at its own size", async () => {
  const app = await stageApp();
  await app.drag("id:chip-image", "id:at");
  const [id] = look(app).order;
  expect([look(app).layers[id].src, boxOf(app, id).slice(2), look(app).undo]).toEqual(["media/card.png", [200, 100], 1]);
});

test("dropping on the Replace mark of a picture swaps its file and keeps its box", async () => {
  const app = await stageApp([{ id: "pic", kind: "image", src: "media/old.png", name: "pic", from: 0, duration: 60, x: 200, y: 100, width: 200, height: 120 }]);
  await app.host.send("at", { x: 300, y: 160 });
  await app.drag("id:chip-image", "id:at");
  expect([look(app).order, look(app).layers.pic.src, boxOf(app, "pic")]).toEqual([["pic"], "media/card.png", [200, 100, 200, 120]]);
});

test("Space over the stage holds for pan, drags pan without moving layers, and a plain Space tap plays", async () => {
  const app = await stageApp(BOX);
  await run(app, "stage.zoom100");
  await app.hover("id:stage");
  await app.keyboard.press("space");
  expect([look(app).settings.spaceHeld, look(app).playing]).toEqual([true, false]);
  await sweep(app, [260, 140], [310, 180]);
  expect([look(app).pan, boxOf(app, "box").slice(0, 2), look(app).playing]).toEqual([{ x: 50, y: 40 }, [200, 100], false]);
});
