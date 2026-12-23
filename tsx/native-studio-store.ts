import { Clipboard, computed, effect, signal, untracked, type Signal } from "nsh";

import { writeAtomic } from "./native-studio-files";
import { StudioHost } from "./native-studio-host";
import type { PlayerState } from "./player";
import {
  EMPTY_DOCUMENT,
  exportStudioTsx,
  historyOf,
  initialStudioState,
  parseStudioSidecarText,
  reduceStudio,
  serializeStudioSidecar,
  sidecarText,
  sidecarTooLarge,
  type StudioAction,
  type StudioComp,
  type StudioDocument,
  type StudioDocuments,
  type StudioHistory,
  type StudioLayer,
  type StudioMarker,
  type StudioState,
  type StudioTab,
  type StudioTool,
} from "./native-studio-state";

export type LoadStatus = "idle" | "loaded" | "missing" | "error";
export type SaveStatus = "idle" | "saving" | "saved" | "error";

export function saveBlocked(status: LoadStatus, save: SaveStatus): boolean {
  return status === "idle" || status === "error" || save === "saving";
}

export type StudioUi = Omit<StudioState, "frame" | "playing">;

export type StudioStore = {
  state: Signal<StudioState>;
  ui: () => StudioUi;
  frame: () => number;
  playing: () => boolean;
  history: () => StudioHistory;
  dispatch: (action: StudioAction) => void;
  player: PlayerState;
  comp: () => StudioComp | null;
  layers: () => StudioLayer[];
  markers: () => StudioMarker[];
  selected: () => StudioLayer[];
  selection: () => string[];
  canUndo: () => boolean;
  canRedo: () => boolean;
  dirty: () => boolean;
  tool: () => StudioTool;
  zoom: () => "fit" | number;
  pan: () => { x: number; y: number };
  activeTab: () => StudioTab;
  gesture: () => boolean;
  endGesture: () => void;
  sidecarPath: () => string | null;
  entryPath: () => string | null;
  loadStatus: () => LoadStatus;
  loadError: () => string | null;
  saveStatus: () => SaveStatus;
  saveError: () => string | null;
  editedWhileSaving: () => boolean;
};

export type StudioStoreOptions = {
  load?: boolean;
  read?: (path: string) => Promise<string>;
  write?: (path: string, text: string) => Promise<void>;
};

type StudioPaths = { entry: string | null; sidecar: string | null };
type Internals = {
  read: (path: string) => Promise<string>;
  write: (path: string, text: string) => Promise<void>;
  loadStatus: Signal<LoadStatus>;
  loadError: Signal<string | null>;
  saveStatus: Signal<SaveStatus>;
  saveError: Signal<string | null>;
  editedWhileSaving: Signal<boolean>;
  inFlight: Promise<void> | null;
};

const internals = new WeakMap<StudioStore, Internals>();

function studioPaths(): StudioPaths {
  const raw = (globalThis as { __superMotionStudioPaths?: unknown }).__superMotionStudioPaths;
  const record = typeof raw === "object" && raw !== null ? (raw as Record<string, unknown>) : {};
  const text = (value: unknown): string | null => (typeof value === "string" && value.length > 0 ? value : null);
  return { entry: text(record.entry), sidecar: text(record.sidecar) };
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function pristine(state: StudioState): boolean {
  return !state.dirty && state.nextId === 1 && state.selectedIds.length === 0 && state.undoStack.length === 0 && state.redoStack.length === 0;
}

async function readFile(path: string): Promise<string> {
  const fs = await import("fs/promises");
  return fs.readFile(path, "utf8");
}

function project(player: PlayerState, state: StudioState): void {
  if (state.activeCompId !== null && player.current()?.id !== state.activeCompId) player.selected.set(state.activeCompId);
  if (state.frame !== player.frame()) player.seek(state.frame);
  if (state.playing !== player.playing()) {
    if (state.playing) player.play();
    else player.pause();
  }
  if (state.loop !== player.loop()) player.setLoop(state.loop);
  if (state.rate !== player.rate()) player.setRate(state.rate);
  if (state.inFrame === null && state.outFrame === null) {
    if (player.inPoint() !== null || player.outPoint() !== null) player.clearMarks();
    return;
  }
  if (player.inPoint() !== state.inFrame) player.inPoint.set(state.inFrame);
  if (player.outPoint() !== state.outFrame) player.outPoint.set(state.outFrame);
}

export function createStudioStore(player: PlayerState, options: StudioStoreOptions = {}): StudioStore {
  const state = signal<StudioState>(initialStudioState());
  const loadStatus = signal<LoadStatus>(options.load === false ? "missing" : "idle");
  const loadError = signal<string | null>(null);
  const saveStatus = signal<SaveStatus>("idle");
  const saveError = signal<string | null>(null);
  const editedWhileSaving = signal(false);

  const dispatch = (action: StudioAction): void => {
    const current = untracked(state);
    const next = reduceStudio(current, action);
    if (next === current) return;
    state.set(next);
    // why: the except wording is for changes that overtook a Save; an edit after it settled is plain unsaved work.
    if (next.documents !== current.documents && untracked(saveStatus) !== "saving") editedWhileSaving.set(false);
  };

  effect(() => {
    const snapshot = state();
    untracked(() => project(player, snapshot));
  });

  effect(() => {
    const frame = player.frame();
    const playing = player.playing();
    const loop = player.loop();
    const rate = player.rate();
    const inFrame = player.inPoint();
    const outFrame = player.outPoint();
    const compId = player.current()?.id ?? null;
    untracked(() => {
      const snapshot = state();
      const action: StudioAction = { type: "SYNC_PLAYBACK" };
      let differs = false;
      if (compId !== null && compId !== snapshot.activeCompId) {
        action.compId = compId;
        differs = true;
      }
      if (frame !== snapshot.frame) {
        action.frame = frame;
        differs = true;
      }
      if (playing !== snapshot.playing) {
        action.playing = playing;
        differs = true;
      }
      if (loop !== snapshot.loop) {
        action.loop = loop;
        differs = true;
      }
      if (rate !== snapshot.rate) {
        action.rate = rate;
        differs = true;
      }
      if (inFrame !== snapshot.inFrame) {
        action.inFrame = inFrame;
        differs = true;
      }
      if (outFrame !== snapshot.outFrame) {
        action.outFrame = outFrame;
        differs = true;
      }
      if (differs) dispatch(action);
    });
  });

  effect(() => {
    const entries = player.entries();
    untracked(() => {
      dispatch({
        type: "LOAD_COMPS",
        comps: entries.map((entry) => ({ id: entry.id, width: entry.width, height: entry.height, fps: entry.fps, duration: entry.durationInFrames })),
      });
    });
  });

  const ui = computed<StudioUi>((previous) => {
    const next = state();
    return previous !== undefined && samePaused(previous, next) ? previous : next;
  });
  const layers = computed(() => documentOf(ui()).layers);
  const selection = computed(() => ui().selectedIds);

  const store: StudioStore = {
    state,
    dispatch,
    player,
    ui,
    frame: computed(() => state().frame),
    playing: computed(() => state().playing),
    history: computed(() => historyOf(ui())),
    comp: computed(() => ui().comps.find((comp) => comp.id === ui().activeCompId) ?? null),
    layers,
    markers: computed(() => documentOf(ui()).markers),
    selected: computed<StudioLayer[]>((previous) => {
      const ids = new Set(selection());
      const next = layers().filter((layer) => ids.has(layer.id));
      return previous !== undefined && previous.length === next.length && previous.every((layer, index) => layer === next[index]) ? previous : next;
    }),
    selection,
    canUndo: computed(() => ui().undoStack.length > 0),
    canRedo: computed(() => ui().redoStack.length > 0),
    dirty: computed(() => ui().dirty),
    tool: computed(() => ui().tool),
    zoom: computed(() => ui().zoom),
    pan: computed(() => ui().pan),
    activeTab: computed(() => ui().activeTab),
    gesture: computed(() => ui().gesture !== null),
    endGesture: () => dispatch({ type: "END_GESTURE" }),
    sidecarPath: () => studioPaths().sidecar,
    entryPath: () => studioPaths().entry,
    loadStatus,
    loadError,
    saveStatus,
    saveError,
    editedWhileSaving,
  };
  internals.set(store, {
    read: options.read ?? readFile,
    write: options.write ?? writeAtomic,
    loadStatus,
    loadError,
    saveStatus,
    saveError,
    editedWhileSaving,
    inFlight: null,
  });
  if (options.load !== false) {
    const path = store.sidecarPath();
    if (path !== null) void loadFrom(store, path);
    else {
      // why: the dev host renders the window before the entry module's body runs, so the wrapper's paths are read in a later microtask.
      queueMicrotask(() => {
        const late = store.sidecarPath();
        if (late !== null) void loadFrom(store, late);
        else loadStatus.set("missing");
      });
    }
  }
  return store;
}

function documentOf(state: StudioUi): StudioDocument {
  return state.documents[state.activeCompId ?? ""] ?? EMPTY_DOCUMENT;
}

function samePaused(a: StudioUi, b: StudioUi): boolean {
  return (Object.keys(b) as (keyof StudioState)[]).every((key) => key === "frame" || key === "playing" || Object.is(a[key], b[key]));
}

const UNSAVED_SIDECAR = "the sidecar could not be loaded, so it was left unchanged";
const STILL_LOADING = "the sidecar is still loading";

export type ReadSidecar = { format: number; documents: StudioDocuments };

export function readDocuments(store: StudioStore, text: string): Promise<ReadSidecar> {
  return parseStudioSidecarText(text, (id) => untracked(store.state).comps.find((item) => item.id === id)?.fps ?? 30);
}

export function documentsText(store: StudioStore, documents: StudioDocuments): string {
  return sidecarText(serializeStudioSidecar({ comps: untracked(store.state).comps, documents }));
}

export async function readSidecar(store: StudioStore): Promise<ReadSidecar | null> {
  const path = store.sidecarPath();
  const io = internals.get(store);
  if (path === null || io === undefined) return null;
  try {
    return await readDocuments(store, await io.read(path));
  } catch (error) {
    notLoaded(io, error);
    return null;
  }
}

function notLoaded(io: Internals, error: unknown): void {
  io.loadError.set(messageOf(error));
  io.loadStatus.set((error as { code?: unknown }).code === "ENOENT" ? "missing" : "error");
}

export function adoptSidecar(store: StudioStore, { format, documents }: ReadSidecar): void {
  store.dispatch({ type: "LOAD_SIDECAR", documents, format });
  const io = internals.get(store);
  io?.loadError.set(null);
  io?.loadStatus.set("loaded");
}

export function sidecarRefused(store: StudioStore): boolean {
  const load = untracked(store.loadStatus);
  return load === "idle" || load === "error";
}

export function allowReplacing(store: StudioStore): void {
  const io = internals.get(store);
  if (io === undefined || untracked(io.loadStatus) !== "error") return;
  io.loadError.set(null);
  io.loadStatus.set("missing");
  io.saveError.set(null);
  io.saveStatus.set("idle");
}

async function loadFrom(store: StudioStore, path: string): Promise<void> {
  const io = internals.get(store);
  if (io === undefined) return;
  // why: the parse yields between macrotasks, so an edit can begin while it runs; loading over one would wipe it, so it is checked before and after.
  const preempted = (): boolean => {
    if (pristine(untracked(store.state))) return false;
    io.loadError.set(`edits began before ${path} loaded, so it was not read; reopen to merge it`);
    io.loadStatus.set("error");
    return true;
  };
  try {
    const text = await io.read(path);
    if (preempted()) return;
    const sidecar = await readDocuments(store, text);
    if (preempted()) return;
    adoptSidecar(store, sidecar);
  } catch (error) {
    notLoaded(io, error);
  } finally {
    // why: a settled read retires the still-loading refusal, or the status line would keep saying it once the file is in.
    if (untracked(io.saveError) === STILL_LOADING) {
      io.saveStatus.set("idle");
      io.saveError.set(null);
    }
  }
}

export function saveStudioSidecar(store: StudioStore): Promise<void> {
  const io = internals.get(store);
  if (io === undefined) return Promise.resolve();
  // why: two writes in flight can land in either order and leave the older body on disk, so a Save called during one waits for it, then writes the window as it stands then.
  if (io.inFlight !== null) return io.inFlight.then(() => saveStudioSidecar(store));
  const running = writeSidecar(store, io);
  io.inFlight = running;
  const settled = (): void => {
    if (io.inFlight === running) io.inFlight = null;
  };
  void running.then(settled, settled);
  return running;
}

async function writeSidecar(store: StudioStore, io: Internals): Promise<void> {
  const path = store.sidecarPath();
  if (path === null) {
    io.saveError.set("the studio has no sidecar path");
    io.saveStatus.set("error");
    return;
  }
  const load = untracked(io.loadStatus);
  // why: a sidecar that failed to load may hold layers this window cannot show, and one still loading has not shown them yet, so writing over either would erase them.
  const refused = load === "error" ? `${UNSAVED_SIDECAR} (${untracked(io.loadError) ?? "unknown error"})` : load === "idle" ? STILL_LOADING : null;
  if (refused !== null) {
    io.saveError.set(refused);
    io.saveStatus.set("error");
    return;
  }
  io.saveStatus.set("saving");
  io.saveError.set(null);
  io.editedWhileSaving.set(false);
  try {
    const snapshot = untracked(store.state);
    const sidecar = serializeStudioSidecar(snapshot);
    const tooLarge = await sidecarTooLarge(sidecar);
    if (tooLarge !== null) {
      io.saveError.set(tooLarge);
      io.saveStatus.set("error");
      return;
    }
    await io.write(path, sidecarText(sidecar));
    // why: the size count and the write span macrotasks, so an edit can land in between; the file is the snapshot, so that is what the window is judged against.
    store.dispatch({ type: "MARK_SAVED", documents: snapshot.documents });
    io.editedWhileSaving.set(untracked(store.state).dirty);
    io.saveStatus.set("saved");
  } catch (error) {
    io.saveError.set(messageOf(error));
    io.saveStatus.set("error");
  }
}

export async function copyStudioTsx(store: StudioStore): Promise<"written" | "failed" | "requested"> {
  try {
    return await Clipboard.writeText(exportStudioTsx(untracked(store.state)));
  } catch {
    return "failed";
  }
}

const hosts = new WeakMap<StudioStore, StudioHost>();

export function studioHost(store: StudioStore): StudioHost | null {
  const known = hosts.get(store);
  if (known !== undefined) return known;
  const entry = store.entryPath();
  if (entry === null) return null;
  const host = new StudioHost(entry);
  hosts.set(store, host);
  return host;
}

export function setStudioHost(store: StudioStore, host: StudioHost): void {
  hosts.set(store, host);
}
