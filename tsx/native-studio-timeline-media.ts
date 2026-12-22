import { effect, signal, untracked, type Signal } from "nsh";

import { hostUnavailable, StudioHostError, type HostFilmstrip, type HostImage, type HostMediaInfo } from "./native-studio-host";
import { clamp } from "./native-studio-model";
import type { MediaHost } from "./native-studio-timeline-model";

export type StripState<T> = { status: "loading" } | { status: "ready"; value: T } | { status: "failed"; code: string };
export type StripSpan = { time: number; perPx: number; width: number; offset: number; loopFrom: number; loopLength: number | null };
type Column = { x: number; time: number };
type Chunk = { key: string; from: number; to: number; count: number };

type Run = (host: MediaHost, abort: AbortSignal) => Promise<unknown>;
type Ask = { key: string; run: Run };
type Entry = { state: Signal<StripState<unknown>>; run: Run; abort: AbortController | null; fresh: boolean };

export const TILES_PER_CHUNK = 16;
export const PEAKS_PER_CHUNK = 512;
export const PEAK_PX = 2;
const WAIT_MS = 60;
const AT_ONCE = 4;
const KEPT_ENTRIES = 240;
const STRIP_HEIGHTS = [48, 96, 160];
const LOADING: StripState<never> = { status: "loading" };

export function sourceTime(span: StripSpan, x: number): number {
  const time = span.time + x * span.perPx;
  if (span.loopLength === null || span.loopLength <= 0) return time;
  return span.loopFrom + ((((time - span.loopFrom) % span.loopLength) + span.loopLength) % span.loopLength);
}

export function tileSeconds(span: StripSpan, tileWidth: number): number {
  return 2 ** clamp(Math.floor(Math.log2(Math.max(1e-6, tileWidth * Math.abs(span.perPx)))), -5, 14);
}

export function peakRate(span: StripSpan): number {
  return 2 ** clamp(Math.ceil(Math.log2(1 / Math.max(1e-6, PEAK_PX * Math.abs(span.perPx)))), -6, 10);
}

function chunksAt(columns: readonly Column[], seconds: number, count: number, key: string): Chunk[] {
  const chunks = new Map<number, Chunk>();
  for (const { time } of columns) {
    const index = Math.floor(Math.max(0, time) / seconds);
    if (!chunks.has(index)) chunks.set(index, { key: `${key}/${seconds}/${index}`, from: index * seconds, to: (index + 1) * seconds, count });
  }
  return [...chunks.values()];
}

export function columnsOf(span: StripSpan, step: number): Column[] {
  const columns: Column[] = [];
  for (let x = -(span.offset % step); x < span.width; x += step) columns.push({ x, time: sourceTime(span, x + step / 2) });
  return columns;
}

export function stripHeight(px: number): number {
  return STRIP_HEIGHTS.find((height) => height >= px * 2) ?? STRIP_HEIGHTS[STRIP_HEIGHTS.length - 1];
}

export function filmChunks(path: string, span: StripSpan, tileWidth: number, height: number): Chunk[] {
  return chunksAt(columnsOf(span, tileWidth), tileSeconds(span, tileWidth) * TILES_PER_CHUNK, TILES_PER_CHUNK, `film/${path}/${height}`);
}

export function peakChunks(path: string, span: StripSpan): Chunk[] {
  return chunksAt(columnsOf(span, PEAK_PX), PEAKS_PER_CHUNK / peakRate(span), PEAKS_PER_CHUNK, `peaks/${path}`);
}

export const missingFile = "ERR_HOST_NOT_FOUND";
export const noFfmpeg = "ERR_HOST_NO_FFMPEG";
export const noSound = "ERR_HOST_NO_SOUND";

export class StripCache {
  readonly host = signal<MediaHost | null>(null);
  private readonly entries = new Map<string, Entry>();
  private readonly wants = new Map<object, readonly Ask[]>();
  private timer: ReturnType<typeof setTimeout> | null = null;
  private running = 0;

  watch(): void {
    effect(() => {
      const host = this.host();
      host?.mediaVersion();
      untracked(() => {
        for (const entry of this.entries.values()) entry.fresh = false;
        this.schedule();
      });
    });
  }

  want(owner: object, asks: readonly Ask[]): void {
    if (asks.length === 0) this.wants.delete(owner);
    else this.wants.set(owner, asks);
    for (const { key, run } of asks) this.entry(key, run);
    this.schedule();
  }

  info(path: string): StripState<HostMediaInfo> {
    return this.read(`probe/${path}`, (host, abort) => host.probe(path, { signal: abort }));
  }

  thumbnail(path: string, size: number): StripState<HostImage> {
    return this.read(`thumb/${path}/${size}`, (host, abort) => host.thumbnail(path, size, { signal: abort }));
  }

  film(path: string, chunk: Chunk, height: number): StripState<HostFilmstrip> {
    const { key, run } = this.filmAsk(path, chunk, height);
    return this.entry(key, run).state() as StripState<HostFilmstrip>;
  }

  peaks(path: string, chunk: Chunk): StripState<number[]> {
    const { key, run } = this.peakAsk(path, chunk);
    return this.entry(key, run).state() as StripState<number[]>;
  }

  loaded<T>(key: string): T | null {
    const state = untracked(() => this.entries.get(key)?.state());
    return state?.status === "ready" ? (state.value as T) : null;
  }

  filmAsk(path: string, { key, from, to, count }: Chunk, height: number): Ask {
    return { key, run: (host, abort) => host.filmstrip({ path, from, to, count, height }, { signal: abort }) };
  }

  peakAsk(path: string, { key, from, to, count }: Chunk): Ask {
    return { key, run: (host, abort) => host.waveform({ path, from, to, buckets: count }, { signal: abort }) };
  }

  private read<T>(key: string, run: Run): StripState<T> {
    const entry = this.entry(key, run);
    if (!entry.fresh && entry.abort === null) this.schedule();
    return entry.state() as StripState<T>;
  }

  private entry(key: string, run: Run): Entry {
    const known = this.entries.get(key);
    if (known !== undefined) return known;
    const entry: Entry = { state: signal<StripState<unknown>>(LOADING), run, abort: null, fresh: false };
    this.entries.set(key, entry);
    return entry;
  }

  private wanted(): Set<string> {
    const keys = new Set<string>();
    for (const asks of this.wants.values()) for (const { key } of asks) keys.add(key);
    return keys;
  }

  private schedule(): void {
    if (this.timer !== null) return;
    this.timer = setTimeout(() => {
      this.timer = null;
      this.settle();
    }, WAIT_MS);
  }

  private settle(): void {
    const host = untracked(this.host);
    const wanted = this.wanted();
    const standing = (key: string): boolean => key.startsWith("probe/") || key.startsWith("thumb/") || wanted.has(key);
    for (const [key, entry] of this.entries) {
      if (standing(key)) continue;
      entry.abort?.abort();
      if (this.entries.size > KEPT_ENTRIES) this.entries.delete(key);
    }
    if (host === null) return;
    for (const [key, entry] of this.entries) {
      if (this.running >= AT_ONCE) return;
      if (standing(key) && !entry.fresh && entry.abort === null) this.start(host, entry);
    }
  }

  private start(host: MediaHost, entry: Entry): void {
    const abort = new AbortController();
    entry.abort = abort;
    entry.fresh = true;
    this.running += 1;
    const settled = (state: StripState<unknown> | null): void => {
      this.running -= 1;
      entry.abort = null;
      if (state === null) entry.fresh = false;
      else entry.state.set(state);
      this.settle();
    };
    entry.run(host, abort.signal).then(
      (value) => settled({ status: "ready", value }),
      (error: unknown) => settled(abort.signal.aborted ? null : { status: "failed", code: error instanceof StudioHostError ? error.code : hostUnavailable }),
    );
  }
}
