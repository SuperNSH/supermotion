import { expect, open, test, type App } from "nsh/test";

import { LIBRARY } from "../../../../tsx/native-studio-library.ts";
import { wordScale } from "../../../../tsx/text-motion.ts";
import { flipSelected } from "../../../../tsx/native-studio-timeline-commands.ts";
import type { StudioStore } from "../../../../tsx/native-studio-store.ts";
import * as S from "../../../../tsx/native-studio-state.ts";

const text = (app: App, selector: string): string => app.accessibility(selector)?.name ?? "";
const count = (app: App): number => Number(text(app, "id:at-count"));

async function shell(size = { width: 1100, height: 760 }): Promise<App> {
  const app = await open("./shell.tsx", { ...size, platform: "macos" });
  await app.waitUntil(() => app.count("id:media-assets/city.mp4") === 1, { timeout: 3000 });
  return app;
}

async function addMedia(app: App, path: string): Promise<void> {
  const before = count(app);
  await app.press(`id:media-${path}`);
  await app.press(`id:media-${path}`);
  await app.waitUntil(() => count(app) === before + 1);
}

test("mute and volume are in the transport as soon as a layer can be heard, they rule its sound, and the bar still fits", async () => {
  const app = await shell();
  expect(app.count("label:Mute sound")).toBe(0);
  await addMedia(app, "assets/logo.png");
  expect(app.count("label:Mute sound"), "a picture makes no sound").toBe(0);
  await addMedia(app, "assets/music.wav");
  expect([app.count("label:Mute sound"), app.count("label:Audio volume")]).toEqual([1, 1]);
  const [transport, options] = ["transport-buttons", "transport-options"].map((id) => app.layout(`id:${id}`)!);
  expect([transport.x + transport.width <= options.x, options.x + options.width <= 1100]).toEqual([true, true]);
  const volume = (): number | null | undefined => app.audio().filter((call) => call.src.includes("music") && typeof call.volume === "number").at(-1)?.volume;
  await app.press("label:Loop playback");
  await app.keyboard.press("space");
  await app.waitUntil(() => volume() === 1);
  await app.press("label:Mute sound");
  await app.waitUntil(() => volume() === 0);
  expect(app.count("label:Unmute sound")).toBe(1);
});

test("the arrows step the playhead after a file is added or cut, and never push a clip nobody pressed on the stage", async () => {
  const app = await shell();
  const at = (): [string, number] => [text(app, "id:at-frame"), (JSON.parse(text(app, "id:at-layers")) as { x: number }[])[0].x];
  await addMedia(app, "assets/city.mp4");
  await app.keyboard.press("shift+right");
  expect(at()).toEqual(["10", 0]);
  await app.press("id:stage");
  await app.keyboard.press("mod+b");
  expect(count(app)).toBe(2);
  await app.keyboard.press("right");
  expect(at(), "a cut is work on the timeline").toEqual(["11", 0]);
  await app.press("id:stage");
  await app.keyboard.press("right");
  expect(text(app, "id:at-frame"), "a click on the stage gives the arrows to the layer").toBe("11");
});

test("the time under the transport takes a time typed in: a timecode, seconds, frames or a step from here", async () => {
  const app = await shell();
  const go = async (typed: string): Promise<string> => {
    await app.keyboard.press("mod+j");
    await app.clear("id:timecode-input");
    await app.type("id:timecode-input", typed);
    await app.submit("id:timecode-input");
    return text(app, "id:at-frame");
  };
  expect(await go("00:01.05")).toBe("35");
  expect(app.count("id:timecode-input"), "the field closes").toBe(0);
  expect(await go("0.5s")).toBe("15");
  expect(await go("42")).toBe("42");
  expect(await go("-=10")).toBe("32");
  expect(await go("9:00"), "past the end is the last frame").toBe("59");
  await app.press("id:timecode");
  await app.clear("id:timecode-input");
  await app.type("id:timecode-input", "soon");
  await app.submit("id:timecode-input");
  expect([app.count("id:timecode-input"), text(app, "id:at-frame")], "a time it cannot read stays open to be mended").toEqual([1, "59"]);
  await app.keyboard.press("escape");
  expect([app.count("id:timecode-input"), text(app, "id:at-frame")]).toEqual([0, "59"]);
});

test("in a portrait video every text the library adds, a title and a caption fit their boxes", () => {
  const comp = { id: "reel", width: 1080, height: 1920, fps: 30, duration: 300 };
  const wide = 0.62;
  const spills = (name: string, layer: { width?: number; height?: number; text?: { text?: string; fontSize?: number } | null }): string[] => {
    const { text: words = "", fontSize = 0 } = layer.text ?? {};
    const lines = words.split("\n");
    const over = Math.max(...lines.map((line) => line.length)) * fontSize * wide > layer.width! || lines.length * fontSize * 1.2 > layer.height! + 1;
    return over ? [`${name}: ${fontSize} px in ${layer.width} x ${layer.height}`] : [];
  };
  const found = LIBRARY.flatMap((item) => item.make(comp).filter((layer) => layer.kind !== "shape").flatMap((layer) => spills(item.id, layer.patch as Parameters<typeof spills>[1])));
  const added = (["text", "caption"] as const).flatMap((kind) => {
    const state = S.reduceStudio(S.initialStudioState({ comps: [comp], activeCompId: "reel", documents: { reel: { layers: [], markers: [] } } }), { type: "ADD_LAYER", kind });
    const layer = state.documents.reel.layers[0];
    return spills(kind, { ...layer, text: { ...layer.text, text: kind === "caption" ? "Most people edit\nvideo the slow way" : "Title" } });
  });
  expect([...found, ...added]).toEqual([]);
});

test("a caption word that pops never grows over more than half of the space beside it", () => {
  const [letter, space] = [0.55, 0.28];
  const peaks = [1, 3, 5, 9, 16].map((letters) => wordScale({ from: 0, to: 10, text: "n".repeat(letters) }, "pop", 5) - 1);
  expect(peaks.map((peak, index) => (peak * letter * [1, 3, 5, 9, 16][index]) / 2 <= space / 2)).toEqual([true, true, true, true, true]);
  expect(Math.round(peaks[0] * 100)).toBe(15);
});

test("an export takes the in to out range when one is set, and the video settings come back after a picture was exported", async () => {
  const app = await shell();
  await app.keyboard.press("mod+e");
  expect(text(app, "id:export-summary")).toContain("60 frames");
  await app.keyboard.press("escape");
  await app.keyboard.press("mod+j");
  await app.clear("id:timecode-input");
  await app.type("id:timecode-input", "19");
  await app.submit("id:timecode-input");
  await app.keyboard.press("o");
  await app.keyboard.press("mod+e");
  expect(text(app, "id:export-summary"), "the marks say what to export").toContain("20 frames");
  await app.press("label:Range: All");
  expect(text(app, "id:export-summary")).toContain("60 frames");
  await app.keyboard.press("escape");
  await app.keyboard.press("mod+shift+e");
  expect([text(app, "id:export-summary").startsWith("1 frame"), app.value("id:export-output")]).toEqual([true, "/project/out/main.png"]);
  await app.keyboard.press("escape");
  await app.keyboard.press("mod+e");
  expect([text(app, "id:export-summary").slice(0, 9), app.value("id:export-output")]).toEqual(["20 frames", "/project/out/main.mp4"]);
});

test("a file longer than the composition says how long the composition must be, once, and hands over the setting", async () => {
  const app = await shell();
  await addMedia(app, "assets/city.mp4");
  await app.waitUntil(() => app.shows("text:city.mp4 is longer than the composition"));
  await app.press("label:Copy the length");
  expect(app.clipboard()).toBe("durationInFrames={150}");
  await app.waitUntil(() => !app.shows("text:city.mp4 is longer than the composition"), { timeout: 3000 });
  await addMedia(app, "assets/city.mp4");
  await app.wait(300);
  expect(app.shows("text:city.mp4 is longer than the composition"), "said once for a length").toBe(false);
});

test("a first look finds plain words: nothing saved yet, Save, Help behind the question mark, and where the size is set", async () => {
  const app = await shell({ width: 1500, height: 900 });
  expect([text(app, "id:save-status"), app.count("label:Save")]).toEqual(["Not saved yet", 1]);
  expect(app.shows("text:Size, frame rate, length and background are set in the <Composition> tag of your file.")).toBe(true);
  expect(app.enabled("label:Open the file")).toBe(true);
  await app.press("label:Help");
  await app.waitUntil(() => app.shows("text:What the studio edits"));
});

test("the stage menu offers what the timeline menu offers: a locked layer cannot be cut, a hidden one can be shown again", async () => {
  const app = await shell();
  await app.press("label:20 layers");
  const menu = async (): Promise<Map<string, { disabled?: boolean }>> => {
    await app.rightClick("id:stage", { position: { x: 250, y: 200 } });
    return new Map((app.menu() ?? []).map((entry) => [entry.label ?? "", entry]));
  };
  await app.keyboard.press("mod+a");
  await app.keyboard.press("mod+l");
  const locked = await menu();
  expect([locked.get("Cut")?.disabled, locked.get("Copy")?.disabled, locked.has("Unlock"), locked.has("Hide")]).toEqual([true, true, true, true]);
  await app.chooseMenuItem("Hide");
  expect([...(await menu()).keys()].some((label) => label.startsWith("Add here")), "a hidden layer is not in the way").toBe(true);
  await app.rightClick("text:Shape 20 >> nth=0");
  expect((app.menu() ?? []).map(({ label }) => label)).toContain("Show");
});

test("a mixed selection locks and hides one way, in one step", () => {
  const shape = (id: string, rest: object) => ({ id, name: id, kind: "shape", from: 0, duration: 60, x: 0, y: 0, width: 10, height: 10, ...rest });
  const comp = { id: "main", width: 320, height: 180, fps: 30, duration: 60 };
  let state = S.reduceStudio(S.initialStudioState({ comps: [comp], activeCompId: "main", documents: {} }), { type: "LOAD_SIDECAR", json: { format: 2, compositions: { main: { layers: [shape("a", {}), shape("b", { locked: true }), shape("c", {})], markers: [] } } } });
  state = S.reduceStudio(state, { type: "SELECT_LAYERS", ids: ["a", "b", "c"] });
  const store = { selected: () => state.documents.main.layers, endGesture: () => (state = S.reduceStudio(state, { type: "END_GESTURE" })), dispatch: (action: S.StudioAction) => (state = S.reduceStudio(state, action)) } as unknown as StudioStore;
  flipSelected(store, "locked");
  expect([state.documents.main.layers.map(({ locked }) => locked), state.undoStack.length]).toEqual([[true, true, true], 1]);
});

test("what the library adds as several layers is named for its parts, and a mask that is turned on can be dragged at once", async () => {
  const app = await shell();
  await app.keyboard.press("mod+k");
  await app.type("label:Search commands", "add a lower third");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.count("text:Lower third bar") > 0 && app.count("text:Lower third name") > 0);
  await app.keyboard.press("escape");
  await app.keyboard.press("mod+k");
  await app.type("label:Search commands", "add an ellipse");
  await app.keyboard.press("enter");
  await app.type("id:inspector-search", "mask");
  await app.waitUntil(() => app.count("id:inspector-mask-on") === 1);
  expect(app.count("label:Mask right edge")).toBe(0);
  await app.press("id:inspector-mask-on");
  expect(text(app, "id:at-mode")).toBe("mask");
  await app.press("id:inspector-mask-feather-number");
  await app.clear("id:inspector-mask-feather-number-input");
  await app.type("id:inspector-mask-feather-number-input", "30");
  await app.submit("id:inspector-mask-feather-number-input");
  await app.keyboard.press("escape");
  expect(text(app, "id:at-mode"), "Escape leaves mask mode after a number is submitted").toBe("none");
  await app.press("id:inspector-mask-on");
  expect(text(app, "id:at-mode")).toBe("none");
});
