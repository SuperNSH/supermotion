import { computed, effect, signal, untracked, type Signal } from "nsh";
import { Picker } from "nsh";

import { extensionOf, fileName, pathOfUri } from "./native-studio-files";
import { isStaleHostAnswer, type HostFilmstrip, type HostMediaFile, type HostMediaInfo, type HostMediaKind, type StudioHost } from "./native-studio-host";
import type { StudioKind, StudioLayer } from "./native-studio-model";
import { addMedia, LAYER_KIND_OF, type MediaPlace } from "./native-studio-media-add";
import { toast } from "./native-studio-panels";
import type { StudioStore } from "./native-studio-store";

export type MediaSort = "name" | "newest" | "largest" | "kind";
export type MediaFilter = HostMediaKind | "all" | "used" | "unused";
export type MissingMedia = { comp: string; path: string; kind: StudioKind; layers: string[] };
export type Importing = { name: string; done: number; total: number };

export const IMPORT_EXTENSIONS: Record<string, readonly string[]> = {
  Images: ["png", "jpg", "jpeg", "webp", "gif", "bmp"],
  Video: ["mp4", "mov", "m4v", "webm", "mkv"],
  Sound: ["wav", "mp3", "m4a", "aac", "flac", "ogg", "opus"],
  Captions: ["srt", "vtt", "json"],
  Fonts: ["ttf", "otf", "woff", "woff2"],
};

export const SCRUB_FRAMES = 16;
const SCRUB_HEIGHT = 90;
const THUMBNAIL_SIZE = 240;
const PART_BYTES = 6 * 1024 * 1024;

export function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function bytesText(bytes: number): string {
  if (bytes < 1000) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1000;
  let unit = 0;
  while (value >= 999.5 && unit < units.length - 1) {
    value /= 1000;
    unit += 1;
  }
  return `${value < 9.95 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

export function secondsText(seconds: number): string {
  const whole = Math.round(seconds);
  if (seconds < 10) return `${seconds.toFixed(1)}s`;
  const two = (value: number): string => String(value).padStart(2, "0");
  return whole >= 3600 ? `${Math.floor(whole / 3600)}:${two(Math.floor(whole / 60) % 60)}:${two(whole % 60)}` : `${Math.floor(whole / 60)}:${two(whole % 60)}`;
}

export function arrange(files: readonly HostMediaFile[], options: { query: string; filter: MediaFilter; sort: MediaSort; used: ReadonlyMap<string, number> }): HostMediaFile[] {
  const words = options.query.toLowerCase().split(/\s+/).filter(Boolean);
  const kept = files.filter((file) => {
    const path = file.path.toLowerCase();
    if (!words.every((word) => path.includes(word))) return false;
    if (options.filter === "all") return true;
    if (options.filter === "used" || options.filter === "unused") return options.used.has(file.path) === (options.filter === "used");
    return file.kind === options.filter;
  });
  const byName = (a: HostMediaFile, b: HostMediaFile): number => {
    const [left, right] = [fileName(a.path).toLowerCase(), fileName(b.path).toLowerCase()];
    return left < right ? -1 : left > right ? 1 : a.path < b.path ? -1 : 1;
  };
  const by: Record<MediaSort, (a: HostMediaFile, b: HostMediaFile) => number> = {
    name: byName,
    newest: (a, b) => b.modified - a.modified || byName(a, b),
    largest: (a, b) => b.bytes - a.bytes || byName(a, b),
    kind: (a, b) => (a.kind === b.kind ? byName(a, b) : a.kind < b.kind ? -1 : 1),
  };
  return kept.sort(by[options.sort]);
}

export function usageOf(documents: Readonly<Record<string, { layers: readonly StudioLayer[] }>>): Map<string, number> {
  const used = new Map<string, number>();
  for (const { layers } of Object.values(documents)) for (const { src } of layers) if (src !== null) used.set(src, (used.get(src) ?? 0) + 1);
  return used;
}

export function missingIn(documents: Readonly<Record<string, { layers: readonly StudioLayer[] }>>, files: readonly HostMediaFile[]): MissingMedia[] {
  const known = new Set(files.map((file) => file.path));
  const missing = new Map<string, MissingMedia>();
  for (const [comp, { layers }] of Object.entries(documents)) {
    for (const layer of layers) {
      if (layer.src === null || known.has(layer.src)) continue;
      const key = `${comp} ${layer.src}`;
      const entry = missing.get(key) ?? { comp, path: layer.src, kind: layer.kind, layers: [] };
      entry.layers.push(layer.id);
      missing.set(key, entry);
    }
  }
  return [...missing.values()];
}

export function relinkCandidates(missing: MissingMedia, files: readonly HostMediaFile[]): HostMediaFile[] {
  const wanted = fileName(missing.path).toLowerCase();
  const stem = wanted.replace(/\.[^.]*$/, "");
  const score = (file: HostMediaFile): number => {
    const name = fileName(file.path).toLowerCase();
    return name === wanted ? 0 : name.startsWith(stem) ? 1 : 2;
  };
  return files.filter((file) => LAYER_KIND_OF[file.kind] === missing.kind).sort((a, b) => score(a) - score(b) || (a.path < b.path ? -1 : 1));
}

async function* inParts(file: Blob): AsyncGenerator<Uint8Array> {
  for (let from = 0; from < file.size; from += PART_BYTES) yield new Uint8Array(await file.slice(from, from + PART_BYTES).arrayBuffer());
}

export function reportImport({ added, failed }: { added: readonly string[]; failed: readonly string[] }): void {
  if (added.length > 0) toast({ title: added.length === 1 ? `${fileName(added[0])} was imported` : `${added.length} files were imported`, tone: "success" });
  if (failed.length > 0) toast({ title: failed.length === 1 ? "A file was not imported" : `${failed.length} files were not imported`, message: failed.join("\n"), tone: "danger" });
}

export class MediaLibrary {
  readonly files: Signal<HostMediaFile[]> = signal<HostMediaFile[]>([]);
  readonly status = signal<"loading" | "ready" | "failed">("loading");
  readonly error = signal<string | null>(null);
  readonly importing = signal<Importing | null>(null);
  readonly query = signal("");
  readonly filter = signal<MediaFilter>("all");
  readonly sort = signal<MediaSort>("name");
  readonly used: () => Map<string, number>;
  readonly missing: () => MissingMedia[];
  readonly shown: () => HostMediaFile[];
  readonly host: StudioHost | null;
  private readonly store: StudioStore;
  private readonly infos = new Map<string, Signal<HostMediaInfo | null>>();
  private readonly pictures = new Map<string, Signal<string | null>>();
  private readonly strips = new Map<string, Signal<HostFilmstrip | null>>();

  constructor(store: StudioStore, host: StudioHost | null) {
    this.store = store;
    this.host = host;
    this.used = computed(() => usageOf(store.ui().documents));
    this.missing = computed(() => (this.status() === "ready" ? missingIn(store.ui().documents, this.files()) : []));
    this.shown = computed(() => arrange(this.files(), { query: this.query(), filter: this.filter(), sort: this.sort(), used: this.used() }));
  }

  start(): void {
    const { host } = this;
    if (host === null) {
      this.status.set("failed");
      this.error.set("this window was opened without a project");
      return;
    }
    effect(() => {
      host.mediaVersion();
      void untracked(() => this.refresh());
    });
  }

  async refresh(): Promise<void> {
    if (this.host === null) return;
    try {
      const files = await this.host.listMedia();
      this.forgetChanged(files);
      this.files.set(files);
      this.error.set(null);
      this.status.set("ready");
    } catch (error) {
      if (isStaleHostAnswer(error)) return;
      this.error.set(messageOf(error));
      if (untracked(this.status) !== "ready") this.status.set("failed");
    }
  }

  private forgetChanged(files: readonly HostMediaFile[]): void {
    const modified = new Map(files.map((file) => [file.path, file.modified]));
    for (const file of untracked(this.files)) {
      if (modified.get(file.path) === file.modified) continue;
      for (const cache of [this.infos, this.pictures, this.strips]) cache.delete(file.path);
    }
  }

  private once<T>(cache: Map<string, Signal<T | null>>, path: string, load: (host: StudioHost) => Promise<T>): Signal<T | null> {
    const known = cache.get(path);
    if (known !== undefined) return known;
    const made = signal<T | null>(null);
    cache.set(path, made);
    if (this.host !== null) load(this.host).then((value) => made.set(value), () => {});
    return made;
  }

  info(path: string): Signal<HostMediaInfo | null> {
    return this.once(this.infos, path, (host) => host.probe(path));
  }

  thumbnail(path: string): Signal<string | null> {
    return this.once(this.pictures, path, async (host) => (await host.thumbnail(path, THUMBNAIL_SIZE)).url);
  }

  filmstrip(path: string): Signal<HostFilmstrip | null> {
    return this.once(this.strips, path, async (host) => {
      const { seconds } = await host.probe(path);
      return host.filmstrip({ path, from: 0, to: Math.max(0.1, seconds ?? 0), count: SCRUB_FRAMES, height: SCRUB_HEIGHT });
    });
  }

  add(file: { path: string; kind: HostMediaKind }, place: MediaPlace = {}): Promise<StudioLayer | null> {
    return addMedia(this.store, this.host, { path: file.path, mediaKind: file.kind }, place);
  }

  replaceTargets(kind: HostMediaKind): StudioLayer[] {
    return this.store.selected().filter((layer) => !layer.locked && layer.src !== null && layer.kind === LAYER_KIND_OF[kind]);
  }

  replace(path: string, layers: readonly string[]): void {
    const { store } = this;
    store.endGesture();
    store.dispatch({ type: "BEGIN_GESTURE", label: `Replace with ${fileName(path)}` });
    for (const id of layers) store.dispatch({ type: "REPLACE_MEDIA", id, src: path });
    store.dispatch({ type: "END_GESTURE" });
  }

  relink(missing: MissingMedia, path: string): void {
    if (untracked(this.store.comp)?.id !== missing.comp) this.store.dispatch({ type: "SWITCH_COMP", id: missing.comp });
    this.replace(path, missing.layers);
  }

  async importPaths(paths: readonly string[]): Promise<{ added: string[]; failed: string[] }> {
    return this.importEach(paths.map((path) => ({ name: fileName(path), take: (host, onProgress) => host.importFile(path, fileName(path), { onProgress }) })));
  }

  importUris(uris: readonly string[]): Promise<{ added: string[]; failed: string[] }> {
    return this.importPaths(uris.flatMap((uri) => pathOfUri(uri) ?? []));
  }

  async pick(): Promise<{ added: string[]; failed: string[] }> {
    const filters = [{ name: "Media", extensions: Object.values(IMPORT_EXTENSIONS).flat() }, ...Object.entries(IMPORT_EXTENSIONS).map(([name, extensions]) => ({ name, extensions: [...extensions] }))];
    const picked = await Picker.pickFiles({ multiple: true, filters });
    // why: NSH's picker gives a file's bytes and never its path, and reads at most 512 MiB; a drop from the Finder gives the path.
    const large = picked.filter((file) => file.file === null).map((file) => `${file.name} is over 512 MB: drop it on this panel from the Finder instead`);
    const read = picked.flatMap((entry) => (entry.file === null ? [] : [{ name: entry.name, file: entry.file }]));
    const result = await this.importEach(read.map(({ name, file }) => ({ name, take: (host) => host.importParts(name, inParts(file)) })));
    return { added: result.added, failed: [...large, ...result.failed] };
  }

  private async importEach(items: readonly { name: string; take: (host: StudioHost, onProgress: (progress: { done: number; total: number }) => void) => Promise<string> }[]): Promise<{ added: string[]; failed: string[] }> {
    const added: string[] = [];
    const failed: string[] = [];
    const known = new Set(Object.values(IMPORT_EXTENSIONS).flat());
    for (const { name, take } of items) {
      if (this.host === null) break;
      if (!known.has(extensionOf(name))) {
        failed.push(`${name} is not a kind of file the studio reads`);
        continue;
      }
      this.importing.set({ name, done: 0, total: 0 });
      try {
        added.push(await take(this.host, ({ done, total }) => this.importing.set({ name, done, total })));
      } catch (error) {
        failed.push(`${name}: ${messageOf(error)}`);
      }
    }
    this.importing.set(null);
    if (added.length > 0) await this.refresh();
    return { added, failed };
  }
}
