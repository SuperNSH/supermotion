import { createPlayer } from "../../../../tsx/player.tsx";
import { createStudioStore, type StudioStore } from "../../../../tsx/native-studio-store.ts";
import { DEFAULT_PREFS, studioPrefs } from "../../../../tsx/native-studio-prefs.ts";
import { StudioSafety } from "../../../../tsx/native-studio-safety.ts";
import type { StudioFiles } from "../../../../tsx/native-studio-files.ts";

export const SIDECAR = "/app/scene.studio.json";
export const ENTRIES = [
  { id: "main", width: 320, height: 180, fps: 30, durationInFrames: 60, component: () => null, defaultProps: {} },
  { id: "other", width: 320, height: 180, fps: 30, durationInFrames: 60, component: () => null, defaultProps: {} },
];

export class Disk implements StudioFiles {
  readonly files = new Map<string, { text: string; at: number }>();
  clock = 1_700_000_000_000;
  beforeRead: ((path: string) => Promise<void>) | null = null;
  full = (_path: string): boolean => false;
  read = async (path: string): Promise<string> => {
    await this.beforeRead?.(path);
    const file = this.files.get(path);
    if (file === undefined) throw Object.assign(new Error(`no ${path}`), { code: "ENOENT" });
    return file.text;
  };
  write = async (path: string, text: string): Promise<void> => {
    if (this.full(path)) throw Object.assign(new Error("no space left on device"), { code: "ENOSPC" });
    this.clock += 1;
    this.files.set(path, { text, at: this.clock });
  };
  modified = async (path: string): Promise<number | null> => this.files.get(path)?.at ?? null;
  names = async (directory: string): Promise<string[]> => [...this.files.keys()].filter((path) => path.startsWith(`${directory}/`)).map((path) => path.slice(directory.length + 1));
  remove = async (path: string): Promise<void> => void this.files.delete(path);
  kept = (kind: string): string[] => [...this.files.keys()].filter((path) => path.includes(`/${kind}/`)).sort();
}

export const settle = async (): Promise<void> => {
  for (let index = 0; index < 30; index++) await new Promise((resolve) => setTimeout(resolve, 0));
};

export type Opened = { store: StudioStore; safety: StudioSafety; fire: () => Promise<void>; tick: () => Promise<void> };

export async function open(
  disk: Disk,
  entries: () => unknown[] = () => ENTRIES,
  paths: { entry: string; sidecar: string } = { entry: "/app/scene.tsx", sidecar: SIDECAR },
): Promise<Opened> {
  (globalThis as { __superMotionStudioPaths?: unknown }).__superMotionStudioPaths = paths;
  studioPrefs.set(DEFAULT_PREFS);
  const store = createStudioStore(createPlayer({ entries: entries as never }), { read: disk.read, write: disk.write });
  let due: (() => void) | null = null;
  let watch: (() => void) | null = null;
  const safety = new StudioSafety(store, {
    files: disk,
    now: () => ++disk.clock,
    every: (_milliseconds, run) => {
      watch = run;
      return () => {
        watch = null;
      };
    },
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
  const tick = async (): Promise<void> => {
    watch?.();
    await settle();
  };
  return { store, safety, fire, tick };
}

export const addText = (store: StudioStore): void => store.dispatch({ type: "ADD_LAYER", kind: "text" });
