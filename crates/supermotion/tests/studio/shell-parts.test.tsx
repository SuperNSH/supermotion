import { expect, test } from "nsh/test";

import { canBind, keyConflicts, keysOf, keyTable, normalKeys, STUDIO_MENUS, studioCommandList } from "../../../../tsx/native-studio-app-commands.ts";
import { arrange, bytesText, missingIn, relinkCandidates, secondsText, usageOf } from "../../../../tsx/native-studio-media.ts";
import { DEFAULT_PREFS, parseLayout, parsePrefs, WORKSPACES } from "../../../../tsx/native-studio-prefs.ts";
import { DEFAULT_TIMELINE, parseTimeline } from "../../../../tsx/native-studio-timeline-prefs.ts";
import { DEFAULT_EXPORT, estimatedBytes, exportCommand, exportProblem, numbered, outputSize, readableError, remainingText, type ExportScene, type ExportSettings } from "../../../../tsx/native-studio-render-queue.ts";

const SCENE: ExportScene = { comp: { id: "main", width: 1920, height: 1080, fps: 30, duration: 90 }, frame: 12, marks: { in: 10, out: 40 } };
const settings = (changes: Partial<ExportSettings>): ExportSettings => ({ ...DEFAULT_EXPORT, output: "/p/out/main.mp4", ...changes });
const args = (changes: Partial<ExportSettings>): string => exportCommand(settings(changes), SCENE, "/p/scene.tsx", "/p/x.studio.json").args.join(" ");
const HEAD = "/p/scene.tsx --composition main --json --studio /p/x.studio.json";

test("every format becomes the command line that makes it", () => {
  expect(args({})).toBe(`render ${HEAD} --stop-with-stdin --codec h264 --bitrate 11197000 --audio-bitrate 192k -o /p/out/main.mp4`);
  expect(args({ format: "hevc", encoder: "native", quality: "low", sound: false })).toBe(`render ${HEAD} --stop-with-stdin --codec hevc --encoder native --bitrate 1866000 --muted -o /p/out/main.mp4`);
  expect(args({ encoder: "software", range: "marks", size: "720" })).toBe(`render ${HEAD} --stop-with-stdin --frames 10-40 --scale 0.6666666666666666 --codec h264 --hardware software --crf 18 --audio-bitrate 192k -o /p/out/main.mp4`);
  expect(args({ format: "prores", output: "/p/a.mov" })).toBe(`render ${HEAD} --stop-with-stdin --codec prores -o /p/a.mov`);
  expect(args({ format: "webm", output: "/p/a.webm", fps: 60 })).toBe(`render ${HEAD} --stop-with-stdin --fps 60 --codec vp9 --crf 27 --audio-bitrate 192k -o /p/a.webm`);
  expect(args({ format: "gif", output: "/p/a.gif", loopGif: false })).toBe(`render ${HEAD} --stop-with-stdin --loop-count 1 -o /p/a.gif`);
  expect(args({ format: "audio", output: "/p/a.wav" })).toBe(`render ${HEAD} --stop-with-stdin -o /p/a.wav`);
  expect(args({ format: "audio", output: "/p/a.mp3" })).toBe(`render ${HEAD} --stop-with-stdin --audio-bitrate 192k -o /p/a.mp3`);
  expect(args({ format: "png", output: "/p/frames", range: "frame" })).toBe(`frames ${HEAD} --frames 12-12 -o /p/frames`);
  expect(args({ format: "still", output: "/p/a.png", size: "half" })).toBe(`still ${HEAD} --frame 12 --scale 0.5 -o /p/a.png`);
});

test("an export's sides stay even at every size, whatever the proportions", () => {
  for (const comp of [{ width: 1920, height: 1080 }, { width: 1080, height: 1920 }, { width: 1080, height: 1080 }, { width: 1080, height: 1350 }, { width: 2560, height: 1097 }, { width: 854, height: 480 }]) {
    for (const size of ["half", "720", "1080", "1440", "2160"] as const) {
      const made = outputSize(size, comp);
      expect([made.width % 2, made.height % 2, Math.round(comp.width * made.scale), Math.round(comp.height * made.scale)], `${size} of ${comp.width}x${comp.height}`).toEqual([0, 0, made.width, made.height]);
    }
  }
  expect(outputSize("1080", { width: 1080, height: 1920 })).toEqual({ width: 1080, height: 1920, scale: 1 });
});

test("a size is estimated only where the bit rate is known", () => {
  expect(estimatedBytes(settings({}), SCENE)).toBe(((11_197_000 + 192_000) * 3) / 8);
  expect(estimatedBytes(settings({ encoder: "software" }), SCENE)).toBe(null);
  expect(estimatedBytes(settings({ format: "gif", output: "a.gif" }), SCENE)).toBe(null);
  expect(estimatedBytes(settings({ format: "audio", output: "a.wav" }), SCENE)).toBe(576_000);
});

test("an export that cannot work says what to change", () => {
  expect(exportProblem(settings({ output: "" }), SCENE, true)).toBe("Choose where to save the file");
  expect(exportProblem(settings({ output: "/p/a.gif" }), SCENE, true)).toBe("H.264 (MP4) is saved as .mp4, .mov, .mkv");
  expect(exportProblem(settings({ range: "marks" }), { ...SCENE, marks: { in: null, out: null } }, true)).toBe("Set an in or out point first");
  expect([exportProblem(settings({}), SCENE, false), exportProblem(settings({ format: "still", output: "a.png" }), SCENE, false)], "both work without ffmpeg").toEqual([null, null]);
  expect(exportProblem(settings({ format: "webm", output: "a.webm" }), SCENE, false)).toBe("VP9 (WebM) needs ffmpeg, which was not found");
  expect(exportProblem(settings({ encoder: "software" }), SCENE, false)).toBe("This encoder needs ffmpeg, which was not found: choose the system encoder");
  expect(readableError(null, "ERR_X: ERR_X: the file is locked")).toBe("the file is locked");
  expect(readableError("ERR_RENDER_SHADER", "ERR_RENDER_SHADER: this composition uses a shader, and no GPU adapter was found")).toContain("needs a GPU, and none was found");
  expect(numbered("/p/a.b/main.mp4", (path) => path === "/p/a.b/main.mp4" || path === "/p/a.b/main-2.mp4")).toBe("/p/a.b/main-3.mp4");
  expect(numbered("/p/a.b/frames", (path) => path === "/p/a.b/frames")).toBe("/p/a.b/frames-2");
});

test("the time left reads as a person says it", () => {
  expect([0.4, 12, 75, 3700].map(remainingText)).toEqual(["almost done", "12 s left", "2 min left", "1 h 2 min left"]);
});

test("stored preferences keep what is valid and take the default for the rest", () => {
  expect(parsePrefs(JSON.stringify({ theme: "light", recoverySeconds: 0, keys: { "a.b": null, c: 3 } }))).toEqual({ ...DEFAULT_PREFS, theme: "light" });
  expect(parsePrefs("{ nope")).toEqual(DEFAULT_PREFS);
  expect(parseLayout(JSON.stringify({ workspace: "colour", leftSize: 9000, leftTab: "layers" }))).toEqual({ ...WORKSPACES.edit, workspace: "colour", leftTab: "layers" });
});

test("the timeline's stored settings keep what is valid", () => {
  expect(parseTimeline(JSON.stringify({ height: 500, rowSize: "tall", format: "weeks", graph: "speed" }))).toEqual({ ...DEFAULT_TIMELINE, height: 500, rowSize: "tall", graph: "speed" });
  expect(parseTimeline(JSON.stringify({ height: 5 }))).toEqual(DEFAULT_TIMELINE);
});

test("no two commands share an id, every menu entry names one, and only commands that take turns share a key", () => {
  const ids = studioCommandList.map((command) => command.id);
  expect(new Set(ids).size).toBe(ids.length);
  const named = (items: readonly unknown[]): string[] => items.flatMap((item) => (typeof item === "string" ? (item === "-" ? [] : [item]) : named((item as { items: readonly unknown[] }).items)));
  expect(named(STUDIO_MENUS).filter((id) => !ids.includes(id))).toEqual([]);
  const shared = [...keyTable({})].filter(([, commands]) => commands.length > 1);
  expect(shared.filter(([, commands]) => commands.slice(0, -1).some((command) => command.enabled === undefined)).map(([key]) => key), "a command that is always on would hide the next").toEqual([]);
});

test("a key can be moved, freed or refused, and a clash names the other command", () => {
  const loop = studioCommandList.find((command) => command.id === "play.loop")!;
  expect(normalKeys("Shift+Mod+K")).toBe("mod+shift+k");
  expect([keysOf(loop, {}), keysOf(loop, { "play.loop": null }), keysOf(loop, { "play.loop": "mod+alt+l" })]).toEqual([["l"], [], ["mod+alt+l"]]);
  expect(keysOf(loop, { "play.loop": "mod+q" }), "a key the platform keeps is not bound").toEqual(["l"]);
  expect(["mod+q", "mod+alt+h", "no+such+key", "mod+alt+l"].map(canBind)).toEqual([false, false, false, true]);
  expect(keyConflicts("play.loop", "mod+s", {}).map((command) => command.id)).toEqual(["file.save"]);
});

const file = (path: string, kind: "image" | "video" | "audio", bytes: number, modified: number) => ({ path, kind, bytes, modified });
const FILES = [file("assets/b.png", "image", 10, 3), file("assets/A.mp4", "video", 900, 1), file("old/b.png", "image", 20, 2), file("c.wav", "audio", 30, 9)];
const layer = (id: string, kind: string, src: string | null) => ({ id, kind, src }) as never;

test("media is found by words, kind and use, and sorted four ways", () => {
  const used = new Map([["c.wav", 2]]);
  const names = (options: Partial<Parameters<typeof arrange>[1]>) => arrange(FILES, { query: "", filter: "all", sort: "name", used, ...options }).map(({ path }) => path);
  expect(names({})).toEqual(["assets/A.mp4", "assets/b.png", "old/b.png", "c.wav"]);
  expect(names({ sort: "newest" })).toEqual(["c.wav", "assets/b.png", "old/b.png", "assets/A.mp4"]);
  expect(names({ sort: "largest" })[0]).toBe("assets/A.mp4");
  expect(names({ query: "b old" })).toEqual(["old/b.png"]);
  expect([names({ filter: "used" }), names({ filter: "unused" }).length, names({ filter: "image" }).length]).toEqual([["c.wav"], 3, 2]);
});

test("use and missing files are counted over every composition, and a relink offers the same name first", () => {
  const documents = { main: { layers: [layer("a", "image", "gone/b.png"), layer("b", "image", "gone/b.png"), layer("c", "text", null)] }, other: { layers: [layer("d", "audio", "c.wav")] } };
  expect(usageOf(documents)).toEqual(new Map([["gone/b.png", 2], ["c.wav", 1]]));
  const missing = missingIn(documents, FILES);
  expect(missing).toEqual([{ comp: "main", path: "gone/b.png", kind: "image", layers: ["a", "b"] }]);
  expect(relinkCandidates(missing[0], FILES).map(({ path }) => path)).toEqual(["assets/b.png", "old/b.png"]);
});

test("sizes and lengths read well", () => {
  expect([999, 1500, 48_000_000, 999_600_000].map(bytesText)).toEqual(["999 B", "1.5 KB", "48 MB", "1.0 GB"]);
  expect([1.25, 9.99, 61, 3725].map(secondsText)).toEqual(["1.3s", "10.0s", "1:01", "1:02:05"]);
});
