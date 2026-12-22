import { expect, open, test, type App } from "nsh/test";

const text = (app: App, selector: string): string => app.accessibility(selector)?.name ?? "";

async function studio(): Promise<App> {
  const app = await open("./format2-view.tsx", { width: 1400, height: 900, platform: "macos" });
  await app.press("label:Load every kind");
  return app;
}

test("the studio opens a document with every kind of layer and selects any of them", async () => {
  const app = await studio();
  for (const id of ["groups-dot", "groups-outer", "media-clip", "media-music", "text-karaoke"]) {
    await app.press(`label:Select ${id}`);
    expect(text(app, "id:picked")).toBe(id);
    for (const tab of ["Layers", "Motion", "Style", "Project"]) if (app.count(`label:${tab} tab`) > 0) await app.press(`label:${tab} tab`);
  }
  await app.press("label:Play ten frames");
  expect([app.count("id:overlay-groups-outer"), app.count("id:overlay-groups-dot"), app.count("id:overlay-video-media-clip"), app.count("id:overlay-caption-text-karaoke"), app.count("id:overlay-media-music")]).toEqual([1, 1, 1, 1, 0]);
});

test("a layer in a group is drawn inside the group's own frame", async () => {
  const app = await studio();
  await app.press("label:Play ten frames");
  const outer = app.layout("id:overlay-groups-outer");
  const dot = app.layout("id:overlay-groups-dot");
  expect(outer !== null && dot !== null && dot.x >= outer.x - 1 && dot.y >= outer.y - 1).toBe(true);
});

test("a playing frame wakes the playhead and the stage, not the bars, the inspector or the document's readers", async () => {
  const app = await studio();
  await app.press("label:Select groups-outer");
  await app.press("label:Start counting");
  await app.press("label:Play ten frames");
  await app.press("label:Report the reads");
  const reads = JSON.parse(text(app, "id:reads")) as Record<string, number>;
  expect(reads.frame).toBeGreaterThan(0);
  for (const name of ["tool", "canUndo", "canRedo", "dirty", "zoom", "history", "markers", "activeTab", "saveStatus", "loadStatus", "pan"]) expect(reads[name] ?? 0, `${name} reads`).toBe(0);
});
