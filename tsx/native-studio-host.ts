import { signal, untracked } from "nsh";


type Json = null | boolean | number | string | Json[] | { [key: string]: Json | undefined };
type JsonObject = { [key: string]: Json | undefined };

export type HostMediaKind = "image" | "video" | "audio" | "captions" | "font";
export type HostMediaFile = { path: string; kind: HostMediaKind; bytes: number; modified: number };
export type HostMediaInfo = {
  kind: HostMediaKind;
  width?: number;
  height?: number;
  seconds?: number;
  fps?: number;
  hasAudio?: boolean;
  hasAlpha?: boolean;
};
export type HostImage = { image: string; url: string };
export type HostFilmstrip = HostImage & { columns: number; width: number; height: number };
export type HostFrame = HostImage & { width: number; height: number };
export type HostCaptionWord = { from: number; to: number; text: string };
export type HostCaptionCue = { from: number; to: number; text: string; words?: HostCaptionWord[] };
export type HostFinding = {
  code: string;
  severity: "error" | "warning";
  message: string;
  frame: number;
  end?: number;
  box?: { x: number; y: number; width: number; height: number };
  fix?: string;
  node?: string;
};
export type HostHello = { version: string; ffmpeg: boolean; root: string };
export type HostFrameParams = {
  composition: string;
  frame: number;
  scale: number;
  document: object | null;
  props: object | null;
};
export type HostCheckParams = { composition: string; document: object | null; props: object | null; every?: string };

export type HostProgress = { done: number; total: number };
export type HostCallOptions = { signal?: AbortSignal; onProgress?: (progress: HostProgress) => void };

type HostPlace = { file?: string; line?: number; column?: number };

export class StudioHostError extends Error {
  readonly code: string;
  readonly file: string | null;
  readonly line: number | null;
  readonly column: number | null;

  constructor(code: string, message: string, place: HostPlace = {}) {
    super(message);
    this.name = "StudioHostError";
    this.code = code;
    this.file = place.file ?? null;
    this.line = place.line ?? null;
    this.column = place.column ?? null;
  }
}

export type HostState = "idle" | "starting" | "ready" | "restarting" | "unavailable";
export type HostStatus = { state: HostState; message: string | null; ffmpeg: boolean | null };

export type HostChild = {
  on: {
    (event: "stdout" | "stderr", handler: (text: string) => void): unknown;
    (event: "exit", handler: (result: { code: number | null; error?: string }) => void): unknown;
  };
  write: (text: string) => void;
  end: () => void;
  kill: () => void;
};

export type HostTransport = {
  spawn: (entry: string) => Promise<HostChild>;
  writeFile: (path: string, content: string) => Promise<void>;
  writeBytes: (path: string, bytes: Uint8Array) => Promise<void>;
  after: (milliseconds: number, run: () => void) => () => void;
};

export const hostCancelled = "ERR_HOST_CANCELLED";
export const hostSuperseded = "ERR_HOST_SUPERSEDED";
export const hostUnavailable = "ERR_HOST_UNAVAILABLE";

export function isStaleHostAnswer(error: unknown): boolean {
  return error instanceof StudioHostError && (error.code === hostCancelled || error.code === hostSuperseded);
}

type CacheGroup = "media" | "render";
type Caller = {
  resolve: (value: unknown) => void;
  reject: (error: StudioHostError) => void;
  onProgress?: (progress: HostProgress) => void;
};
type Call = {
  id: number;
  key: string;
  method: string;
  params: JsonObject;
  cache: CacheGroup | null;
  epoch: number;
  repeatable: boolean;
  retried: boolean;
  callers: Set<Caller>;
  read: (result: JsonObject) => unknown;
  onSettled: (() => void) | null;
};
type FrameSlot = { active: Call | null; waiting: Call | null; stopTimer: (() => void) | null };
type CallSettings = {
  cache?: CacheGroup;
  repeatable?: boolean;
  read?: (result: JsonObject) => unknown;
};

const cacheLimit = 600;
const inlineBytesLimit = 512 * 1024;
const frameReplaceDelay = 120;
const firstRestartDelay = 250;
const longestRestartDelay = 10_000;
const crashesBeforeGivingUp = 5;
const requestsDirectory = ".supermotion/studio/requests";

export class StudioHost {
  readonly status = signal<HostStatus>({ state: "idle", message: null, ffmpeg: null });
  readonly sourcesVersion = signal(0);
  readonly mediaVersion = signal(0);
  readonly sourceError = signal<StudioHostError | null>(null);

  private readonly entry: string;
  private readonly transport: HostTransport;
  private readonly calls = new Map<number, Call>();
  private readonly byKey = new Map<string, Call>();
  private readonly unsent = new Set<Call>();
  private readonly results = new Map<string, { group: CacheGroup; value: unknown }>();
  private readonly frames = new Map<string, FrameSlot>();
  private readonly session = Math.floor(Math.random() * 0xffffffff).toString(36);
  private readonly epochs: Record<CacheGroup, number> = { media: 0, render: 0 };
  private child: HostChild | null = null;
  private root: string | null = null;
  private nextId = 1;
  private crashes = 0;
  private stopRestart: (() => void) | null = null;
  private stderrTail = "";
  private disposed = false;

  constructor(entry: string, transport: HostTransport = processTransport()) {
    this.entry = entry;
    this.transport = transport;
  }

  listMedia(options?: HostCallOptions): Promise<HostMediaFile[]> {
    return this.call("listMedia", {}, { read: (result) => result.files }, options);
  }

  probe(path: string, options?: HostCallOptions): Promise<HostMediaInfo> {
    return this.call("probe", { path }, { cache: "media" }, options);
  }

  thumbnail(path: string, size: number, options?: HostCallOptions): Promise<HostImage> {
    return this.call("thumbnail", { path, size }, { cache: "media", read: this.withUrl }, options);
  }

  filmstrip(
    range: { path: string; from: number; to: number; count: number; height: number },
    options?: HostCallOptions,
  ): Promise<HostFilmstrip> {
    return this.call("filmstrip", { ...range }, { cache: "media", read: this.withUrl }, options);
  }

  waveform(
    range: { path: string; from: number; to: number; buckets: number },
    options?: HostCallOptions,
  ): Promise<number[]> {
    return this.call("waveform", { ...range }, { cache: "media", read: (result) => result.peaks }, options);
  }

  captions(path: string, fps: number, options?: HostCallOptions): Promise<HostCaptionCue[]> {
    return this.call("captions", { path, fps }, { cache: "media", read: (result) => result.cues }, options);
  }

  importFile(source: string, name: string, options?: HostCallOptions): Promise<string> {
    return this.call("importFile", { source, name }, { repeatable: false, read: (result) => result.path }, options);
  }

  async importParts(name: string, parts: AsyncIterable<Uint8Array>, options?: HostCallOptions): Promise<string> {
    await this.call("listMedia", {}, {}, options);
    const files: string[] = [];
    for await (const bytes of parts) {
      const file = `${requestsDirectory}/${this.session}-${this.nextId++}.part`;
      await this.transport.writeBytes(`${this.root ?? ""}/${file}`, bytes);
      files.push(file);
    }
    return this.call("importParts", { name, parts: files }, { repeatable: false, read: (result) => result.path }, options);
  }

  get projectRoot(): string | null {
    return this.root;
  }

  check(params: HostCheckParams, options?: HostCallOptions): Promise<HostFinding[]> {
    const settings: CallSettings = { cache: "render", read: (result) => result.findings };
    return this.call("check", { ...params } as JsonObject, settings, options);
  }

  frame(params: HostFrameParams, options?: HostCallOptions): Promise<HostFrame> {
    const settings: CallSettings = { cache: "render", read: this.withUrl };
    return this.request("frame", { ...params } as JsonObject, settings, options, (call) =>
      this.queueFrame(params.composition, call),
    );
  }

  retry(): void {
    if (untracked(this.status).state !== "unavailable" || this.disposed) return;
    this.crashes = 0;
    this.setState("idle");
    if (this.unsent.size > 0) this.start();
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.stopRestart?.();
    for (const slot of this.frames.values()) slot.stopTimer?.();
    this.frames.clear();
    this.failAll(new StudioHostError(hostCancelled, "the studio closed"));
    const child = this.child;
    this.child = null;
    try {
      child?.end();
    } catch {
      child?.kill();
    }
    this.results.clear();
    this.setState("idle");
  }

  private readonly withUrl = (result: JsonObject): unknown => ({
    ...result,
    url: fileUrl(`${this.root ?? ""}/${String(result.image)}`),
  });

  private call<T>(
    method: string,
    params: JsonObject,
    settings: CallSettings,
    options: HostCallOptions | undefined,
  ): Promise<T> {
    return this.request(method, params, settings, options, (call) => this.send(call));
  }

  private request<T>(
    method: string,
    params: JsonObject,
    settings: CallSettings,
    options: HostCallOptions = {},
    begin: (call: Call) => void,
  ): Promise<T> {
    if (this.disposed) return Promise.reject(new StudioHostError(hostCancelled, "the studio closed"));
    if (options.signal?.aborted) return Promise.reject(new StudioHostError(hostCancelled, "the request was cancelled"));
    const key = `${method} ${JSON.stringify(params)}`;
    const known = this.results.get(key);
    if (known !== undefined) {
      this.results.delete(key);
      this.results.set(key, known);
      return Promise.resolve(known.value as T);
    }
    return new Promise<T>((resolve, reject) => {
      const caller: Caller = { resolve: resolve as (value: unknown) => void, reject, onProgress: options.onProgress };
      const cache = settings.cache ?? null;
      const shared = settings.repeatable === false ? undefined : this.byKey.get(key);
      const call = shared ?? {
        id: this.nextId++,
        key,
        method,
        params,
        cache,
        epoch: cache === null ? 0 : this.epochs[cache],
        repeatable: settings.repeatable !== false,
        retried: false,
        callers: new Set<Caller>(),
        read: settings.read ?? ((result: JsonObject) => result),
        onSettled: null,
      };
      call.callers.add(caller);
      options.signal?.addEventListener("abort", () => this.leave(call, caller), { once: true });
      if (shared !== undefined) return;
      this.calls.set(call.id, call);
      if (call.repeatable) this.byKey.set(key, call);
      begin(call);
    });
  }

  private leave(call: Call, caller: Caller): void {
    if (!call.callers.delete(caller)) return;
    caller.reject(new StudioHostError(hostCancelled, "the request was cancelled"));
    if (call.callers.size > 0) return;
    const wasSent = !this.unsent.has(call) && !this.isWaitingFrame(call);
    this.forget(call);
    if (wasSent) this.write({ method: "cancel", params: { id: call.id } });
  }

  private forget(call: Call): void {
    this.calls.delete(call.id);
    this.unsent.delete(call);
    if (this.byKey.get(call.key) === call) this.byKey.delete(call.key);
    for (const slot of this.frames.values()) if (slot.waiting === call) slot.waiting = null;
    const settled = call.onSettled;
    call.onSettled = null;
    settled?.();
  }

  private fail(call: Call, error: StudioHostError): void {
    const callers = [...call.callers];
    call.callers.clear();
    this.forget(call);
    for (const caller of callers) caller.reject(error);
  }

  private failAll(error: StudioHostError): void {
    for (const call of [...this.calls.values()]) this.fail(call, error);
  }

  private isWaitingFrame(call: Call): boolean {
    return [...this.frames.values()].some((slot) => slot.waiting === call);
  }

  private queueFrame(composition: string, call: Call): void {
    const slot = this.frames.get(composition) ?? { active: null, waiting: null, stopTimer: null };
    this.frames.set(composition, slot);
    if (slot.active === null) {
      this.sendFrame(slot, call);
      return;
    }
    const older = slot.waiting;
    slot.waiting = call;
    if (older !== null) this.fail(older, new StudioHostError(hostSuperseded, "a newer frame took this one's place"));
    slot.stopTimer ??= this.transport.after(frameReplaceDelay, () => {
      slot.stopTimer = null;
      this.sendWaitingFrame(slot);
    });
  }

  private sendFrame(slot: FrameSlot, call: Call): void {
    slot.active = call;
    call.onSettled = () => {
      if (slot.active !== call) return;
      slot.active = null;
      this.sendWaitingFrame(slot);
    };
    this.send(call);
  }

  private sendWaitingFrame(slot: FrameSlot): void {
    slot.stopTimer?.();
    slot.stopTimer = null;
    const next = slot.waiting;
    if (next === null || this.disposed) return;
    slot.waiting = null;
    this.sendFrame(slot, next);
  }

  private send(call: Call): void {
    if (this.child !== null && this.root !== null) {
      this.deliver(call, this.child, this.root);
      return;
    }
    const { state, message } = untracked(this.status);
    if (state === "unavailable") {
      this.fail(call, new StudioHostError(hostUnavailable, message ?? "the studio host is not available"));
      return;
    }
    this.unsent.add(call);
    if (state === "idle") this.start();
  }

  private deliver(call: Call, child: HostChild, root: string): void {
    const inline = JSON.stringify({ id: call.id, method: call.method, params: call.params });
    if (inline.length * 3 <= inlineBytesLimit || utf8Length(inline) <= inlineBytesLimit) {
      this.writeLine(inline);
      return;
    }
    const paramsFile = `${requestsDirectory}/${this.session}-${call.id}.json`;
    this.transport.writeFile(`${root}/${paramsFile}`, JSON.stringify(call.params)).then(
      () => {
        if (this.child !== child || !this.calls.has(call.id)) return;
        this.write({ id: call.id, method: call.method, paramsFile });
      },
      (error: unknown) => this.fail(call, new StudioHostError("ERR_HOST_IO", messageOf(error))),
    );
  }

  private write(message: JsonObject): void {
    this.writeLine(JSON.stringify(message));
  }

  private writeLine(line: string): void {
    const child = this.child;
    if (child === null) return;
    try {
      child.write(`${line}\n`);
    } catch (error) {
      this.lost(child, messageOf(error));
      child.kill();
    }
  }

  private start(): void {
    this.setState(this.crashes > 0 ? "restarting" : "starting");
    this.stderrTail = "";
    this.transport.spawn(this.entry).then(
      (child) => {
        if (this.disposed) {
          child.kill();
          return;
        }
        this.child = child;
        child.on("stderr", (text) => {
          this.stderrTail = `${this.stderrTail}${text}\n`.slice(-2048);
        });
        child.on("stdout", (line) => {
          if (this.child === child) this.receive(line);
        });
        child.on("exit", (result) => {
          const ending = result.error ?? `supermotion studio-host exited with code ${String(result.code)}`;
          const reason = this.stderrTail.trim() || ending;
          if (this.child === child && this.root === null && this.crashes === 0) {
            this.child = null;
            this.giveUp(reason);
          } else {
            this.lost(child, reason);
          }
        });
        this.write({ id: 0, method: "hello", params: {} });
      },
      (error: unknown) => {
        if (!this.disposed) this.giveUp(`supermotion studio-host could not start: ${messageOf(error)}`);
      },
    );
  }

  private lost(child: HostChild, reason: string): void {
    if (this.child !== child) return;
    this.child = null;
    this.root = null;
    this.crashes += 1;
    if (this.crashes >= crashesBeforeGivingUp) {
      this.giveUp(reason);
      return;
    }
    for (const slot of this.frames.values()) {
      slot.stopTimer?.();
      slot.stopTimer = null;
      if (slot.waiting !== null) {
        const stale = slot.active;
        const waiting = slot.waiting;
        slot.waiting = null;
        if (stale !== null) {
          stale.onSettled = null;
          slot.active = null;
          this.fail(stale, new StudioHostError(hostSuperseded, "a newer frame took this one's place"));
        }
        slot.active = waiting;
        waiting.onSettled = () => {
          if (slot.active !== waiting) return;
          slot.active = null;
          this.sendWaitingFrame(slot);
        };
        this.unsent.add(waiting);
      }
    }
    for (const call of [...this.calls.values()]) {
      if (this.unsent.has(call) || this.isWaitingFrame(call)) continue;
      if (!call.repeatable || call.retried) {
        this.fail(call, new StudioHostError("ERR_HOST_CRASHED", reason));
      } else {
        call.retried = true;
        this.unsent.add(call);
      }
    }
    if (this.unsent.size === 0) {
      this.setState("idle", reason);
      return;
    }
    this.setState("restarting", reason);
    const delay = Math.min(longestRestartDelay, firstRestartDelay * 2 ** (this.crashes - 1));
    this.stopRestart = this.transport.after(delay, () => {
      this.stopRestart = null;
      this.start();
    });
  }

  private giveUp(message: string): void {
    this.setState("unavailable", message);
    this.failAll(new StudioHostError(hostUnavailable, message));
  }

  private receive(line: string): void {
    const message = parseObject(line);
    if (message === null) return;
    if (typeof message.event === "string") {
      this.handleEvent(message.event, message);
      return;
    }
    if (message.id === 0) {
      this.greeted(message);
      return;
    }
    const call = typeof message.id === "number" ? this.calls.get(message.id) : undefined;
    if (call === undefined) return;
    const progress = asObject(message.progress);
    if (progress !== null) {
      const { done, total } = progress as HostProgress;
      for (const caller of call.callers) caller.onProgress?.({ done, total });
      return;
    }
    const error = asObject(message.error);
    if (error !== null) {
      this.fail(call, errorFrom(error));
      return;
    }
    this.crashes = 0;
    let value: unknown;
    try {
      value = call.read(asObject(message.result) ?? {});
    } catch (error) {
      this.fail(call, new StudioHostError("ERR_HOST_BAD_RESPONSE", messageOf(error)));
      return;
    }
    if (call.cache !== null && call.epoch === this.epochs[call.cache]) this.remember(call.key, call.cache, value);
    const callers = [...call.callers];
    call.callers.clear();
    this.forget(call);
    for (const caller of callers) caller.resolve(value);
  }

  private greeted(message: JsonObject): void {
    const hello = asObject(message.result) as HostHello | null;
    if (hello === null || typeof hello.root !== "string") {
      this.giveUp("supermotion studio-host did not say hello; update supermotion");
      this.child?.kill();
      this.child = null;
      return;
    }
    this.root = hello.root.replace(/\\/g, "/");
    this.status.set({ state: "ready", message: null, ffmpeg: hello.ffmpeg });
    const waiting = [...this.unsent];
    this.unsent.clear();
    for (const call of waiting) this.send(call);
  }

  private handleEvent(name: string, message: JsonObject): void {
    if (name === "evicted" && Array.isArray(message.files)) {
      const files = new Set(message.files);
      for (const [key, { value }] of [...this.results]) {
        const image = asObject(value)?.image;
        if (image !== undefined && files.has(image)) this.results.delete(key);
      }
    } else if (name === "media") {
      this.dropResults("media");
      this.dropResults("render");
      this.mediaVersion.set(untracked(this.mediaVersion) + 1);
    } else if (name === "sources") {
      const error = asObject(message.error);
      this.dropResults("render");
      this.sourceError.set(error === null ? null : errorFrom(error));
      this.sourcesVersion.set(untracked(this.sourcesVersion) + 1);
    }
  }

  private dropResults(group: CacheGroup): void {
    this.epochs[group] += 1;
    for (const [key, entry] of [...this.results]) if (entry.group === group) this.results.delete(key);
    for (const [key, call] of [...this.byKey]) if (call.cache === group) this.byKey.delete(key);
  }

  private remember(key: string, group: CacheGroup, value: unknown): void {
    this.results.delete(key);
    this.results.set(key, { group, value });
    if (this.results.size <= cacheLimit) return;
    const oldest = this.results.keys().next().value;
    if (oldest !== undefined) this.results.delete(oldest);
  }

  private setState(state: HostState, message: string | null = null): void {
    this.status.set({ state, message, ffmpeg: untracked(this.status).ffmpeg });
  }
}

export function fileUrl(path: string): string {
  const forward = path.replace(/\\/g, "/");
  const encoded = forward.split("/").map(encodeURIComponent).join("/").replace(/^([A-Za-z])%3A\//, "$1:/");
  return encoded.startsWith("/") ? `file://${encoded}` : `file:///${encoded}`;
}

function processTransport(): HostTransport {
  return {
    spawn: async (entry) => {
      const process = await import("process");
      return process.spawn("supermotion", ["studio-host", "--entry", entry], {
        cwd: directoryOf(entry),
        stdin: "pipe",
        lines: true,
      }) as unknown as HostChild;
    },
    writeFile: async (path, content) => {
      const fs = await import("fs/promises");
      await fs.writeFile(path, content);
    },
    writeBytes: async (path, bytes) => {
      const fs = await import("fs/promises");
      await fs.writeFile(path, bytes);
    },
    after: (milliseconds, run) => {
      const timer = setTimeout(run, milliseconds);
      return () => clearTimeout(timer);
    },
  };
}

function directoryOf(path: string): string {
  const cut = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return cut <= 0 ? "/" : path.slice(0, cut);
}

function asObject(value: unknown): JsonObject | null {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? (value as JsonObject) : null;
}

function parseObject(line: string): JsonObject | null {
  try {
    return asObject(JSON.parse(line));
  } catch {
    return null;
  }
}

function errorFrom(error: JsonObject): StudioHostError {
  return new StudioHostError(String(error.code), String(error.message), error as HostPlace);
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function utf8Length(text: string): number {
  let bytes = 0;
  for (const char of text) {
    const code = char.codePointAt(0) ?? 0;
    bytes += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
  }
  return bytes;
}
