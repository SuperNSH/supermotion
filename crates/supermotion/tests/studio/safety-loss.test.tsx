import { expect, test } from "nsh/test";

import { documentsText } from "../../../../tsx/native-studio-store.ts";
import { appOf, startExport } from "../../../../tsx/native-studio-app.ts";
import { requestClose } from "../../../../tsx/native-studio-app-commands.ts";
import { DEFAULT_EXPORT, type ExportRunner } from "../../../../tsx/native-studio-render-queue.ts";
import { DEFAULT_PREFS, studioPrefs } from "../../../../tsx/native-studio-prefs.ts";
import { openStyles, parseStyles, stylesText, type StylePreset } from "../../../../tsx/native-studio-inspector-presets.tsx";
import { followLinks, pathOfUri } from "../../../../tsx/native-studio-files.ts";
import { fileUrl } from "../../../../tsx/native-studio-host.ts";
import { addText, Disk, ENTRIES, open, settle, SIDECAR } from "./safety-driver.ts";

const HOUR = 3_600_000;
const layersIn = (text: string | undefined, comp = "main"): number => (text === undefined ? -1 : ((JSON.parse(text) as { compositions: Record<string, { layers: unknown[] } | undefined> }).compositions[comp]?.layers.length ?? -1));

async function crashedWith(disk: Disk, layers: number): Promise<void> {
  const window = await open(disk);
  for (let index = 0; index < layers; index++) addText(window.store);
  await window.fire();
}

test("an edit made while a file changed on disk is read again is kept, and the change asks", async () => {
  const disk = new Disk();
  const { store, safety } = await open(disk);
  addText(store);
  await safety.save();
  await disk.write(SIDECAR, documentsText(store, { main: { layers: [], markers: [{ frame: 3, label: "theirs" }] } }));
  let reads = 0;
  disk.beforeRead = async (path) => {
    if (path !== SIDECAR) return;
    reads += 1;
    if (reads > 1) addText(store);
  };
  await safety.checkFile();
  disk.beforeRead = null;
  if (reads === 1) expect(store.markers().length).toBe(1);
  else expect(store.layers().length).toBe(2);

  const slow = await open(disk);
  await disk.write(SIDECAR, documentsText(store, { main: { layers: [], markers: [{ frame: 9, label: "theirs again" }] } }));
  disk.beforeRead = async () => addText(slow.store);
  await slow.safety.checkFile();
  disk.beforeRead = null;
  expect([slow.store.layers().length, slow.store.canUndo(), slow.store.dirty(), slow.safety.conflict() !== null]).toEqual([1, true, true, true]);
});

test("a save while recovered edits are offered leaves them for the next window", async () => {
  const disk = new Disk();
  await crashedWith(disk, 3);
  disk.clock += HOUR;
  const second = await open(disk);
  expect(second.safety.recovered() !== null).toBe(true);
  addText(second.store);
  expect(await second.safety.save()).toBe(true);
  await settle();
  const third = await open(disk);
  expect(third.safety.recovered()?.documents.main.layers.length).toBe(3);
  await third.safety.discardRecovered();
  expect((await open(disk)).safety.recovered()).toBe(null);
});

test("edits made while recovered ones are offered get a recovery copy of their own, and both come back", async () => {
  const disk = new Disk();
  await crashedWith(disk, 3);
  disk.clock += HOUR;
  const second = await open(disk);
  addText(second.store);
  await second.fire();
  disk.clock += HOUR;
  const third = await open(disk);
  expect(third.safety.recovered()?.documents.main.layers.length).toBe(1);
  await third.safety.restoreRecovered();
  expect([third.store.layers().length, third.safety.recovered()?.documents.main.layers.length]).toEqual([1, 3]);
  await third.safety.restoreRecovered();
  expect([third.store.layers().length, third.safety.recovered()]).toEqual([3, null]);
  expect(third.safety.versions().map(({ label }) => label)).toEqual(["before restore"]);
});

test("restored edits keep their old copy until a new one is on the disk", async () => {
  const disk = new Disk();
  await crashedWith(disk, 2);
  disk.clock += HOUR;
  const second = await open(disk);
  await second.safety.restoreRecovered();
  const third = await open(disk);
  expect(third.safety.recovered()?.documents.main.layers.length).toBe(2);
  await second.fire();
  expect(disk.kept("recovery").filter((path) => path.endsWith(".json")).length).toBe(1);
  await second.safety.save();
  await settle();
  expect(disk.kept("recovery")).toEqual([]);
});

test("a second window leaves the unsaved edits of an open one alone, and takes them once it is gone", async () => {
  const disk = new Disk();
  const first = await open(disk);
  addText(first.store);
  await first.fire();
  await first.tick();
  const second = await open(disk);
  expect([second.store.layers().length, second.safety.restored(), second.safety.recovered()]).toEqual([0, null, null]);
  disk.clock += 2500;
  await first.tick();
  await second.fire();
  expect([second.store.layers().length, second.safety.recovered()]).toEqual([0, null]);
  second.store.dispatch({ type: "ADD_MARKER", frame: 4 });
  await second.fire();
  expect(await second.safety.save()).toBe(true);
  await settle();
  expect(disk.kept("recovery").filter((path) => path.endsWith(".json")).length).toBe(1);

  const third = await open(disk);
  disk.clock += 5000;
  await third.fire();
  expect(third.safety.recovered()?.documents.main.layers.length).toBe(1);
});

test("layers of a composition that is not in the source stay in the file", async () => {
  const disk = new Disk();
  const first = await open(disk);
  addText(first.store);
  first.store.dispatch({ type: "SWITCH_COMP", id: "other" });
  addText(first.store);
  await first.safety.save();
  const renamed = await open(disk, () => [ENTRIES[0], { ...ENTRIES[1], id: "outro" }]);
  expect(renamed.store.dirty()).toBe(false);
  addText(renamed.store);
  expect(await renamed.safety.save()).toBe(true);
  const text = disk.files.get(SIDECAR)?.text;
  expect([layersIn(text), layersIn(text, "other"), layersIn(text, "outro")]).toEqual([2, 1, 0]);
  renamed.store.dispatch({ type: "SWITCH_COMP", id: "outro" });
  renamed.store.dispatch({ type: "COPY_DOCUMENT", from: "other" });
  expect(renamed.store.layers().length).toBe(1);
});

test("a window that opens before its compositions are known keeps the file's layers", async () => {
  const disk = new Disk();
  const first = await open(disk);
  addText(first.store);
  await first.safety.save();
  const late = await open(disk, () => []);
  expect([late.store.loadStatus(), late.store.dirty()]).toEqual(["loaded", false]);
  late.store.dispatch({ type: "LOAD_COMPS", comps: [{ id: "main", width: 320, height: 180, fps: 30, duration: 60 }] });
  expect([late.store.layers().length, late.store.dirty()]).toEqual([1, false]);
});

test("a save does not write over a file it cannot read", async () => {
  const disk = new Disk();
  const { store, safety } = await open(disk);
  addText(store);
  await safety.save();
  const newer = JSON.stringify({ format: 3, compositions: {}, colour: "a later version wrote this" });
  await disk.write(SIDECAR, newer);
  addText(store);
  expect(await safety.save()).toBe(false);
  expect([disk.files.get(SIDECAR)?.text === newer, safety.conflict()?.problem?.includes("format")]).toEqual([true, true]);
  expect(await safety.keepMine()).toBe(true);
  expect(layersIn(disk.files.get(SIDECAR)?.text)).toBe(2);
  expect([...disk.files.values()].filter(({ text }) => text === newer).length, "the file that was replaced is kept").toBe(1);
});

test("a file that is half written for a moment does not ask", async () => {
  const disk = new Disk();
  const { store, safety, tick } = await open(disk);
  addText(store);
  await safety.save();
  const whole = disk.files.get(SIDECAR)?.text ?? "";
  await disk.write(SIDECAR, whole.slice(0, 40));
  await tick();
  expect(safety.conflict()).toBe(null);
  await disk.write(SIDECAR, whole);
  await tick();
  expect(safety.conflict()).toBe(null);
  await disk.write(SIDECAR, whole.slice(0, 40));
  await tick();
  await tick();
  expect(safety.conflict() !== null).toBe(true);
});

test("keeping the window's edits keeps a version of the file they replace", async () => {
  const disk = new Disk();
  const { store, safety } = await open(disk);
  addText(store);
  await safety.save();
  addText(store);
  await disk.write(SIDECAR, documentsText(store, { main: { layers: [], markers: [{ frame: 3, label: "theirs" }] } }));
  await safety.checkFile();
  expect(await safety.keepMine()).toBe(true);
  const theirs = safety.versions().find(({ label }) => label === "from the file");
  expect((await safety.openVersion(theirs!)).main.markers.length).toBe(1);
});

test("edits are not replaced when no version of them can be kept", async () => {
  const disk = new Disk();
  const { store, safety } = await open(disk);
  addText(store);
  await safety.save();
  addText(store);
  disk.full = (path) => path.includes("/versions/");
  await expect(safety.revert()).rejects.toThrow("no space left");
  await expect(safety.restoreVersion(safety.versions()[0])).rejects.toThrow("no space left");
  await disk.write(SIDECAR, documentsText(store, { main: { layers: [], markers: [] } }));
  await safety.checkFile();
  await expect(safety.takeTheirs()).rejects.toThrow("no space left");
  expect([store.layers().length, store.canUndo(), safety.conflict() !== null]).toEqual([2, true, true]);
});

test("versions made before edits are replaced are kept even when saves keep none", async () => {
  const disk = new Disk();
  const { store, safety } = await open(disk);
  studioPrefs.set({ ...DEFAULT_PREFS, versionsKept: 0 });
  addText(store);
  await safety.save();
  addText(store);
  await safety.revert();
  expect([store.layers().length, safety.versions().map(({ label }) => label)]).toEqual([1, ["before revert"]]);
});

test("a recovery copy that could not be written is tried again without another edit", async () => {
  const disk = new Disk();
  const { store, safety, fire } = await open(disk);
  disk.full = () => true;
  addText(store);
  await fire();
  expect([disk.kept("recovery"), safety.recoveryError()?.includes("no space left")]).toEqual([[], true]);
  disk.full = () => false;
  await fire();
  expect([disk.kept("recovery").length, safety.recoveryError()]).toEqual([1, null]);
});

test("a revert to a file that cannot be read keeps the edits and their recovery copy", async () => {
  const disk = new Disk();
  const { store, safety, fire } = await open(disk);
  addText(store);
  await safety.save();
  addText(store);
  await fire();
  await disk.write(SIDECAR, "{ broken");
  await expect(safety.revert()).rejects.toThrow("not JSON");
  expect([store.layers().length, store.dirty(), disk.kept("recovery").length]).toEqual([2, true, 1]);
});

test("a damaged recovery file is put aside and named", async () => {
  const disk = new Disk();
  await crashedWith(disk, 1);
  const [path] = disk.kept("recovery");
  await disk.write(path, "{ half");
  const { store, safety, fire } = await open(disk);
  expect(safety.recoveryError()?.includes("could not be read")).toBe(true);
  addText(store);
  await fire();
  expect([...disk.files.values()].some(({ text }) => text === "{ half")).toBe(true);
  expect((await open(disk)).safety.recoveryError()).toBe(null);
});

test("a save asked for during another one waits and writes what the window holds then", async () => {
  const disk = new Disk();
  const { store, safety } = await open(disk);
  addText(store);
  const first = safety.save();
  addText(store);
  expect([await safety.save(), await first]).toEqual([true, true]);
  expect([layersIn(disk.files.get(SIDECAR)?.text), store.dirty()]).toEqual([2, false]);
});

test("a file that changes during a drag is read when the drag is over", async () => {
  const disk = new Disk();
  const { store, safety, tick } = await open(disk);
  addText(store);
  await safety.save();
  await disk.write(SIDECAR, documentsText(store, { main: { layers: [], markers: [{ frame: 3, label: "theirs" }] } }));
  store.dispatch({ type: "BEGIN_GESTURE" });
  await tick();
  expect(store.layers().length).toBe(1);
  store.endGesture();
  await tick();
  expect([store.layers().length, store.markers().length]).toEqual([0, 1]);
});

test("a studio file behind a chain of links is written where the chain ends", async () => {
  const links = new Map([["/app/a.json", "links/b.json"], ["/app/links/b.json", "/real/c.json"], ["/app/loop", "loop"]]);
  const linkAt = async (path: string): Promise<string | null> => links.get(path) ?? null;
  expect([await followLinks("/app/a.json", linkAt), await followLinks("/app/plain.json", linkAt)]).toEqual(["/real/c.json", "/app/plain.json"]);
  await expect(followLinks("/app/loop", linkAt)).rejects.toThrow("circle");
});

test("style presets are not written over before the file is read, and two saves land in order", async () => {
  const preset = (name: string): StylePreset => ({ name, style: {} as StylePreset["style"] });
  let text = stylesText([preset("Old")]);
  const { store } = await open(new Disk());
  const delays = [20, 0];
  const library = openStyles(store, {
    read: async () => {
      await settle();
      return text;
    },
    write: async (next) => {
      await new Promise((resolve) => setTimeout(resolve, delays.shift() ?? 0));
      text = next;
    },
  });
  await expect(library.save([preset("Early")])).rejects.toThrow("still loading");
  expect(parseStyles(text).map(({ name }) => name)).toEqual(["Old"]);
  await settle();
  await settle();
  await Promise.all([library.save([preset("Old"), preset("One")]), library.save([preset("Old"), preset("One"), preset("Two")])]);
  expect(parseStyles(text).map(({ name }) => name)).toEqual(["Old", "One", "Two"]);
});

test("project paths with spaces, quotes, unicode and percent signs round-trip URIs, saves, versions and recovery", async () => {
  const tricky = '/app/my "café" 100% reel/scène "1".studio.json';
  const entry = '/app/my "café" 100% reel/scène "1".tsx';
  expect(pathOfUri(fileUrl(tricky))).toBe(tricky);
  expect(pathOfUri('file:///Users/a/100% done/"café"/a.mp4')).toBe('/Users/a/100% done/"café"/a.mp4');
  const disk = new Disk();
  const { store, safety, fire } = await open(disk, () => ENTRIES, { entry, sidecar: tricky });
  addText(store);
  await fire();
  expect(disk.kept("recovery").length).toBe(1);
  expect(await safety.save()).toBe(true);
  expect([layersIn(disk.files.get(tricky)?.text), safety.versions().length]).toEqual([1, 1]);
  const reopened = await open(disk, () => ENTRIES, { entry, sidecar: tricky });
  expect([reopened.store.loadStatus(), reopened.store.layers().length]).toEqual(["loaded", 1]);
});

test("saving during a running export updates the sidecar without changing the export's frozen copy", async () => {
  const disk = new Disk();
  const { store } = await open(disk);
  addText(store);
  const started: { args: string[]; done: () => void }[] = [];
  const runner: ExportRunner = {
    makeDirectory: async () => {},
    spawn: async (args) => {
      let exit: ((result: { code: number | null; error?: string }) => void) | null = null;
      started.push({ args, done: () => exit?.({ code: 0 }) });
      return {
        on: (event, handler) => {
          if (event === "exit") exit = handler as (result: { code: number | null; error?: string }) => void;
        },
        end: () => exit?.({ code: 1 }),
        kill: () => exit?.({ code: 1 }),
      };
    },
  };
  const app = appOf(store, { files: disk, runner });
  await app.safety.save();
  await startExport(app, { ...DEFAULT_EXPORT, output: "/app/out/a.mp4" });
  await startExport(app, { ...DEFAULT_EXPORT, output: "/app/out/b.mp4" });
  await settle();
  const frozenAt = (args: string[]): string => args[args.indexOf("--studio") + 1];
  const firstFrozen = frozenAt(started[0].args);
  addText(store);
  expect(await app.safety.save()).toBe(true);
  expect([layersIn(disk.files.get(SIDECAR)?.text), layersIn(disk.files.get(firstFrozen)?.text)]).toEqual([2, 1]);
  started[0].done();
  await settle();
  const secondFrozen = frozenAt(started[1].args);
  expect(firstFrozen).not.toBe(secondFrozen);
  expect([disk.files.has(firstFrozen), disk.files.has(SIDECAR), disk.files.has(secondFrozen)]).toEqual([false, true, true]);
  started[1].done();
  await settle();
  expect(disk.files.has(secondFrozen)).toBe(false);
});

test("closing during an in-flight save waits for the save to finish before closing or asking", async () => {
  const disk = new Disk();
  let releaseWrite: (() => void) | null = null;
  const baseWrite = disk.write;
  disk.write = async (path, text) => {
    if (path === SIDECAR) await new Promise<void>((resolve) => { releaseWrite = resolve; });
    await baseWrite(path, text);
  };
  const { store } = await open(disk);
  const app = appOf(store, { files: disk });
  let closed = 0;
  app.window = { close: () => { closed += 1; } } as never;
  addText(store);
  const saving = app.safety.save();
  await settle();
  store.dispatch({ type: "MARK_SAVED", documents: store.ui().documents });
  requestClose(store);
  expect([closed, app.dialog()]).toEqual([0, null]);
  releaseWrite?.();
  await saving;
  await settle();
  expect([closed, app.dialog()]).toEqual([1, null]);

  disk.full = () => true;
  addText(store);
  const failing = app.safety.save();
  await settle();
  store.dispatch({ type: "MARK_SAVED", documents: store.ui().documents });
  requestClose(store);
  expect(closed).toBe(1);
  releaseWrite?.();
  await failing;
  await settle();
  expect([closed, app.dialog()]).toEqual([1, "close"]);
});

test("shrinking a composition's duration or changing its fps and size clamps frame and marks and keeps layers", async () => {
  const disk = new Disk();
  const { store, safety } = await open(disk);
  addText(store);
  store.dispatch({ type: "SEEK", frame: 55 });
  store.dispatch({ type: "SET_MARKS", inFrame: 40, outFrame: 58 });
  store.dispatch({ type: "LOAD_COMPS", comps: [{ id: "main", width: 1280, height: 720, fps: 60, duration: 20 }] });
  expect([store.frame(), store.ui().inFrame, store.ui().outFrame, store.layers().length]).toEqual([19, 19, 19, 1]);
  expect(await safety.save()).toBe(true);
  expect(layersIn(disk.files.get(SIDECAR)?.text)).toBe(1);
});

test("opening a sidecar from a newer format and saving to a read-only folder refuse without losing edits", async () => {
  const newerDisk = new Disk();
  const future = JSON.stringify({ format: 3, compositions: { main: { layers: [], markers: [] } } });
  await newerDisk.write(SIDECAR, future);
  const opened = await open(newerDisk);
  expect([opened.store.loadStatus(), opened.store.loadError()?.includes("format")]).toEqual(["error", true]);
  addText(opened.store);
  expect(await opened.safety.save()).toBe(false);
  expect(newerDisk.files.get(SIDECAR)?.text).toBe(future);

  const roDisk = new Disk();
  const base = roDisk.write;
  roDisk.write = async (path, text) => {
    if (path === SIDECAR) throw Object.assign(new Error("permission denied"), { code: "EACCES" });
    await base(path, text);
  };
  const ro = await open(roDisk);
  addText(ro.store);
  await ro.fire();
  expect(await ro.safety.save()).toBe(false);
  expect([ro.store.saveStatus(), ro.store.saveError()?.includes("permission denied"), ro.store.dirty(), roDisk.kept("recovery").length]).toEqual(["error", true, true, 1]);
});
