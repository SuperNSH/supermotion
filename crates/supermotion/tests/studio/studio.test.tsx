import { expect, open, test, type App } from "nsh/test";
import { arrowMetrics, pillMetrics, saveStatusText } from "../../../../tsx/native-studio.tsx";
import type { StudioStore } from "../../../../tsx/native-studio-store.ts";
import { UI } from "../../../../tsx/native-studio-kit.tsx";
import { shapeKey } from "../../../../tsx/native-studio-stage.tsx";
import { defaultLayer } from "../../../../tsx/native-studio-state.ts";
import { choose, enter } from "./inspector-driver.ts";

const SCROLLBAR_ROOM = 8;

async function studio(): Promise<App> {
  return open("./studio.tsx", { width: 1175, height: 800, platform: "macos" });
}

const text = (app: App, selector: string): string => app.accessibility(selector)?.name ?? "";

const PANEL_OF: Record<string, string> = { "Add a text layer": "text", "Add a Subtitle": "text", "Add a shape layer": "shapes", "Add an Arrow": "shapes", "Add a badge layer": "elements", "Add a Lower third": "elements" };

async function add(app: App, label: string): Promise<void> {
  await app.press(`id:left-tab-${PANEL_OF[label]}`);
  await app.press(`label:${label}`);
}

async function onRealHost(app: App): Promise<boolean> {
  try {
    await app.screenshot();
    return true;
  } catch (error) {
    return /real platform/i.test(error instanceof Error ? error.message : String(error)) ? false : true;
  }
}

const mount = (shape: "ellipse" | "triangle" | "star", fill: string | null, strokeWidth = 2): string =>
  `shape-mount-${shapeKey({ ...defaultLayer("shape", shape, 30), id: "layer-1", width: 89.6, height: 72, box: { fill, stroke: null, strokeWidth, radius: null } })}`;

async function dragSlider(app: App, track: string, label: string, fraction: number): Promise<void> {
  const box = app.layout(track);
  expect(box).not.toBeNull();
  await app.drag(`label:${label}`, { x: Math.round((box?.width ?? 0) * fraction) });
}

const AUDIO_ROW_WIDTH = 44 + 72 + 6 * 2;
const FRAME_WIDTH = 320;
const FRAME_HEIGHT = 180;
const FRAMES = 60;

async function seekFrame(app: App, frame: number): Promise<void> {
  const ruler = app.layout("id:ruler")!;
  await app.press("id:ruler", { position: { x: Math.round(((ruler.width - SCROLLBAR_ROOM) * frame) / FRAMES), y: 5 } });
  expect(text(app, "id:timecode-now")).toBe(`00:0${Math.floor(frame / 30)}.${String(frame % 30).padStart(2, "0")}`);
}

const num = (app: App, id: string): number => parseFloat(app.accessibility(`id:inspector-${id}-number`)?.value ?? app.accessibility(`id:inspector-${id}`)?.value ?? "");
const picked = (app: App, id: string): string => text(app, `id:inspector-${id}`);
const color = (app: App, id = "fill"): string | null | undefined => app.accessibility(`id:inspector-${id}`)?.value;
const centred = (app: App): boolean => app.accessibility("label:Align: Centre text")?.checked === "true";

async function recolor(app: App, hex: string, id = "fill"): Promise<void> {
  await app.press(`id:inspector-${id}`);
  await app.clear("id:color-hex");
  await app.type("id:color-hex", hex);
  await app.submit("id:color-hex");
  await app.keyboard.press("escape");
}
const selected = (app: App, label: string): boolean | undefined => app.accessibility(`label:${label}`)?.selected;

function box(app: App): number[] {
  return [num(app, "x"), num(app, "y"), num(app, "w"), num(app, "h")];
}

function insideComp(app: App): boolean {
  const [x, y, w, h] = box(app);
  return x >= 0 && y >= 0 && x + w <= FRAME_WIDTH && y + h <= FRAME_HEIGHT;
}

async function undoRevertsTheWholePreset(app: App, clips: number): Promise<void> {
  for (let index = 1; index <= clips; index++) expect(app.count(`id:clip-layer-${index}`)).toBe(1);
  expect(app.enabled("label:Undo the last edit")).toBe(true);
  await app.press("label:Undo the last edit");
  for (let index = 1; index <= clips; index++) expect(app.count(`id:clip-layer-${index}`), `clip ${index} after one undo`).toBe(0);
  expect([app.enabled("label:Undo the last edit"), app.enabled("label:Redo the undone edit")], "the preset was the only undo step").toEqual([false, true]);
  await app.press("label:Redo the undone edit");
  expect(app.count("id:clip-layer-1")).toBe(1);
}

test("the studio window shows the live stage, the dock and the sidebar", async () => {
  const app = await studio();
  expect(app.shows("text:scene one 0")).toBe(true);
  expect(app.shows("text:scene two")).toBe(false);
  for (const label of [
    "Split at playhead",
    "Safe areas",
    "Grid",
    "Save",
    "Help",
    "Media",
    "Text",
    "Shapes",
    "Elements",
    "Effects",
    "Captions",
    "Layers",
    "Export",
    "Workspace",
    "Undo the last edit",
    "Redo the undone edit",
    "Select tool",
    "Text tool",
    "Shape tool",
    "Badge tool",
    "Hand tool",
    "Razor tool",
    "Slip tool",
    "Jump to start",
    "Previous frame",
    "Play",
    "Next frame",
    "Jump to end",
    "Loop playback",
    "Set in point at the playhead",
    "Set out point at the playhead",
    "Add a marker at the playhead",
    "Timeline zoom",
    "Fit the timeline",
  ]) {
    expect(app.count(`label:${label}`), label).toBe(1);
  }
  for (const tab of ["inspector", "animate", "markers", "history", "problems"]) expect(app.count(`id:tab-${tab}`)).toBe(1);
  expect(text(app, "id:timecode-now")).toBe("00:00.00");
  expect(app.count("label:Sequence scene-two")).toBe(1);
  expect([app.shows("text:Copy a size"), app.count("text:Markers")]).toEqual([true, 1]);
  expect(app.count("text:Title safe")).toBe(0);
  expect(app.enabled("label:Undo the last edit")).toBe(false);
  expect(app.enabled("label:Redo the undone edit")).toBe(false);
  expect(text(app, "id:save-status")).toBe("Not saved yet");
  expect(text(app, "id:stage-fonts")).toBe("Fonts: system fallback (no fonts directory was published)");
  expect(app.accessibility("label:Safe areas")?.selected).not.toBe(true);
  expect(app.accessibility("label:Grid")?.selected).not.toBe(true);
});

test("+ Text adds an overlay at the playhead that renders on the stage and in the timeline", async () => {
  const app = await studio();
  await app.press("label:Jump to end");
  expect(text(app, "id:timecode-now")).toBe("00:01.29");
  await add(app, "Add a text layer");
  expect([app.count("id:overlay-text-layer-1"), app.count("label:Layer Text 1")], "on the stage and in the timeline").toEqual([1, 1]);
  expect([num(app, "start"), num(app, "duration")]).toEqual([59, 1]);
  expect(app.value("id:inspector-text")).toBe("Title");
  expect(app.enabled("label:Undo the last edit")).toBe(true);
  expect(text(app, "id:save-status")).toBe("Unsaved changes");
  await app.press("label:Jump to start");
  expect([app.count("id:overlay-text-layer-1"), app.count("label:Layer Text 1")], "the clip starts at frame 59").toEqual([0, 1]);
});

test("Add a Title drops a bold centred title that shows at the playhead, as one undo step", async () => {
  const app = await studio();
  await seekFrame(app, 10);
  await add(app, "Add a text layer");
  expect([app.count("id:clip-layer-1"), app.count("id:overlay-text-layer-1"), app.count("id:shape-layer-1"), app.value("id:inspector-name")]).toEqual([1, 1, 0, "Text 1"]);
  expect(app.value("id:inspector-text")).toBe("Title");
  expect([...box(app), insideComp(app), num(app, "font-size"), num(app, "start"), num(app, "duration")]).toEqual([32, 72, 256, 20, true, 16, 10, 50]);
  expect([picked(app, "font-weight"), centred(app), color(app, "color")]).toEqual(["Extra bold", true, "#ffffff"]);
  expect([app.viewStyle("id:overlay-layer-1")?.opacity ?? 1, text(app, "id:timecode-now")], "it shows where it was added").toEqual([1, "00:00.10"]);
  await seekFrame(app, 0);
  expect(app.count("id:overlay-text-layer-1"), "the clip starts at frame 10").toBe(0);
  await seekFrame(app, 20);
  expect(app.count("id:overlay-text-layer-1")).toBe(1);
  await undoRevertsTheWholePreset(app, 1);
});

test("Add a Subtitle drops a lighter line under the title as one undo step", async () => {
  const app = await studio();
  await seekFrame(app, 10);
  await add(app, "Add a Subtitle");
  expect([app.count("id:clip-layer-1"), app.count("id:overlay-text-layer-1"), app.value("id:inspector-text")]).toEqual([1, 1, "Subtitle"]);
  expect([...box(app), insideComp(app), num(app, "font-size"), num(app, "start")]).toEqual([32, 94, 256, 14, true, 10, 10]);
  expect([picked(app, "font-weight"), centred(app), color(app, "color")?.toLowerCase()]).toEqual(["Medium", true, "#cbd5e1"]);
  await undoRevertsTheWholePreset(app, 1);
});

test("Add a Lower third drops a bar and a centred name, both selected, as one undo step", async () => {
  const app = await studio();
  await seekFrame(app, 10);
  await add(app, "Add a Lower third");
  expect([app.count("id:clip-layer-1"), app.count("id:clip-layer-2"), app.count("id:clip-layer-3"), app.count("text:2 layers selected"), app.count("label:Transition in slideRight 10f")]).toEqual([1, 1, 0, 1, 2]);
  expect(text(app, "id:timecode-now"), "the playhead waits where both have arrived").toBe("00:00.20");
  expect([app.count("id:overlay-text-layer-2"), app.count("id:shape-layer-1")]).toEqual([1, 1]);
  const bar = app.viewStyle("id:shape-layer-1")!;
  expect([bar.backgroundColor?.toLowerCase().startsWith("#4f8cff"), bar.borderTopLeftRadius ?? 6], "the bar's fill and radius").toEqual([true, 6]);
  await app.press("id:left-tab-layers");
  expect([app.accessibility("label:Select layer Lower third bar")?.selected, app.accessibility("label:Select layer Lower third name")?.selected], "both selected").toEqual([true, true]);
  await app.press("label:Select layer Lower third bar");
  await app.press("id:tab-inspector");
  expect([...box(app), insideComp(app), num(app, "start"), num(app, "duration"), num(app, "radius"), color(app)?.toLowerCase()]).toEqual([16, 144, 109, 24, true, 10, 50, 6, "#4f8cff"]);
  await app.press("id:left-tab-layers");
  await app.press("label:Select layer Lower third name");
  await app.press("id:tab-inspector");
  expect(app.value("id:inspector-text")).toBe("Your name");
  expect([...box(app), insideComp(app), num(app, "font-size"), num(app, "line-height")]).toEqual([23, 150, 95, 13, true, 11, 1.2]);
  expect([picked(app, "font-weight"), centred(app), color(app, "color")?.toLowerCase()]).toEqual(["Bold", false, "#0b0d11"]);
  await app.press("id:left-tab-layers");
  await app.press("label:Select layer Lower third bar");
  await app.press("id:tab-animate");
  expect([picked(app, "in-transition"), num(app, "in-duration"), picked(app, "in-easing")]).toEqual(["Slide Right", 10, "Ease out"]);
  await undoRevertsTheWholePreset(app, 2);
});

test("Add a badge layer drops a green pill above the centre as one undo step", async () => {
  const app = await studio();
  await seekFrame(app, 10);
  await add(app, "Add a badge layer");
  expect([app.count("id:clip-layer-1"), app.value("id:inspector-name")]).toEqual([1, "Badge 1"]);
  expect(app.value("id:inspector-text")).toBe("NEW");
  expect([...box(app), insideComp(app), num(app, "padding"), num(app, "radius")]).toEqual([144, 25, 33, 23, true, 4, 11.5]);
  expect(app.layout("id:overlay-layer-1")!.width, "no box over 40 % of the width").toBeLessThanOrEqual(FRAME_WIDTH * 0.4);
  expect(app.count("id:overlay-badge-label-layer-1")).toBe(1);
  expect([num(app, "font-size"), picked(app, "font-weight"), color(app, "color")?.toLowerCase()]).toEqual([10, "Extra bold", "#06281c"]);
  const tsx = text(app, "id:tsx-preview");
  expect([tsx.includes('backgroundColor: "#34d399"'), tsx.includes("padding: 4"), tsx.includes("borderRadius: 11.5")], "the pill's fill, padding and radius in the exported TSX").toEqual([true, true, true]);
  await undoRevertsTheWholePreset(app, 1);
});

test("a label typed into the Inspector is one undo step in the studio: Add a badge layer, type a ten-character label, undo once and the label is NEW again", async () => {
  const app = await studio();
  await seekFrame(app, 10);
  await add(app, "Add a badge layer");
  expect([app.value("id:inspector-name"), app.value("id:inspector-text")]).toEqual(["Badge 1", "NEW"]);
  await app.clear("id:inspector-text");
  await app.type("id:inspector-text", "Iris badge");
  expect(app.value("id:inspector-text")).toBe("Iris badge");
  await app.press("label:Undo the last edit");
  expect([app.value("id:inspector-text"), app.enabled("label:Undo the last edit"), app.enabled("label:Redo the undone edit")], "one undo reverts the label and leaves the preset").toEqual(["NEW", true, true]);
  await app.press("label:Redo the undone edit");
  expect(app.value("id:inspector-text")).toBe("Iris badge");
});

test("the Pill and the Arrow presets size from the composition: a 1080p pill hugs its text, a small composition keeps both proportionate", () => {
  const hd = pillMetrics({ width: 1920, height: 1080 });
  expect([hd.width, hd.height, hd.fontSize, hd.padding, hd.radius]).toEqual([103, 73, 30, 14, 36.5]);
  expect([hd.x + hd.width / 2, hd.y + hd.height / 2]).toEqual([960.5, 216.5]);
  expect(hd.width).toBeLessThanOrEqual(1920 * 0.1);
  const small = pillMetrics({ width: 320, height: 180 });
  expect([small.x, small.y, small.width, small.height, small.fontSize, small.padding, small.radius]).toEqual([144, 25, 33, 23, 10, 4, 11.5]);
  expect(small.width).toBeLessThanOrEqual(320 * 0.4);
  const arrow = arrowMetrics({ width: 1920, height: 1080 });
  expect([arrow.x, arrow.y, arrow.width, arrow.height, arrow.strokeWidth]).toEqual([816, 524, 288, 32, 8]);
  expect(arrowMetrics({ width: 320, height: 180 })).toEqual({ x: 136, y: 77, width: 48, height: 27, strokeWidth: 3 });
});

test("Add an Arrow drops a violet outlined arrow across the centre as one undo step", async () => {
  const app = await studio();
  await seekFrame(app, 10);
  await add(app, "Add an Arrow");
  expect([app.count("id:clip-layer-1"), app.count("id:shape-layer-1"), app.count("id:overlay-text-layer-1"), picked(app, "shape")]).toEqual([1, 0, 0, "Arrow"]);
  expect([...box(app), insideComp(app), num(app, "stroke"), app.count("id:inspector-fill-type")], "a stroked arrow has no fill to choose").toEqual([136, 77, 48, 27, true, 3, 0]);
  expect(num(app, "h"), "the box hugs the 24-pt head and its stroke").toBe(27);
  const tsx = text(app, "id:tsx-preview");
  expect([tsx.includes('stroke="#a78bfa"'), tsx.includes("strokeWidth={3}")], "the arrow's stroke in the exported TSX").toEqual([true, true]);
  await undoRevertsTheWholePreset(app, 1);
});

test("the Arrow preset recolours by the stroke it draws with, and offers no fill", async () => {
  const app = await studio();
  await seekFrame(app, 24);
  await add(app, "Add an Arrow");
  expect([color(app, "stroke-color")?.toLowerCase(), app.count("id:inspector-fill")]).toEqual(["#a78bfa", 0]);
  await recolor(app, "#fb7185", "stroke-color");
  expect(color(app, "stroke-color")?.toLowerCase()).toBe("#fb7185");
  const tsx = text(app, "id:tsx-preview");
  expect([tsx.includes('stroke="#fb7185"'), tsx.includes('stroke="#a78bfa"'), tsx.includes('fill="none"')], "the exported arrow draws the new stroke").toEqual([true, false, true]);
});

test("a lower third whose slide does not fit the remaining frames keeps no transition", async () => {
  const app = await studio();
  await app.press("label:Jump to end");
  await add(app, "Add a Lower third");
  expect([app.count("label:Transition in slideRight 10f"), app.count("id:shape-layer-1"), app.count("id:overlay-text-layer-2")]).toEqual([0, 1, 1]);
});

test("the inspector edits the selected layer's text, size, position and timing live", async () => {
  const app = await studio();
  await add(app, "Add a text layer");
  await app.clear("id:inspector-text");
  await app.type("id:inspector-text", "Hello studio");
  expect(app.count("text:Hello studio")).toBe(3);
  expect([num(app, "font-size"), num(app, "x"), num(app, "start")]).toEqual([16, 32, 0]);
  await app.drag("id:inspector-font-size", { x: 20 });
  await app.drag("id:inspector-x", { x: 60 });
  expect([num(app, "font-size") > 30, num(app, "x") > 80]).toEqual([true, true]);
  await enter(app, "inspector-start", "30");
  expect([num(app, "start"), num(app, "duration")], "a full-length layer gives up its tail").toEqual([30, 30]);
  await app.press("label:Jump to start");
  expect(app.count("text:Hello studio")).toBe(2);
  await app.press("label:Jump to end");
  expect(app.count("text:Hello studio")).toBe(3);
  await enter(app, "inspector-opacity-number", "0");
  expect(num(app, "opacity")).toBe(0);
  await app.press("id:inspector-visible");
  expect(app.count("text:Hello studio")).toBe(2);
});

test("layers can be picked in the Layers panel, hidden, duplicated and deleted", async () => {
  const app = await studio();
  await add(app, "Add a text layer");
  await add(app, "Add a shape layer");
  expect(app.count("text:Title")).toBe(2);
  expect([app.count("id:clip-layer-1"), app.count("id:clip-layer-2")]).toEqual([1, 1]);
  expect(color(app)?.toLowerCase()).toBe("#86aaff");
  await recolor(app, "#f5b541");
  expect(color(app)?.toLowerCase()).toBe("#f5b541");
  await app.press("id:left-tab-layers");
  expect(app.count("label:Select layer Text 1")).toBe(1);
  expect(app.count("label:Select layer Shape 2")).toBe(1);
  await app.press("label:Select layer Text 1");
  await app.press("id:tab-inspector");
  expect(app.value("id:inspector-text")).toBe("Title");
  await app.press("id:left-tab-layers");
  await app.press("label:Hide Text 1");
  expect(app.count("id:overlay-text-layer-1")).toBe(0);
  await app.press("label:Show Text 1");
  expect(app.count("id:overlay-text-layer-1")).toBe(1);
  await app.press("id:tab-inspector");
  await app.press("label:Safe areas");
  expect(app.accessibility("label:Safe areas")?.selected).toBe(true);
  expect(app.count("text:Title safe")).toBe(1);
  await app.press("label:Safe areas");
  await app.press("id:left-tab-layers");
  await app.press("label:Select layer Text 1");
  await app.press("id:tab-inspector");
  const before = app.count("text:Title");
  await app.press("label:Duplicate layer");
  expect(app.count("text:Title")).toBe(before + 2);
  await app.press("id:left-tab-layers");
  expect(app.count("label:Select layer Text 3")).toBe(1);
  expect(app.count("label:Select layer Text 1")).toBe(1);
  await app.press("label:Select layer Text 3");
  await app.press("id:tab-inspector");
  await app.press("label:Delete layer");
  await app.press("id:left-tab-layers");
  expect(app.count("label:Select layer Text 3")).toBe(0);
  expect(app.count("label:Select layer Text 1")).toBe(1);
  expect(app.count("text:Title")).toBe(2);
  await app.keyboard.press("mod+shift+a");
  expect([app.count("text:320 × 180"), app.count("text:00:02.00 · 60 frames")]).toEqual([1, 1]);
});

test("the timeline seeks from the ruler, a drag along it and the sequence bars", async () => {
  const app = await studio();
  const ruler = app.layout("id:ruler");
  expect(ruler).not.toBeNull();
  await app.press("id:ruler", { position: { x: Math.round((ruler!.width - SCROLLBAR_ROOM) * 0.5), y: 5 } });
  expect(text(app, "id:timecode-now")).toBe("00:01.00");
  expect(app.shows("text:scene two")).toBe(true);
  await app.press("label:Sequence scene-two");
  expect(text(app, "id:timecode-now")).toBe("00:00.20");
  await app.press("label:Jump to end");
  expect(text(app, "id:timecode-now")).toBe("00:01.29");
  await app.press("label:Next frame");
  expect(text(app, "id:timecode-now")).toBe("00:01.29");
  await app.drag("id:ruler", { x: -ruler!.width });
  expect(text(app, "id:timecode-now")).toBe("00:00.00");
  await app.press("label:Previous frame");
  expect(text(app, "id:timecode-now")).toBe("00:00.00");
  await app.press("label:Set in point at the playhead");
  await app.press("label:Jump to end");
  await app.press("label:Set out point at the playhead");
  await app.press("label:Clear in and out points");
  await app.press("label:Playback speed");
  await app.chooseMenuItem("2x");
  expect(app.shows("text:2x")).toBe(true);
  await app.press("label:Add a marker at the playhead");
  expect(app.count("id:marker-59")).toBe(1);
  await app.press("label:Jump to start");
  await app.press("id:marker-59");
  expect(text(app, "id:timecode-now")).toBe("00:01.29");
});

test("overlay layers paint over the composition and are selectable on the stage", async () => {
  const app = await studio();
  await app.keyboard.press("mod+0");
  await add(app, "Add a text layer");
  await app.press("id:overlay-layer-1");
  expect(app.value("id:inspector-name")).toBe("Text 1");
  expect(app.value("id:inspector-text")).toBe("Title");
  await add(app, "Add a shape layer");
  expect(app.shows("text:scene one 0")).toBe(true);
  expect(app.value("id:inspector-name")).toBe("Shape 2");
  await enter(app, "inspector-x", "300");
  await app.press("id:overlay-layer-1");
  expect(app.value("id:inspector-name")).toBe("Text 1");
  expect(app.count("id:handle-layer-1-nw")).toBe(1);
  expect(app.count("id:rotate-layer-1")).toBe(1);
});

test("a layer's edits repaint its overlay on the stage", async () => {
  const app = await studio();
  await add(app, "Add a shape layer");
  expect(app.viewStyle("id:shape-layer-1")?.backgroundColor).toMatch(/^#86aaff/);
  await recolor(app, "#f5b541");
  expect(app.viewStyle("id:shape-layer-1")?.backgroundColor).toMatch(/^#f5b541/);
  expect(num(app, "x")).toBe(115.2);
  const left = app.layout("id:overlay-layer-1")!.x;
  await app.drag("id:inspector-x", { x: 60 });
  expect([num(app, "x") > 150, app.layout("id:overlay-layer-1")!.x > left]).toEqual([true, true]);
  await choose(app, "inspector-shape", "Arrow");
  expect(picked(app, "shape")).toBe("Arrow");
  expect(app.count("id:shape-layer-1")).toBe(0);
  await enter(app, "inspector-opacity-number", "0");
  expect(app.count("id:overlay-layer-1"), "a layer at opacity 0 paints nothing, as the render does").toBe(0);
  await enter(app, "inspector-opacity-number", "50");
  expect(app.count("id:overlay-layer-1")).toBe(1);
});

test("zoom presets and safe areas change the stage", async () => {
  const app = await studio();
  expect(app.layout("id:stage-frame")!.width).toBeGreaterThan(320);
  await app.keyboard.press("mod+0");
  expect(app.layout("id:stage-frame")!.width).toBe(320);
  await app.keyboard.press("mod+1");
  expect(app.layout("id:stage-frame")!.width).toBe(160);
  await app.press("label:Safe areas");
  expect(app.count("text:Title safe")).toBe(1);
  await app.press("label:Grid");
  expect(app.count("id:stage-grid")).toBe(1);
});

test("the top bar reports unsaved edits over an earlier save", async () => {
  const app = await studio();
  await add(app, "Add a text layer");
  expect(text(app, "id:save-status")).toBe("Unsaved changes");
  if (!(await onRealHost(app))) return;
  await app.press("label:Point the sidecar at a file");
  await app.press("label:Save");
  await app.waitUntil(() => app.shows("text:Saved studio-save.studio.json"), { timeout: 5000 });
  await add(app, "Add a shape layer");
  expect([app.shows("text:Unsaved changes"), app.shows("text:Saved studio-save.studio.json")]).toEqual([true, false]);
  await app.press("label:Remove the sidecar");
});

test("while the sidecar's first read is pending, Save and Export are off, the status says it is loading, and nothing is written until the read settles", async () => {
  const app = await open("./pending.tsx", { width: 1175, height: 800, platform: "macos" });
  expect([text(app, "id:pending-load"), text(app, "id:pending-writes"), text(app, "id:save-status"), app.shows("text:Not saved yet")]).toEqual(["idle", "0", "Loading scene.studio.json…", false]);
  expect([app.enabled("id:top-save"), app.enabled("id:top-export")]).toEqual([false, false]);
  await app.keyboard.press("mod+s");
  expect([text(app, "id:pending-writes"), text(app, "id:save-status")]).toEqual(["0", "Not saved: the sidecar is still loading"]);
  await app.press("label:Settle the sidecar read");
  await app.waitUntil(() => text(app, "id:pending-load") === "loaded", { timeout: 5000 });
  expect([text(app, "id:pending-layers"), text(app, "id:pending-markers"), text(app, "id:pending-writes"), text(app, "id:save-status")]).toEqual(["original", "Keep me", "0", "Loaded scene.studio.json"]);
  expect([app.enabled("id:top-save"), app.enabled("id:top-export")]).toEqual([true, true]);
  await add(app, "Add a text layer");
  expect([text(app, "id:pending-layers"), text(app, "id:save-status")]).toEqual(["original,layer-1", "Unsaved changes"]);
  await app.press("id:top-save");
  await app.waitUntil(() => text(app, "id:pending-writes") === "1", { timeout: 5000 });
  expect([text(app, "id:pending-written"), text(app, "id:save-status")]).toEqual(["original,layer-1", "Saved scene.studio.json"]);
});

const EXCEPT = "Saved scene.studio.json, except the changes made while it was saving";
const PLAIN = "Saved scene.studio.json";

async function saving(): Promise<App> {
  const app = await open("./saving.tsx", { width: 1175, height: 800, platform: "macos" });
  await app.waitUntil(() => text(app, "id:saving-load") === "loaded", { timeout: 5000 });
  return app;
}

async function heldSave(app: App): Promise<void> {
  await app.press("id:top-save");
  await app.waitUntil(() => text(app, "id:saving-held") === "1", { timeout: 5000 });
}

async function released(app: App, landed: string): Promise<void> {
  await app.press("label:Release the held write");
  await app.waitUntil(() => text(app, "id:saving-landed") === landed && text(app, "id:saving-held") === "0", { timeout: 5000 });
}

const verdict = (app: App): string => text(app, "id:save-status");
const UNSAVED = "Unsaved changes";

test("an undo during a Save is judged against the file: the status says the window differs from it until a Save writes the window, and an undo back to the file, a redo and a later edit move it", async () => {
  const app = await saving();
  expect([verdict(app), text(app, "id:saving-layers")]).toEqual(["Loaded scene.studio.json", "original"]);
  await add(app, "Add a text layer");
  expect(verdict(app)).toEqual(UNSAVED);
  await heldSave(app);
  expect(verdict(app)).toEqual("Saving…");
  await app.keyboard.press("mod+z");
  expect(text(app, "id:saving-layers")).toBe("original");
  await released(app, "1");
  expect([text(app, "id:saving-written"), text(app, "id:saving-layers"), text(app, "id:saving-dirty"), verdict(app)], "the file holds the undone layer").toEqual(["original,layer-1", "original", "true", EXCEPT]);
  await heldSave(app);
  await released(app, "2");
  expect([text(app, "id:saving-written"), verdict(app)], "the next Save writes the window").toEqual(["original", PLAIN]);
  await add(app, "Add a text layer");
  await heldSave(app);
  await add(app, "Add a shape layer");
  await released(app, "3");
  expect([text(app, "id:saving-written"), text(app, "id:saving-layers"), verdict(app)], "an edit during the Save").toEqual(["original,layer-2", "original,layer-2,layer-3", EXCEPT]);
  await app.keyboard.press("mod+z");
  expect(verdict(app), "an undo back to the file's content").toEqual(PLAIN);
  await app.keyboard.press("mod+shift+z");
  expect(verdict(app), "a redo").toEqual(UNSAVED);
  await app.keyboard.press("mod+z");
  expect(verdict(app)).toEqual(PLAIN);
  await add(app, "Add a shape layer");
  expect([verdict(app), text(app, "id:saving-written")], "a later edit").toEqual([UNSAVED, "original,layer-2"]);
});

test("while a Save is in flight Save and Cmd+S are off and one write is pending; once it lands they are back on", async () => {
  const app = await saving();
  await add(app, "Add a text layer");
  await heldSave(app);
  expect([verdict(app), app.enabled("id:top-save")]).toEqual(["Saving…", false]);
  await app.keyboard.press("mod+s");
  await add(app, "Add a shape layer");
  await app.keyboard.press("mod+s");
  expect([text(app, "id:saving-held"), text(app, "id:saving-landed")]).toEqual(["1", "0"]);
  await released(app, "1");
  expect([text(app, "id:saving-written"), verdict(app), app.enabled("id:top-save")]).toEqual(["original,layer-1", EXCEPT, true]);
  await app.keyboard.press("mod+s");
  await app.waitUntil(() => text(app, "id:saving-held") === "1");
  await released(app, "2");
  expect([text(app, "id:saving-written"), verdict(app)]).toEqual(["original,layer-1,layer-2", PLAIN]);
});

test("saveStatusText orders saving, save errors, load errors, loading, saved but overtaken, dirty, saved, loaded and missing", () => {
  const store = (patch: Partial<Record<"saveStatus" | "saveError" | "editedWhileSaving" | "loadStatus" | "loadError" | "dirty" | "sidecarPath", () => unknown>>): StudioStore =>
    ({ saveStatus: () => "idle", saveError: () => null, editedWhileSaving: () => false, loadStatus: () => "missing", loadError: () => null, dirty: () => false, sidecarPath: () => "/tmp/reel.studio.json", ...patch }) as unknown as StudioStore;
  expect(saveStatusText(store({ saveStatus: () => "saved", loadStatus: () => "loaded", dirty: () => true }))).toEqual({ text: "Unsaved changes", color: UI.warning });
  expect(saveStatusText(store({ saveStatus: () => "saved", loadStatus: () => "loaded", dirty: () => true, editedWhileSaving: () => true }))).toEqual({ text: "Saved reel.studio.json, except the changes made while it was saving", color: UI.warning });
  expect(saveStatusText(store({ saveStatus: () => "saved", loadStatus: () => "loaded", dirty: () => false, editedWhileSaving: () => true }))).toEqual({ text: "Saved reel.studio.json", color: UI.success });
  expect(saveStatusText(store({ saveStatus: () => "saved", loadStatus: () => "loaded" }))).toEqual({ text: "Saved reel.studio.json", color: UI.success });
  expect(saveStatusText(store({ saveStatus: () => "saving", loadStatus: () => "loaded", dirty: () => true, editedWhileSaving: () => true }))).toEqual({ text: "Saving…", color: UI.textSecondary });
  expect(saveStatusText(store({ saveStatus: () => "error", saveError: () => "disk full", dirty: () => true }))).toEqual({ text: "Not saved: disk full", color: UI.danger });
  expect(saveStatusText(store({ loadStatus: () => "error", loadError: () => "bad json", dirty: () => true }))).toEqual({ text: "Not loaded: bad json. The file was left unchanged; Save and Export are off until it loads.", color: UI.danger });
  expect(saveStatusText(store({ loadStatus: () => "error", loadError: () => "bad json", saveStatus: () => "error", saveError: () => "the sidecar could not be loaded, so it was left unchanged (bad json)", dirty: () => true }))).toEqual({ text: "Not saved: the sidecar could not be loaded, so it was left unchanged (bad json)", color: UI.danger });
  expect(saveStatusText(store({ loadStatus: () => "missing" }))).toEqual({ text: "Not saved yet", color: UI.textTertiary });
  expect(saveStatusText(store({ loadStatus: () => "loaded" }))).toEqual({ text: "Loaded reel.studio.json", color: UI.textSecondary });
  expect(saveStatusText(store({ loadStatus: () => "idle", dirty: () => true }))).toEqual({ text: "Loading reel.studio.json…", color: UI.textSecondary });
  expect(saveStatusText(store({ loadStatus: () => "idle", saveStatus: () => "error", saveError: () => "the sidecar is still loading" }))).toEqual({ text: "Not saved: the sidecar is still loading", color: UI.danger });
  expect(saveStatusText(store({}))).toEqual({ text: "Not saved yet", color: UI.textTertiary });
});

test("an ellipse, triangle or star remounts its canvas when its fill or stroke changes", async () => {
  const app = await studio();
  await add(app, "Add a shape layer");
  expect(app.count("id:shape-layer-1")).toBe(1);
  await choose(app, "inspector-shape", "Ellipse");
  expect([app.count("id:shape-layer-1"), app.count(`id:${mount("ellipse", "#86aaff")}`)]).toEqual([0, 1]);
  await recolor(app, "#34d399");
  expect([app.count(`id:${mount("ellipse", "#34d399")}`), app.count(`id:${mount("ellipse", "#86aaff")}`)]).toEqual([1, 0]);
  await choose(app, "inspector-shape", "Triangle");
  await recolor(app, "#f5b541");
  expect([app.count(`id:${mount("triangle", "#f5b541")}`), app.count(`id:${mount("ellipse", "#34d399")}`)]).toEqual([1, 0]);
  await choose(app, "inspector-shape", "Star");
  await recolor(app, "#a78bfa");
  expect([app.count(`id:${mount("star", "#a78bfa")}`), app.count(`id:${mount("triangle", "#f5b541")}`)]).toEqual([1, 0]);
  await enter(app, "inspector-stroke", "6");
  const stroke = 6;
  expect([app.count(`id:${mount("star", "#a78bfa", stroke)}`), app.count(`id:${mount("star", "#a78bfa")}`)]).toEqual([1, 0]);
  await app.press("label:Fill type: None");
  expect([app.count(`id:${mount("star", null, stroke)}`), app.count(`id:${mount("star", "#a78bfa", stroke)}`)]).toEqual([1, 0]);
});

test("a click on one layer of a multi-selection selects only it", async () => {
  const app = await studio();
  await app.keyboard.press("mod+0");
  await add(app, "Add a shape layer");
  await add(app, "Add a text layer");
  await app.keyboard.press("mod+a");
  expect(app.count("text:2 layers selected")).toBe(1);
  const stage = app.layout("id:stage")!;
  const frame = app.layout("id:stage-frame")!;
  await app.press("id:stage", { position: { x: Math.round(frame.x - stage.x + 160), y: Math.round(frame.y - stage.y + 115) } });
  expect([app.count("text:2 layers selected"), app.value("id:inspector-name"), app.count("id:handle-layer-1-nw"), app.count("id:handle-layer-2-nw")]).toEqual([0, "Shape 1", 1, 0]);
});

test("Escape takes a running clip drag back and leaves the selection and the tool alone", async () => {
  const app = await studio();
  await add(app, "Add a text layer");
  await app.press("label:Razor tool");
  await app.press("label:Select tool");
  const before = app.layout("id:clip-layer-1")!;
  await app.dragAndHold("id:clip-layer-1-end", { x: -200 });
  expect(app.layout("id:clip-layer-1")!.width).toBeLessThan(before.width);
  await app.keyboard.press("escape");
  await app.drop();
  expect([app.layout("id:clip-layer-1"), app.value("id:inspector-name")]).toEqual([before, "Text 1"]);
  await app.keyboard.press("escape");
  expect(app.count("id:inspector-name")).toBe(0);
});

test("the dock keeps the timecode inside the window at 1175 and 960 wide", async () => {
  for (const width of [1175, 960]) {
    const app = await open("./studio.tsx", { width, height: 800, platform: "macos" });
    expect([app.count("label:Mute sound"), app.count("label:Unmute sound")], `${width}: the fixture has no audio`).toEqual([0, 0]);
    const transport = app.layout("id:transport")!;
    const timecode = app.layout("id:timecode")!;
    expect(text(app, "id:timecode-now")).toBe("00:00.00");
    expect(timecode.x + timecode.width, `${width} wide`).toBeLessThanOrEqual(width - 12);
    expect(timecode.x + timecode.width, `${width}: flush with the dock's content`).toBeLessThanOrEqual(transport.x + transport.width);
    expect(timecode.x + AUDIO_ROW_WIDTH, `${width}: room for the sound controls`).toBeLessThanOrEqual(transport.x + transport.width);
    expect([timecode.hidden, timecode.clipped]).toEqual([false, false]);
  }
});

test("escape closes the shortcuts modal and keeps the selection", async () => {
  const app = await studio();
  await add(app, "Add a text layer");
  expect([app.value("id:inspector-name"), app.accessibility("label:Select tool")?.selected]).toEqual(["Text 1", true]);
  await app.keyboard.press("shift+/");
  expect(app.count("id:shortcuts-modal")).toBe(1);
  await app.keyboard.press("escape");
  expect([app.count("id:shortcuts-modal"), app.value("id:inspector-name"), app.accessibility("label:Select tool")?.selected]).toEqual([0, "Text 1", true]);
});

test("mod+shift+k splits the selected clip at the playhead, and does nothing on a clip's edge", async () => {
  const app = await studio();
  await seekFrame(app, 10);
  await add(app, "Add a text layer");
  await app.keyboard.press("mod+shift+k");
  expect([app.count("id:clip-layer-1"), app.count("id:clip-layer-2")], "the playhead is on the clip's first frame").toEqual([1, 0]);
  await seekFrame(app, 30);
  await app.keyboard.press("mod+shift+k");
  expect([app.count("id:clip-layer-1"), app.count("id:clip-layer-2"), app.value("id:inspector-name"), app.enabled("label:Undo the last edit")]).toEqual([1, 1, "Text 2", true]);
  await app.press("label:Undo the last edit");
  expect(app.count("id:clip-layer-2")).toBe(0);
});

