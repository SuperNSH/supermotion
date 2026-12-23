import { expect, test } from "nsh/test";
import { arrowPath, boundsOf, gripCursor, heldInView, gripPoint, hitTestLayer, hitsAt, HANDLES, quadOf, rotatePoint, rotationFor, stageLayer, stageLayers, stagePlacement, starPath, targetsAt, trianglePath, wheelZoom, withinArea, zoomTo, type Handle, type Point, type StageLayer } from "../../../../tsx/native-studio-stage.tsx";
import { applyResize, isUpright, keepsRatio, moveMany, resizeLayer, resizeMany, rotateMany, transformStart, type TransformStart } from "../../../../tsx/native-studio-stage-transform.ts";
import { snapEdges, snapMove, snapPoint, type SnapScene } from "../../../../tsx/native-studio-stage-snap.ts";
import { momentOf, placedAt } from "../../../../tsx/native-studio-stage-geometry.ts";
import { applyAffine, defaultLayer, selectionBounds, TRANSITION_KINDS, type LayerPlace, type StudioLayer, type StudioTransition } from "../../../../tsx/native-studio-state.ts";

const COMP = { width: 320, height: 180 };
const near = (a: number, b: number, tolerance = 0.02): boolean => Math.abs(a - b) <= tolerance;
const close = (point: Point, x: number, y: number, tolerance = 0.02): boolean => near(point.x, x, tolerance) && near(point.y, y, tolerance);
const free = { keep: false, centre: false };
const kept = { keep: true, centre: false };

function rect(id: string, fields: Partial<StudioLayer> = {}): StudioLayer {
  return { ...defaultLayer("shape", "rect", 30), id, name: id, from: 0, duration: 60, x: 100, y: 50, width: 80, height: 40, ...fields };
}
function group(id: string, fields: Partial<StudioLayer> = {}): StudioLayer {
  return { ...defaultLayer("group", "rect", 30), id, name: id, from: 0, duration: 60, x: 0, y: 0, width: COMP.width, height: COMP.height, ...fields };
}
function staged(layers: StudioLayer[], id: string): StageLayer {
  const item = stageLayer(layers, layers.find((layer) => layer.id === id) as StudioLayer, 0, COMP);
  if (item === null) throw new Error(`${id} is not on the stage`);
  return item;
}
function placed(layers: StudioLayer[], places: LayerPlace[]): StudioLayer[] {
  return layers.map((layer) => ({ ...layer, ...places.find((place) => place.id === layer.id) }));
}
const startOf = (layers: StudioLayer[], id: string): TransformStart => transformStart(layers, staged(layers, id), 0);
const at = (item: StageLayer, handle: Handle): Point => gripPoint(item.matrix, item.placed.width, item.placed.height, handle, 1);
const OPPOSITE: Record<Handle, Handle> = { nw: "se", n: "s", ne: "sw", e: "w", se: "nw", s: "n", sw: "ne", w: "e" };

test("wheel zoom keeps the composition point under the pointer, starts from the fitted scale and clamps", () => {
  const box = { width: 1000, height: 600 };
  const pan = { x: 0, y: 0 };
  const fit = stagePlacement("fit", pan, COMP, box);
  expect(near(fit.scale, 3.125, 1e-6) && near(fit.top, 18.75, 1e-6)).toBe(true);
  const point = { x: 700, y: 300 };
  const under = (zoom: "fit" | number, at: { x: number; y: number }): string => {
    const placed = stagePlacement(zoom, at, COMP, box);
    return `${((point.x - placed.left) / placed.scale).toFixed(4)},${((point.y - placed.top) / placed.scale).toFixed(4)}`;
  };
  const before = under("fit", pan);
  const zoomed = wheelZoom("fit", pan, point, box, COMP, -200);
  expect(near(zoomed.zoom as number, 3.125 * Math.exp(0.2), 1e-9)).toBe(true);
  expect(under(zoomed.zoom, zoomed.pan)).toBe(before);
  const out = wheelZoom(zoomed.zoom, zoomed.pan, point, box, COMP, 500);
  expect(near(out.zoom as number, 3.125 * Math.exp(-0.3), 1e-9)).toBe(true);
  expect(under(out.zoom, out.pan)).toBe(before);
  expect(wheelZoom(16, pan, point, box, COMP, -900).zoom).toBe(16);
  expect(near(wheelZoom(0.05, pan, point, box, COMP, 900).zoom as number, 0.05, 1e-9)).toBe(true);
  expect(wheelZoom("fit", pan, point, box, null, -200)).toEqual({ zoom: "fit", pan });
  const panned = stagePlacement(1, { x: 30, y: -10 }, COMP, box);
  expect([near(panned.left, 370), near(panned.top, 200)]).toEqual([true, true]);
});

test("applyResize anchors the opposite edge, keeps the aspect ratio with shift and never shrinks below a pixel", () => {
  const box = { left: 10, top: 20, right: 110, bottom: 70 };
  expect(applyResize(box, "se", 20, -10, free)).toEqual({ left: 10, top: 20, right: 130, bottom: 60 });
  expect(applyResize(box, "nw", 20, -10, free)).toEqual({ left: 30, top: 10, right: 110, bottom: 70 });
  expect(applyResize(box, "ne", 20, 10, free)).toEqual({ left: 10, top: 30, right: 130, bottom: 70 });
  expect(applyResize(box, "sw", -20, 10, free)).toEqual({ left: -10, top: 20, right: 110, bottom: 80 });
  expect(applyResize(box, "n", 0, 100, free)).toEqual({ left: 10, top: 69, right: 110, bottom: 70 });
  expect(applyResize(box, "w", 500, 0, free)).toEqual({ left: 109, top: 20, right: 110, bottom: 70 });
  expect(applyResize(box, "se", 50, 0, kept)).toEqual({ left: 10, top: 20, right: 160, bottom: 95 });
  expect(applyResize(box, "nw", 10, -20, kept)).toEqual({ left: -30, top: 0, right: 110, bottom: 70 });
  expect(applyResize(box, "e", -50, 0, kept)).toEqual({ left: 10, top: 32.5, right: 60, bottom: 57.5 });
  expect(applyResize(box, "s", 0, 25, kept)).toEqual({ left: -15, top: 20, right: 135, bottom: 95 });
  expect(applyResize(box, "se", 10, 5, { keep: false, centre: true })).toEqual({ left: 0, top: 15, right: 120, bottom: 75 });
  expect(applyResize(box, "e", 10, 99, { keep: false, centre: true })).toEqual({ left: 0, top: 20, right: 120, bottom: 70 });
});

test("rotationFor reads degrees clockwise from the top, and shapes are drawn from their own fields", () => {
  const centre = { x: 100, y: 100 };
  expect([
    rotationFor(centre, { x: 100, y: 50 }), rotationFor(centre, { x: 150, y: 100 }), rotationFor(centre, { x: 100, y: 150 }), rotationFor(centre, { x: 50, y: 100 }), rotationFor(centre, { x: 100, y: 0 }),
  ]).toEqual([0, 90, 180, 270, 0]);
  expect(arrowPath(100, 40, 24, 30)).toBe("M 0 20.00 L 100.00 20.00 M 79.22 8.00 L 100.00 20.00 L 79.22 32.00");
  expect(trianglePath(100, 50)).toBe("M 50 0 L 100 50 L 0 50 Z");
  expect(starPath(100, 100, 5, 0.45)).toBe(
    "M 50.00 0.00 L 63.23 31.80 L 97.55 34.55 L 71.40 56.95 L 79.39 90.45 L 50.00 72.50 L 20.61 90.45 L 28.60 56.95 L 2.45 34.55 L 36.77 31.80 Z",
  );
  expect(starPath(100, 50, 5, 0.45)).toBe(
    "M 50.00 0.00 L 56.61 15.90 L 73.78 17.27 L 60.70 28.48 L 64.69 45.23 L 50.00 36.25 L 35.31 45.23 L 39.30 28.48 L 26.22 17.27 L 43.39 15.90 Z",
  );
});

test("rotatePoint turns a point about a centre clockwise", () => {
  const centre = { x: 100, y: 100 };
  const turned = rotatePoint({ x: 110, y: 100 }, centre, 90);
  expect([close(turned, 100, 110), close(rotatePoint(turned, centre, -90), 110, 100), close(rotatePoint({ x: 110, y: 100 }, centre, 0), 110, 100)]).toEqual([true, true, true]);
  const tilted = rotatePoint({ x: 150, y: 80 }, centre, -30);
  expect(close(rotatePoint(tilted, centre, 30), 150, 80)).toBe(true);
});

test("every handle keeps the opposite point still and follows the pointer, whatever the turn, flip or parent", () => {
  const cases: [string, StudioLayer[]][] = [
    ["plain", [rect("a")]],
    ["turned", [rect("a", { rotation: 30 })]],
    ["flipped", [rect("a", { scaleX: -1 })]],
    ["flipped and turned", [rect("a", { scaleX: -1, scaleY: 1.5, rotation: 70 })]],
    ["in a turned group", [rect("a", { parent: "g", rotation: 15 }), group("g", { rotation: 40, scale: 0.5 })]],
    ["in a mirrored group", [rect("a", { parent: "g", rotation: 15 }), group("g", { scaleX: -1, rotation: 20 })]],
  ];
  const wrong: string[] = [];
  for (const [name, layers] of cases) {
    for (const handle of HANDLES) {
      const before = staged(layers, "a");
      const from = at(before, handle);
      const centre = applyAffine(before.matrix, before.placed.width / 2, before.placed.height / 2);
      const pull = { x: (from.x - centre.x) * 0.3, y: (from.y - centre.y) * 0.3 };
      const after = staged(placed(layers, [resizeLayer(startOf(layers, "a"), handle, pull.x, pull.y, free)]), "a");
      const still = at(before, OPPOSITE[handle]);
      if (!close(at(after, OPPOSITE[handle]), still.x, still.y)) wrong.push(`${name} ${handle} moved its anchor`);
      if (!close(at(after, handle), from.x + pull.x, from.y + pull.y)) wrong.push(`${name} ${handle} left the pointer`);
    }
  }
  expect(wrong).toEqual([]);
});

test("moving and turning follow the pointer inside turned, scaled and mirrored groups", () => {
  for (const parent of [group("g", { rotation: 40, scale: 0.5 }), group("g", { scaleX: -1, rotation: 20 })]) {
    const layers = [rect("a", { parent: "g", rotation: 10 }), parent];
    const before = staged(layers, "a");
    const moved = staged(placed(layers, moveMany([startOf(layers, "a")], 24, -9)), "a");
    expect(close(at(moved, "nw"), at(before, "nw").x + 24, at(before, "nw").y - 9)).toBe(true);
    const centre = applyAffine(before.matrix, 40, 20);
    const spun = staged(placed(layers, rotateMany([startOf(layers, "a")], centre, 35)), "a");
    const wanted = rotatePoint(at(before, "ne"), centre, 35);
    expect(close(at(spun, "ne"), wanted.x, wanted.y)).toBe(true);
  }
});

test("several layers resize and turn as one block", () => {
  const layers = [rect("a", { x: 20, y: 20 }), rect("b", { x: 140, y: 100, rotation: 90 })];
  const starts = ["a", "b"].map((id) => startOf(layers, id));
  const union = selectionBounds(["a", "b"].map((id) => boundsOf(staged(layers, id))));
  if (union === null) throw new Error("no union");
  const grown = placed(layers, resizeMany(starts, union, "se", (union.right - union.left) * 0.5, (union.bottom - union.top) * 0.5, kept));
  const after = selectionBounds(["a", "b"].map((id) => boundsOf(staged(grown, id))));
  expect([near(after!.left, union.left), near(after!.top, union.top), near(after!.right, union.left + (union.right - union.left) * 1.5), near(after!.bottom, union.top + (union.bottom - union.top) * 1.5)]).toEqual([true, true, true, true]);
  const pivot = { x: 160, y: 90 };
  const turned = placed(layers, rotateMany(starts, pivot, 90));
  for (const id of ["a", "b"]) {
    const wanted = rotatePoint(at(staged(layers, id), "nw"), pivot, 90);
    expect(close(at(staged(turned, id), "nw"), wanted.x, wanted.y)).toBe(true);
  }
});

test("pictures keep their ratio unless Shift is held, shapes keep it only with Shift, and text scales from its corners", () => {
  expect([keepsRatio("image", "se", false), keepsRatio("video", "e", false), keepsRatio("image", "se", true)]).toEqual([true, true, false]);
  expect([keepsRatio("shape", "se", false), keepsRatio("shape", "se", true)]).toEqual([false, true]);
  expect([keepsRatio("text", "se", false), keepsRatio("text", "e", false)]).toEqual([true, false]);
  expect([isUpright([1, 0, 0, 1, 0, 0]), isUpright([0, 1, -1, 0, 0, 0]), isUpright([0.7, 0.7, -0.7, 0.7, 0, 0])]).toEqual([true, true, false]);
});

test("a turned layer is hit in its drawn box, a mask hides what it cuts, and a group answers for its children", () => {
  const turned = rect("a", { x: -20, y: 40, width: 240, height: 120, rotation: 90 });
  const hit = (layer: StudioLayer, point: Point): string | null => hitTestLayer([layer], 0, COMP, point)?.id ?? null;
  expect([hit(turned, { x: 200, y: 100 }), hit(turned, { x: 30, y: 100 }), hit(turned, { x: 100, y: 200 }), hit(turned, { x: 150, y: 100 })]).toEqual([null, null, "a", "a"]);
  const mask = { shape: "ellipse" as const, x: 0, y: 0, width: 1, height: 1, radius: 0, feather: 0, invert: false };
  expect([hit(rect("m", { mask }), { x: 101, y: 51 }), hit(rect("m", { mask }), { x: 140, y: 70 }), hit(rect("m", { mask: { ...mask, invert: true } }), { x: 140, y: 70 })]).toEqual([null, "m", null]);
  const layers = [rect("under", { x: 90, y: 40, width: 120, height: 80 }), rect("a", { parent: "g" }), rect("b", { parent: "g", x: 110 }), group("g")];
  const drawn = stageLayers(layers, 0, COMP);
  const point = { x: 130, y: 70 };
  expect(hitsAt(drawn, point).map((item) => item.layer.id)).toEqual(["b", "a", "under"]);
  expect([targetsAt(drawn, point, null), targetsAt(drawn, point, "g")]).toEqual([["g", "under"], ["b", "a", "under"]]);
});

test("a marquee takes what it touches or only what it encloses, by the drawn outline", () => {
  const drawn = stageLayers([rect("a", { x: 10, y: 10 }), rect("turned", { x: 100, y: 60, width: 100, height: 10, rotation: 45 })], 0, COMP);
  expect(withinArea(drawn, { left: 0, top: 0, right: 50, bottom: 60 }, null, false)).toEqual(["a"]);
  expect(withinArea(drawn, { left: 0, top: 0, right: 50, bottom: 60 }, null, true)).toEqual([]);
  expect(withinArea(drawn, { left: 0, top: 0, right: 100, bottom: 60 }, null, true)).toEqual(["a"]);
  expect(withinArea(drawn, { left: 170, top: 30, right: 185, bottom: 45 }, null, false)).toEqual([]);
});

test("the outline of a layer that a parent shears is a sheared box on the same corners", () => {
  const layers = [rect("a", { parent: "g", rotation: 30 }), group("g", { scaleX: 2 })];
  const item = staged(layers, "a");
  const quad = quadOf(item.matrix, 80, 40);
  const turn = (quad.rotation * Math.PI) / 180;
  const lean = Math.tan((quad.skew * Math.PI) / 180);
  const corner = (x: number, y: number): Point => {
    const [sx, sy] = [x * quad.width + lean * y * quad.height, y * quad.height];
    return { x: quad.centre.x + sx * Math.cos(turn) - sy * Math.sin(turn), y: quad.centre.y + sx * Math.sin(turn) + sy * Math.cos(turn) };
  };
  for (const [handle, x, y] of [["nw", -0.5, -0.5], ["ne", 0.5, -0.5], ["se", 0.5, 0.5], ["sw", -0.5, 0.5]] as const) {
    const wanted = at(item, handle);
    expect(close(corner(x, y), wanted.x, wanted.y)).toBe(true);
  }
});

test("the resize cursor turns with the layer", () => {
  const cursor = (rotation: number, handle: Handle): string => {
    const item = staged([rect("a", { rotation })], "a");
    return gripCursor(item.matrix, 80, 40, handle);
  };
  expect([cursor(0, "e"), cursor(90, "e"), cursor(0, "se"), cursor(90, "se"), cursor(45, "e")]).toEqual(["ew-resize", "ns-resize", "nwse-resize", "nesw-resize", "nwse-resize"]);
});

test("zoom to the selection centres it with a margin", () => {
  const box = { width: 1000, height: 600 };
  const view = zoomTo({ left: 100, top: 50, right: 180, bottom: 90 }, box, COMP, 40);
  const { left, top, scale } = stagePlacement(view.zoom, view.pan, COMP, box);
  expect([near(scale, 11.5), near(left + 140 * scale, 500), near(top + 70 * scale, 300)]).toEqual([true, true, true]);
});

const EMPTY: SnapScene = { comp: COMP, boxes: [], guides: { x: [], y: [] }, grid: null };
const box = (left: number, top: number, width: number, height: number) => ({ left, top, right: left + width, bottom: top + height });

test("a moving box snaps to the nearest stage line, third, guide or layer edge and says which", () => {
  const boxes = [box(100, 50, 80, 40)];
  const snap = snapMove(box(63, 70, 200, 20), { ...EMPTY, boxes }, 6);
  expect([snap.dx, snap.dy, snap.lines.filter((line) => line.vertical).map((line) => line.at), snap.lines.filter((line) => !line.vertical).map((line) => line.at)]).toEqual([-3, 0, [160], [70, 90]]);
  const third = snapMove(box(104, 20, 11, 11), EMPTY, 6);
  expect([near(104 + third.dx, 320 / 3), third.lines.some((line) => line.kind === "third")]).toEqual([true, true]);
  const guide = snapMove(box(40, 20, 11, 11), { ...EMPTY, guides: { x: [37], y: [] } }, 6);
  expect([guide.dx, guide.lines[0]?.kind]).toEqual([-3, "guide"]);
  expect(snapMove(box(30, 30, 11, 11), EMPTY, 0)).toEqual({ dx: 0, dy: 0, lines: [], labels: [] });
  expect(snapMove(box(43, 33, 11, 11), { ...EMPTY, grid: 20 }, 6)).toMatchObject({ dx: -3 });
});

test("a box between two others snaps to equal gaps, and one after a row continues its gap, both labelled", () => {
  const boxes = [box(20, 40, 30, 30), box(200, 40, 40, 30)];
  const middle = snapMove(box(102, 41, 41, 30), { ...EMPTY, boxes }, 6);
  expect(near(102 + middle.dx - 50, 200 - (102 + middle.dx + 41), 0.51)).toBe(true);
  expect(middle.labels.length).toBe(2);
  expect(new Set(middle.labels.map((label) => label.text)).size).toBe(1);
  const row = snapMove(box(133, 41, 17, 30), { ...EMPTY, boxes: [box(10, 40, 30, 30), box(70, 40, 30, 30)] }, 6);
  expect([row.dx, row.labels.map((label) => label.text)]).toEqual([-3, ["30", "30"]]);
});

test("a resized edge snaps to other edges and to another layer's size", () => {
  const boxes = [box(20, 20, 70, 30)];
  const edge = snapEdges(box(40, 100, 47, 20), { x: "right", y: null }, { ...EMPTY, boxes }, 6);
  expect([edge.dx, edge.dy]).toEqual([3, 0]);
  const size = snapEdges(box(200, 100, 67, 20), { x: "right", y: null }, { ...EMPTY, boxes }, 6);
  expect([size.dx, size.labels.map((label) => label.text)]).toEqual([3, ["70", "70"]]);
  expect(snapPoint({ x: 158, y: 3 }, EMPTY, 6)).toMatchObject({ dx: 2, dy: -3 });
});

test("panning always leaves a strip of the composition in view", () => {
  const box = { width: 400, height: 300 };
  expect(heldInView({ zoom: 1, pan: { x: 5000, y: -5000 } }, COMP, box).pan).toEqual({ x: 320, y: -200 });
  expect(heldInView({ zoom: 1, pan: { x: 30, y: 40 } }, COMP, box).pan).toEqual({ x: 30, y: 40 });
});

test("two frames a still layer calls the same moment put it in the same place, and one that moves never skips a frame", () => {
  const lengths = [1, 5, 40, 90];
  const edges = [null, ...TRANSITION_KINDS.flatMap((kind) => lengths.map((duration): StudioTransition => ({ kind, duration, delay: duration % 3 === 0 ? 0 : duration, easing: "easeOut" })))];
  let shared = 0;
  for (const transitionIn of edges)
    for (const transitionOut of [null, edges[2], edges[7], edges[12]]) {
      const layer = rect("a", { from: 7, transitionIn, transitionOut });
      const seen = new Map<number, string>();
      for (let frame = 0; frame < 80; frame += 1) {
        const moment = momentOf(layer, frame - layer.from, 0);
        const shown = placedAt(layer, frame, COMP);
        const place = JSON.stringify(shown === null ? null : { ...shown, local: 0 });
        if (seen.has(moment)) shared += 1;
        expect(seen.get(moment) ?? place, `${JSON.stringify([transitionIn, transitionOut])} at ${frame}`).toBe(place);
        seen.set(moment, place);
      }
    }
  expect(shared).toBeGreaterThan(1000);
  const moving = rect("b", { keyframes: { x: [{ frame: 0, value: 0, easing: "linear" }, { frame: 50, value: 90, easing: "linear" }] } });
  expect(new Set(Array.from({ length: 60 }, (_, local) => momentOf(moving, local, 0))).size).toBe(60);
  expect([momentOf({ ...rect("c"), kind: "video" }, -10, 45), momentOf({ ...rect("c"), kind: "video" }, -50, 45)], "a video wakes ahead of its start to load").toEqual([-10, Number.NEGATIVE_INFINITY]);
});
