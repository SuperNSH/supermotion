import { effect, signal, untracked, type Signal } from "nsh";

import { directoryOf, diskFiles, fileName, isMissing, wallClock, type StudioFiles } from "./native-studio-files";
import { studioPrefs } from "./native-studio-prefs";
import { sameDocuments } from "./native-studio-reducer";
import type { StudioDocument, StudioDocuments } from "./native-studio-model";
import { adoptSidecar, allowReplacing, documentsText, readDocuments, readSidecar, saveStudioSidecar, sidecarRefused, type ReadSidecar, type StudioStore } from "./native-studio-store";

export type Recovered = { savedAt: number; documents: StudioDocuments };
export type Conflict = { file: ReadSidecar | null; documents: StudioDocuments | null; modified: number | null; problem: string | null };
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
const STILL_OPEN_MS = 2500;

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

function markOf(recovery: string): string {
  return recovery.replace(/\.json$/, ".open");
}

function cleanName(label: string): string {
  return label.trim().replace(/[^\p{L}\p{N} _-]+/gu, "").slice(0, 60);
}

type RecoveryFile = { savedAt: number; modified: number | null; sidecar: unknown };
type Left = Recovered & { path: string; modified: number | null };

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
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
  private readonly window = Math.floor(Math.random() * 0xffffffff).toString(36);
  private seen: number | null = null;
  private unreadable: number | null = null;
  private stopTimer: (() => void) | null = null;
  private work: Promise<unknown> = Promise.resolve();
  private saves: Promise<unknown> = Promise.resolve();
  private activeSaves = 0;
  private written: StudioDocuments | null = null;
  private offered: Left[] = [];
  private replaced: string[] = [];

  constructor(store: StudioStore, options: SafetyOptions = {}) {
    this.store = store;
    this.files = options.files ?? diskFiles;
    this.now = options.now ?? wallClock;
    this.every = options.every ?? repeat;
    this.after = options.after ?? later;
  }

  private place(): { recovery: string; versions: string; name: string } | null {
    const sidecar = this.store.sidecarPath();
    const state = stateDirectory(this.store.entryPath());
    if (sidecar === null || state === null) return null;
    const hash = [...directoryOf(sidecar)].reduce((sum, letter) => (Math.imul(sum, 31) + (letter.codePointAt(0) ?? 0)) >>> 0, 7).toString(36);
    const name = `${fileName(sidecar).replace(/\.studio\.json$/, "")}-${hash}`;
    return { recovery: `${state}/recovery`, versions: `${state}/versions/${name}`, name };
  }

  private recoveryPath(): string | null {
    const place = this.place();
    return place === null ? null : `${place.recovery}/${place.name}-${this.window}.json`;
  }

  private queue<T>(job: () => Promise<T>): Promise<T> {
    const done = this.work.then(job);
    this.work = done.catch(() => {});
    return done;
  }

  private report(what: string): (error: unknown) => void {
    return (error) => this.recoveryError.set(`${what}: ${messageOf(error)}`);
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
    const stop = this.every(WATCH_MS, () => {
      void this.checkFile();
      if (this.written !== null) void this.sayOpen();
    });
    return () => {
      stop();
      this.stopTimer?.();
      this.stopTimer = null;
    };
  }

  private async open(): Promise<void> {
    await this.remember();
    await this.queue(() => this.findRecoveries()).catch(this.report("Unsaved edits of an earlier session could not be looked for"));
    await this.listVersions();
  }

  private async remember(): Promise<void> {
    const sidecar = this.store.sidecarPath();
    this.seen = sidecar === null ? null : await this.files.modified(sidecar).catch(() => null);
  }

  private async sayOpen(): Promise<void> {
    const path = this.recoveryPath();
    if (path !== null) await this.queue(async () => {
      if (this.written !== null) await this.files.write(markOf(path), String(this.now()));
    }).catch(() => {});
  }

  private async lastOpen(path: string): Promise<number | null> {
    const text = await this.files.read(markOf(path)).catch(() => null);
    const at = Number(text);
    return text === null || !Number.isFinite(at) ? null : at;
  }

  private async findRecoveries(): Promise<void> {
    const place = this.place();
    if (place === null) return;
    const own = this.recoveryPath();
    const names = await this.files.names(place.recovery);
    const paths = names.filter((name) => name.startsWith(`${place.name}-`) && /^[0-9a-z]+\.json$/.test(name.slice(place.name.length + 1))).map((name) => `${place.recovery}/${name}`).filter((path) => path !== own);
    const gone: string[] = [];
    const maybeOpen: [path: string, at: number][] = [];
    for (const path of paths) {
      const at = await this.lastOpen(path);
      if (at !== null && this.now() - at < STILL_OPEN_MS) maybeOpen.push([path, at]);
      else gone.push(path);
    }
    await this.take(gone);
    if (maybeOpen.length === 0) return;
    this.after(STILL_OPEN_MS, () => {
      void this.queue(async () => {
        const closed: string[] = [];
        for (const [path, at] of maybeOpen) if ((await this.lastOpen(path)) === at) closed.push(path);
        await this.take(closed);
      }).catch(this.report("Unsaved edits of an earlier session could not be looked for"));
    });
  }

  private async take(paths: readonly string[]): Promise<void> {
    const left: Left[] = [];
    for (const path of paths) {
      const text = await this.files.read(path).catch((error: unknown) => {
        if (isMissing(error)) return null;
        throw error;
      });
      if (text === null) continue;
      try {
        const file = JSON.parse(text) as RecoveryFile;
        const { documents } = await readDocuments(this.store, JSON.stringify(file.sidecar));
        left.push({ savedAt: file.savedAt, modified: file.modified, documents, path });
      } catch (error) {
        const copy = path.replace(/\.json$/, `-unreadable-${this.now()}.txt`);
        await this.files.write(copy, text);
        await this.removeRecovery(path);
        this.recoveryError.set(`Unsaved edits of an earlier session could not be read and are kept in ${copy}: ${messageOf(error)}`);
      }
    }
    for (const found of left.sort((a, b) => b.savedAt - a.savedAt)) {
      const { store } = this;
      const dirty = untracked(store.dirty);
      if (sameDocuments(found.documents, untracked(store.ui).documents)) {
        if (dirty) this.replaced.push(found.path);
        else await this.removeRecovery(found.path);
        continue;
      }
      const fresh = this.now() - found.savedAt < RESTORE_BY_ITSELF_MS && found.modified === this.seen;
      if (fresh && !dirty && !untracked(store.gesture)) {
        store.dispatch({ type: "RESTORE_DOCUMENTS", documents: found.documents });
        this.replaced.push(found.path);
        this.restored.set({ savedAt: found.savedAt, documents: found.documents });
      } else {
        this.offered.push(found);
      }
    }
    this.offerNext();
  }

  private offerNext(): void {
    const [next] = this.offered;
    this.recovered.set(next === undefined ? null : { savedAt: next.savedAt, documents: next.documents });
  }

  private async removeRecovery(path: string): Promise<void> {
    await this.files.remove(path);
    await this.files.remove(markOf(path));
  }

  private async removeReplaced(): Promise<void> {
    for (const path of this.replaced.splice(0)) await this.removeRecovery(path);
  }

  private schedule(dirty: boolean, seconds: number): void {
    if (!dirty) {
      this.restored.set(null);
      this.stopTimer?.();
      this.stopTimer = null;
      if (this.written !== null || this.replaced.length > 0) void this.dropRecovery();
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
      const path = this.recoveryPath();
      if (path === null || !untracked(this.store.dirty) || this.written === documents) return;
      const sidecar = JSON.parse(documentsText(this.store, documents)) as unknown;
      const file: RecoveryFile = { savedAt: this.now(), modified: this.seen, sidecar };
      await this.files.write(path, JSON.stringify(file));
      this.written = documents;
      this.recoveryAt.set(this.now());
      this.recoveryError.set(null);
      await this.removeReplaced();
    }).catch((error: unknown) => {
      this.report("The recovery copy could not be written")(error);
      this.schedule(untracked(this.store.dirty), untracked(studioPrefs).recoverySeconds);
    });
  }

  dropRecovery(): Promise<void> {
    this.written = null;
    return this.queue(async () => {
      const path = this.recoveryPath();
      if (path !== null && this.written === null) await this.removeRecovery(path);
      await this.removeReplaced();
      this.recoveryAt.set(null);
    }).catch(this.report("The recovery copy could not be removed"));
  }

  async restoreRecovered(): Promise<void> {
    const [found] = this.offered;
    if (found === undefined) return;
    if (untracked(this.store.dirty)) await this.keepReplaced("before restore");
    if (this.offered[0] !== found) return;
    this.offered.shift();
    this.store.dispatch({ type: "RESTORE_DOCUMENTS", documents: found.documents });
    this.replaced.push(found.path);
    this.offerNext();
  }

  async discardRecovered(): Promise<void> {
    const found = this.offered.shift();
    this.offerNext();
    if (found !== undefined) await this.queue(() => this.removeRecovery(found.path)).catch(this.report("The recovery copy could not be removed"));
  }

  async checkFile(saving = false): Promise<void> {
    const store = this.store;
    const sidecar = store.sidecarPath();
    const busy = (): boolean => untracked(store.saveStatus) === "saving" || untracked(this.conflict) !== null || (!saving && untracked(store.gesture));
    if (sidecar === null || untracked(store.loadStatus) === "idle" || busy()) return;
    const modified = await this.files.modified(sidecar).catch(() => this.seen);
    if (modified === this.seen || busy()) return;
    if (modified === null) {
      this.conflict.set({ file: null, documents: null, modified, problem: null });
      return;
    }
    let file: ReadSidecar;
    try {
      file = await readDocuments(store, await this.files.read(sidecar));
    } catch (error) {
      // why: another program may be halfway through writing the file, so a problem counts once it is still there at the next look, or when a save would write over it.
      if (saving || this.unreadable === modified) this.conflict.set({ file: null, documents: null, modified, problem: messageOf(error) });
      this.unreadable = modified;
      return;
    }
    if (busy()) return;
    const { documents } = file;
    const { saved, documents: here } = untracked(store.ui);
    if (sameDocuments(documents, here) || (saved !== null && sameDocuments(documents, saved))) {
      this.seen = modified;
      if (sameDocuments(documents, here)) store.dispatch({ type: "MARK_SAVED", documents });
      return;
    }
    if (untracked(store.dirty)) {
      this.conflict.set({ file, documents, modified, problem: null });
      return;
    }
    this.seen = modified;
    adoptSidecar(store, file);
    this.reloaded.set(untracked(this.reloaded) + 1);
  }

  async keepMine(): Promise<boolean> {
    const found = untracked(this.conflict);
    if (found === null) return false;
    if (found.documents !== null) await this.keepReplaced("from the file", () => found.documents ?? {});
    else if (found.modified !== null) await this.copyAside();
    this.seen = found.modified;
    this.conflict.set(null);
    allowReplacing(this.store);
    return this.save();
  }

  async takeTheirs(): Promise<void> {
    const found = untracked(this.conflict);
    if (found === null) return;
    if (found.problem !== null) throw new Error(found.problem);
    await this.keepReplaced("before reload");
    this.conflict.set(null);
    this.seen = found.modified;
    if (found.file === null) this.store.dispatch({ type: "RESTORE_DOCUMENTS", documents: {} });
    else adoptSidecar(this.store, found.file);
  }

  async reload(): Promise<boolean> {
    await this.remember();
    const { seen } = this;
    const file = await readSidecar(this.store);
    if (file === null) return false;
    if (untracked(this.store.dirty)) await this.keepReplaced("before reload");
    this.seen = seen;
    adoptSidecar(this.store, file);
    return true;
  }

  private async copyAside(): Promise<string | null> {
    const sidecar = this.store.sidecarPath();
    const place = this.place();
    if (sidecar === null || place === null) return null;
    const copy = `${place.recovery}/${place.name}-unreadable-${this.now()}.txt`;
    await this.files.write(copy, await this.files.read(sidecar));
    return copy;
  }

  async replaceUnreadable(): Promise<string | null> {
    const copy = await this.copyAside();
    if (copy === null) return null;
    allowReplacing(this.store);
    this.conflict.set(null);
    await this.remember();
    await this.save();
    return copy;
  }

  isSaving(): boolean {
    return this.activeSaves > 0;
  }

  whenSaved(): Promise<void> {
    return this.saves.then(() => undefined);
  }

  save(): Promise<boolean> {
    this.activeSaves += 1;
    const done = this.saves.then(() => this.saveNow()).finally(() => {
      this.activeSaves -= 1;
    });
    this.saves = done.catch(() => {});
    return done;
  }

  private async saveNow(): Promise<boolean> {
    const store = this.store;
    if (sidecarRefused(store)) {
      await saveStudioSidecar(store);
      return false;
    }
    await this.checkFile(true);
    if (untracked(this.conflict) !== null) return false;
    await saveStudioSidecar(store);
    if (untracked(store.saveStatus) !== "saved") return false;
    await this.remember();
    if (!untracked(store.dirty)) await this.dropRecovery();
    await this.keepVersion("");
    return true;
  }

  async revert(): Promise<void> {
    const path = this.store.sidecarPath();
    if (path === null) return;
    await this.remember();
    const { seen } = this;
    const file = seen === null ? null : await readDocuments(this.store, await this.files.read(path));
    await this.keepReplaced("before revert");
    this.seen = seen;
    this.conflict.set(null);
    if (file === null) this.store.dispatch({ type: "RESTORE_DOCUMENTS", documents: {} });
    else adoptSidecar(this.store, file);
    await this.dropRecovery();
  }

  async listVersions(): Promise<void> {
    const directory = this.place()?.versions;
    if (directory === undefined) return;
    const names = await this.files.names(directory).catch(() => []);
    this.versions.set(names.flatMap((file) => versionOf(file) ?? []).sort((a, b) => b.savedAt - a.savedAt));
  }

  private async writeVersion(label: string, documents: StudioDocuments, kept: number): Promise<void> {
    await this.queue(async () => {
      const directory = this.place()?.versions;
      if (directory === undefined || kept === 0) return;
      const name = cleanName(label);
      await this.files.write(`${directory}/${this.now()}${name === "" ? "" : ` ${name}`}.json`, documentsText(this.store, documents));
      await this.listVersions();
      for (const old of untracked(this.versions).slice(kept)) await this.files.remove(`${directory}/${old.file}`);
      await this.listVersions();
    });
  }

  keepVersion(label: string): Promise<void> {
    return this.writeVersion(label, untracked(this.store.ui).documents, untracked(studioPrefs).versionsKept).catch(this.report("The version could not be kept"));
  }

  private async keepReplaced(label: string, documents: () => StudioDocuments = () => untracked(this.store.ui).documents): Promise<void> {
    let kept: StudioDocuments | null = null;
    while (kept !== documents()) {
      kept = documents();
      await this.writeVersion(label, kept, Math.max(1, untracked(studioPrefs).versionsKept));
    }
  }

  async openVersion(version: Version): Promise<StudioDocuments> {
    return (await readDocuments(this.store, await this.files.read(`${this.place()?.versions ?? ""}/${version.file}`))).documents;
  }

  async restoreVersion(version: Version): Promise<void> {
    const documents = await this.openVersion(version);
    await this.keepReplaced("before restore");
    this.store.dispatch({ type: "RESTORE_DOCUMENTS", documents });
  }

  async saveCopy(path: string): Promise<void> {
    await this.files.write(path, documentsText(this.store, untracked(this.store.ui).documents));
  }
}
