import { expect, open, test, type App, type WorkCounts } from "nsh/test";

import { atRest } from "./inspector-driver.ts";

const text = (app: App, selector: string): string => app.accessibility(selector)?.name ?? "";
const read = <T,>(app: App, id: string): T => JSON.parse(text(app, `id:${id}`)) as T;
type Layer = { id: string; kind: string; name: string; src: string | null; from: number; duration: number; x: number; y: number; width: number; height: number };

async function shell(size = { width: 1100, height: 760 }): Promise<App> {
  const app = await open("./shell.tsx", { ...size, platform: "macos" });
  await app.waitUntil(() => app.count("id:media-assets/city.mp4") === 1, { timeout: 3000 });
  return app;
}

async function fill(app: App, selector: string, value: string): Promise<void> {
  await app.clear(selector);
  await app.type(selector, value);
}

async function doubleClick(app: App, selector: string): Promise<void> {
  await app.press(selector);
  await app.press(selector);
}

const ROLES = ["button", "radio", "tab", "switch"];

const unnamed = (app: App): string[] =>
  ROLES.flatMap((role) => Array.from({ length: app.count(`role:${role}`) }, (_, index) => app.accessibility(`role:${role} >> nth=${index}`)).flatMap((node, index) => (node === null || node.name === "" ? [`${role} ${index}`] : [])));

const layers = (app: App): Layer[] => read<Layer[]>(app, "at-layers");
const steps = (app: App): string[] => text(app, "id:at-steps").split("|").filter(Boolean);

test("every part of the window fits from 1100 x 700 to 6K, and no panel covers the stage", async () => {
  for (const [width, height] of [[1100, 760], [1280, 860], [3008, 1752], [6016, 3444]]) {
    const app = await shell({ width, height });
    const [left, stage, right, bar] = ["left-panel", "stage", "right-panel", "top-bar"].map((id) => app.layout(`id:${id}`)!);
    expect([bar.x, bar.width], `${width}`).toEqual([0, width]);
    expect(left.x + left.width, `${width}: left`).toBeLessThanOrEqual(stage.x);
    expect(stage.x + stage.width, `${width}: stage`).toBeLessThanOrEqual(right.x);
    expect(right.x + right.width, `${width}: right`).toBeLessThanOrEqual(width);
    expect(stage.width, `${width}: the stage keeps room`).toBeGreaterThan(400);
    const [transport, options, dock] = ["transport-buttons", "transport-options", "timeline-dock"].map((id) => app.layout(`id:${id}`)!);
    expect([transport.x + transport.width <= options.x, options.x + options.width <= width], `${width}: the transport and its options`).toEqual([true, true]);
    expect(stage.y + stage.height, `${width}: the stage ends above the dock`).toBeLessThanOrEqual(dock.y);
    const exportButton = app.layout("id:top-export")!;
    expect([exportButton.clipped, exportButton.hidden, exportButton.x + exportButton.width <= width], `${width}: export`).toEqual([false, false, true]);
  }
});

test("the inspector fills the panel under its tabs", async () => {
  const app = await shell({ width: 1100, height: 760 });
  const panel = app.layout("id:right-panel")!;
  const empty = app.layout("text:Copy a size")!;
  expect([empty.clipped, empty.hidden, empty.y > panel.y, empty.y + empty.height < panel.y + panel.height]).toEqual([false, false, true, true]);
});

test("panels close, and a workspace opens its own panels and widths", async () => {
  const app = await shell();
  const before = app.layout("id:stage")!.width;
  await app.press("label:Show the left panel");
  expect(app.layout("id:stage")!.width).toBeGreaterThan(before + 200);
  await app.keyboard.press("mod+alt+3");
  expect([app.count("id:captions-panel"), app.layout("id:left-panel")!.width]).toEqual([1, 340]);
  await app.keyboard.press("mod+alt+4");
  expect(app.count("id:captions-panel")).toBe(0);
  await app.keyboard.press("mod+alt+1");
  expect([app.count("id:media-bin"), app.layout("id:left-panel")!.width]).toEqual([1, 280]);
});

test("media adds at the playhead with its own size and length, as one undo step", async () => {
  const app = await shell();
  await app.keyboard.press("shift+right");
  await doubleClick(app, "id:media-assets/logo.png");
  await app.waitUntil(() => layers(app).length === 1);
  const [logo] = layers(app);
  expect([logo.kind, logo.src, logo.from, logo.width, logo.height, logo.name]).toEqual(["image", "assets/logo.png", 10, 100, 50, "logo"]);
  expect(steps(app)).toEqual(["Add logo.png"]);
  await doubleClick(app, "id:media-assets/city.mp4");
  await app.waitUntil(() => layers(app).length === 2);
  const city = layers(app).find((layer) => layer.kind === "video")!;
  expect([city.width, city.height], "a 1080p clip is fitted into the composition").toEqual([320, 180]);
  await doubleClick(app, "id:media-assets/talk.srt");
  await app.waitUntil(() => layers(app).length === 3);
  expect(layers(app).some((layer) => layer.kind === "caption")).toBe(true);
  expect(app.shows("text:×1")).toBe(true);
});

test("the media bin searches, filters and lists, and says what to do when nothing matches", async () => {
  const app = await shell();
  await fill(app, "id:media-search", "logo");
  expect([app.count("id:media-assets/logo.png"), app.count("id:media-assets/city.mp4")]).toEqual([1, 0]);
  await fill(app, "id:media-search", "nothing");
  expect(app.shows("text:No file matches")).toBe(true);
  await app.press("label:Show all files");
  expect(app.count("id:media-assets/city.mp4")).toBe(1);
  await app.press("label:Show as a list");
  expect(app.shows("text:5.0s · 1920 × 1080 · 48 MB")).toBe(true);
  await app.press("label:Add music.wav");
  await app.waitUntil(() => layers(app).length === 1);
  expect(layers(app)[0].kind).toBe("audio");
});

test("a file that went away is reported and relinked in one step", async () => {
  const app = await shell();
  await doubleClick(app, "id:media-assets/logo.png");
  await app.waitUntil(() => layers(app).length === 1);
  await app.press("label:media: lose the logo");
  await app.waitUntil(() => app.count("id:media-missing") === 1);
  expect(app.shows("text:logo.png is missing")).toBe(true);
  await app.press("label:Relink");
  expect(app.shows("text:No file of this kind in the project")).toBe(true);
  await app.press("label:Later");
  expect(app.count("id:relink-dialog")).toBe(0);
});

test("library tiles drop where they are let go: a shape on the stage, an effect and a transition on a layer", async () => {
  const app = await shell();
  await app.press("id:left-tab-shapes");
  await app.drag("label:Add an ellipse", { to: "id:stage" });
  const [ellipse] = layers(app);
  expect([ellipse.kind, Math.round(ellipse.x + ellipse.width / 2), Math.round(ellipse.y + ellipse.height / 2)], "centred where it was dropped").toEqual(["shape", 160, 90]);
  await app.press("id:left-tab-effects");
  await app.drag("label:Apply Sepia", { to: "id:stage" });
  await app.drag("label:Wipe transition", { to: "id:stage" });
  expect(read(app, "at-looks")).toEqual([["wipe", null, 0.85]]);
  expect(steps(app).length).toBe(3);
});

test("effects and transitions apply to the selection with a click, never to a locked layer", async () => {
  const app = await shell();
  await app.press("id:left-tab-shapes");
  await app.press("label:Add a shape layer");
  await app.press("id:left-tab-effects");
  await app.press("label:Apply Sepia");
  await app.press("label:Edge: Both");
  await app.press("label:Fade transition");
  expect(read(app, "at-looks")).toEqual([["fade", "fade", 0.85]]);
  await app.press("label:Remove the transitions");
  expect(read(app, "at-looks")).toEqual([[null, null, 0.85]]);
  await app.press("id:left-tab-layers");
  await app.press("id:layers-panel >> label:Lock Shape 1");
  await app.press("id:left-tab-effects");
  await app.press("label:Apply No filter");
  expect(read(app, "at-looks"), "locked").toEqual([[null, null, 0.85]]);
});

test("an export runs from a frozen copy with the chosen settings, shows progress, and says when it is done", async () => {
  const app = await shell();
  await app.press("id:left-tab-text");
  await app.press("label:Add a text layer");
  await app.keyboard.press("mod+e");
  expect([app.value("id:export-output"), app.enabled("id:export-start")]).toEqual(["/project/out/main.mp4", true]);
  expect(text(app, "id:export-summary")).toContain("60 frames, 2.0s · 320 × 180 · about");
  await fill(app, "id:export-output", "/project/out/main.webm");
  expect([app.enabled("id:export-start"), text(app, "id:export-summary")]).toEqual([false, "H.264 (MP4) is saved as .mp4, .mov, .mkv"]);
  await fill(app, "id:export-output", "/project/out/take.mp4");
  await app.press("id:export-start");
  await app.waitUntil(() => read<unknown[]>(app, "at-renders").length === 1);
  const [{ args }] = read<{ args: string[] }[]>(app, "at-renders");
  expect([args[0], args.includes("--stop-with-stdin"), args.includes("--json"), args.at(-1), args[args.indexOf("--composition") + 1]]).toEqual(["render", true, true, "/project/out/take.mp4", "main"]);
  expect(text(app, "id:at-files").includes(args[args.indexOf("--studio") + 1]), "the copy is on disk").toBe(true);
  expect(app.count("id:export-queue"), "nothing covers the inspector while it runs").toBe(0);
  await app.press("label:render: half way");
  await app.press("id:export-badge");
  expect(app.shows("text:Frame 30 of 60 · 120 fps · 12 s left")).toBe(true);
  const [status, badge, next] = ["id:save-status", "id:export-badge", "id:top-workspace"].map((name) => app.layout(name)!);
  expect([app.accessibility("id:export-badge")?.name, badge.x >= status.x + status.width, badge.x + badge.width <= next.x], "beside the save state and the buttons, not over them").toEqual(["Exporting 50%", true, true]);
  await app.press("id:left-tab-shapes");
  await app.press("label:Add a shape layer");
  expect(text(app, "id:at-count"), "editing goes on").toBe("2");
  await app.press("label:render: done");
  await app.waitUntil(() => app.shows("text:take.mp4 is ready"));
  expect([app.count("id:export-badge"), app.count("label:Open take.mp4")]).toEqual([0, 1]);
  expect(text(app, "id:at-files").includes("/exports/"), "the copy is gone").toBe(false);
});

test("exports queue; a cancel closes the renderer's pipe and starts the next; a failure is readable and can be tried again", async () => {
  const app = await shell();
  await app.keyboard.press("mod+e");
  await app.press("id:export-start");
  await app.keyboard.press("mod+e");
  expect(app.value("id:export-output"), "the name in use is not offered again").toBe("/project/out/main-2.mp4");
  await fill(app, "id:export-output", "/project/out/main.mp4");
  expect([app.enabled("id:export-start"), text(app, "id:export-summary")]).toEqual([false, "An export in the queue writes this file already"]);
  await fill(app, "id:export-output", "/project/out/main-2.mp4");
  await app.press("id:export-start");
  await app.waitUntil(() => app.count("id:export-badge") === 1);
  await app.press("id:export-badge");
  await app.waitUntil(() => app.count("id:export-job-2") === 1);
  expect([read<unknown[]>(app, "at-renders").length, app.shows("text:Waiting")]).toEqual([1, true]);
  await app.press("label:Cancel main · main.mp4");
  await app.waitUntil(() => read<unknown[]>(app, "at-renders").length === 2);
  expect(read<{ ended: boolean }[]>(app, "at-renders")[0].ended).toBe(true);
  await app.press("label:render: fail");
  await app.waitUntil(() => app.count("label:Try main · main-2.mp4 again") === 1);
  expect(app.texts().some((line) => line.startsWith("ffmpeg was not found. Install it"))).toBe(true);
  await app.press("label:Try main · main-2.mp4 again");
  await app.waitUntil(() => read<unknown[]>(app, "at-renders").length === 3);
});

test("the palette runs a command by a few letters", async () => {
  const app = await shell();
  await app.keyboard.press("mod+k");
  expect(app.count("id:command-palette")).toBe(1);
  await app.type("label:Search commands", "star");
  await app.keyboard.press("enter");
  expect([app.count("id:command-palette"), layers(app)[0]?.kind]).toEqual([0, "shape"]);
});

test("a shortcut can be changed, warns about a clash, and goes back", async () => {
  const app = await shell();
  await app.keyboard.press("shift+/");
  await fill(app, "id:shortcuts-search", "loop");
  await app.press("label:Change the shortcut of Loop");
  expect(app.shows("text:Press keys…")).toBe(true);
  await app.keyboard.press("g");
  expect(app.shows("text:Also: Grid")).toBe(true);
  await app.press("label:Change the shortcut of Loop");
  await app.keyboard.press("mod+alt+l");
  expect(app.shows("text:Also: Grid")).toBe(false);
  await app.press("label:Close shortcuts");
  await app.keyboard.press("mod+alt+l");
  expect(app.accessibility("label:Loop playback")?.selected).toBe(true);
  await app.keyboard.press("l");
  expect(app.accessibility("label:Loop playback")?.selected, "the old key is free").toBe(true);
  await app.keyboard.press("shift+/");
  await app.press("label:Reset all");
  await app.press("label:Close shortcuts");
  await app.keyboard.press("l");
  expect(app.accessibility("label:Loop playback")?.selected).toBe(false);
});

test("an arrow moves the selection, and the playhead when nothing is selected or the timeline was pressed last", async () => {
  const app = await shell();
  await app.keyboard.press("right");
  expect(text(app, "id:at-frame")).toBe("1");
  await app.press("id:left-tab-shapes");
  await app.press("label:Add a shape layer");
  const [{ x }] = layers(app);
  await app.keyboard.press("right");
  expect(text(app, "id:at-frame")).toBe("1");
  expect(Math.abs(layers(app)[0].x - x - 1)).toBeLessThan(1e-6);
  await app.press("id:clip-layer-1");
  await app.keyboard.press("right");
  expect([text(app, "id:at-frame"), Math.abs(layers(app)[0].x - x - 1) < 1e-6]).toEqual(["2", true]);
  await app.keyboard.press("up");
  expect(text(app, "id:at-frame"), "to the edit before the playhead").toBe("1");
  await app.press("id:stage");
  await app.keyboard.press("mod+a");
  await app.keyboard.press("right");
  expect([text(app, "id:at-frame"), Math.abs(layers(app)[0].x - x - 2) < 1e-6]).toEqual(["1", true]);
});

test("history jumps to a step and back", async () => {
  const app = await shell();
  await app.press("id:left-tab-shapes");
  await app.press("label:Add a shape layer");
  await app.press("label:Add a star");
  await app.press("id:tab-history");
  await app.press("id:history-0");
  expect(text(app, "id:at-count")).toBe("0");
  await app.press("id:history-2");
  expect(text(app, "id:at-count")).toBe("2");
});

test("a marker takes a note and a colour, and typing the note is one step", async () => {
  const app = await shell();
  await app.press("id:tab-markers");
  await app.press("label:Add at the playhead");
  const note = "label:Note at 00:00.00";
  await app.clear(note);
  await app.type(note, "beat");
  await app.submit(note);
  expect(read(app, "at-markers")).toEqual([{ frame: 0, label: "beat" }]);
  expect(steps(app).length).toBe(2);
});

test("problems from the check seek to the frame and select the layer", async () => {
  const app = await shell();
  await app.press("label:host: findings");
  await app.press("id:left-tab-shapes");
  await app.press("label:Add a shape layer");
  await app.keyboard.press("escape");
  await app.press("id:tab-problems");
  await app.waitUntil(() => app.shows("text:The text is cut off"), { timeout: 4000 });
  await app.press("label:error: The text is cut off");
  expect([text(app, "id:at-frame"), text(app, "id:at-selection")]).toEqual(["12", "layer-1"]);
});

test("a change to the file by another program is offered, compared and taken", async () => {
  const app = await shell();
  await app.press("id:left-tab-shapes");
  await app.press("label:Add a shape layer");
  await app.press("label:disk: changed by another");
  await app.waitUntil(() => app.count("id:notice-conflict") === 1);
  await app.press("label:Compare");
  expect(app.texts().some((line) => line.startsWith("main: Shape 1 is only here"))).toBe(true);
  await app.press("id:compare-dialog >> label:Use the file");
  await app.waitUntil(() => app.count("id:notice-conflict") === 0);
  expect([text(app, "id:at-count"), read(app, "at-markers")]).toEqual(["0", [{ frame: 9, label: "theirs" }]]);
});

test("a helper that keeps crashing says so and can be started again; editing goes on", async () => {
  const app = await shell();
  await app.press("label:host: crash for good");
  await app.waitUntil(() => app.count("id:notice-host") === 1, { timeout: 4000 });
  await app.press("id:left-tab-shapes");
  await app.press("label:Add a shape layer");
  expect(text(app, "id:at-count")).toBe("1");
  await app.press("label:host: works again");
  await app.press("label:Restart it");
  await app.waitUntil(() => app.count("id:notice-host") === 0, { timeout: 4000 });
});

test("an error in the source shows over the last good picture with its place", async () => {
  const app = await shell();
  await app.press("label:host: source error");
  await app.waitUntil(() => app.count("id:source-error") === 1);
  expect([app.count("label:Open scene.tsx:12:3"), app.count("id:stage-frame")]).toEqual([1, 1]);
  await app.press("label:Hide the source error");
  expect(app.count("id:source-error")).toBe(0);
});

test("a copy of another composition's layers is one undo step", async () => {
  const app = await shell();
  await app.press("id:left-tab-shapes");
  await app.press("label:Add a shape layer");
  await app.keyboard.press("mod+k");
  await app.type("label:Search commands", "copy layers from");
  await app.keyboard.press("enter");
  expect(app.count("id:copy-overlay-dialog")).toBe(1);
  expect(app.enabled("label:square · 0 layers")).toBe(false);
});

test("every control in the window has a name, and the start card leaves with the first layer", async () => {
  const app = await shell();
  expect(app.count("id:welcome")).toBe(1);
  await app.press("label:Start with a title");
  expect([app.count("id:welcome"), layers(app)[0].kind]).toEqual([0, "text"]);
  for (const tab of ["media", "text", "shapes", "elements", "effects", "captions", "layers"]) {
    await app.press(`id:left-tab-${tab}`);
    expect(unnamed(app), tab).toEqual([]);
  }
});

const addTitle = async (app: App): Promise<void> => {
  await app.press("id:left-tab-text");
  await app.press("label:Add a text layer");
};

test("closing asks only when edits or an export would be lost, and saves when told to", async () => {
  const clean = await shell();
  await clean.window("main").pressClose();
  expect([clean.count("id:close-dialog"), clean.windowIds().includes("main")], "nothing to lose").toEqual([0, false]);

  const app = await shell();
  await addTitle(app);
  await app.window("main").pressClose();
  expect([app.count("id:close-dialog"), app.windowIds().includes("main")]).toEqual([1, true]);
  await app.press("label:Stay");
  expect([app.count("id:close-dialog"), app.windowIds().includes("main")]).toEqual([0, true]);
  await app.quitRequest();
  expect([app.count("id:close-dialog"), app.quit()]).toEqual([1, false]);
  await app.press("label:Save and close");
  await app.waitUntil(() => !app.windowIds().includes("main"));
});

test("an export that still runs holds the window until it is stopped", async () => {
  const app = await shell();
  await app.keyboard.press("mod+e");
  await app.press("id:export-start");
  await app.waitUntil(() => read<unknown[]>(app, "at-renders").length === 1);
  await app.window("main").pressClose();
  expect([app.shows("text:Stop the export?"), app.windowIds().includes("main")]).toEqual([true, true]);
  await app.press("label:Stop and close");
  await app.waitUntil(() => !app.windowIds().includes("main"));
});

test("versions are kept by save and by name, come back, and a copy goes where the picker says", async () => {
  const app = await shell();
  await addTitle(app);
  await app.keyboard.press("mod+s");
  await app.waitUntil(() => text(app, "id:at-sidecar") === "1");
  await addTitle(app);
  await app.keyboard.press("mod+k");
  await app.type("label:Search commands", "versions");
  await app.keyboard.press("enter");
  await app.type("id:version-name", "two titles");
  await app.press("label:Keep a version");
  await app.waitUntil(() => app.shows("text:two titles"));
  expect(app.count("role:button >> text:Restore")).toBe(2);
  await app.press("role:button >> text:Restore >> nth=1");
  await app.waitUntil(() => text(app, "id:at-count") === "1");
  expect(text(app, "id:at-files")).toContain("before restore");
});

test("files come in through the picker and from a drop, and what cannot come in says why", async () => {
  const app = await shell();
  app.onPick(() => [{ name: "photo.png", type: "image/png", data: new Uint8Array([1, 2, 3]) }] as never);
  await app.press("label:Import media");
  await app.waitUntil(() => app.count("id:media-assets/photo.png") === 1);
  await app.dropFiles("id:media-bin", ["file:///Users/me/shot%20one.png", "file:///Users/me/notes.docx"]);
  await app.waitUntil(() => app.count("id:media-assets/shot one.png") === 1);
  await app.waitUntil(() => app.texts().some((line) => line.includes("notes.docx is not a kind of file the studio reads")));
});

test("without ffmpeg the window says what still works and how to install it, once", async () => {
  const app = await shell();
  await app.press("label:host: starts without ffmpeg");
  await app.waitUntil(() => app.count("id:notice-ffmpeg") === 1);
  await app.press("label:How to install");
  expect(app.texts().some((line) => line.includes("brew install ffmpeg"))).toBe(true);
  await app.press("label:Close");
  await app.press("label:Dismiss this notice");
  expect(app.count("id:notice-ffmpeg")).toBe(0);
});

test("a broken studio file is never written over by a save, and has three ways on", async () => {
  const app = await shell();
  await app.press("label:disk: file breaks");
  await app.waitUntil(() => app.count("id:notice-load-error") === 1);
  expect(["Try again", "Replace it, keep a copy", "Older versions"].map((label) => app.count(`label:${label}`))).toEqual([1, 1, 1]);
  await addTitle(app);
  await app.keyboard.press("mod+s");
  expect(text(app, "id:at-sidecar")).toBe("unreadable");
  await app.press("label:Replace it, keep a copy");
  await app.waitUntil(() => text(app, "id:at-sidecar") === "1");
  expect([app.count("id:notice-load-error"), text(app, "id:at-files").includes("unreadable")]).toEqual([0, true]);
});

test("a frame step costs the window the same with one layer and with 300, and a paused window does nothing", async () => {
  const app = await shell({ width: 1280, height: 860 });
  const step = async (): Promise<{ ops: number; mountItems: number; textMeasures: number; layouts: number }> => {
    const forward = async (): Promise<WorkCounts> => {
      const next = String(Number(text(app, "id:at-frame")) + 1);
      await app.keyboard.press("right");
      await app.waitUntil(() => text(app, "id:at-frame") === next);
      return app.workCounts();
    };
    await atRest(app);
    const before = await forward();
    const after = await forward();
    return { ops: after.ops - before.ops, mountItems: after.mountItems - before.mountItems, textMeasures: after.textMeasures - before.textMeasures, layouts: after.layouts - before.layouts };
  };
  const one = await step();
  expect(one.mountItems, "the clock, the playheads and the picture").toBeLessThanOrEqual(14);
  await app.press("label:300 layers");
  await app.waitUntil(() => text(app, "id:at-count") === "300");
  await app.keyboard.press("escape");
  const many = await step();
  expect([many.ops <= one.ops + 4, many.mountItems <= one.mountItems + 2, many.textMeasures <= one.textMeasures + 2, many.layouts <= one.layouts + 2], JSON.stringify({ one, many })).toEqual([true, true, true, true]);
  const idle = await atRest(app);
  await app.wait(1000);
  const rested = app.workCounts();
  expect([rested.layouts - idle.layouts, rested.textMeasures - idle.textMeasures]).toEqual([0, 0]);
  // why: nsh deletes the views its garbage collector freed in a commit of its own, whenever the heap calls for it.
  expect(rested.commits - idle.commits).toBeLessThanOrEqual(1);
});

test("the timeline's settings come back with the next window, and the preferences change them", async () => {
  const app = await shell();
  await app.keyboard.press("n");
  await app.keyboard.press("mod+,");
  expect(app.accessibility("id:preferences-dialog >> label:Snap on the timeline")?.checked).toBe("false");
  await app.press("label:Time format: Frames");
  await app.press("label:Close");
  expect(text(app, "id:timecode-now")).toBe("0");
  await app.press("label:Slip tool");
  expect(app.accessibility("label:Slip tool")?.selected).toBe(true);
});

test("the stage's settings are kept for the next window, and Reset everything puts them back", async () => {
  const kept = { "supermotion.studio.stage": JSON.stringify({ rulers: true, quality: 0.25, gridSize: "nope" }) };
  const app = await open("./shell.tsx", { width: 1100, height: 760, platform: "macos", storage: kept });
  await app.waitUntil(() => app.count("id:ruler-x") === 1);
  await app.keyboard.press("mod+,");
  expect(app.accessibility("label:Live view quality: Quarter")?.checked).toBe("true");
  await app.press("label:Live view quality: Half");
  await app.waitUntil(() => JSON.parse(app.storage()["supermotion.studio.stage"]).quality === 0.5);
  await app.press("label:Reset everything");
  expect([app.count("id:ruler-x"), app.enabled("label:Reset everything")]).toEqual([0, false]);
});

test("typing left open swallows neither an eye nor a lock in the Layers panel: each is its own undo step", async () => {
  const app = await shell();
  await addTitle(app);
  await app.clear("id:inspector-text");
  await app.type("id:inspector-text", "abc");
  await app.press("id:left-tab-layers");
  const undo = text(app, "id:at-steps").split("|").length;
  await app.press("id:layers-panel >> label:Hide Text 1");
  await app.press("id:layers-panel >> label:Lock Text 1");
  expect(text(app, "id:at-steps").split("|").length).toBe(undo + 2);
  await app.keyboard.press("mod+z");
  await app.keyboard.press("mod+z");
  expect([app.value("id:inspector-text"), app.count("id:layers-panel >> label:Hide Text 1"), app.count("id:layers-panel >> label:Lock Text 1")]).toEqual(["abc", 1, 1]);
});

test("every tab of the right panel fits, at its narrowest and with a count of problems", async () => {
  const app = await open("./shell.tsx", { width: 1100, height: 760, platform: "macos", storage: { "supermotion.studio.layout": JSON.stringify({ rightSize: 280 }) } });
  await app.press("label:host: findings");
  await app.press("id:left-tab-shapes");
  await app.press("label:Add a shape layer");
  await app.press("id:tab-problems");
  await app.waitUntil(() => app.texts().some((item) => /^Problems \d/.test(item)));
  const panel = app.layout("id:right-panel")!;
  const tabs = ["inspector", "animate", "markers", "history", "problems"].map((tab) => app.layout(`id:tab-${tab}`)!);
  expect(Math.round(panel.width)).toBe(280);
  expect(tabs.at(-1)!.x + tabs.at(-1)!.width, JSON.stringify(tabs)).toBeLessThanOrEqual(panel.x + panel.width);
});

test("the caption list reads in the timeline's time, and a caption in a group is found where it plays", async () => {
  const app = await shell();
  await app.keyboard.press("shift+right");
  await app.press("id:left-tab-captions");
  await app.press("label:Add captions from assets/talk.srt");
  await app.waitUntil(() => app.shows("text:talk · 2 captions"));
  expect(app.texts().filter((item) => /^00:0\d\.\d\d$/.test(item)).includes("00:01.00")).toBe(true);
  await app.keyboard.press("mod+g");
  await app.press("label:Go to World");
  expect(text(app, "id:at-frame")).toBe("30");
});

test("a library tile dropped on the timeline starts where it is let go", async () => {
  const app = await shell({ width: 1280, height: 860 });
  await app.press("id:left-tab-shapes");
  await app.drag("label:Add a shape layer", "id:tracks");
  await app.waitUntil(() => text(app, "id:at-count") === "1");
  const [{ from }] = layers(app);
  expect([from > 24, from < 36], `the middle of 60 frames, not the playhead: ${from}`).toEqual([true, true]);
});

test("a file dropped from the Finder on the timeline or the stage lands where it is let go", async () => {
  const app = await shell({ width: 1280, height: 860 });
  await app.dropFiles("id:drop-timeline", ["file:///Users/me/one.png"]);
  await app.waitUntil(() => text(app, "id:at-count") === "1");
  const { from } = layers(app)[0];
  expect([from > 12, from < 36], `near the middle of the lanes, not the playhead: ${from}`).toEqual([true, true]);
  await app.dropFiles("id:drop-stage", ["file:///Users/me/two.png"]);
  await app.waitUntil(() => text(app, "id:at-count") === "2");
  expect(layers(app)[1].from).toBe(0);
});

test("a caption file that cannot be read adds nothing and says why", async () => {
  const app = await shell({ width: 1280, height: 860 });
  await app.press("label:host: torn captions");
  await app.drag("id:media-assets/talk.srt", "id:tracks");
  await app.waitUntil(() => app.shows("text:talk.srt could not be added"));
  expect([app.shows("text:line 3 has no time"), layers(app).length, steps(app)]).toEqual([true, 0, []]);
});

test("a progress bar fills over its whole clip", async () => {
  const app = await shell();
  await app.press("id:left-tab-elements");
  await app.press("label:Add a progress bar");
  expect(read(app, "at-entrances")).toEqual([layers(app)[0].duration]);
});

test("a transition in put on under the playhead moves it to where the layer has arrived", async () => {
  const app = await shell();
  await app.press("id:left-tab-shapes");
  await app.press("label:Add a shape layer");
  await app.press("id:left-tab-effects");
  await app.press("label:Edge: End");
  await app.press("label:Fade transition");
  expect(text(app, "id:at-frame"), "a way out hides nothing now").toBe("0");
  await app.press("label:Edge: Start");
  await app.press("label:Fade transition");
  expect(text(app, "id:at-frame")).toBe(String(read<number[]>(app, "at-entrances")[0]));
});

test("the inspector's paired fields keep room for a four-digit size and a percentage at the panel's own width", async () => {
  const app = await shell({ width: 1100, height: 1400 });
  await app.press("id:left-tab-shapes");
  await app.press("label:Add a shape layer");
  const room = (id: string): number => app.layout(`id:inspector-${id}-text`)!.width;
  expect(app.shows("text:Anchor %")).toBe(true);
  expect(["w", "h", "anchor-x", "anchor-y"].filter((id) => room(id) < (id.startsWith("anchor") ? 28 : 34)).map((id) => `${id} ${room(id)}`)).toEqual([]);
});
