import { expect, test } from "nsh/test";

import { createPlayer } from "../../../../tsx/player.tsx";
import { createStudioStore, documentsText, type StudioStore } from "../../../../tsx/native-studio-store.ts";
import { DEFAULT_PREFS, studioPrefs } from "../../../../tsx/native-studio-prefs.ts";
import { differences, StudioSafety, versionOf } from "../../../../tsx/native-studio-safety.ts";
import type { StudioFiles } from "../../../../tsx/native-studio-files.ts";

const SIDECAR = "/app/scene.studio.json";
const ENTRIES = [
  { id: "main", width: 320, height: 180, fps: 30, durationInFrames: 60, component: () => null, defaultProps: {} },
  { id: "other", width: 320, height: 180, fps: 30, durationInFrames: 60, component: () => null, defaultProps: {} },
];

class Disk implements StudioFiles {
  readonly files = new Map<string, { text: string; at: number }>();
  clock = 1_700_000_000_000;
  read = async (path: string): Promise<string> => {
    const file = this.files.get(path);
    if (file === undefined) throw Object.assign(new Error(`no ${path}`), { code: "ENOENT" });
    return file.text;
  };
  write = async (path: string, text: string): Promise<void> => {
    this.clock += 1;
    this.files.set(path, { text, at: this.clock });
  };
  modified = async (path: string): Promise<number | null> => this.files.get(path)?.at ?? null;
  names = async (directory: string): Promise<string[]> => [...this.files.keys()].filter((path) => path.startsWith(`${directory}/`)).map((path) => path.slice(directory.length + 1));
  remove = async (path: string): Promise<void> => void this.files.delete(path);
  kept = (kind: string): string[] => [...this.files.keys()].filter((path) => path.includes(`/${kind}/`)).sort();
}

const settle = async (): Promise<void> => {
  for (let index = 0; index < 30; index++) await new Promise((resolve) => setTimeout(resolve, 0));
};

async function open(disk: Disk): Promise<{ store: StudioStore; safety: StudioSafety; fire: () => Promise<void> }> {
  (globalThis as { __superMotionStudioPaths?: unknown }).__superMotionStudioPaths = { entry: "/app/scene.tsx", sidecar: SIDECAR };
  studioPrefs.set(DEFAULT_PREFS);
  const store = createStudioStore(createPlayer({ entries: () => ENTRIES as never }), { read: disk.read, write: disk.write });
  let due: (() => void) | null = null;
  const safety = new StudioSafety(store, {
    files: disk,
    now: () => ++disk.clock,
    every: () => () => {},
    after: (_milliseconds, run) => {
      due = run;
      return () => {
        due = null;
      };
    },
  });
  safety.start();
  await settle();
  const fire = async (): Promise<void> => {
    const run = due;
    due = null;
    run?.();
    await settle();
  };
  return { store, safety, fire };
}

const addText = (store: StudioStore): void => store.dispatch({ type: "ADD_LAYER", kind: "text" });

test("unsaved edits go to a recovery file, come back after a crash, and the file goes away with a save", async () => {
  const disk = new Disk();
  const first = await open(disk);
  addText(first.store);
  expect(disk.kept("recovery")).toEqual([]);
  await first.fire();
  expect([disk.kept("recovery").length, disk.files.has(SIDECAR)]).toEqual([1, false]);

  const second = await open(disk);
  expect([second.store.layers().length, second.store.dirty(), second.safety.restored() !== null, second.safety.recovered()]).toEqual([1, true, true, null]);
  expect(await second.safety.save()).toBe(true);
  await settle();
  expect([disk.kept("recovery"), disk.kept("versions").length, second.store.dirty(), second.safety.restored()]).toEqual([[], 1, false, null]);
});

test("an old recovery file asks first, and edits made meanwhile do not overwrite it", async () => {
  const disk = new Disk();
  const first = await open(disk);
  addText(first.store);
  await first.fire();
  disk.clock += 3_600_000;
  const [path] = disk.kept("recovery");
  const kept = disk.files.get(path)?.text;
  const second = await open(disk);
  expect([second.store.layers().length, second.safety.recovered() !== null]).toEqual([0, true]);
  addText(second.store);
  addText(second.store);
  await second.fire();
  expect(disk.files.get(path)?.text).toBe(kept);
  second.safety.restoreRecovered();
  expect([second.store.layers().length, second.store.dirty()]).toEqual([1, true]);
});

test("a sidecar changed by another program reloads a clean window and stops a save from a changed one", async () => {
  const disk = new Disk();
  const { store, safety } = await open(disk);
  addText(store);
  await safety.save();
  const one = disk.files.get(SIDECAR)?.text ?? "";
  addText(store);
  await safety.save();
  await disk.write(SIDECAR, one);
  await safety.checkFile();
  expect([store.layers().length, safety.reloaded(), safety.conflict()]).toEqual([1, 1, null]);

  store.dispatch({ type: "ADD_LAYER", kind: "shape" });
  await disk.write(SIDECAR, documentsText(store, { main: { layers: [], markers: [] }, other: { layers: [], markers: [] } }));
  const theirs = disk.files.get(SIDECAR)?.text;
  expect(await safety.save()).toBe(false);
  expect([disk.files.get(SIDECAR)?.text === theirs, safety.conflict() !== null]).toEqual([true, true]);
  expect(differences(store.ui().documents, safety.conflict()?.documents ?? {}).map(({ text }) => text)).toEqual(["Text 1 is only here", "Shape 2 is only here"]);
  expect(await safety.keepMine()).toBe(true);
  expect([disk.files.get(SIDECAR)?.text === theirs, store.dirty()]).toEqual([false, false]);
});

test("taking the file's version and reverting both keep a version of what they replace", async () => {
  const disk = new Disk();
  const { store, safety } = await open(disk);
  addText(store);
  await safety.save();
  const saved = disk.files.get(SIDECAR)?.text ?? "";
  addText(store);
  await disk.write(SIDECAR, `${saved} `);
  await safety.checkFile();
  expect(safety.conflict()).toBe(null);
  await safety.revert();
  expect([store.layers().length, store.dirty(), safety.versions().map(({ label }) => label)]).toEqual([1, false, ["before revert", ""]]);
  await safety.restoreVersion(safety.versions()[0]);
  expect([store.layers().length, store.dirty()]).toEqual([2, true]);
});

test("a studio file that cannot be read can be read again, or replaced with a copy kept", async () => {
  const disk = new Disk();
  await disk.write(SIDECAR, "{ broken");
  const { store, safety } = await open(disk);
  expect(store.loadStatus()).toBe("error");
  addText(store);
  expect([await safety.save(), disk.files.get(SIDECAR)?.text], "a save never writes over it").toEqual([false, "{ broken"]);
  const copy = await safety.replaceUnreadable();
  expect([disk.files.get(copy ?? "")?.text, store.loadStatus(), store.saveStatus(), store.dirty()]).toEqual(["{ broken", "missing", "saved", false]);
  expect(JSON.parse(disk.files.get(SIDECAR)!.text).compositions.main.layers.length).toBe(1);

  const again = new Disk();
  await again.write(SIDECAR, "{ broken");
  const second = await open(again);
  await again.write(SIDECAR, disk.files.get(SIDECAR)!.text);
  expect([await second.safety.reload(), second.store.loadStatus(), second.store.layers().length]).toEqual([true, "loaded", 1]);
});

test("only the chosen number of versions is kept, newest first", async () => {
  const disk = new Disk();
  const { store, safety } = await open(disk);
  studioPrefs.set({ ...DEFAULT_PREFS, versionsKept: 3 });
  for (let index = 0; index < 5; index++) {
    addText(store);
    await safety.keepVersion(`v${index} / é`);
  }
  expect(safety.versions().map(({ label }) => label)).toEqual(["v4  é", "v3  é", "v2  é"]);
  expect([versionOf("notes.json"), versionOf("1700000000000.json")?.label]).toEqual([null, ""]);
});

test("COPY_DOCUMENT takes another composition's overlay as one undo step, and RESTORE_DOCUMENTS leaves the file's state to compare with", async () => {
  const { store } = await open(new Disk());
  addText(store);
  store.dispatch({ type: "ADD_MARKER", frame: 3 });
  store.dispatch({ type: "SWITCH_COMP", id: "other" });
  store.dispatch({ type: "COPY_DOCUMENT", from: "main" });
  expect([store.layers().length, store.markers().length]).toEqual([1, 1]);
  store.dispatch({ type: "UNDO" });
  expect([store.layers().length, store.markers().length]).toEqual([0, 0]);
  store.dispatch({ type: "COPY_DOCUMENT", from: "other" });
  expect(store.canRedo()).toBe(true);
  store.dispatch({ type: "MARK_SAVED" });
  const before = store.ui().documents;
  store.dispatch({ type: "RESTORE_DOCUMENTS", documents: {} });
  expect(store.dirty()).toBe(true);
  store.dispatch({ type: "RESTORE_DOCUMENTS", documents: before });
  expect(store.dirty()).toBe(false);
});
