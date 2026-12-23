import { effect, signal, untracked, type Signal } from "nsh";

import { directoryOf, diskFiles, fileName, isMissing, wallClock, type StudioFiles } from "./native-studio-files";
import { studioPrefs } from "./native-studio-prefs";
import { sameDocuments } from "./native-studio-reducer";
import type { StudioDocument, StudioDocuments } from "./native-studio-model";
import { allowReplacing, documentsText, readDocuments, reloadSidecar, saveBlocked, saveStudioSidecar, type StudioStore } from "./native-studio-store";

export type Recovered = { savedAt: number; documents: StudioDocuments };
export type Conflict = { documents: StudioDocuments | null; modified: number | null };
export type Version = { file: string; savedAt: number; label: string };
export type Difference = { comp: string; text: string };

export type SafetyOptions = {
  files?: StudioFiles;
  now?: () => number;
  every?: (milliseconds: number, run: () => void) => () => void;
  after?: (milliseconds: number, run: () => void) => () => void;
};

const WATCH_MS = 2000;
const RESTORE_BY_ITSELF_MS = 60_000;

const repeat = (milliseconds: number, run: () => void): (() => void) => {
  const timer = setInterval(run, milliseconds);
  return () => clearInterval(timer);
};
const later = (milliseconds: number, run: () => void): (() => void) => {
  const timer = setTimeout(run, milliseconds);
  return () => clearTimeout(timer);
};

function stateDirectory(entry: string | null): string | null {
  const { fontsDir } = ((globalThis as { __superMotionStudioPaths?: unknown }).__superMotionStudioPaths ?? {}) as { fontsDir?: unknown };
  if (typeof fontsDir === "string" && fontsDir !== "") return directoryOf(fontsDir);
  return entry === null ? null : `${directoryOf(entry)}/.supermotion`;
}

function cleanName(label: string): string {
  return label.trim().replace(/[^\p{L}\p{N} _-]+/gu, "").slice(0, 60);
}

export function versionOf(file: string): Version | null {
  const match = /^(\d{13})(?: (.*))?\.json$/.exec(file);
  return match === null ? null : { file, savedAt: Number(match[1]), label: match[2] ?? "" };
}

function describe(name: string, before: number, after: number): string | null {
  return before === after ? null : `${name}: ${before} here, ${after} in the file`;
}

export function differences(here: StudioDocuments, there: StudioDocuments): Difference[] {
  const out: Difference[] = [];
  const empty: StudioDocument = { layers: [], markers: [] };
  for (const comp of [...new Set([...Object.keys(here), ...Object.keys(there)])].sort()) {
    const mine = here[comp] ?? empty;
    const theirs = there[comp] ?? empty;
    const add = (text: string | null): void => {
      if (text !== null) out.push({ comp, text });
    };
    const known = new Map(theirs.layers.map((layer) => [layer.id, layer]));
    for (const layer of mine.layers) {
      const other = known.get(layer.id);
      known.delete(layer.id);
      if (other === undefined) add(`${layer.name} is only here`);
      else if (!sameDocuments({ a: { layers: [layer], markers: [] } }, { a: { layers: [other], markers: [] } })) add(`${layer.name} differs`);
    }
    for (const layer of known.values()) add(`${layer.name} is only in the file`);
    const order = (document: StudioDocument): string => document.layers.map((layer) => layer.id).join();
    if (mine.layers.length === theirs.layers.length && known.size === 0 && order(mine) !== order(theirs)) add("The layer order differs");
    add(describe("Markers", mine.markers.length, theirs.markers.length));
  }
  return out;
}

export class StudioSafety {
  readonly recovered = signal<Recovered | null>(null);
  readonly restored = signal<Recovered | null>(null);
  readonly conflict = signal<Conflict | null>(null);
  readonly versions: Signal<Version[]> = signal<Version[]>([]);
  readonly recoveryError = signal<string | null>(null);
  readonly recoveryAt = signal<number | null>(null);
  readonly reloaded = signal(0);
  private readonly store: StudioStore;
  private readonly files: StudioFiles;
  private readonly now: () => number;
  private readonly every: NonNullable<SafetyOptions["every"]>;
  private readonly after: NonNullable<SafetyOptions["after"]>;
  private seen: number | null = null;
  private stopTimer: (() => void) | null = null;
  private work: Promise<void> = Promise.resolve();
  private written: StudioDocuments | null = null;

  constructor(store: StudioStore, options: SafetyOptions = {}) {
    this.store = store;
    this.files = options.files ?? diskFiles;
    this.now = options.now ?? wallClock;
    this.every = options.every ?? repeat;
    this.after = options.after ?? later;
  }

  private path(kind: "recovery" | "versions"): string | null {
    const sidecar = this.store.sidecarPath();
    const state = stateDirectory(this.store.entryPath());
    if (sidecar === null || state === null) return null;
    const name = fileName(sidecar).replace(/\.studio\.json$/, "");
    const place = [...directoryOf(sidecar)].reduce((hash, letter) => (Math.imul(hash, 31) + (letter.codePointAt(0) ?? 0)) >>> 0, 7).toString(36);
    return kind === "recovery" ? `${state}/recovery/${name}-${place}.json` : `${state}/versions/${name}-${place}`;
  }

  private queue(job: () => Promise<void>): Promise<void> {
    this.work = this.work.then(job).catch((error: unknown) => this.recoveryError.set(error instanceof Error ? error.message : String(error)));
    return this.work;
  }

  start(): () => void {
    const store = this.store;
    let opened = false;
    effect(() => {
      const status = store.loadStatus();
      if (opened || status === "idle") return;
      opened = true;
      void untracked(() => this.open());
    });
    effect(() => {
      store.ui().documents;
      const dirty = store.dirty();
      const seconds = studioPrefs().recoverySeconds;
      untracked(() => this.schedule(dirty, seconds));
    });
    const stop = this.every(WATCH_MS, () => void this.checkFile());
    return () => {
      stop();
      this.stopTimer?.();
      this.stopTimer = null;
    };
  }

  private async open(): Promise<void> {
    await this.remember();
    await this.queue(async () => {
      const path = this.path("recovery");
      if (path === null) return;
      const text = await this.files.read(path).catch((error: unknown) => {
        if (isMissing(error)) return null;
        throw error;
      });
      if (text === null) return;
      const file = JSON.parse(text) as { savedAt: number; modified: number | null; sidecar: unknown };
      const { documents } = await readDocuments(this.store, JSON.stringify(file.sidecar));
      const found = { savedAt: file.savedAt, documents };
      if (sameDocuments(documents, untracked(this.store.ui).documents)) {
        await this.files.remove(path);
        return;
      }
      const fresh = this.now() - file.savedAt < RESTORE_BY_ITSELF_MS && file.modified === this.seen;
      if (fresh && !untracked(this.store.dirty)) {
        this.store.dispatch({ type: "RESTORE_DOCUMENTS", documents });
        this.restored.set(found);
      } else {
        this.recovered.set(found);
      }
    });
    await this.listVersions();
  }

  private async remember(): Promise<void> {
    const sidecar = this.store.sidecarPath();
    this.seen = sidecar === null ? null : await this.files.modified(sidecar).catch(() => null);
  }

  private schedule(dirty: boolean, seconds: number): void {
    if (!dirty) {
      this.restored.set(null);
      this.stopTimer?.();
      this.stopTimer = null;
      if (this.written !== null) void this.dropRecovery();
      return;
    }
    this.stopTimer ??= this.after(seconds * 1000, () => {
      this.stopTimer = null;
      void this.writeRecovery();
    });
  }

  writeRecovery(): Promise<void> {
    return this.queue(async () => {
      const { documents } = untracked(this.store.ui);
      const path = this.path("recovery");
      if (path === null || !untracked(this.store.dirty) || this.written === documents || untracked(this.recovered) !== null) return;
      const sidecar = JSON.parse(documentsText(this.store, documents)) as unknown;
      await this.files.write(path, JSON.stringify({ savedAt: this.now(), modified: this.seen, sidecar }));
      this.written = documents;
      this.recoveryAt.set(this.now());
      this.recoveryError.set(null);
    });
  }

  dropRecovery(): Promise<void> {
    this.written = null;
    return this.queue(async () => {
      const path = this.path("recovery");
      if (path !== null) await this.files.remove(path);
      this.recoveryAt.set(null);
    });
  }

  restoreRecovered(): void {
    const found = untracked(this.recovered);
    if (found === null) return;
    this.recovered.set(null);
    this.store.dispatch({ type: "RESTORE_DOCUMENTS", documents: found.documents });
  }

  discardRecovered(): Promise<void> {
    this.recovered.set(null);
    return this.dropRecovery();
  }

  async checkFile(): Promise<void> {
    const store = this.store;
    const sidecar = store.sidecarPath();
    if (sidecar === null || untracked(store.saveStatus) === "saving" || untracked(store.loadStatus) === "idle" || untracked(this.conflict) !== null) return;
    const modified = await this.files.modified(sidecar).catch(() => this.seen);
    if (modified === this.seen || untracked(store.saveStatus) === "saving") return;
    if (modified === null) {
      this.conflict.set({ documents: null, modified });
      return;
    }
    let documents: StudioDocuments;
    try {
      documents = (await readDocuments(store, await this.files.read(sidecar))).documents;
    } catch {
      return;
    }
    const { saved, documents: here } = untracked(store.ui);
    if (sameDocuments(documents, here) || (saved !== null && sameDocuments(documents, saved))) {
      this.seen = modified;
      if (sameDocuments(documents, here)) store.dispatch({ type: "MARK_SAVED", documents });
      return;
    }
    if (untracked(store.dirty)) {
      this.conflict.set({ documents, modified });
      return;
    }
    if (await reloadSidecar(store)) {
      this.seen = modified;
      this.reloaded.set(untracked(this.reloaded) + 1);
    }
  }

  keepMine(): Promise<boolean> {
    const found = untracked(this.conflict);
    if (found === null) return Promise.resolve(false);
    this.seen = found.modified;
    this.conflict.set(null);
    return this.save();
  }

  async takeTheirs(): Promise<void> {
    const found = untracked(this.conflict);
    if (found === null) return;
    await this.keepVersion("before reload");
    this.conflict.set(null);
    this.seen = found.modified;
    if (found.documents === null) this.store.dispatch({ type: "RESTORE_DOCUMENTS", documents: {} });
    else await reloadSidecar(this.store);
  }

  async reload(): Promise<boolean> {
    if (untracked(this.store.dirty)) await this.keepVersion("before reload");
    const read = await reloadSidecar(this.store);
    await this.remember();
    return read;
  }

  async replaceUnreadable(): Promise<string | null> {
    const sidecar = this.store.sidecarPath();
    const place = this.path("recovery");
    if (sidecar === null || place === null) return null;
    const copy = place.replace(/\.json$/, `-unreadable-${this.now()}.txt`);
    await this.files.write(copy, await this.files.read(sidecar));
    allowReplacing(this.store);
    await this.remember();
    await this.save();
    return copy;
  }

  async save(): Promise<boolean> {
    const store = this.store;
    if (saveBlocked(untracked(store.loadStatus), untracked(store.saveStatus))) {
      if (untracked(store.saveStatus) !== "saving") await saveStudioSidecar(store);
      return false;
    }
    await this.checkFile();
    if (untracked(this.conflict) !== null) return false;
    await saveStudioSidecar(store);
    if (untracked(store.saveStatus) !== "saved") return false;
    await this.remember();
    if (!untracked(store.dirty)) await this.dropRecovery();
    await this.keepVersion("");
    return true;
  }

  async revert(): Promise<void> {
    await this.keepVersion("before revert");
    await this.remember();
    if (this.seen === null) this.store.dispatch({ type: "RESTORE_DOCUMENTS", documents: {} });
    else await reloadSidecar(this.store);
    await this.remember();
    await this.dropRecovery();
  }

  async listVersions(): Promise<void> {
    const directory = this.path("versions");
    if (directory === null) return;
    const names = await this.files.names(directory).catch(() => []);
    this.versions.set(names.flatMap((file) => versionOf(file) ?? []).sort((a, b) => b.savedAt - a.savedAt));
  }

  async keepVersion(label: string): Promise<void> {
    await this.queue(async () => {
      const directory = this.path("versions");
      const { versionsKept } = untracked(studioPrefs);
      if (directory === null || versionsKept === 0) return;
      const name = cleanName(label);
      await this.files.write(`${directory}/${this.now()}${name === "" ? "" : ` ${name}`}.json`, documentsText(this.store, untracked(this.store.ui).documents));
      await this.listVersions();
      for (const old of untracked(this.versions).slice(versionsKept)) await this.files.remove(`${directory}/${old.file}`);
      await this.listVersions();
    });
  }

  async openVersion(version: Version): Promise<StudioDocuments> {
    return (await readDocuments(this.store, await this.files.read(`${this.path("versions") ?? ""}/${version.file}`))).documents;
  }

  async restoreVersion(version: Version): Promise<void> {
    const documents = await this.openVersion(version);
    await this.keepVersion("before restore");
    this.store.dispatch({ type: "RESTORE_DOCUMENTS", documents });
  }

  async saveCopy(path: string): Promise<void> {
    await this.files.write(path, documentsText(this.store, untracked(this.store.ui).documents));
  }
}
