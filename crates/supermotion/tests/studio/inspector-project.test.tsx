import { expect, open, test, type App } from "nsh/test";

import { exportDisabled } from "../../../../tsx/native-studio-inspector";

type Seen = { layers: { id: string; visible: boolean; locked: boolean; text: string | null }[]; selection: string[]; undo: number; tab: string; load: string; save: string; mp4: string; saved: string; frame: number; loop: boolean; safeAreas: boolean; grid: boolean };

const sidebar = (): Promise<App> => open("./inspector-project.tsx", { width: 760, height: 900, platform: "macos" });
const named = (app: App, selector: string): string => app.accessibility(selector)?.name ?? "";
const seen = (app: App): Seen => JSON.parse(named(app, "id:report")) as Seen;
const order = (app: App): string[] => seen(app).layers.map(({ id }) => id);
const checked = (app: App, label: string): boolean => app.accessibility(`label:${label}`)?.checked === "true";
const actions = (app: App): boolean[] => ["save", "export", "copy"].map((id) => app.enabled(`id:project-${id}`));
const NOT_LOADED = 'text:Not loaded: main: layers[0].kind must be text, shape, badge or image, got "sticker". The file was left unchanged; Save and Export are off until it loads.';

async function layered(...kinds: string[]): Promise<App> {
  const app = await sidebar();
  for (const kind of kinds) {
    await app.press("id:tab-layers");
    await app.press(`label:Layers: add ${kind}`);
  }
  await app.press("id:tab-layers");
  return app;
}

test("the tabs switch the panel", async () => {
  const app = await sidebar();
  for (const [id, words] of [["animate", "Select a layer to animate it"], ["layers", "No overlay layers yet"], ["project", "Sidecar"], ["inspector", "Composition"]]) {
    await app.press(`id:tab-${id}`);
    expect([seen(app).tab, app.shows(`text:${words}`)], id).toEqual([id, true]);
  }
});

test("the Layers tab lists layers topmost first, and reorders, hides, locks and picks them", async () => {
  const app = await layered("text", "shape", "badge");
  const row = (name: string): number => app.layout(`label:Select layer ${name}`)!.y;
  expect([row("Badge 3") < row("Shape 2"), row("Shape 2") < row("Text 1")]).toEqual([true, true]);
  await app.press("label:Send Badge 3 backward");
  expect(order(app)).toEqual(["layer-1", "layer-3", "layer-2"]);
  await app.press("label:Select layer Text 1");
  await app.press("label:Bring Text 1 to front");
  expect(order(app)).toEqual(["layer-3", "layer-2", "layer-1"]);
  await app.press("label:Send Text 1 to back");
  await app.press("label:Send Text 1 backward");
  expect(order(app)).toEqual(["layer-1", "layer-3", "layer-2"]);
  await app.press("label:Lock Text 1");
  expect([seen(app).layers[0].locked, app.enabled("label:Bring Text 1 forward"), app.enabled("label:Unlock Text 1")]).toEqual([true, false, true]);
  await app.press("label:Visibility of Text 1");
  expect(seen(app).layers[0].visible).toBe(false);
  await app.press("label:Seek to sequence scene-two");
  expect(seen(app).frame).toBe(20);
});

test("Shift adds a row to the selection", async () => {
  const app = await layered("text", "shape");
  await app.keyboard.down("shift");
  await app.press("label:Select layer Text 1");
  await app.keyboard.up("shift");
  expect(seen(app).selection).toEqual(["layer-2", "layer-1"]);
});

test("typing left open swallows neither a reorder, an eye nor a lock: each is its own undo step", async () => {
  const app = await layered("text", "shape");
  await app.press("label:Select layer Text 1");
  await app.press("id:tab-inspector");
  await app.clear("id:inspector-text");
  await app.type("id:inspector-text", "abc");
  await app.press("id:tab-layers");
  const { undo } = seen(app);
  for (const label of ["Bring Text 1 forward", "Visibility of Text 1", "Lock Text 1"]) {
    await app.press(`label:${label}`);
    expect(seen(app).undo, label).toBe(undo + 1);
    await app.press("label:Undo");
    expect([order(app), seen(app).layers[0]], label).toEqual([["layer-1", "layer-2"], { id: "layer-1", visible: true, locked: false, text: "abc" }]);
  }
  await app.press("label:Undo");
  expect(seen(app).layers[0].text).toBe("Title");
});

test("the Project tab shows the composition, the sidecar's state and the TSX, copies it and switches the preview's aids", async () => {
  const app = await sidebar();
  await app.press("id:tab-project");
  for (const fact of ["320 × 180", "30 fps", "60 frames · 00:02.00", "No entry: this window was not opened by supermotion preview", "No sidecar yet"]) expect(app.shows(`text:${fact}`), fact).toBe(true);
  await app.press("id:project-save");
  expect(app.shows("text:the studio has no sidecar path")).toBe(true);
  await app.press("id:tab-layers");
  await app.press("label:Layers: add text");
  await app.press("id:tab-project");
  expect([app.shows("text:Unsaved changes"), named(app, "id:tsx-preview").includes("export function StudioOverlay")]).toEqual([true, true]);
  await app.press("id:project-copy");
  expect([app.clipboard()?.includes("export function StudioOverlay"), app.texts().some((line) => line.startsWith("Copied "))]).toEqual([true, true]);
  for (const label of ["Safe guides", "Background grid", "Loop the preview"]) {
    const on = checked(app, label);
    await app.press(`label:${label}`);
    expect(checked(app, label), label).toBe(!on);
  }
  expect([seen(app).safeAreas, seen(app).grid, seen(app).loop]).toEqual([false, true, true]);
});

test("Export MP4 needs an entry, a settled sidecar, no render and no save under way", () => {
  const off = (mp4: "idle" | "rendering" | "done" | "error", load?: "loaded" | "error" | "idle" | "missing", save?: "saving" | "saved", outputs = ["out/main.mp4"]): boolean =>
    exportDisabled({ mp4Status: () => mp4, ...(load === undefined ? {} : { loadStatus: () => load }), ...(save === undefined ? {} : { saveStatus: () => save }) }, outputs);
  expect([off("idle", undefined, undefined, []), off("rendering"), off("idle", "loaded", "saving"), off("idle", "error"), off("idle", "idle")]).toEqual([true, true, true, true, true]);
  expect([off("idle"), off("done"), off("error"), off("idle", "loaded", "saved"), off("idle", "missing"), off("idle", "loaded")]).toEqual([false, false, false, false, false, false]);
});

test("while the sidecar fails to load, Save and Export are off, Copy TSX stays on, and the tab says why", async () => {
  const app = await sidebar();
  await app.press("label:Break the sidecar");
  await app.waitUntil(() => seen(app).load === "error");
  await app.press("id:tab-project");
  expect([actions(app), app.shows("text:Not loaded"), app.shows(NOT_LOADED)]).toEqual([[false, false, true], true, true]);
});

test("a sidecar still being read keeps Save and Export off and says it is loading", async () => {
  const app = await sidebar();
  await app.press("label:Hold a broken sidecar read");
  await app.press("id:tab-project");
  expect([actions(app), app.shows("text:Loading…"), app.shows("text:Not loaded")]).toEqual([[false, false, true], true, false]);
  await app.press("label:Settle the held sidecar read");
  await app.waitFor(NOT_LOADED);
  expect([actions(app), app.shows("text:Loading…")]).toEqual([[false, false, true], false]);
});

test("Export MP4 saves first, stops after a failed save, and says what went wrong", async () => {
  const app = await sidebar();
  await app.press("label:Set export paths");
  await app.press("id:tab-layers");
  await app.press("label:Layers: add text");
  await app.press("id:tab-project");
  await app.press("id:project-export");
  await app.waitUntil(() => seen(app).mp4 === "error");
  expect([seen(app).saved, seen(app).save]).toEqual(["idle:Title", "saved"]);
  expect(named(app, "id:project-mp4").startsWith("Export failed: ")).toBe(true);
  await app.press("label:Fail saves");
  await app.press("id:project-export");
  await app.waitFor("id:project-export-error");
  expect([named(app, "id:project-export-error"), seen(app).save]).toEqual(["Export needs the sidecar: disk full", "error"]);
});

test("a long export failure wraps instead of being cut", async () => {
  const app = await sidebar();
  await app.press("label:Long mp4 failure");
  await app.press("id:tab-project");
  const box = app.layout("id:project-mp4")!;
  expect([named(app, "id:project-mp4").length > 200, box.height >= 54], JSON.stringify(box)).toEqual([true, true]);
});
