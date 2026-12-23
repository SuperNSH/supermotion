import { expect, open, test, type App } from "nsh/test";

async function onRealHost(app: App): Promise<boolean> {
  try {
    await app.screenshot();
    return true;
  } catch (error) {
    return /real platform/i.test(error instanceof Error ? error.message : String(error)) ? false : true;
  }
}

test("the studio reads the wrapper's paths after the entry module has run, loads the sidecar and exports an MP4", async () => {
  const app = await open("./store-paths.tsx", { width: 1175, height: 800, platform: "macos" });
  const real = await onRealHost(app);
  const texts = () => app.texts();
  const status = (): string => app.accessibility("id:save-status")?.name ?? "";
  await app.waitUntil(() => status().startsWith("Loaded ") || status().startsWith("Not loaded: filesystem read"), { timeout: 5000 });
  if (real) {
    expect(status()).toBe("Loaded store-paths-scene.studio.json");
    await app.press("id:left-tab-layers");
    expect(app.count("label:Select layer From sidecar")).toBe(1);
  } else {
    expect(status().startsWith("Not loaded: filesystem read"), "a headless engine cannot read files, and the studio says so").toBe(true);
  }
  expect(app.shows("text:No project is open"), "the media panel has the project too").toBe(false);
  if (real) {
    expect(app.enabled("id:top-export")).toBe(true);
    await app.press("id:top-export");
    await app.press("id:export-start");
    await app.waitUntil(() => texts().some((t) => t.endsWith(" is ready") || t.includes("supermotion: ")), { timeout: 240_000 });
    expect(texts().find((t) => t.endsWith(" is ready") || t.includes("supermotion: ")), "the export runs supermotion by the granted name, creates out/ and reports the file").toMatch(/^main(-\d+)?\.mp4 is ready$/);
  } else {
    expect([app.enabled("id:top-save"), app.enabled("id:top-export")], "a sidecar that failed to load is not saved over").toEqual([false, false]);
    expect(status().endsWith(". The file was left unchanged; Save and Export are off until it loads."), "the status says what is off and why").toBe(true);
  }
}, 300_000);
