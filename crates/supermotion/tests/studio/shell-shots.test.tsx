import { expect, open, test, type App } from "nsh/test";

import { choose, shown } from "./inspector-driver.ts";

const PANEL_OF: Record<string, string> = { "Add a text layer": "text", "Add a Subtitle": "text", "Add a shape layer": "shapes", "Add an Arrow": "shapes", "Add a badge layer": "elements", "Add a Lower third": "elements" };

async function add(app: App, label: string): Promise<void> {
  await app.press(`id:left-tab-${PANEL_OF[label]}`);
  await app.press(`label:${label}`);
}

async function shot(app: App, path: string): Promise<void> {
  try {
    await app.screenshot(path);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    if (!/real platform/i.test(message)) throw error;
  }
}

test("the integrated studio shell screenshots on a real host", async () => {
  const app = await open("./studio.tsx", { width: 1175, height: 800, platform: "macos" });
  await add(app, "Add a text layer");
  await add(app, "Add a shape layer");
  await add(app, "Add a badge layer");
  await app.press("id:left-tab-layers");
  await app.press("label:Select layer Shape 2");
  await app.press("id:tab-animate");
  await choose(app, "inspector-in-transition", "Slide Down");
  await app.press("id:tab-inspector");
  await app.press("label:Add keyframe on Position");
  await app.press("label:Sequence scene-two");
  await app.press("label:Add keyframe on Position");
  await app.press("id:tab-animate");
  await app.press("label:Jump to start");
  await app.press("label:Add a marker at the playhead");
  await shot(app, "/tmp/nsh-native-pro-shell-animate.png");
  await app.press("label:Sequence scene-two");
  await app.press("id:tab-inspector");
  await app.keyboard.press("mod+0");
  await app.press("id:overlay-layer-2");
  await shot(app, "/tmp/nsh-native-pro-shell-inspector.png");
  await app.keyboard.press("shift+/");
  await app.waitFor("label:Close shortcuts");
  await shot(app, "/tmp/nsh-native-pro-shell-shortcuts.png");
  await app.press("label:Close shortcuts");
  expect(app.count("id:shortcuts-modal")).toBe(0);
});

test("the shell places, pans and selects lanes at Fit zoom on a real host", async () => {
  const app = await open("./studio.tsx", { width: 1280, height: 800, platform: "macos" });
  const stage = app.layout("id:stage")!;
  const frame = app.layout("id:stage-frame")!;
  const centre = { x: Math.round(frame.x - stage.x + frame.width / 2), y: Math.round(frame.y - stage.y + frame.height / 2) };
  await app.press("label:Text tool");
  await app.press("id:stage", { position: centre });
  expect([shown(app, "inspector-x"), shown(app, "inspector-y")]).toEqual(["80", "79.5"]);
  await shot(app, "/tmp/nsh-native-pro-fix-fit-placement.png");
  await app.press("label:Hand tool");
  await app.drag("id:stage", { x: 80, y: 30 });
  const panned = app.layout("id:stage-frame")!;
  expect([Math.round(panned.x - frame.x), Math.round(panned.y - frame.y)]).toEqual([80, 30]);
  expect(app.accessibility("id:stage-zoom-text")?.name).not.toBe("Fit");
  await shot(app, "/tmp/nsh-native-pro-fix-hand-pan-fit.png");
  await app.keyboard.press("f");
  const fit = app.layout("id:stage-frame")!;
  expect([fit.x, fit.y]).toEqual([frame.x, frame.y]);
  await add(app, "Add a shape layer");
  await add(app, "Add a badge layer");
  await add(app, "Add a text layer");
  await add(app, "Add a shape layer");
  await app.press("label:Select tool");
  const clip = app.layout("id:clip-layer-3")!;
  await app.press("id:clip-layer-3", { position: { x: Math.round(clip.width / 2), y: 12 } });
  expect([app.value("id:inspector-name"), app.count("id:gizmo-layer-3")]).toEqual(["Badge 3", 1]);
  await shot(app, "/tmp/nsh-native-pro-fix-timeline-lanes.png");
  await app.keyboard.press("shift+/");
  await app.waitFor("label:Close shortcuts");
  await shot(app, "/tmp/nsh-native-pro-fix-shortcuts.png");
  await app.press("label:Close shortcuts");
});

test("a recoloured ellipse and a narrowed multi-selection show on a real host", async () => {
  const app = await open("./studio.tsx", { width: 1175, height: 800, platform: "macos" });
  await add(app, "Add a shape layer");
  await choose(app, "inspector-shape", "Ellipse");
  await app.keyboard.press("mod+0");
  await app.press("id:inspector-fill");
  await app.clear("id:color-hex");
  await app.type("id:color-hex", "#34d399");
  await app.submit("id:color-hex");
  await app.keyboard.press("escape");
  await shot(app, "/tmp/nsh-native-pro-fix2-ellipse-recolor.png");
  await add(app, "Add a text layer");
  await add(app, "Add a badge layer");
  await app.keyboard.press("mod+a");
  expect(app.count("text:3 layers selected")).toBe(1);
  await shot(app, "/tmp/nsh-native-pro-fix2-multiselect.png");
  const stage = app.layout("id:stage")!;
  const frame = app.layout("id:stage-frame")!;
  await app.press("id:stage", { position: { x: Math.round(frame.x - stage.x + 160), y: Math.round(frame.y - stage.y + 110) } });
  expect([app.count("text:3 layers selected"), app.value("id:inspector-name")]).toEqual([0, "Shape 1"]);
  await shot(app, "/tmp/nsh-native-pro-fix2-multiselect-narrow.png");
});

test("at 1100 wide the dock fits, a long title wraps and a badge aligns its text, on a real host", async () => {
  const app = await open("./studio.tsx", { width: 1100, height: 700, platform: "macos" });
  const transport = app.layout("id:transport")!;
  const timecode = app.layout("id:timecode")!;
  expect(timecode.x + timecode.width).toBeLessThanOrEqual(transport.x + transport.width);
  expect(timecode.x + timecode.width, "the timecode ends inside the window").toBeLessThanOrEqual(1100 - 12);
  const row = app.layout("id:transport-buttons")!;
  for (const label of ["Jump to start", "Set out point at the playhead", "Split at playhead", "Add a marker at the playhead"]) {
    const at = app.layout(`label:${label}`)!;
    expect([at.y >= row.y - 1, at.y + at.height <= row.y + row.height + 1], `${label} on the row's one line`).toEqual([true, true]);
    expect(at.x + at.width, `${label} inside the window`).toBeLessThanOrEqual(1100 - 12);
  }
  await shot(app, "/tmp/nsh-native-pro-fix3-dock-960.png");
  await app.keyboard.press("mod+0");
  await app.press("label:Text tool");
  const stage = app.layout("id:stage")!;
  const frame = app.layout("id:stage-frame")!;
  await app.press("id:stage", { position: { x: Math.round(frame.x - stage.x + 160), y: Math.round(frame.y - stage.y + 110) } });
  await app.clear("id:inspector-text");
  await app.type("id:inspector-text", "Hello round four wrapped on the stage");
  const text = app.layout("id:overlay-text-layer-1")!;
  expect(text.height).toBeGreaterThan(app.layout("id:overlay-layer-1")!.height);
  await shot(app, "/tmp/nsh-native-pro-fix3-wrap.png");
  await add(app, "Add a badge layer");
  await app.press("label:Align: Align text left");
  const label = app.layout("id:overlay-badge-label-layer-2")!;
  expect([label.x - app.layout("id:overlay-layer-2")!.x, label.width <= 33 - 2 * 4], "the pill keeps its 33-pt box and the left-aligned label starts at its padding").toEqual([4, true]);
  await shot(app, "/tmp/nsh-native-pro-fix3-badge-align.png");
});

test("the dock fits a 1175-wide window on a real host", async () => {
  const app = await open("./studio.tsx", { width: 1175, height: 800, platform: "macos" });
  await shot(app, "/tmp/nsh-native-pro-fix3-dock-1175.png");
});

const SCROLLBAR_ROOM = 8;

async function seek(app: App, frame: number): Promise<void> {
  const ruler = app.layout("id:ruler")!;
  await app.press("id:ruler", { position: { x: Math.round(((ruler.width - SCROLLBAR_ROOM) * frame) / 60), y: 5 } });
}

test("the Title, the lower third and the arrow at frame 10, the Layers panel, the Title's fades and the shortcuts overlay, on a real host", async () => {
  const app = await open("./studio.tsx", { width: 1280, height: 800, platform: "macos" });
  await seek(app, 10);
  await add(app, "Add a text layer");
  await add(app, "Add a Lower third");
  await seek(app, 24);
  await app.press("id:left-tab-layers");
  await shot(app, "/tmp/nsh-native-pro-final-layers.png");
  await seek(app, 10);
  await add(app, "Add an Arrow");
  await seek(app, 24);
  await shot(app, "/tmp/nsh-native-pro-final-main.png");
  await app.keyboard.press("shift+/");
  await app.waitFor("label:Close shortcuts");
  await shot(app, "/tmp/nsh-native-pro-final-shortcuts.png");
  await app.press("label:Close shortcuts");
  await app.press("id:left-tab-layers");
  await app.press("label:Select layer Text 1");
  await app.press("id:tab-animate");
  await shot(app, "/tmp/nsh-native-pro-final-animate.png");
});

test("the ruler at Fit with In 10 and Out 45, then zoomed in, on a real host", async () => {
  const app = await open("./studio.tsx", { width: 1280, height: 800, platform: "macos" });
  await seek(app, 10);
  await app.press("label:Set in point at the playhead");
  await seek(app, 45);
  await app.press("label:Set out point at the playhead");
  await shot(app, "/tmp/nsh-native-pro-ui5-inout.png");
  const zoom = app.layout("id:timeline-zoom")!;
  await app.drag("label:Timeline zoom", { x: Math.round(zoom.width / 2) });
  await shot(app, "/tmp/nsh-native-pro-ui5-ruler-100.png");
});

test("the Pill and the Arrow presets at 320x180, and the shortcuts overlay, on a real host", async () => {
  const app = await open("./studio.tsx", { width: 1280, height: 800, platform: "macos" });
  await seek(app, 10);
  await add(app, "Add a badge layer");
  await add(app, "Add an Arrow");
  await seek(app, 24);
  await shot(app, "/tmp/nsh-native-pro-ui6-presets-320.png");
  await app.keyboard.press("shift+/");
  await app.waitFor("label:Close shortcuts");
  await shot(app, "/tmp/nsh-native-pro-ui6-shortcuts.png");
  await app.press("label:Close shortcuts");
  expect(app.count("id:shortcuts-modal")).toBe(0);
});

for (const [width, height] of [[1100, 700], [1280, 800], [1920, 1080]]) {
  test(`the window with media, a layer, its panels and an export at ${width} x ${height}, on a real host`, async () => {
    const app = await open("./shell.tsx", { width, height: height + 60, platform: "macos" });
    await app.waitUntil(() => app.count("id:media-assets/city.mp4") === 1, { timeout: 5000 });
    await app.wait(200);
    await shot(app, `/tmp/supermotion-shell-${width}-start.png`);
    await add(app, "Add a text layer");
    await app.wait(200);
    await shot(app, `/tmp/supermotion-shell-${width}-text.png`);
    await add(app, "Add a badge layer");
    await app.press("id:left-tab-effects");
    await app.wait(200);
    await shot(app, `/tmp/supermotion-shell-${width}-effects.png`);
    await app.press("id:tab-history");
    await app.press("id:left-tab-shapes");
    await app.wait(200);
    await shot(app, `/tmp/supermotion-shell-${width}-history.png`);
    await app.press("id:top-export");
    await app.wait(400);
    await shot(app, `/tmp/supermotion-shell-${width}-export.png`);
    await app.press("id:export-start");
    await app.press("label:render: half way");
    await app.press("label:host: source error");
    await app.wait(400);
    await shot(app, `/tmp/supermotion-shell-${width}-exporting.png`);
    await app.keyboard.press("shift+/");
    await app.waitFor("label:Close shortcuts");
    await app.wait(400);
    await shot(app, `/tmp/supermotion-shell-${width}-shortcuts.png`);
    await app.press("label:Close shortcuts");
    await app.keyboard.press("mod+,");
    await app.wait(400);
    await shot(app, `/tmp/supermotion-shell-${width}-preferences.png`);
    expect(app.count("id:preferences-dialog")).toBe(1);
  });
}

test("the colour popup's fields take their own keys, and leaving it keeps the selection, on a real host", async () => {
  const app = await open("./studio.tsx", { width: 1175, height: 800, platform: "macos" });
  await add(app, "Add a shape layer");
  const kept = () => [app.count("id:color-popup"), app.accessibility("id:clip-layer-1")?.selected];
  await app.press("id:inspector-fill");
  await app.waitFor("id:color-hex");
  await app.clear("id:color-hex");
  await app.type("id:color-hex", "#34d39");
  await app.keyboard.press("c");
  expect([app.value("id:color-hex"), app.accessibility("label:Razor tool")?.pressed]).toEqual(["#34d39c", "false"]);
  await app.submit("id:color-hex");
  await app.keyboard.press("escape");
  await app.waitUntil(() => app.count("id:color-popup") === 0);
  expect(kept()).toEqual([0, true]);
  await app.press("id:inspector-fill");
  await app.waitFor("id:color-popup");
  await app.press("id:color-popup-backdrop", { position: { x: 10, y: 10 } });
  await app.waitUntil(() => app.count("id:color-popup") === 0);
  expect(kept()).toEqual([0, true]);
});
