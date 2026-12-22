import { expect, test, type App } from "nsh/test";

import { shape, stageApp } from "./stage-drive";

const RED = { color: "#ff0000", x: -4, y: 0, blur: 0 };
const BLUE = { color: "#0000ff", x: 0, y: 6, blur: 3 };
const radii = (app: App, id: string): number[] => (app.viewStyle(id)?.cornerRadii ?? []).map(Math.round);
const shadows = (app: App, id: string) => (app.viewStyle(id)?.boxShadow ?? []).map(({ x, y, blur, inset }) => [x, y, blur, inset]);

test("a box on the stage has its own corners, and its shadows as one list with the inner ones", async () => {
  const app = await stageApp([shape("box", 40, 40, 200, 100, { radius: 10, corners: { topLeft: 40, bottomRight: 0 }, shadows: [BLUE, { ...RED, inset: true }] })]);
  expect(radii(app, "id:shape-box")).toEqual([40, 10, 0, 10]);
  expect(shadows(app, "id:shape-box")).toEqual([[0, 6, 3, false], [-4, 0, 0, true]]);
});

test("a corner's keyframes round that corner alone", async () => {
  const keyframes = { radiusTopRight: [{ frame: 0, value: 0, easing: "linear" }, { frame: 20, value: 40, easing: "linear" }] };
  const app = await stageApp([shape("box", 40, 40, 200, 100, { radius: 10, keyframes })]);
  await app.host.send("do", [{ type: "SEEK", frame: 10 }]);
  expect(radii(app, "id:shape-box")).toEqual([10, 20, 10, 10]);
});

test("an inner shadow of a picture lies over it, and the others around it", async () => {
  const app = await stageApp([shape("pic", 40, 40, 200, 100, { kind: "image", shape: undefined, fill: undefined, src: "media/card.png", shadows: [BLUE, { ...RED, inset: true }] })]);
  expect([shadows(app, "id:overlay-image-pic"), shadows(app, "id:overlay-inset-pic")]).toEqual([[[0, 6, 3, false]], [[-4, 0, 0, true]]]);
});

test("what casts as a whole gets one view for each shadow, and a single one of a star stays on the shape", async () => {
  const group = [shape("dot", 0, 0, 40, 40, { parent: "g" }), shape("g", 40, 40, 80, 80, { kind: "group", shape: undefined, fill: undefined, shadows: [RED, BLUE] })];
  const app = await stageApp([...group, shape("star", 200, 40, 80, 80, { shape: "star", shadows: [RED, BLUE] }), shape("plain", 300, 40, 80, 80, { shape: "star", shadow: RED })]);
  expect(["g-1", "g-2", "g-3", "star-1", "star-2", "plain-1"].map((id) => app.count(`id:overlay-drop-${id}`))).toEqual([1, 1, 0, 1, 1, 0]);
  const [outer, inner] = [app.layout("id:overlay-drop-g-2")!, app.layout("id:overlay-g")!];
  expect([outer.x, outer.y, outer.width, outer.height]).toEqual([inner.x, inner.y, inner.width, inner.height]);
});
